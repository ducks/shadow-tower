import importlib.util
from pathlib import Path
import unittest

spec=importlib.util.spec_from_file_location('network',Path(__file__).parents[1]/'tools/airports/inspect_ground_network.py')
m=importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


def line(fid,ids,coords,kind='taxiway',**tags):
    return {'type':'Feature','id':fid,'properties':{'kind':kind,'ref':fid,'node_ids':ids,'tags':tags},
            'geometry':{'type':'LineString','coordinates':coords}}


def network(*features):
    return m.Network({'features':list(features)})


class NetworkTests(unittest.TestCase):
    def test_crossing_and_coincident_coordinates_do_not_connect(self):
        n=network(line('A',['1','2'],[[0,0],[.002,0]]),
                  line('B',['3','4'],[[.001,-.001],[.001,.001]]),
                  line('C',['5','6'],[[.002,0],[.003,0]]))
        self.assertEqual(len(n.components),3)
        self.assertEqual(n.route('1','6')['status'],'disconnected')
        self.assertEqual(n.route('1','4')['status'],'disconnected')

    def test_shared_nodes_and_reverse_direction_preserve_source(self):
        n=network(line('A',['1','2'],[[0,0],[.001,0]],oneway='-1'),
                  line('B',['2','3'],[[.001,0],[.002,0]]))
        route=n.route('3','1')
        self.assertEqual([leg['feature'] for leg in route['legs']],['B','A'])
        self.assertFalse(any(leg['inferred'] for leg in route['legs']))
        self.assertEqual(n.route('1','3')['status'],'disconnected')
        self.assertEqual(n.route('1','1')['geometry']['type'],'Point')

    def test_gap_is_measured_to_segment_interior_without_adding_edge(self):
        n=network(line('stand',['1','2'],[[.001,-.002],[.001,-.00004]],kind='parking_position'),
                  line('lane',['3','4'],[[0,0],[.002,0]],kind='taxilane'))
        gaps=n.inspect('stand')[0]['gap_candidates']
        self.assertAlmostEqual(gaps[0]['segment_fraction'],.5)
        self.assertAlmostEqual(gaps[0]['distance_m'],4.4478,places=3)
        self.assertEqual(n.route('1','3')['status'],'disconnected')

    def test_restrictions_block_arcs_and_unknown_direction_fails(self):
        for tags in ({'access':'no'},{'disused':'yes'},{'construction':'taxiway'},{'oneway:conditional':'yes @ night'}):
            n=network(line('A',['1','2'],[[0,0],[.001,0]],**tags))
            self.assertEqual(n.route('1','2')['status'],'disconnected')
            self.assertEqual(len(n.excluded),1)
        with self.assertRaises(ValueError):
            network(line('A',['1','2'],[[0,0],[.001,0]],oneway='reversible'))

    def test_conflicting_node_coordinates_rejected(self):
        with self.assertRaises(ValueError):
            network(line('A',['1','2'],[[0,0],[.001,0]]),line('B',['2','3'],[[.002,0],[.003,0]]))

class ReviewTests(unittest.TestCase):
    def test_split_join_preserves_original_and_direction(self):
        original={'features':[line('stand',['s','e'],[[.001,-.001],[.001,-.0001]],kind='parking_position'),
                              line('lane',['a','b'],[[0,0],[.002,0]],oneway='yes')]}
        review={'version':1,'scope':'simulation_geometry_only','input_sha256':'fixture',
                'splits':[{'feature':'lane','segment':['a','b'],'fraction':.5,'node':'join','evidence':['fixture review']}],
                'connections':[{'id':'connector','label':'reviewed gap','node_ids':['e','join'],
                                'coordinates':[[.001,-.0001],[.001,0]],'evidence':['fixture review']}]}
        modified=m.apply_review(original,review,'fixture'); n=m.Network(modified)
        self.assertEqual(original['features'][1]['properties']['node_ids'],['a','b'])
        self.assertEqual(n.route('s','a')['status'],'disconnected')
        route=n.route('s','b')
        self.assertEqual(sum(leg['inferred'] for leg in route['legs']),1)
        self.assertTrue(route['legs'][-1]['review_splits'])
        with self.assertRaises(ValueError): m.apply_review(original,review,'changed-input')
        review['splits'][0]['evidence']=[]
        with self.assertRaises(ValueError): m.apply_review(original,review,'fixture')

    def test_bundled_review_connects_c12_to_traced_hold_only_when_applied(self):
        import hashlib,json
        root=Path(__file__).parents[1]
        raw=(root/'config/kpdx-context.geojson').read_bytes(); original=json.loads(raw)
        review=json.loads((root/'config/kpdx-ground-review.json').read_text())
        n=m.Network(original)
        self.assertEqual(n.route('12537602197','8074090807')['status'],'disconnected')
        n=m.Network(m.apply_review(original,review,hashlib.sha256(raw).hexdigest()))
        route=n.route('12537602197','review:k1-hold')
        trace=json.loads((root/'config/kpdx-taxi-trace.json').read_text())
        hold=trace['approach']['waypoints'][-1]
        self.assertEqual(route['geometry']['coordinates'][-1],[hold['longitude_deg'],hold['latitude_deg']])
        self.assertTrue(950<route['length_m']<960)
        self.assertNotIn('8074090807',[leg['to'] for leg in route['legs']])
        self.assertEqual(len({leg['feature'] for leg in route['legs'] if leg['inferred']}),2)
        pavement=json.loads((root/'config/kpdx-pavement.geojson').read_text())
        self.assertEqual(m.runway_intersections(route,pavement)['intersections'],[])

    def test_runway_crossing_is_detected_even_with_endpoints_outside(self):
        n=network(line('A',['a','b'],[[-.001,0],[.002,0]]))
        pavement={'features':[{'properties':{'kind':'runway_pavement_proposal','runway':'TEST'},
                   'geometry':{'type':'Polygon','coordinates':[[[0,-.001],[.001,-.001],[.001,.001],[0,.001],[0,-.001]]]}}]}
        self.assertEqual(m.runway_intersections(n.route('a','b'),pavement)['intersections'],
                         [{'runway':'TEST','route_segment_indices':[0]}])
