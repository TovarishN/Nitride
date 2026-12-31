"""Check recovery edit sequences through LSP and record time to usable completion.

This is an interactive-sized workload, not the fresh Engine recovery matrix.
Each edited result (diagnostics, completion, definition and checked quick fixes)
is compared with a fresh server opened on exactly the same source.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import tempfile

from benchmark_checkpoint import ROOT
from benchmark_editor_projection import Session, open_document


ORIGINAL = 'let first : Scalar = 1;\nfirst + 2;\nlet later : Scalar = 3;\nlater * 4;'
SCENARIOS = {
    'missing-delimiter': ORIGINAL.replace('first + 2;', 'first + 2', 1),
    'truncated-call': ORIGINAL.replace('first + 2;', 'duration(', 1),
    'malformed-paste': ORIGINAL.replace('let later', '@@@ ;\nlet later', 1),
}


def inspect(session, uri, text, step, notification, timed=True):
    lines = text.splitlines()
    line = next(i for i, value in enumerate(lines) if value.startswith('later *'))
    full_range = {'start': {'line': 0, 'character': 0},
                  'end': {'line': len(lines)-1, 'character': len(lines[-1])}}
    base = 100 + 10 * step
    document = {'uri': uri}
    session.diagnostics.clear()
    session.diagnostic_times.clear()
    # The completion request is the freshness barrier. Issue it directly with
    # the edit, rather than first settling analysis with another request.
    start = session.send(notification, {'id': base, 'method': 'textDocument/completion',
                         'params': {'textDocument': document, 'position': {'line': line, 'character': 3}}})
    completed, completion = session.responses(base)[base]
    assert 'result' in completion, completion
    items = completion['result']
    assert any(item['label'] == 'later' for item in items), (text, items)
    diagnostics = [notice['diagnostics'] for notice in session.diagnostics if notice['uri'] == uri]
    assert diagnostics, text
    diagnostic = diagnostics[-1]
    session.send({'id': base+1, 'method': 'textDocument/definition',
                  'params': {'textDocument': document, 'position': {'line': line, 'character': 1}}},
                 {'id': base+2, 'method': 'textDocument/codeAction',
                  'params': {'textDocument': document, 'range': full_range,
                             'context': {'diagnostics': diagnostic, 'only': ['quickfix']}}})
    replies = session.responses(base+1, base+2)
    definition = replies[base+1][1]['result']
    actions = replies[base+2][1]['result']
    # Avoid recording temporary paths in the retained report.
    observation = json.loads(json.dumps({'diagnostics': diagnostic, 'completion': items,
                                        'definition': definition, 'repairs': actions}).replace(uri, 'fixture'))
    sample = {'source': text, 'observation': observation}
    if timed:
        sample['completion_ms'] = (completed - start) / 1e6
    return sample


def run(binary, repeats):
    with tempfile.TemporaryDirectory(prefix='nitride-recovery-edit-') as name:
        root = Path(name)
        shutil.copytree(ROOT/'languages/portable', root/'portable')
        (root/'nitride.nproj').write_text('workspace { include portable; }')
        source = root/'main.portable'
        source.write_text(ORIGINAL)
        uri = source.as_uri()
        cases = [('restored', ORIGINAL), *SCENARIOS.items()]
        fresh = {}
        for name, text in cases:
            with Session(str(binary), root) as session:
                fresh[name] = inspect(session, uri, text, 0, open_document(uri, text), timed=False)['observation']
        samples = []
        with Session(str(binary), root) as session:
            first = inspect(session, uri, ORIGINAL, 0, open_document(uri, ORIGINAL))
            assert first['observation'] == fresh['restored']
            step = 0
            for _ in range(repeats):
                for name, text in SCENARIOS.items():
                    for label, content in ((name, text), ('restored', ORIGINAL)):
                        step += 1
                        sample = inspect(session, uri, content, step,
                            {'method':'textDocument/didChange','params':{'textDocument':{'uri':uri,'version':step+1},
                                                                        'contentChanges':[{'text':content}]}})
                        assert sample['observation'] == fresh[label], (label, sample['observation'], fresh[label])
                        samples.append({'case':label, 'completion_ms':sample['completion_ms'],
                                        'diagnostics':len(sample['observation']['diagnostics']),
                                        'repairs':len(sample['observation']['repairs']),
                                        'later_definition':sample['observation']['definition']})
    return {'binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),
            'fresh_observations':fresh,'samples':samples,'complete':True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,required=True)
    parser.add_argument('--repeats',type=int,default=10)
    parser.add_argument('--output',type=Path,required=True)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True,exist_ok=True)
    report = run(args.binary,args.repeats)
    args.output.write_text(json.dumps(report,indent=2)+'\n')

if __name__ == '__main__':
    main()
