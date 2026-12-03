"""Build illustrative C14 connectors from pinned OSM stand geometry.

Reviewed against data/airport-context/review/c12.jpg (OSIP 2024): the
C12/C14 apron is continuous pavement. Connectors are simulation assumptions,
not published taxi/pushback procedures or aircraft-envelope validation.
"""
import hashlib
import json
import math
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from pavement import local_frame
from inspect_ground_network import runway_intersections
from build_c12_departure import rounded

ROOT = Path(__file__).resolve().parents[3]
CONFIG = ROOT / 'config'

def main():
    read = lambda name: json.loads((CONFIG / name).read_text())
    context = read('kpdx-context.geojson')
    stand = next(f for f in context['features'] if f['properties'].get('osm_id') == '1354785969')
    stop, lane = stand['geometry']['coordinates']
    project, inverse = local_frame(*stop)
    departure = read('kpdx-c12-departure.json')
    arrival = read('kpdx-arrival-taxi.json')
    coords = lambda spec: [[p['longitude_deg'],p['latitude_deg']] for p in spec['waypoints']]
    taxi = coords(departure['approach'])
    def insert_nearest(points, target):
        q=project(target); candidates=[]
        for i,(a,b) in enumerate(zip(points,points[1:])):
            a,b=project(a),project(b);d=[b[k]-a[k] for k in range(2)]
            t=max(0,min(1,sum((q[k]-a[k])*d[k] for k in range(2))/sum(x*x for x in d)))
            point=[a[k]+t*d[k] for k in range(2)]
            candidates.append((math.dist(q,point),i,t,point))
        _,i,t,point=min(candidates)
        if t<1e-6:return i
        if t>1-1e-6:return i+1
        points.insert(i+1,inverse(point));return i+1
    join = insert_nearest(taxi,lane)
    assert math.dist(project(taxi[join]),project(lane)) < 25, 'C14 lane connector too long'
    def spec(points,speed):
        movement=[inverse(p) for p in rounded([project(p) for p in points],radius=8)]
        movement[0]=points[0];movement[-1]=points[-1]
        return {'version':1,'speed_mps':speed,'waypoints':[{'longitude_deg':p[0],'latitude_deg':p[1]} for p in movement]}
    pushback=spec([stop,lane,taxi[join]],1.5)
    departure['pushback']=pushback
    departure['approach']=spec(taxi[join:],4)
    departure['route_id']='kpdx-c14-k1-simulation-v1'
    departure['name']='C14 illustrative pushback and taxi to K1'
    inbound=coords(arrival['taxi'])
    at=insert_nearest(inbound,taxi[join])
    assert math.dist(project(inbound[at]),project(taxi[join]))<25
    arrival['taxi']=spec(inbound[:at+1]+[taxi[join],lane,stop],4)
    arrival['stand']='C14';arrival['id']='kpdx-10l-a4-c14-simulation-v1'
    provenance={'kind':'source-pinned-simulation-proposal','stand_osm_way':'1354785969',
        'inputs_sha256':{name:hashlib.sha256((CONFIG/name).read_bytes()).hexdigest() for name in ['kpdx-context.geojson','kpdx-c12-departure.json','kpdx-arrival-taxi.json']},
        'visual_review':'data/airport-context/review/c12.jpg; continuous C12/C14 apron pavement',
        'limitations':['Inferred short lane connectors, not surveyed paths','Illustrative pushback turn; no aircraft envelope validation','Shared surface serializes all taxi movement']}
    pavement=read('kpdx-pavement.geojson')
    for bundle,stages in [(departure,['pushback','approach']),(arrival,['taxi'])]:
        bundle['provenance']=provenance
        bundle['runway_checks']={}
        for stage in stages:
            check=runway_intersections({'status':'structural_path_only','geometry':{'type':'LineString','coordinates':coords(bundle[stage])}},pavement)
            assert not check['intersections'],stage
            bundle['runway_checks'][stage]=check
    departure.pop('display',None)
    for name,bundle in [('kpdx-c14-departure.json',departure),('kpdx-c14-arrival.json',arrival)]:
        (CONFIG/name).write_text(json.dumps(bundle,indent=2)+'\n')
    print('C14 connectors generated; departure and taxi-in do not intersect runway polygons.')

if __name__=='__main__': main()
