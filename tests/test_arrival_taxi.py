import importlib.util
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools/airports/pdx'))
spec = importlib.util.spec_from_file_location('arrival', ROOT / 'tools/airports/pdx/build_arrival_taxi.py')
arrival = importlib.util.module_from_spec(spec)
spec.loader.exec_module(arrival)


class ArrivalTaxiTests(unittest.TestCase):
    def test_reproducible_connected_route_and_runway_release(self):
        result = arrival.build(ROOT / 'config')
        self.assertEqual(result, json.loads((ROOT / 'config/kpdx-arrival-taxi.json').read_text()))
        self.assertEqual(result['exit']['waypoints'][-1], result['taxi']['waypoints'][0])
        departure = json.loads((ROOT / 'config/kpdx-c12-departure.json').read_text())
        self.assertEqual(result['taxi']['waypoints'][-1], departure['pushback']['waypoints'][0])
        self.assertTrue(result['runway_checks']['exit']['intersections'])
        self.assertEqual({i['runway'] for i in result['runway_checks']['exit']['intersections']}, {'10L/28R'})
        self.assertFalse(result['runway_checks']['taxi']['intersections'])
        p = result['provenance']
        nodes = [p['exit_entry_node']] + [leg['to'] for leg in p['source_route']['legs']]
        self.assertLess(nodes.index(p['mapped_hold_node']), nodes.index(p['runway_release_node']))
        self.assertLessEqual(p['release_marker_offset_m'], 10)
        self.assertTrue(any(leg['inferred'] for leg in p['source_route']['legs']))
