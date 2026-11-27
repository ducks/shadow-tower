#!/usr/bin/env python3
"""Build an offline C12 departure proposal from pinned reviewed geometry.

Pushback and corner rounding are simulation assumptions, not aircraft-envelope
validation or an airport-issued pushback procedure.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from inspect_ground_network import Network, apply_review, runway_intersections
from pavement import local_frame


def quadratic(a,b,c,steps=16):
    return [[(1-t)**2*a[k]+2*(1-t)*t*b[k]+t*t*c[k] for k in range(2)] for t in [i/steps for i in range(steps+1)]]


def rounded(points, radius=10.):
    # Tiny source offsets are useful evidence but cause steering jitter. Keep
    # the original route in provenance and simplify only the movement proposal.
    filtered=[points[0]]
    for p in points[1:-1]:
        if math.dist(p,filtered[-1])>=3.: filtered.append(p)
    if math.dist(filtered[-1],points[-1])<3. and len(filtered)>1: filtered.pop()
    points=filtered+[points[-1]]
    result=[points[0]]
    for a,b,c in zip(points,points[1:],points[2:]):
        before=math.dist(a,b); after=math.dist(b,c)
        trim=min(radius,before*.25,after*.25)
        u=[(a[k]-b[k])/before for k in range(2)];v=[(c[k]-b[k])/after for k in range(2)]
        if sum(u[k]*v[k] for k in range(2)) < -.9999:
            result.append(b); continue
        entry=[b[k]+trim*u[k] for k in range(2)];exit=[b[k]+trim*v[k] for k in range(2)]
        result.extend(quadratic(entry,b,exit,8))
    result.append(points[-1])
    return [p for i,p in enumerate(result) if i==0 or math.dist(p,result[i-1])>.001]


def build(raw,review,trace,pavement,movement_review):
    digest=hashlib.sha256(raw).hexdigest()
    context=apply_review(json.loads(raw),review,digest)
    network=Network(apply_review(context,movement_review,digest))
    query=review['route_query'];source=network.route(query['start'],query['goal'])
    if source['status']!='structural_path_only':raise ValueError('Reviewed route is disconnected')
    ids=[query['start']]+[leg['to'] for leg in source['legs']]
    join=ids.index('review:c12-taxilane')
    coords=source['geometry']['coordinates'];project,inverse=local_frame(*coords[0])
    xy=[project(p) for p in coords];p,j,nextpoint=xy[0],xy[join],xy[join+1]
    incoming=[(j[k]-p[k])/math.dist(p,j) for k in range(2)]
    forward=[(nextpoint[k]-j[k])/math.dist(j,nextpoint) for k in range(2)]
    trim=20.0
    entry=[j[k]-incoming[k]*trim for k in range(2)]
    # Back onto the lane opposite the planned forward taxi direction, then stop.
    end=[j[k]-forward[k]*trim for k in range(2)]
    pushback=[p]+quadratic(entry,j,end)
    taxi=rounded([end]+xy[join:])
    def geographic(points):return [inverse(p) for p in points]
    pushback,taxi=geographic(pushback),geographic(taxi)
    # Keep reviewed join endpoints exact, independent of projection roundoff.
    pushback[0]=coords[0];taxi[-1]=coords[-1];taxi[0]=pushback[-1]
    def spec(points,speed):return {'version':1,'speed_mps':speed,'waypoints':[{'longitude_deg':p[0],'latitude_deg':p[1]} for p in points]}
    checks={}
    for name,points in [('pushback',pushback),('taxi',taxi)]:
        checks[name]=runway_intersections({'status':'structural_path_only','geometry':{'type':'LineString','coordinates':points}},pavement)
        if checks[name]['intersections']:raise ValueError(f'{name} intersects a runway polygon')
    if spec(taxi,4.)['waypoints'][-1]!=trace['lineup']['waypoints'][0]:raise ValueError('Disconnected lineup')
    return {'version':1,'airport_id':'KPDX','route_id':'kpdx-c12-k1-departure-v1',
            'name':'C12 pushback and taxi to K1','pushback':spec(pushback,1.5),'disconnect_seconds':10,
            'approach':spec(taxi,4.),'lineup':trace['lineup'],
            'provenance':{'context_sha256':hashlib.sha256(raw).hexdigest(),'review':review,'movement_review':movement_review,
                          'source_route':source,'method':'c12-geometric-pushback-and-rounded-taxi-v1',
                          'assumptions':{'pushback_corner_trim_m':20,'taxi_corner_max_trim_m':10,'taxi_min_vertex_spacing_m':3,'initial_stand_wait_seconds':5},
                          'limitations':['Proposed geometric pushback, not a published procedure','No aircraft envelope, tug dynamics, acceleration, gate conflicts or taxi clearance','Taxi corner rounding departs from source centerlines','Historical imagery and partial map coverage']},
            'runway_checks':checks,
            'display':{'type':'FeatureCollection','features':[{'type':'Feature','properties':{'stage':stage},'geometry':{'type':'LineString','coordinates':points}} for stage,points in [('pushback',pushback),('approach',taxi),('lineup',[[p['longitude_deg'],p['latitude_deg']] for p in trace['lineup']['waypoints']])]]} }


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--config',type=Path,default=Path('config'))
    parser.add_argument('--output',type=Path,default=Path('config/kpdx-c12-departure.json'))
    args=parser.parse_args();read=lambda name:json.loads((args.config/name).read_text())
    result=build((args.config/'kpdx-context.geojson').read_bytes(),read('kpdx-ground-review.json'),read('kpdx-taxi-trace.json'),read('kpdx-pavement.geojson'),read('kpdx-c12-movement-review.json'))
    args.output.write_text(json.dumps(result,indent=2)+'\n')
    print(f'Built {result["route_id"]}; no centerline intersections with bundled runway polygons')

if __name__=='__main__':main()
