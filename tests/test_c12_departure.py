import importlib.util
import json
import math
from pathlib import Path
import unittest

ROOT=Path(__file__).parents[1]
spec=importlib.util.spec_from_file_location('c12',ROOT/'tools/airports/pdx/build_c12_departure.py')
c12=importlib.util.module_from_spec(spec);spec.loader.exec_module(c12)


class C12Tests(unittest.TestCase):
    def test_bundle_reproduces_and_stages_join(self):
        read=lambda name:json.loads((ROOT/'config'/name).read_text())
        result=c12.build((ROOT/'config/kpdx-context.geojson').read_bytes(),read('kpdx-ground-review.json'),read('kpdx-taxi-trace.json'),read('kpdx-pavement.geojson'),read('kpdx-c12-movement-review.json'))
        self.assertEqual(result,read('kpdx-c12-departure.json'))
        self.assertEqual(result['pushback']['waypoints'][-1],result['approach']['waypoints'][0])
        self.assertEqual(result['approach']['waypoints'][-1],result['lineup']['waypoints'][0])
        self.assertTrue(all(not c['intersections'] for c in result['runway_checks'].values()))
        # Motion reverses at tug disconnect; the nose can keep the same heading.
        p=result['pushback']['waypoints'];a=result['approach']['waypoints']
        reverse=[p[-1][k]-p[-2][k] for k in ('longitude_deg','latitude_deg')]
        forward=[a[1][k]-a[0][k] for k in ('longitude_deg','latitude_deg')]
        cosine=sum(x*y for x,y in zip(reverse,forward))/(math.hypot(*reverse)*math.hypot(*forward))
        self.assertLess(cosine,-.99)
        self.assertGreater(len(a),len(result['provenance']['source_route']['legs']))
        legs=result['provenance']['source_route']['legs']
        self.assertNotIn('6285234615',[leg['to'] for leg in legs])
        self.assertTrue(any(leg['feature']=='review:c12-apron-exit-link' and leg['inferred'] for leg in legs))

    def test_stale_review_does_not_generate_movement(self):
        read=lambda name:json.loads((ROOT/'config'/name).read_text())
        with self.assertRaises(ValueError):
            c12.build(b'{"features":[]}',read('kpdx-ground-review.json'),read('kpdx-taxi-trace.json'),read('kpdx-pavement.geojson'),read('kpdx-c12-movement-review.json'))
