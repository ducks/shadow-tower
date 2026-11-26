import importlib.util
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).parents[1]
spec = importlib.util.spec_from_file_location('trace', ROOT/'tools/airports/trace_ground_route.py')
trace = importlib.util.module_from_spec(spec)
spec.loader.exec_module(trace)


class TraceTests(unittest.TestCase):
    def test_projection_and_image_limits(self):
        image = {'width': 200, 'height': 100, 'crs': 'EPSG:4326', 'bounds': [-1, -1, 1, 1]}
        self.assertEqual(trace.geographic([100, 50], image), {'latitude_deg': 0, 'longitude_deg': 0})
        self.assertEqual(trace.geographic([0, 0], image), {'latitude_deg': 1, 'longitude_deg': -1})
        image['crs'] = 'EPSG:3857'
        self.assertEqual(trace.geographic([100, 50], image), {'latitude_deg': 0, 'longitude_deg': 0})
        with self.assertRaises(ValueError):
            trace.geographic([-1, 50], image)

    def test_reproduce_bundle_and_reject_disconnected_hold(self):
        source = json.loads((ROOT/'tools/airports/pdx/k_k1_trace.json').read_text())
        self.assertEqual(trace.build(source), json.loads((ROOT/'config/kpdx-taxi-trace.json').read_text()))
        source['lineup_pixels'][0][0] += 10
        with self.assertRaises(ValueError):
            trace.build(source)

    def test_segment_can_leave_concave_pavement_despite_inside_endpoints(self):
        ring = [[0,0],[4,0],[4,4],[3,4],[3,1],[1,1],[1,4],[0,4],[0,0]]
        trace.validate_ring(ring)
        self.assertFalse(trace.covered([0.5,3], [3.5,3], [ring]))
        self.assertTrue(trace.covered([0.5,0.5], [3.5,0.5], [ring]))

    def test_union_join_and_tiny_gap(self):
        a = [[0,0],[1,0],[1,1],[0,1],[0,0]]
        b = [[1,0],[2,0],[2,1],[1,1],[1,0]]
        self.assertTrue(trace.covered([0.5,0.5], [1.5,0.5], [a,b]))
        b = [[x+0.0001,y] for x,y in b]
        self.assertFalse(trace.covered([0.5,0.5], [1.5,0.5], [a,b]))

    def test_reject_crossing_boundary_and_self_intersection(self):
        source = json.loads((ROOT/'tools/airports/pdx/k_k1_trace.json').read_text())
        source['approach_pixels'][2] = [1500,1000]
        with self.assertRaisesRegex(ValueError, 'leaves modeled pavement'):
            trace.build(source)
        with self.assertRaises(ValueError):
            trace.validate_ring([[0,0],[4,4],[0,4],[4,0],[0,0]])


if __name__ == '__main__':
    unittest.main()
