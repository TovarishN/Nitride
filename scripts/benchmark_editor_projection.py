"""Measure syntax projection and grammar reloads through the native LSP transport.

Build both binaries with the same flags and run without concurrent builds.
The report retains matched process samples, reply hashes and diagnostic counts.
"""
import argparse
import hashlib
import json
from pathlib import Path
import platform
from queue import Queue
import statistics
import subprocess
import tempfile
from threading import Thread
from time import perf_counter_ns

from release.train import frame


def digest(data):
    return hashlib.sha256(data).hexdigest()


class Session:
    def __init__(self, binary, root, memory_log=None):
        command = [binary, 'lsp']
        self.memory_log = memory_log
        if memory_log is not None:
            import sys
            command = [sys.executable, str(Path(__file__).with_name('measure_child.py')), *command]
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=memory_log, start_new_session=memory_log is not None)
        self.received = Queue()
        self.diagnostics = []
        self.diagnostic_times = []
        Thread(target=self.read, daemon=True).start()
        try:
            self.send({'id': 1, 'method': 'initialize', 'params': {'rootUri': root.as_uri()}},
                      {'method': 'initialized', 'params': {}})
            self.responses(1)
        except BaseException:
            self.stop()
            raise

    def read(self):
        try:
            stream = self.process.stdout
            while header := stream.readline():
                length = int(header.split(b':', 1)[1])
                if stream.readline() != b'\r\n':
                    raise ValueError(f'Unexpected header {header!r}')
                message = json.loads(stream.read(length))
                self.received.put((perf_counter_ns(), message))
        finally:
            self.received.put((perf_counter_ns(), None))

    def send(self, *messages):
        batch = b''.join(map(frame, messages))
        started = perf_counter_ns()
        self.process.stdin.write(batch)
        self.process.stdin.flush()
        return started

    def responses(self, *ids):
        replies = {}
        while set(replies) != set(ids):
            timestamp, message = self.received.get(timeout=60)
            if message is None:
                raise RuntimeError(f'LSP exited before answering {ids}')
            if message.get('method') == 'textDocument/publishDiagnostics':
                self.diagnostics.append(message['params'])
                self.diagnostic_times.append(timestamp)
            if message.get('id') in ids:
                replies[message['id']] = (timestamp, message)
        return replies

    def __enter__(self):
        return self

    def __exit__(self, error, *_):
        try:
            if error is None:
                self.send({'id': 999, 'method': 'shutdown', 'params': None},
                          {'method': 'exit', 'params': None})
                self.responses(999)
                if self.process.wait(timeout=10) != 0:
                    raise RuntimeError('LSP exited unsuccessfully')
        finally:
            self.stop()

    def stop(self):
        if self.process.poll() is None:
            if self.memory_log is not None:
                import os, signal
                os.killpg(self.process.pid, signal.SIGKILL)
            else:
                self.process.kill()
            self.process.wait()
        self.process.stdin.close()
        self.process.stdout.close()


def open_document(uri, text):
    return {'method': 'textDocument/didOpen', 'params': {
        'textDocument': {'uri': uri, 'text': text, 'version': 1, 'languageId': ''}}}


def barrier(id_):
    return {'id': id_, 'method': 'workspace/symbol', 'params': {'query': ''}}


def projection(session, root, size):
    uri = (root / 'sample.projected').as_uri()
    word = 'a' * 63 + ' '
    text = word * ((size - 3) // len(word)) + 'old'
    expected = [{'span': [len(text) - 3, len(text)], 'rule': 'Proj.Keyword', 'replacement': 'after'}]
    samples = []
    # An unopened URI measures request-only parsing. Then open the same
    # source and settle diagnostics to measure reuse of a matching snapshot.
    for mode in ('request_only', 'matching_snapshot'):
        if mode == 'matching_snapshot':
            session.send(open_document(uri, text), barrier(2))
            session.responses(2)
        for i in range(4):
            request_id = 10 + i * 2
            started = session.send(
                {'id': request_id, 'method': 'nitride/syntaxTokens', 'params': {
                    'textDocument': {'uri': uri}, 'text': text}},
                {'id': request_id + 1, 'method': 'nitride/benchmarkPing', 'params': {}},
            )
            replies = session.responses(request_id, request_id + 1)
            projected_at, reply = replies[request_id]
            ping_at, ping = replies[request_id + 1]
            assert reply.get('result', {}).get('nodes') == expected, reply
            assert ping['error']['code'] == -32601, ping
            if i:
                samples.append({'mode': mode, 'bytes': len(text), 'input_sha256': digest(text.encode()), 'projection_ms': (projected_at - started) / 1e6,
                                'ping_ms': (ping_at - started) / 1e6, 'ping_first': ping_at < projected_at,
                                'reply_sha256': digest(json.dumps(reply['result'], sort_keys=True).encode())})
    return samples


def reload_language(session, root):
    a = (root / 'sample.projected').as_uri()
    others = [(root / f'neighbor{i}.other').as_uri() for i in range(8)]
    session.send(open_document(a, 'old'), *(open_document(uri, 'xyz\n' * 16384) for uri in others), barrier(2))
    session.responses(2)
    initial = {notice['uri']: notice['diagnostics'] for notice in session.diagnostics}
    assert all(initial.get(uri) == [] for uri in [a, *others]), initial
    grammar = (root / 'Proj.ngr').as_uri()
    samples = []
    for i in range(4):
        session.diagnostics.clear()
        # Alternate a syntax change with restoring the initial grammar.
        source = (root / 'Proj.ngr').read_text() if i % 2 else (root / 'Proj.ngr').read_text().replace('"old"', '"new"')
        update = open_document(grammar, source) if i == 0 else {
            'method': 'textDocument/didChange', 'params': {
                'textDocument': {'uri': grammar, 'version': i + 1},
                'contentChanges': [{'text': source}]}}
        started = session.send(update, barrier(10 + i))
        at, reply = session.responses(10 + i)[10 + i]
        assert 'result' in reply, reply
        notices = [notice for notice in session.diagnostics if notice['uri'] == a]
        assert notices and bool(notices[-1]['diagnostics']) == (i % 2 == 0), notices
        adjacent = [notice for notice in session.diagnostics if notice['uri'] in others]
        assert all(notice['diagnostics'] == [] for notice in adjacent), adjacent
        if i:
            samples.append({'reload_ms': (at - started) / 1e6,
                            'affected_publications': len(notices), 'neighbor_publications': len(adjacent)})
    return samples


def workspace(root):
    (root / 'nitrogen.json').write_text(json.dumps({'languages': [
        {'name': 'Proj', 'extensions': ['.projected'], 'grammars': ['Proj.ngr'], 'start': 'Proj.Start'},
        {'name': 'Other', 'extensions': ['.other'], 'grammars': ['Other.ngr'], 'start': 'Other.Start'},
    ]}))
    (root / 'Proj.ngr').write_text(
        'syntax module Proj { token Word = "' + 'a' * 63 +
        '"; token Keyword = "old" => "after"; syntax Start = Word* Keyword; }')
    (root / 'Other.ngr').write_text('syntax module Other { token Word = "xyz"; syntax Start = Word*; }')


def cpu_model():
    if platform.system() == 'Darwin':
        result = subprocess.run(['sysctl', '-n', 'machdep.cpu.brand_string'], capture_output=True, text=True)
        if result.returncode == 0:
            return result.stdout.strip()
    return platform.processor() or platform.machine()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', required=True, type=Path)
    parser.add_argument('--after', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--pairs', type=int, default=5)
    parser.add_argument('--cpu', help='record the CPU model if the host query is unavailable')
    parser.add_argument('--build-description', required=True)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error('--pairs must be at least one')
    binaries = {'before': args.before.resolve(), 'after': args.after.resolve()}
    report = {
        'host': platform.platform(),
        'cpu': args.cpu or cpu_model(),
        'rustc': subprocess.check_output(['rustc', '-Vv'], text=True).strip(),
        'revision': subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip(),
        'build': args.build_description,
        'binaries': {label: {'path': str(path), 'sha256': digest(path.read_bytes())} for label, path in binaries.items()},
        'complete': False, 'cases': {},
    }
    for name, run in (
        ('projection_256k', lambda session, root: projection(session, root, 256 * 1024)),
        ('projection_4m', lambda session, root: projection(session, root, 4 * 1024 * 1024)),
        ('reload_with_eight_unrelated_documents', reload_language),
    ):
        case = report['cases'][name] = {'before': [], 'after': []}
        for pair in range(args.pairs):
            order = ('before', 'after') if pair % 2 == 0 else ('after', 'before')
            for label in order:
                with tempfile.TemporaryDirectory(prefix='nitride-editor-projection-') as folder:
                    root = Path(folder).resolve()
                    workspace(root)
                    with Session(binaries[label], root) as session:
                        case[label].extend(run(session, root))
        case['medians'] = {}
        for label in binaries:
            case['medians'][label] = {}
            for mode in sorted({sample.get('mode', 'reload') for sample in case[label]}):
                samples = [sample for sample in case[label] if sample.get('mode', 'reload') == mode]
                case['medians'][label][mode] = {
                    key: statistics.median(sample[key] for sample in samples)
                    for key in samples[0] if key.endswith(('_ms', '_publications'))
                }
                if mode != 'reload':
                    case['medians'][label][mode]['pings_first'] = sum(sample['ping_first'] for sample in samples)
        print(name, case['medians'], flush=True)
    report['complete'] = True
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')


if __name__ == '__main__':
    main()
