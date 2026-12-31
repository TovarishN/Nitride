"""Measure same-symbol references in an ordered typed program (exploratory)."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import tempfile

from benchmark_programs import fixture
from benchmark_editor_projection import Session, open_document


def run(binaries, size, files, repeats):
    report = {'complete': False, 'measurements': [], 'size': size, 'files': files}
    with tempfile.TemporaryDirectory(prefix='nitride-refs-') as name:
        root = Path(name)
        paths, parts = fixture(root, size, files)
        uris = [p.as_uri() for p in paths]
        expected = 1 + sum(s.count('+ shared;') for s in parts)
        for binary in binaries:
            samples = []
            signature = None
            with Session(str(binary), root) as session:
                session.send(*(open_document(uri, part) for uri, part in zip(uris, parts)),
                             {'id': 2, 'method': 'workspace/symbol',
                              'params': {'query': '__no_symbol_matches__'}})
                session.responses(2)
                for i in range(repeats + 1):
                    request_id = 100 + i
                    start = session.send({'id': request_id, 'method': 'textDocument/references',
                                          'params': {'textDocument': {'uri': uris[0]},
                                                     'position': {'line': 0, 'character': 4},
                                                     'context': {'includeDeclaration': True}}})
                    end, reply = session.responses(request_id)[request_id]
                    locations = reply['result']
                    assert len(locations) == expected, (len(locations), expected)
                    normalized = [dict(value, uri=uris.index(value['uri'])) for value in locations]
                    fingerprint = hashlib.sha256(json.dumps(normalized, sort_keys=True).encode()).hexdigest()
                    if signature is None:
                        signature = fingerprint
                    assert fingerprint == signature
                    if i:
                        samples.append((end - start) / 1e6)
            report['measurements'].append({'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
                                           'locations': expected, 'signature': signature,
                                           'samples_ms': samples, 'median_ms': statistics.median(samples)})
    assert len({m['signature'] for m in report['measurements']}) == 1
    report['complete'] = True
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', required=True, type=Path)
    parser.add_argument('--after', required=True, type=Path)
    parser.add_argument('--size', default=262144, type=int)
    parser.add_argument('--files', default=8, type=int)
    parser.add_argument('--repeats', default=3, type=int)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    report = run([args.before, args.after], args.size, args.files, args.repeats)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()
