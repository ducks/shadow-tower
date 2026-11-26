#!/usr/bin/env python3
"""Offline OSM XML -> airport context GeoJSON. Preserve mapped geometry only."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import xml.etree.ElementTree as ET


def tags(element):
    return {t.get('k'): t.get('v') for t in element.findall('tag')}


def category(t):
    kind = t.get('aeroway')
    if kind in ('terminal', 'hangar'):
        return kind
    if t.get('building') not in (None, 'no'):
        return 'building'
    return kind if kind in ('apron', 'taxiway', 'taxilane', 'gate', 'parking_position', 'jet_bridge', 'holding_position') else None


def join_rings(parts):
    parts = [list(p) for p in parts]
    rings = []
    while parts:
        ring = parts.pop(0)
        while ring[0] != ring[-1]:
            for i, part in enumerate(parts):
                if part[0] == ring[-1]:
                    ring.extend(part[1:]); parts.pop(i); break
                if part[-1] == ring[-1]:
                    ring.extend(part[-2::-1]); parts.pop(i); break
            else:
                raise ValueError('Incomplete relation ring')
        if len(ring) < 4:
            raise ValueError('Invalid relation ring')
        rings.append(ring)
    return rings


def build(raw, source):
    root = ET.fromstring(raw)
    nodes = {n.get('id'): [float(n.get('lon')), float(n.get('lat'))] for n in root.findall('node')}
    ways = {w.get('id'): [n.get('ref') for n in w.findall('nd')] for w in root.findall('way')}
    features, skipped = [], []
    def emit(element, kind, geometry, refs=None):
        t = tags(element)
        features.append({'type': 'Feature', 'id': f"osm-{element.tag}-{element.get('id')}",
                         'properties': {'kind': kind, 'name': t.get('name'), 'ref': t.get('ref'),
                                        'osm_type': element.tag, 'osm_id': element.get('id'),
                                        'osm_version': element.get('version'), 'osm_timestamp': element.get('timestamp'),
                                        'tags': t, 'node_ids': refs}, 'geometry': geometry})
    for element in root:
        kind = category(tags(element))
        if not kind:
            continue
        try:
            if element.tag == 'node':
                emit(element, kind, {'type': 'Point', 'coordinates': nodes[element.get('id')]})
            elif element.tag == 'way':
                refs = ways[element.get('id')]
                coords = [nodes[n] for n in refs]
                polygon = kind in ('building', 'terminal', 'hangar', 'apron')
                if len(coords) < (4 if polygon else 2) or (polygon and refs[0] != refs[-1]):
                    raise ValueError('Incomplete feature')
                emit(element, kind, {'type': 'Polygon' if polygon else 'LineString',
                                     'coordinates': [coords] if polygon else coords}, refs)
            elif element.tag == 'relation':
                members = element.findall('member')
                if tags(element).get('type') != 'multipolygon' or any(m.get('role') not in ('outer', '') for m in members):
                    raise ValueError('Unsupported relation roles (no guessing holes)')
                rings = join_rings([ways[m.get('ref')] for m in members if m.get('type') == 'way'])
                if not rings:
                    raise ValueError('Missing relation ways')
                emit(element, kind, {'type': 'MultiPolygon', 'coordinates': [[[nodes[n] for n in ring]] for ring in rings]})
        except (KeyError, ValueError) as error:
            skipped.append({'type': element.tag, 'id': element.get('id'), 'reason': str(error)})
    counts = dict(Counter(f['properties']['kind'] for f in features))
    return {'type': 'FeatureCollection', 'features': features,
            'provenance': {'source': 'OpenStreetMap contributors', **source,
                           'raw_sha256': hashlib.sha256(raw).hexdigest(),
                           'attribution_url': 'https://www.openstreetmap.org/copyright',
                           'license': 'ODbL', 'transform': 'osm-airport-context-v1',
                           'scope': 'bounded reference extract; display context, not validated aircraft routing'},
            'diagnostics': {'counts': counts, 'skipped': skipped}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    data = build(args.input.read_bytes(), json.loads(args.source.read_text()))
    args.output.write_text(json.dumps(data, separators=(',', ':')) + '\n')
    print(json.dumps(data['diagnostics'], indent=2))


if __name__ == '__main__':
    main()
