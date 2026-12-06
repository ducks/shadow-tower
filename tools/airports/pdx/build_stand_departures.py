#!/usr/bin/env python3
"""Build explicit, pinned stand-to-existing-taxi-route simulation connectors.

Only the stands named in the review configuration may connect. Proximity is a
bounded diagnostic, not permission to connect arbitrary airport features.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from inspect_ground_network import nearest_on_segment, runway_intersections
from pavement import local_frame
from geometry import intersections, ring_contains
from build_c12_departure import rounded, quadratic

ROOT = Path(__file__).resolve().parents[3]


def building_hits(points, context):
    project, _ = local_frame(*points[0])
    route = [project(p) for p in points]
    hits = []
    for feature in context['features']:
        if feature['properties']['kind'] not in ('terminal', 'building', 'hangar'):
            continue
        geometry = feature['geometry']
        polygons = [geometry['coordinates']] if geometry['type'] == 'Polygon' else geometry['coordinates'] if geometry['type'] == 'MultiPolygon' else []
        for polygon in polygons:
            ring = [project(p) for p in polygon[0]]
            if any(ring_contains(a, ring) or ring_contains(b, ring) or any(intersections(a,b,c,d) for c,d in zip(ring,ring[1:])) for a,b in zip(route,route[1:])):
                hits.append(feature['id'])
    return sorted(set(hits))


def build(config, base, context, pavement, hashes):
    outputs = {}
    taxi = [[p['longitude_deg'], p['latitude_deg']] for p in base['approach']['waypoints']]
    for stand, item in config['stands'].items():
        feature = next(f for f in context['features'] if f['id'] == item['feature'])
        if (feature['properties']['kind'] != 'parking_position' or
                feature['properties']['ref'] != stand or feature['geometry']['type'] != 'LineString'):
            raise ValueError(f'{stand}: unexpected stand source feature')
        points = feature['geometry']['coordinates']
        stop, lane = points[0], points[-1]
        candidates = [(nearest_on_segment(lane, a, b), i)
                      for i, (a, b) in enumerate(zip(taxi, taxi[1:]))]
        (gap, join, _), index = min(candidates, key=lambda item: item[0][0])
        if gap > config['max_connector_m']:
            raise ValueError(f'{stand}: connector gap {gap:.1f} exceeds reviewed bound')
        suffix = [join] + taxi[index+1:]
        while len(suffix)>1 and math.dist(suffix[0],suffix[1])<1e-10:
            suffix.pop(1)
        project, inverse = local_frame(*stop)
        source = [project(p) for p in points]
        j = project(join)
        next_point = project(suffix[1])
        forward = [(next_point[k]-j[k])/math.dist(j,next_point) for k in range(2)]
        toward = [(j[k]-source[-2][k])/math.dist(j,source[-2]) for k in range(2)]
        trim = config['pushback_turn_m']
        entry = [j[k]-toward[k]*trim for k in range(2)]
        end = [j[k]-forward[k]*trim for k in range(2)]
        # Back into the lane opposite forward taxi, so nose direction agrees
        # across the pushback-to-taxi transition instead of flipping 180 degrees.
        push_xy = source[:-1] + quadratic(entry,j,end,16)
        taxi_xy = [end] + [project(p) for p in suffix]
        push = [inverse(p) for p in push_xy]
        outbound = [inverse(p) for p in rounded(taxi_xy, config['taxi_turn_m'])]
        push[0]=stop;outbound[0]=push[-1];outbound[-1]=taxi[-1]
        def spec(coords, speed):
            return {'version':1,'speed_mps':speed,'waypoints':[{'longitude_deg':p[0],'latitude_deg':p[1]} for p in coords]}
        checks = {}
        for stage, coords in [('pushback',push),('approach',outbound)]:
            checks[stage] = runway_intersections({'status':'structural_path_only','geometry':{'type':'LineString','coordinates':coords}},pavement)
            if checks[stage]['intersections'] or building_hits(coords,context):
                raise ValueError(f'{stand}/{stage}: centerline intersects a runway or building')
        outputs[item['output']] = dict(version=1, airport_id=config['airport_id'],
            route_id=f"{config['airport_id'].lower()}-{stand.lower()}-departure-v1",
            name=f'{stand} illustrative pushback and taxi to shared runway holding point',
            pushback=spec(push,config['pushback_speed_mps']), disconnect_seconds=10,
            approach=spec(outbound,config['taxi_speed_mps']), lineup=base['lineup'],
            provenance={'kind':'source-pinned-simulation-proposal','stand_feature':item['feature'],
                'inputs_sha256':hashes,'connector_gap_m':gap,'join_coordinate':join,
                'source_stand_path':points,'review':config['review'],
                'limitations':['Inferred connector and pushback curve, not an airport-issued procedure',
                              'Historical imagery and partial OSM geometry',
                              'Centerline runway/building checks; no full aircraft-versus-building envelope check',
                              'Departure only; no arrival route is registered for this stand']},runway_checks=checks)
    return outputs


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--config',type=Path,default=ROOT/'config/kpdx-stand-expansion.json')
    args=parser.parse_args(); root=args.config.parent; config=json.loads(args.config.read_text())
    inputs={name:(root/name).read_bytes() for name in config['inputs_sha256']}
    hashes={name:hashlib.sha256(raw).hexdigest() for name,raw in inputs.items()}
    if hashes != config['inputs_sha256']: raise ValueError('Source inputs changed; stand review must be repeated')
    outputs=build(config,json.loads(inputs[config['base_departure']]),json.loads(inputs[config['context']]),json.loads(inputs[config['pavement']]),hashes)
    for name,bundle in outputs.items():
        (root/name).write_text(json.dumps(bundle,indent=2)+'\n')
        print(f"{name}: reviewed connector {bundle['provenance']['connector_gap_m']:.1f} m")


if __name__=='__main__':main()
