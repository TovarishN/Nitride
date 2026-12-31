"""Prepare and optionally launch an isolated Zed typed-program handshake probe.

The native GUI must be usable. The probe verifies initial LSP traffic; it does
not simulate unsaved editor keystrokes or claim manual visual acceptance.
Only disposable workspace sources are logged.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time
from urllib.parse import urlparse, unquote

from benchmark_checkpoint import ROOT


PROXY = '''#!/usr/bin/env python3
import os, subprocess, sys, threading
from pathlib import Path
ROOT = Path(__file__).parent
server = subprocess.Popen([str(ROOT/'nitride'), 'lsp'], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
def forward(source, destination, log_path):
    with log_path.open('ab', buffering=0) as log:
        try:
            while chunk := source.read1(65536):
                log.write(chunk)
                destination.write(chunk)
                destination.flush()
        except (BrokenPipeError, OSError):
            pass
        finally:
            if destination is server.stdin:
                destination.close()
threading.Thread(target=forward, args=(sys.stdin.buffer, server.stdin, ROOT/'client.lsp'), daemon=True).start()
forward(server.stdout, sys.stdout.buffer, ROOT/'server.lsp')
sys.exit(server.wait())
'''


def messages(path):
    """Only complete Content-Length frames; tolerate a partial trailing message."""
    if not path.exists():
        return []
    data = path.read_bytes()
    result = []
    while b'\r\n\r\n' in data:
        header, data = data.split(b'\r\n\r\n', 1)
        size = next((int(line.split(b':',1)[1]) for line in header.split(b'\r\n')
                     if line.lower().startswith(b'content-length:')), None)
        if size is None or len(data) < size:
            break
        result.append(json.loads(data[:size]))
        data = data[size:]
    return result


def prepare(root, binary, extension_wasm, grammar_wasm):
    data = root/'zed-data'
    extension = data/'extensions/installed/nitride'
    extension.mkdir(parents=True)
    for name in ('extension.toml',):
        shutil.copy2(ROOT/'editors/zed'/name, extension/name)
    shutil.copytree(ROOT/'editors/zed/languages', extension/'languages')
    shutil.copy2(extension_wasm, extension/'extension.wasm')
    (extension/'grammars').mkdir()
    shutil.copy2(grammar_wasm, extension/'grammars/nitride.wasm')
    # The proxy and server are outside the workspace (no file-watcher churn).
    shutil.copy2(binary, root/'nitride')
    proxy = root/'nitride-proxy'
    proxy.write_text(PROXY)
    proxy.chmod(0o700)
    workspace = root/'workspace'
    shutil.copytree(ROOT/'languages/portable', workspace/'portable')
    (workspace/'nitride.nproj').write_text('workspace { include portable; }')
    (workspace/'nitride.program.json').write_text(json.dumps({'files':['declarations.portable','main.portable']}))
    (workspace/'declarations.portable').write_text('let x : Scalar = 6; // no final newline')
    (workspace/'main.portable').write_text('x * 7;')
    settings = workspace/'.zed/settings.json'
    settings.parent.mkdir()
    settings.write_text(json.dumps({'file_types':{'Nitride Program':['portable']},
                                    'lsp':{'nitride':{'binary':{'path':str(proxy),'arguments':[]}}}},indent=2))
    return workspace, data


def is_main(uri, workspace):
    if not isinstance(uri, str):
        return False
    parsed = urlparse(uri)
    return parsed.scheme == 'file' and Path(unquote(parsed.path)).resolve() == (workspace/'main.portable').resolve()


def probe(cli, root, workspace, data, timeout):
    command = [str(cli), '--foreground', '--user-data-dir', str(data), '--new',
               str(workspace), str(workspace/'main.portable')]
    with (root/'zed.log').open('wb') as log:
        process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            end = time.monotonic() + timeout
            while time.monotonic() < end and process.poll() is None:
                if any(m.get('method') == 'textDocument/publishDiagnostics' and
                       is_main(m.get('params',{}).get('uri'), workspace)
                       for m in messages(root/'server.lsp')):
                    break
                time.sleep(.2)
        finally:
            if process.poll() is None:
                import os
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                except ProcessLookupError:
                    pass
    opened = any(m.get('method') == 'textDocument/didOpen' and
                 is_main(m.get('params',{}).get('textDocument',{}).get('uri'), workspace)
                 for m in messages(root/'client.lsp'))
    diagnostics = [m['params']['diagnostics'] for m in messages(root/'server.lsp')
                   if m.get('method') == 'textDocument/publishDiagnostics' and
                   is_main(m.get('params',{}).get('uri'), workspace)]
    return {'handshake_complete':opened and bool(diagnostics) and diagnostics[-1] == [],
            'main_did_open':opened, 'main_diagnostics':diagnostics,
            'exit':process.returncode, 'log':(root/'zed.log').read_text(errors='replace')}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--zed',type=Path,required=True,help='installed Zed CLI executable')
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--extension-wasm',type=Path,required=True)
    parser.add_argument('--grammar-wasm',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--timeout',type=int,default=30)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True,exist_ok=True)
    report = {'manual_acceptance':False, 'handshake_complete':False,
              'server_sha256':hashlib.sha256(args.binary.read_bytes()).hexdigest(),
              'extension_sha256':hashlib.sha256(args.extension_wasm.read_bytes()).hexdigest(),
              'grammar_sha256':hashlib.sha256(args.grammar_wasm.read_bytes()).hexdigest()}
    try:
        report['zed_version'] = subprocess.check_output([str(args.zed),'--version'],text=True).strip()
        with tempfile.TemporaryDirectory(prefix='nitride-zed-') as name:
            root = Path(name)
            workspace, data = prepare(root,args.binary,args.extension_wasm,args.grammar_wasm)
            report.update(probe(args.zed,root,workspace,data,args.timeout))
    except Exception as error:
        report['error'] = str(error)
    finally:
        args.output.write_text(json.dumps(report,indent=2)+'\n')
    if not report['handshake_complete']:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
