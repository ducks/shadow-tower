#!/usr/bin/env python3
"""Build a source-pinned simulation route from runway 10L via A4 back to C12."""
import hashlib
import json
import math
from pathlib import Path
import sys
import tomllib
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from inspect_ground_network import Network, apply_review, runway_intersections
from pavement import local_frame
from build_c12_departure import rounded

ROOT=Path(__file__).resolve().parents[3]
START='2886051221'  # Mapped 10L centerline end of the forward A4 exit.
HOLD='8074090812'
CLEAR='1473388925'  # Southern end of A4, beyond its mapped hold position.
STAND='12537602197'

def build(config):
    paths=[config/name for name in ['kpdx-context.geojson','kpdx-ground-review.json','kpdx-c12-movement-review.json','kpdx-pavement.geojson','kpdx.toml']]
    hashes={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in paths}
    raw=paths[0].read_bytes();context=json.loads(raw)
    for p in paths[1:3]:context=apply_review(context,json.loads(p.read_text()),hashes[paths[0].name])
    network=Network(context);route=network.route(START,STAND)
    if route['status']!='structural_path_only':raise ValueError('No connected source route to C12')
    nodes=[START]+[leg['to'] for leg in route['legs']]
    if not nodes.index(HOLD)<nodes.index(CLEAR):raise ValueError('Runway release point must follow the mapped hold position')
    split=nodes.index(CLEAR);coords=route['geometry']['coordinates']
    runway=tomllib.loads(paths[-1].read_text())['runways'][0]
    stop=[runway['a_lon']+(runway['b_lon']-runway['a_lon'])*.50,runway['a_lat']+(runway['b_lat']-runway['a_lat'])*.50]
    project,inverse=local_frame(*stop)
    def movement(points):
        result=[inverse(p) for p in rounded([project(p) for p in points],radius=10)]
        result[0]=points[0];result[-1]=points[-1]
        return result
    all_points=movement([stop]+coords)
    release_index=min(range(len(all_points)),key=lambda i:math.dist(project(all_points[i]),project(coords[split])))
    release_offset=math.dist(project(all_points[release_index]),project(coords[split]))
    if release_offset>10:raise ValueError('Rounded release marker drifted from its source junction')
    exit_points=all_points[:release_index+1];taxi_points=all_points[release_index:]
    pavement=json.loads(paths[3].read_text())
    def check(points):return runway_intersections({'status':'structural_path_only','geometry':{'type':'LineString','coordinates':points}},pavement)
    exit_check,taxi_check=check(exit_points),check(taxi_points)
    if any(x['runway']!='10L/28R' for x in exit_check['intersections']) or taxi_check['intersections']:raise ValueError('Route crosses another runway or returns to a runway after release')
    def spec(points):return {'version':1,'speed_mps':4.0,'waypoints':[{'longitude_deg':p[0],'latitude_deg':p[1]} for p in points]}
    return {'version':1,'id':'kpdx-10l-a4-c12-arrival-v1','stand':'C12','runway':'10L','exit':spec(exit_points),'taxi':spec(taxi_points),
            'provenance':{'inputs_sha256':hashes,'source_route':route,'exit_entry_node':START,'mapped_hold_node':HOLD,'runway_release_node':CLEAR,'release_marker_offset_m':release_offset,'stand_node':STAND,
                          'method':'mapped-a4-to-c12-with-rounded-corners-v1','rollout_stop_fraction':.50,
                          'assumptions':['Landing stops at 50% of 10L, before A4, instead of the landing-only 70% stop','Synthetic on-runway continuation joins the mapped A4 endpoint','Runway stays occupied until the aircraft reference point reaches the rounded path marker adjacent to the southern end of A4, beyond the mapped hold position','10 m maximum corner trims and constant 4 m/s taxi; no aircraft envelope, braking, conflict or operating-procedure validation','Retains existing explicit C12/apron source-gap reviews']},
            'runway_checks':{'exit':exit_check,'taxi':taxi_check}}

if __name__=='__main__':
    out=ROOT/'config/kpdx-arrival-taxi.json';out.write_text(json.dumps(build(ROOT/'config'),indent=2)+'\n');print(out.relative_to(ROOT))
