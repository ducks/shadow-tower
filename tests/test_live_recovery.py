import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('recovery', Path(__file__).resolve().parents[1] / 'tools/recover_live_operations.py')
recovery = importlib.util.module_from_spec(spec)
spec.loader.exec_module(recovery)


class Recovery(unittest.TestCase):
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
