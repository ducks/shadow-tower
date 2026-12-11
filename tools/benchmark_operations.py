#!/usr/bin/env python3
"""Run a fixed, repeated operations suite; preserve every attempt, including failures."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--suite', type=Path, default=ROOT / 'config/benchmarks/suite.json')
    parser.add_argument('--output', type=Path, required=True, help='New artifact directory')
    parser.add_argument('--workers', type=int, default=1, choices=(1, 2))
    args = parser.parse_args()
    suite = json.loads(args.suite.read_text())
    assert suite['version'] == 1
    assert 1 <= suite['repeats'] <= 10
    assert 1 <= suite['max_calls'] <= 100
    assert 0 <= suite['until'] <= 10000
    cases = suite['scenarios']
    assert 1 <= len(cases) <= 20
    assert len({c['id'] for c in cases}) == len(cases)
    for case in cases:
        assert case['id'] and all(c.isalnum() or c in '-_' for c in case['id'])
    binary = ROOT / 'target/debug/examples/airport_agent'
    assert binary.exists(), 'Build airport_agent first'
    args.output.mkdir(parents=True, exist_ok=False)
    # Snapshot inputs and provenance before any provider calls. Never load secrets into artifacts.
    source_paths = ['src/operations.rs', 'src/operations_benchmark.rs', 'examples/airport_agent.rs']
    provenance = {'suite': suite, 'revision': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
                  'working_tree_dirty': bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT)),
                  'source_sha256': {p: hashlib.sha256((ROOT / p).read_bytes()).hexdigest() for p in source_paths},
                  'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
                  'provider': {k: os.environ.get(k) for k in ['SHADOW_LLM_ENDPOINT', 'SHADOW_LLM_MODEL', 'SHADOW_LLM_MAX_TOKENS']},
                  'workers': args.workers}
    # Do not record endpoint URLs: local provider configs can contain credentials.
    del provenance['provider']['SHADOW_LLM_ENDPOINT']
    (args.output / 'manifest.json').write_text(json.dumps(provenance, indent=2) + '\n')
    for case in cases:
        payload = (args.suite.parent / case['file']).read_bytes()
        json.loads(payload)
        (args.output / (case['id'] + '.scenario.json')).write_bytes(payload)

    def execute(case, repeat):
        name = f"{case['id']}-{repeat}"
        artifact = args.output / (name + '.json')
        with (args.output / (name + '.log')).open('x') as log:
            process = subprocess.run([str(binary), '--scenario', str(args.output / (case['id'] + '.scenario.json')),
                                      '--until', str(suite['until']), '--max-calls', str(suite['max_calls']),
                                      '--output', str(artifact)], cwd=ROOT, stdout=log, stderr=log)
        row = {'scenario': case['id'], 'repeat': repeat, 'expected_complete': case['expected_complete'],
               'exit_code': process.returncode, 'artifact': artifact.name}
        try:
            report = json.loads(artifact.read_text())
            benchmark = report['benchmark']
            row.update({k: benchmark[k] for k in ['baseline', 'resource_aware_baseline', 'agent', 'stop_reason']})
            row['calls'] = len(benchmark['exchanges'])
            responses = report['provider']['responses']
            costs = [r.get('usage', {}).get('cost') for r in responses]
            row['reported_cost_usd'] = sum(c for c in costs if isinstance(c, (int, float)))
            row['cost_reporting_complete'] = len(responses) == row['calls'] and all(isinstance(c, (int, float)) for c in costs)
            row['invalid_replies'] = sum(e['error'] is not None and e['reply'] is not None for e in benchmark['exchanges'])
        except (OSError, ValueError, KeyError) as error:
            row['artifact_error'] = type(error).__name__
        return row

    rows = []
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        futures = [pool.submit(execute, case, repeat) for case in cases for repeat in range(1, suite['repeats'] + 1)]
        for future in as_completed(futures):
            row = future.result()
            rows.append(row)
            rows.sort(key=lambda r: (r['scenario'], r['repeat']))
            temporary = args.output / 'summary.tmp'
            temporary.write_text(json.dumps(rows, indent=2) + '\n')
            temporary.replace(args.output / 'summary.json')
            print(json.dumps(row), flush=True)
    assert len(rows) == len(cases) * suite['repeats']
    if any('artifact_error' in row for row in rows):
        raise SystemExit('Some runs failed to produce evidence; inspect logs')


if __name__ == '__main__':
    main()
