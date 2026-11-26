import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('context', Path(__file__).parents[1]/'tools/airports/import_osm_context.py')
context = importlib.util.module_from_spec(spec)
spec.loader.exec_module(context)


class ContextTests(unittest.TestCase):
    def test_preserves_connections_and_reports_missing_geometry(self):
        raw = b'''<osm><node id="1" lon="0" lat="0"><tag k="aeroway" v="gate"/><tag k="ref" v="E1"/></node>
        <node id="2" lon="1" lat="0"/><node id="3" lon="0" lat="1"/>
        <way id="4"><nd ref="1"/><nd ref="2"/><tag k="aeroway" v="jet_bridge"/></way>
        <way id="5"><nd ref="2"/><nd ref="3"/><nd ref="1"/></way>
        <relation id="6"><member type="way" ref="4" role="outer"/><member type="way" ref="5" role="outer"/><tag k="type" v="multipolygon"/><tag k="aeroway" v="terminal"/></relation>
        <way id="7"><nd ref="2"/><nd ref="99"/><tag k="aeroway" v="taxiway"/></way></osm>'''
        result = context.build(raw, {'url': 'fixture'})
        self.assertEqual(result['diagnostics']['counts'], {'gate': 1, 'jet_bridge': 1, 'terminal': 1})
        self.assertEqual(result['diagnostics']['skipped'][0]['id'], '7')
        gate, bridge, terminal = result['features']
        self.assertEqual(bridge['properties']['node_ids'], ['1', '2'])
        self.assertEqual(gate['geometry']['coordinates'], bridge['geometry']['coordinates'][0])
        self.assertEqual(terminal['geometry']['coordinates'], [[[[0.,0.],[1.,0.],[0.,1.],[0.,0.]]]])

    def test_incomplete_relation_is_rejected(self):
        with self.assertRaises(ValueError):
            context.join_rings([['1','2'], ['3','4']])
        self.assertEqual(context.join_rings([['1','2'], ['1','3','2']]), [['1','2','3','1']])
