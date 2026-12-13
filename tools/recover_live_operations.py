"""Export a live run's durable journal for airport_schedule --replay.

A final checkpoint is authoritative. Otherwise use the initial scenario and
complete, ordered progress batches; ignore only an unterminated last line left
by an interrupted write. This exports evidence, not an automatic live restart.
"""
import argparse
import json
from pathlib import Path


def recover(directory):
    checkpoint = json.loads((directory / 'checkpoint.json').read_text())
    if 'benchmark' in checkpoint:
        return checkpoint['benchmark']['agent_journal']
    journal = checkpoint['agent_journal']
    if checkpoint.get('version') != 2 or journal['attempts']:
        raise ValueError('expected initial live checkpoint version 2')
    offsets = {'attempt': 0, 'exchange': 0, 'response': 0}
    with (directory / 'progress.jsonl').open('rb') as stream:
        for sequence, line in enumerate(stream):
            if not line.endswith(b'\n'):
                break
            batch = json.loads(line)
            if batch.get('version') != 1 or batch.get('sequence') != sequence:
                raise ValueError('invalid progress version or sequence')
            for name in offsets:
                if batch.get(name + '_offset') != offsets[name]:
                    raise ValueError('invalid progress offset: ' + name)
                offsets[name] += len(batch[name + 's'])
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
