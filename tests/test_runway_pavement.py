"""Geometry and georeferencing checks; no network or imagery dependency."""
import importlib.util
import math
import json
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('pavement', Path(__file__).parents[1] / 'tools/airports/pavement.py')
p = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)


class PavementTests(unittest.TestCase):
    def test_bundled_demo_geometry_matches_reference_input(self):
        root = Path(__file__).parents[1]
        source = json.loads((root / 'config/kpdx-pavement-input.json').read_text())
        bundled = json.loads((root / 'config/kpdx-pavement.geojson').read_text())
        self.assertEqual(p.build(source), bundled)

    def row(self):
        return dict(a=[0, 0], b=[0.01, 0], width_m=45.72,
                    reported_length_m=1113.1948272,
                    a_threshold_m=30.48, b_threshold_m=60.96)

    def test_eastbound_dimensions_winding_and_thresholds(self):
        ring, thresholds, metrics = p.rectangle(self.row())
        self.assertEqual(ring[0], ring[-1])
        self.assertAlmostEqual(metrics['endpoint_length_m'], 1113.19490793, places=5)
        self.assertAlmostEqual(metrics['derived_heading_true'], 90)
        # Independent meridional-radius conversion at the equator.
        width = (ring[3][1] - ring[0][1]) * math.pi / 180 * 6335439.32729282
        self.assertAlmostEqual(width, 45.72, places=6)
        area = sum(a[0]*b[1]-b[0]*a[1] for a,b in zip(ring,ring[1:]))
        self.assertGreater(area, 0)
        self.assertGreater(thresholds[0]['coordinates'][0][0], 0)
        self.assertLess(thresholds[1]['coordinates'][0][0], 0.01)

    def test_northbound_and_invalid_geometry(self):
        row = self.row()
        row.update(b=[0, 0.01])
        self.assertAlmostEqual(p.rectangle(row)[2]['derived_heading_true'], 0)
        for changes in [dict(width_m=-1), dict(width_m=float('nan')),
                        dict(b=[0, 0]),
                        dict(a_threshold_m=999999)]:
            with self.assertRaises(ValueError):
                p.rectangle({**self.row(), **changes})

    def test_projected_extent_controls_pixels(self):
        metadata = {'width': 200, 'height': 100,
                    'crs': 'EPSG:3857', 'bounds': [-1000, -500, 1000, 500]}
        x, y = p.pixel([0, 0], metadata)
        self.assertAlmostEqual(x, 100)
        self.assertAlmostEqual(y, 50)
        self.assertLess(p.pixel([0, 0.001], metadata)[1], y)

    def test_independent_source_and_geographic_image(self):
        source = {'version': 1, 'airport': 'TEST', 'source': {'name': 'Hand measured'},
                  'runways': [{**self.row(), 'id': 'example', 'name': '09/27'}]}
        result = p.build(source)
        self.assertEqual(len(result['features']), 3)
        self.assertEqual(result['features'][0]['properties']['source']['name'], 'Hand measured')
        metadata = {'crs': 'EPSG:4326', 'bounds': [-1, -1, 1, 1], 'width': 200, 'height': 100}
        self.assertEqual(p.pixel([0, 0], metadata), (100, 50))
        metadata['crs'] = 'unknown'
        with self.assertRaises(ValueError):
            p.pixel([0, 0], metadata)


if __name__ == '__main__':
    unittest.main()
