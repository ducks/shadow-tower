#!/usr/bin/env python3
"""Audit an offline airport context bundle; query structural routes without snapping gaps.

Coordinates are GeoJSON lon/lat. Node identity, never proximity or matching names,
creates connectivity. Results describe source geometry, not operational permission.
"""
import argparse
import copy
from collections import defaultdict
import hashlib
import heapq
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geometry import intersections, ring_contains
from pavement import local_frame

KINDS = {'taxiway', 'taxilane', 'parking_position'}


def distance(a, b):
    lat1, lat2 = map(math.radians, (a[1], b[1]))
    dlat, dlon = lat2-lat1, math.radians(b[0]-a[0])
    h = math.sin(dlat/2)**2 + math.cos(lat1)*math.cos(lat2)*math.sin(dlon/2)**2
    return 6371000 * 2 * math.asin(math.sqrt(min(1., h)))


def nearest_on_segment(p, a, b):
    # Local equirectangular projection for airport-scale gap diagnostics only.
    scale = math.cos(math.radians(p[1]))
    av = [(a[0]-p[0])*scale, a[1]-p[1]]
    bv = [(b[0]-a[0])*scale, b[1]-a[1]]
    denom = sum(v*v for v in bv)
    t = max(0., min(1., -sum(x*y for x,y in zip(av,bv))/denom)) if denom else 0.
    q = [a[i]+t*(b[i]-a[i]) for i in range(2)]
    return distance(p,q), q, t


def apply_review(collection, review, input_hash):
    """Apply explicit, hash-pinned simulation geometry decisions to a copy."""
    if review.get('version') != 1 or review.get('input_sha256') != input_hash:
        raise ValueError('Review is not for this exact context bundle')
    if review.get('scope') != 'simulation_geometry_only':
        raise ValueError('Unsupported review scope')
    result = copy.deepcopy(collection)
    features = {f['id']: f for f in result['features']}
    existing_nodes = {n for f in result['features'] for n in f['properties'].get('node_ids') or []}
    for split in review.get('splits', []):
        if not split.get('evidence'):
            raise ValueError('Split needs review evidence')
        f = features[split['feature']]
        ids, coords = f['properties']['node_ids'], f['geometry']['coordinates']
        a,b = split['segment']; t = split['fraction']; node = split['node']
        if not 0 < t < 1 or node in existing_nodes:
            raise ValueError('Invalid split fraction or reused node')
        try: i = next(i for i in range(len(ids)-1) if ids[i:i+2] == [a,b])
        except StopIteration: raise ValueError('Reviewed segment no longer exists')
        coord = [coords[i][j]+t*(coords[i+1][j]-coords[i][j]) for j in range(2)]
        ids.insert(i+1,node); coords.insert(i+1,coord); existing_nodes.add(node)
        f['properties'].setdefault('review_splits',[]).append(split)
    for connection in review.get('connections', []):
        if connection['id'] in features or not connection.get('evidence'):
            raise ValueError('Duplicate feature or missing review evidence')
        f={'type':'Feature','id':connection['id'],
           'properties':{'kind':'taxilane','ref':connection['label'],
                         'node_ids':connection['node_ids'],'tags':{},'inferred':True,
                         'review_evidence':connection['evidence']},
           'geometry':{'type':'LineString','coordinates':connection['coordinates']}}
        features[f['id']]=f; result['features'].append(f)
    return result


class Network:
    def __init__(self, collection):
        self.features = collection['features']
        self.nodes, self.arcs, self.segments = {}, defaultdict(list), []
        self.points, self.lines = [], []
        self.excluded = []
        for f in self.features:
            p, g = f['properties'], f['geometry']
            if g['type'] == 'Point' and p['kind'] in ('gate','parking_position','holding_position'):
                self.points.append(f)
            if g['type'] != 'LineString' or p['kind'] not in KINDS:
                continue
            ids, coords = p.get('node_ids'), g['coordinates']
            if not ids or len(ids) != len(coords) or len(ids)<2:
                raise ValueError(f"{f['id']}: missing or mismatched source node IDs")
            for node, coord in zip(ids,coords):
                if len(coord)!=2 or not all(math.isfinite(v) for v in coord) or abs(coord[0])>180 or abs(coord[1])>90:
                    raise ValueError(f"{f['id']}: invalid coordinate")
                if node in self.nodes and self.nodes[node] != coord:
                    raise ValueError(f'Conflicting coordinates for node {node}')
                self.nodes[node] = coord
            tags = p.get('tags',{})
            direction = tags.get('oneway','no')
            if direction not in ('no','0','false','yes','1','true','-1'):
                raise ValueError(f"{f['id']}: unsupported oneway {direction}")
            blocked = tags.get('access') == 'no' or tags.get('disused') == 'yes' or tags.get('construction') not in (None,'no') or any(k.endswith(':conditional') for k in tags)
            if blocked:
                self.excluded.append({'feature':f['id'], 'reason':'closure, access=no, construction, or conditional restriction requires review'})
                continue
            self.lines.append(f)
            for a,b in zip(ids,ids[1:]):
                length = distance(self.nodes[a],self.nodes[b])
                if a==b or length<.001:
                    raise ValueError(f"{f['id']}: zero-length segment")
                self.segments.append((a,b,f))
                if direction != '-1':
                    self.arcs[a].append((b,length,f))
                if direction in ('no','0','false','-1'):
                    self.arcs[b].append((a,length,f))
        neighbors=defaultdict(set)
        for a,b,_ in self.segments:
            neighbors[a].add(b); neighbors[b].add(a)
        remaining=set(self.nodes); components=[]
        while remaining:
            todo=[min(remaining)]; remaining.remove(todo[0]); component=[]
            while todo:
                n=todo.pop(); component.append(n)
                for other in sorted(neighbors[n]):
                    if other in remaining:
                        remaining.remove(other); todo.append(other)
            components.append(sorted(component))
        self.components=sorted(components,key=lambda c:(-len(c),c[0]))
        self.membership={n:i for i,c in enumerate(self.components) for n in c}

    def route(self,start,goal):
        if start not in self.nodes or goal not in self.nodes:
            raise ValueError('Route endpoints must be explicit source node IDs in the network')
        costs={start:0.}; previous={}; queue=[(0.,start)]
        while queue:
            cost,node=heapq.heappop(queue)
            if cost!=costs[node]: continue
            if node==goal: break
            for target,length,f in sorted(self.arcs[node],key=lambda arc:(arc[0],arc[2]['id'])):
                candidate=cost+length
                if candidate<costs.get(target,math.inf):
                    costs[target]=candidate; previous[target]=(node,f,length)
                    heapq.heappush(queue,(candidate,target))
        if goal not in costs:
            return {'status':'disconnected','start':start,'goal':goal,'legs':[]}
        legs=[]; node=goal
        while node!=start:
            parent,f,length=previous[node]; p=f['properties']
            legs.append({'from':parent,'to':node,'feature':f['id'],'ref':p.get('ref'),
                         'kind':p['kind'],'length_m':length,'tags':p.get('tags',{}),'inferred':p.get('inferred',False),'review_evidence':p.get('review_evidence'), 'review_splits':p.get('review_splits',[])})
            node=parent
        legs.reverse()
        return {'status':'structural_path_only','start':start,'goal':goal,'length_m':costs[goal],
                'legs':legs,'geometry':({'type':'LineString','coordinates':[self.nodes[start]]+[self.nodes[x['to']] for x in legs]} if legs else {'type':'Point','coordinates':self.nodes[start]}),
                'unvalidated':['aircraft dimensions and turns','pushback and direction where untagged',
                               'runway crossings and hold permissions','current closures and occupancy']}

    def inspect(self,reference):
        matches=[]
        for f in self.points+self.lines:
            p,g=f['properties'],f['geometry']
            if reference not in (p.get('ref'),p.get('name'),f['id']): continue
            ids=p.get('node_ids') or ([p['osm_id']] if g['type']=='Point' else [])
            record={'feature':f['id'],'kind':p['kind'],'ref':p.get('ref'),'node_ids':ids,
                    'components':sorted({self.membership[n] for n in ids if n in self.membership})}
            if g['type']=='Point': positions=[(ids[0],g['coordinates'])]
            else: positions=[(ids[0],g['coordinates'][0]),(ids[-1],g['coordinates'][-1])]
            candidates=[]
            for n,coord in positions:
                nearest=None
                for a,b,other in self.segments:
                    if other['properties']['kind'] not in ('taxiway','taxilane'): continue
                    # Find gaps between components, not the feature's own neighbors.
                    if n in self.membership and self.membership[n]==self.membership[a]: continue
                    gap,q,t=nearest_on_segment(coord,self.nodes[a],self.nodes[b])
                    candidate=(gap,other['id'],a,b,q,t)
                    if nearest is None or candidate[:4]<nearest[:4]: nearest=candidate
                if nearest:
                    gap,feature,a,b,q,t=nearest
                    candidates.append({'from_node':n,'from_coordinate':coord,'to_feature':feature,
                                       'to_segment':[a,b],'to_coordinate':q,'segment_fraction':t,
                                       'distance_m':gap,'status':'unconnected_candidate_not_a_route'})
            record['gap_candidates']=sorted(candidates,key=lambda x:x['distance_m'])
            matches.append(record)
        return matches

    def report(self):
        return {'nodes':len(self.nodes),'source_segments':len(self.segments),
                'weak_components':len(self.components),'component_sizes':list(map(len,self.components)),
                'excluded_features':self.excluded,
                'connection_rule':'shared source node IDs only; no proximity or name matching',
                'scope':'structural connectivity only; untagged directions assumed bidirectional; runway centerlines excluded, crossings not yet checked'}



def runway_intersections(route, pavement):
    """Centerline intersections with approximate supplied runway polygons only."""
    if route.get('status') != 'structural_path_only':
        return {'status':'no_path_to_check','intersections':[]}
    points=route['geometry']['coordinates'] if route['geometry']['type']=='LineString' else [route['geometry']['coordinates']]
    project,_=local_frame(*points[0]); hits=[]
    for feature in pavement['features']:
        g=feature['geometry']
        if g['type']!='Polygon' or feature['properties'].get('kind')!='runway_pavement_proposal': continue
        if len(g['coordinates'])!=1: raise ValueError('Runway check supports simple polygons only')
        ring=[project(p) for p in g['coordinates'][0]]; segments=[]
        for i,(a,b) in enumerate(zip(points,points[1:])):
            a,b=project(a),project(b)
            if ring_contains(a,ring) or ring_contains(b,ring) or any(intersections(a,b,c,d) for c,d in zip(ring,ring[1:])):
                segments.append(i)
        if segments or (len(points)==1 and ring_contains(project(points[0]),ring)):
            hits.append({'runway':feature['properties'].get('runway'),'route_segment_indices':segments})
    return {'status':'checked_approximate_polygons','intersections':hits,
            'scope':'centerline only; no aircraft footprint, protected-area buffer, or clearance inference'}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input',type=Path)
    parser.add_argument('--runway-pavement',type=Path,help='Check path against supplied approximate runway polygons')
    parser.add_argument('--review',type=Path,help='Explicit reviewed simulation geometry overrides pinned to this input')
    parser.add_argument('--inspect',action='append',default=[])
    parser.add_argument('--start',help='explicit OSM node ID')
    parser.add_argument('--goal',help='explicit OSM node ID')
    parser.add_argument('--output',type=Path)
    parser.add_argument('--review-geojson',type=Path,help='Export selected features, gap candidates, and structural path for review')
    args=parser.parse_args()
    if bool(args.start)!=bool(args.goal): parser.error('--start and --goal must be supplied together')
    raw=args.input.read_bytes(); collection=json.loads(raw)
    review=json.loads(args.review.read_text()) if args.review else None
    if review: collection=apply_review(collection,review,hashlib.sha256(raw).hexdigest())
    network=Network(collection)
    result={'version':1,'input_sha256':hashlib.sha256(raw).hexdigest(),
            'provenance':collection.get('provenance'), 'review':review, 'network':network.report(),
            'features':{ref:network.inspect(ref) for ref in args.inspect}}
    if args.start: result['route']=network.route(args.start,args.goal)
    if args.runway_pavement:
        if not args.start: parser.error('--runway-pavement requires a route query')
        pavement_raw=args.runway_pavement.read_bytes()
        result['runway_check']=runway_intersections(result['route'],json.loads(pavement_raw))
        result['runway_check']['input_sha256']=hashlib.sha256(pavement_raw).hexdigest()
    if args.review_geojson:
        selected={f['feature'] for matches in result['features'].values() for f in matches}
        features=[f for f in collection['features'] if f['id'] in selected]
        for reference,matches in result['features'].items():
            for match in matches:
                for gap in match['gap_candidates']:
                    features.append({'type':'Feature','properties':{'kind':'gap_candidate','reference':reference,**gap},
                                     'geometry':{'type':'LineString','coordinates':[gap['from_coordinate'],gap['to_coordinate']]}})
        route=result.get('route',{})
        if route.get('geometry'):
            features.append({'type':'Feature','properties':{'kind':'structural_route',**{k:v for k,v in route.items() if k!='geometry'}},'geometry':route['geometry']})
        args.review_geojson.write_text(json.dumps({'type':'FeatureCollection','features':features,
            'provenance':result['provenance'],'input_sha256':result['input_sha256'],
            'scope':'review only; candidate gap lines are not network edges'},indent=2)+'\n')
    output=json.dumps(result,indent=2)+'\n'
    if args.output: args.output.write_text(output)
    else: print(output,end='')


if __name__=='__main__':
    main()
