import importlib.util
import copy
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('recovery', Path(__file__).resolve().parents[1] / 'tools/recover_live_operations.py')
recovery = importlib.util.module_from_spec(spec)
spec.loader.exec_module(recovery)


class Recovery(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.path = Path(temporary.name)
        self.initial = {'version': 2, 'agent_journal': {'version': 1, 'scenario': {}, 'attempts': []}}
        self.batch = {'version': 1, 'sequence': 0, 'attempt_offset': 0,
                      'exchange_offset': 0, 'response_offset': 0,
                      'attempts': [{'test': 1}], 'exchanges': [{'decision': 1}],
                      'responses': [{'choices': []}]}
        self.write_checkpoint(self.initial)

    def write_checkpoint(self, value):
        (self.path / 'checkpoint.json').write_text(json.dumps(value))

    def write_batches(self, *batches):
        (self.path / 'progress.jsonl').write_text(''.join(json.dumps(b) + '\n' for b in batches))

    def test_multiple_batches_and_empty_progress(self):
        self.write_batches()
        self.assertEqual(recovery.recover(self.path), self.initial['agent_journal'])
        second = dict(self.batch, sequence=1, attempt_offset=1, exchange_offset=1,
                      response_offset=1, attempts=[{'test': 2}], exchanges=[], responses=[])
        self.write_batches(self.batch, second)
        self.assertEqual(recovery.recover(self.path)['attempts'], [{'test': 1}, {'test': 2}])

    def test_malformed_complete_batches(self):
        mutations = []
        for name in ('attempts', 'exchanges', 'responses'):
            for value in ({}, '', None, [1], ['record']):
                mutations.append((name, value))
        for name in ('version', 'sequence', 'attempt_offset', 'exchange_offset', 'response_offset'):
            for value in (True, False, 0.0, 1.0, -1, None, '0', 99):
                mutations.append((name, value))
        for name, value in mutations:
            with self.subTest(field=name, value=value):
                self.write_batches(dict(self.batch, **{name: value}))
                with self.assertRaises(ValueError):
                    recovery.recover(self.path)
        for value in ([], None, 'batch'):
            with self.subTest(batch=value):
                self.write_batches(value)
                with self.assertRaises(ValueError):
                    recovery.recover(self.path)
        for name in self.batch:
            with self.subTest(missing=name):
                batch = self.batch.copy()
                del batch[name]
                self.write_batches(batch)
                with self.assertRaises(ValueError):
                    recovery.recover(self.path)

    def test_complete_invalid_json_is_not_an_interrupted_tail(self):
        self.write_batches(self.batch)
        with (self.path / 'progress.jsonl').open('a') as stream:
            stream.write('{"broken":\n')
        with self.assertRaises(ValueError):
            recovery.recover(self.path)

    def test_malformed_checkpoints(self):
        values = [None, [], {}, {'benchmark': []}, {'benchmark': {}},
                  dict(self.initial, version=True), dict(self.initial, version=2.0)]
        for field, value in (('version', True), ('version', 1.0), ('version', 2),
                             ('scenario', []), ('attempts', {}), ('attempts', ['record'])):
            journal = dict(self.initial['agent_journal'], **{field: value})
            values.extend([dict(self.initial, agent_journal=journal),
                           {'benchmark': {'agent_journal': journal}}])
        for value in values:
            with self.subTest(checkpoint=value):
                self.write_checkpoint(value)
                with self.assertRaises(ValueError):
                    recovery.recover(self.path)

    def test_final_checkpoint_does_not_require_progress(self):
        journal = copy.deepcopy(self.initial['agent_journal'])
        journal['attempts'] = [{'final': 2}]
        self.write_checkpoint({'benchmark': {'agent_journal': journal}})
        self.assertEqual(recovery.recover(self.path), journal)

    def test_complete_batches_and_interrupted_tail(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d)
            initial = {'version': 2, 'agent_journal': {'version': 1, 'scenario': {}, 'attempts': []}}
            (path / 'checkpoint.json').write_text(json.dumps(initial))
            batch = {'version': 1, 'sequence': 0, 'attempt_offset': 0, 'exchange_offset': 0, 'response_offset': 0,
                     'attempts': [{'test': 1}], 'exchanges': [], 'responses': []}
            line = json.dumps(batch) + '\n'
            (path / 'progress.jsonl').write_text(line + '{"interrupted":')
            self.assertEqual(recovery.recover(path)['attempts'], [{'test': 1}])
            batch['sequence'] = 1
            (path / 'progress.jsonl').write_text(line + json.dumps(batch) + '\n')
            with self.assertRaisesRegex(ValueError, 'offset'):
                recovery.recover(path)
            (path / 'progress.jsonl').write_text(line + '{}\n')
            with self.assertRaises(ValueError):
                recovery.recover(path)
            final = {'benchmark': {'agent_journal': {'version': 1, 'scenario': {}, 'attempts': [{'final': 2}]}}}
            (path / 'checkpoint.json').write_text(json.dumps(final))
            self.assertEqual(recovery.recover(path), final['benchmark']['agent_journal'])


if __name__ == '__main__':
    unittest.main()
