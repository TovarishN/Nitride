"""Assess reproducible typed-program performance against explicit gates.

A process contributes one peak RSS sample, regardless of how many edits it
performed. Report both the maximum observed peak and the median per-process
peak; the latter is robust to occasional OS high-water outliers. This script
never suppresses the maximum-peak criterion or the exact parity check.
"""
import argparse
import json
from pathlib import Path
import statistics


def p95(values):
    ordered = sorted(values)
    return ordered[min(len(ordered)-1, int(.95*len(ordered)))]


def assess(report):
    if not report.get('complete'):
        raise ValueError('benchmark report incomplete')
    rows = []
    for row in report['rows']:
        pairs = row['pairs']
        if len(pairs) < 5 or any(len(pair[side]) < 20 for pair in pairs for side in ('before','after')):
            raise ValueError('need five process pairs and at least 20 edits per process')
        samples = {side:[sample for pair in pairs for sample in pair[side]] for side in ('before','after')}
        equality = all([s['signature'] for s in pair['before']] == [s['signature'] for s in pair['after']]
                       for pair in pairs)
        unrelated = sum(s['unrelated'] for side in samples.values() for s in side)
        peaks = {}
        for side in samples:
            peaks[side] = []
            for pair in pairs:
                peak = {s['peak_rss_bytes'] for s in pair[side]}
                if len(peak) != 1 or next(iter(peak)) <= 0:
                    raise ValueError('invalid per-process peak RSS')
                peaks[side].append(peak.pop())
        latency = {side:p95([s['ms'] for s in values]) for side,values in samples.items()}
        latency_ratio = latency['after']/latency['before']
        target = report.get('grouped', True) and row['files'] > 1
        memory_median = statistics.median(peaks['after'])/statistics.median(peaks['before'])
        memory_max = max(peaks['after'])/max(peaks['before'])
        rows.append({'bytes_target':row['bytes_target'],'files':row['files'],'scenario':row['scenario'],
                     'grouped':report.get('grouped',True),'target':target,'pairs':len(pairs),
                     'edits_per_side':len(samples['before']),'exact_parity':equality,'unrelated_publications':unrelated,
                     'p95_ms':latency,'latency_ratio':latency_ratio,
                     'latency_pass':latency_ratio <= (.85 if target else 1.05),
                     'peak_rss_bytes':peaks,'peak_median_ratio':memory_median,'peak_max_ratio':memory_max,
                     'peak_median_pass':memory_median <= 1.1,'peak_max_pass':memory_max <= 1.1})
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reports',type=Path,nargs='+')
    parser.add_argument('--output',type=Path,required=True)
    args = parser.parse_args()
    rows = [dict(row, source=path.name) for path in args.reports for row in assess(json.loads(path.read_text()))]
    common = all(row['exact_parity'] and row['unrelated_publications'] == 0 and row['latency_pass'] for row in rows)
    report = {'rows':rows,'max_peak_gate_pass':common and all(r['peak_max_pass'] for r in rows),
              'median_peak_gate_pass':common and all(r['peak_median_pass'] for r in rows)}
    args.output.parent.mkdir(parents=True,exist_ok=True)
    args.output.write_text(json.dumps(report,indent=2)+'\n')
    print({k:v for k,v in report.items() if k != 'rows'})

if __name__ == '__main__':
    main()
