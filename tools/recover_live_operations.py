"""Export a live run's durable journal for airport_schedule --replay.

A final checkpoint is authoritative. Otherwise use the initial scenario and
complete, ordered progress batches; ignore only an unterminated last line left
by an interrupted write. This exports evidence, not an automatic live restart.
"""
import argparse
import json
from pathlib import Path


def journal_from(value):
    if (not isinstance(value, dict) or type(value.get('version')) is not int
            or value['version'] != 1 or not isinstance(value.get('scenario'), dict)
            or not isinstance(value.get('attempts'), list)
            or any(not isinstance(record, dict) for record in value['attempts'])):
        raise ValueError('invalid journal structure or version')
    return value


def recover(directory):
    checkpoint = json.loads((directory / 'checkpoint.json').read_text())
    if not isinstance(checkpoint, dict):
        raise ValueError('expected checkpoint object')
    if 'benchmark' in checkpoint:
        benchmark = checkpoint['benchmark']
        if not isinstance(benchmark, dict):
            raise ValueError('expected benchmark object')
        return journal_from(benchmark.get('agent_journal'))
    journal = journal_from(checkpoint.get('agent_journal'))
    if type(checkpoint.get('version')) is not int or checkpoint['version'] != 2 or journal['attempts']:
        raise ValueError('expected initial live checkpoint version 2')
    offsets = {'attempt': 0, 'exchange': 0, 'response': 0}
    with (directory / 'progress.jsonl').open('rb') as stream:
        for sequence, line in enumerate(stream):
            if not line.endswith(b'\n'):
                break
            batch = json.loads(line)
            if (not isinstance(batch, dict)
                    or type(batch.get('version')) is not int or batch['version'] != 1
                    or type(batch.get('sequence')) is not int or batch['sequence'] != sequence):
                raise ValueError('invalid progress version or sequence')
            for name in offsets:
                offset = batch.get(name + '_offset')
                if type(offset) is not int or offset != offsets[name]:
                    raise ValueError('invalid progress offset: ' + name)
                records = batch.get(name + 's')
                if not isinstance(records, list) or any(not isinstance(record, dict) for record in records):
                    raise ValueError('invalid progress records: ' + name)
                offsets[name] += len(records)
            journal['attempts'].extend(batch['attempts'])
    return journal


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    journal = recover(args.directory)
    with args.output.open('x') as output:
        json.dump(journal, output)
        output.write('\n')
