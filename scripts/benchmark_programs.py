"""Matched typed program edit benchmark through the actual LSP transport.

Run release binaries while other builds/tests are idle. Each sample checks all
diagnostics and the edited program's cross-file definition on a freshness barrier.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import statistics
import re
import tempfile
import sys

sys.path.insert(0,str(Path(__file__).resolve().parent))

from benchmark_editor_projection import Session, open_document
from benchmark_checkpoint import ROOT


def fixture(root, size, count, grouped=True):
    shutil.copytree(ROOT / 'languages/portable', root / 'portable')
    (root / 'nitride.nproj').write_text('workspace { include portable; }')
    paths = [root / f'part{i}.portable' for i in range(count)]
    if grouped:
        (root / 'nitride.program.json').write_text(json.dumps({'files':[p.name for p in paths]}))
    pieces = ['let shared : Scalar = 1;\n'] + ['']*(count-1)
    for i in range(count):
        line = 0
        while len(pieces[i]) < size//count:
            pieces[i] += f'let v{i}_{line} : Scalar = {line};\nv{i}_{line} + shared;\n'
            line += 1
        paths[i].write_text(pieces[i])
    return paths, pieces


def scenario(source, name):
    if name == 'literal':
        return source.replace('= 1;', '= 2;', 1), False
    if name == 'rename':
        return source.replace('let shared', 'let changed', 1), True
    if name == 'type':
        return source.replace('shared : Scalar = 1', 'shared : Time = duration(1)', 1), True
    if name == 'shadow':
        return source.replace('let shared : Scalar = 1;\n', 'let shared : Scalar = 1;\nlet shared : Time = duration(1);\n',1), True
    raise ValueError(name)


def run(binary, size, count, name, edits, grouped=True):
    with tempfile.TemporaryDirectory(prefix='nitride-program-bench-') as name_dir:
        root = Path(name_dir)
        paths, parts = fixture(root,size,count,grouped)
        uris = [p.as_uri() for p in paths]
        changed, invalid = scenario(parts[0],name)
        with (root/'memory.log').open('w+') as memory_log, Session(str(binary),root,memory_log) as session:
            barrier = lambda id: {'id':id,'method':'workspace/symbol','params':{'query':'__no_symbol_matches__'}}
            session.send(*(open_document(uri, part) for uri,part in zip(uris,parts)),barrier(2))
            session.responses(2)
            initial = {d['uri']:d['diagnostics'] for d in session.diagnostics}
            assert all(initial.get(uri) == [] for uri in uris), initial
            samples = []
            for i in range(edits + 1):
                source = changed if i%2 == 0 else parts[0]
                session.diagnostics.clear()
                session.diagnostic_times.clear()
                id = 1000+i
                start = session.send({'method':'textDocument/didChange','params':{
                    'textDocument':{'uri':uris[0],'version':i+2},'contentChanges':[{'text':source}]}},barrier(id))
                at,reply = session.responses(id)[id]
                assert reply.get('result') == [], reply
                diagnostics = {d['uri']:d['diagnostics'] for d in session.diagnostics}
                assert set(diagnostics) >= set(uris), diagnostics.keys()
                if not invalid or i%2:
                    assert all(diagnostics[uri] == [] for uri in uris)
                else:
                    assert any(diagnostics[uri] for uri in uris)
                # Cross-file diagnostics are normalized to relative member IDs.
                signature = [diagnostics[uri] for uri in uris]
                last_diagnostic = max(session.diagnostic_times, default=at)
                # Cross-file symbol request after the barrier. A damaged or
                # renamed use can legitimately be unresolved.
                target_text = source if count == 1 else parts[-1]
                target_lines = target_text.splitlines()
                query_line = next(j for j,line in enumerate(target_lines) if '+ shared;' in line)
                query_character = target_lines[query_line].index('shared')
                query_id = 100000+i
                request_start = session.send({'id':query_id,'method':'textDocument/definition','params':{
                    'textDocument':{'uri':uris[-1]},'position':{'line':query_line,'character':query_character}}})
                request_end, answer = session.responses(query_id)[query_id]
                location = answer.get('result')
                if isinstance(location,dict) and 'uri' in location:
                    location = dict(location,uri=uris.index(location['uri']))
                if not invalid or i%2:
                    assert location and location['uri'] == 0, answer
                if i:
                    samples.append({'ms':(at-start)/1e6,'request_ms':(request_end-request_start)/1e6,'diagnostic_ms':(last_diagnostic-start)/1e6,'signature':hashlib.sha256(json.dumps([signature,location],sort_keys=True).encode()).hexdigest(),
                                    'diagnostics':sum(map(len,signature)),'unrelated':sum(d['uri'] not in uris for d in session.diagnostics)})
        log = (root/'memory.log').read_text()
        match = re.search(r'peak_rss_bytes=(\d+)',log)
        if not match:
            raise RuntimeError('No peak RSS measurement')
        if match:
            for sample in samples:
                sample['peak_rss_bytes'] = int(match.group(1))
        return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before',type=Path,required=True)
    parser.add_argument('--after',type=Path)
    parser.add_argument('--sizes',nargs='+',type=int,default=[65536,262144,1048576])
    parser.add_argument('--files',nargs='+',type=int,default=[1,8])
    parser.add_argument('--scenarios',nargs='+',default=['literal','rename','type','shadow'])
    parser.add_argument('--ungrouped', action='store_true', help='omit explicit program manifest; one file only')
    parser.add_argument('--pairs',type=int,default=5)
    parser.add_argument('--edits',type=int,default=20)
    parser.add_argument('--output',type=Path,required=True)
    args = parser.parse_args()
    if args.ungrouped and args.files != [1]:
        parser.error('--ungrouped requires --files 1')
    args.output.parent.mkdir(parents=True,exist_ok=True)
    report = {'complete':False,'rows':[], 'grouped':not args.ungrouped}
    args.output.write_text(json.dumps(report,indent=2)+'\n')
    report.update({'before_sha256':hashlib.sha256(args.before.read_bytes()).hexdigest(),
              'after_sha256':hashlib.sha256(args.after.read_bytes()).hexdigest() if args.after else None})
    try:
        for size in args.sizes:
            for count in args.files:
                for scenario_name in args.scenarios:
                    row = {'bytes_target':size,'files':count,'scenario':scenario_name,'pairs':[]}
                    report['rows'].append(row)
                    for i in range(args.pairs):
                        variants = [('before',args.before)]
                        if args.after: variants.append(('after',args.after))
                        pair = {}
                        for label,binary in variants[::(-1 if i%2 else 1)]:
                            pair[label] = run(binary,size,count,scenario_name,args.edits,not args.ungrouped)
                        if args.after:
                            assert [s['signature'] for s in pair['before']] == [s['signature'] for s in pair['after']], 'diagnostics differ'
                        row['pairs'].append(pair)
                        args.output.write_text(json.dumps(report,indent=2)+'\n')
                    for label,_ in variants:
                        values = sorted(s['ms'] for pair in row['pairs'] for s in pair[label])
                        row[label+'_median_ms'] = statistics.median(values)
                        row[label+'_p95_ms'] = values[min(len(values)-1, int(0.95*len(values)))]
                        memory = [s.get('peak_rss_bytes') for pair in row['pairs'] for s in pair[label]]
                        if all(v is not None for v in memory): row[label+'_max_rss_bytes'] = max(memory)
                    print({k:v for k,v in row.items() if k != 'pairs'},flush=True)
        report['complete'] = True
    finally:
        args.output.write_text(json.dumps(report,indent=2)+'\n')

if __name__ == '__main__':
    main()
