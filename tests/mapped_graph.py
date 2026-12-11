"""Check the running scripted graph API without changing its journal.

Usage: python3 tests/mapped_graph.py http://127.0.0.1:8102
"""
import hashlib
import json
import sys
from urllib.error import HTTPError
from urllib.request import urlopen

root = sys.argv[1] if len(sys.argv) == 2 else 'http://127.0.0.1:8102'

def read(path):
    with urlopen(root + path, timeout=60) as response:
        return response.read()

def get(path):
    return json.loads(read(path))

before = hashlib.sha256(read('/operations/journal')).hexdigest()
graph = get('/operations/graph')
assert len(graph['movements']) == 10
assert graph['ground_section_count'] > 0
assert not any(n['kind'] == 'ground_section' for n in graph['nodes'])
assert len([n for n in graph['nodes'] if n['kind'] == 'holding_point']) == 1
assert len([n for n in graph['nodes'] if n['kind'] == 'runway_exit']) == 1
full = get('/operations/graph?full=true')
assert len(full['nodes']) == len(graph['nodes']) + graph['ground_section_count']

query = '/operations/clearance?flight_id=FLIGHT_A&permission='
after = get(query + 'pushback&tick=0')
assert not after['allowed'] and after['rejection']['kind'] == 'wrong_phase'
assert after['query_point'] == 'after_recorded_actions'
initial = get(query + 'pushback&tick=0&before_clearances=true')
assert initial['query_point'] == 'before_clearances'
assert initial['allowed'] and not initial['blockers']
assert any(r['kind'] == 'common_clearance_point' and r['other_movement'] == 'FLIGHT_B/taxi_out' for r in initial['downstream_relationships'])
blocked = get(query + 'taxi_out&tick=67')
assert not blocked['allowed'] and blocked['rejection']['kind'] == 'resource_busy'
assert 'FLIGHT_B' in blocked['explanation']
assert any(b['owner'] == 'FLIGHT_B' and b['reserved_section_count'] > 0 for b in blocked['blockers'])
assert all(len(b['reserved_sections']) <= 6 and len(b['occupied_sections']) <= 6 for b in blocked['blockers'])
released = get(query + 'taxi_out&tick=438&before_clearances=true')
assert released['allowed'] and not released['blockers']
assert blocked['relationships'] == released['relationships']
unknown = get('/operations/clearance?flight_id=UNKNOWN&permission=pushback&tick=0')
assert unknown['rejection']['kind'] == 'unknown_flight'
for suffix in ['taxi_out&tick=10001', 'not_a_clearance&tick=0']:
    try:
        get(query + suffix)
        raise AssertionError('invalid query was accepted')
    except HTTPError as error:
        assert error.code == 400
final=get('/state?tick=10000')['snapshot']
assert final['tick']==1931 and all(a['inferred_phase']=='parked' for a in final['aircraft'])
assert hashlib.sha256(read('/operations/journal')).hexdigest() == before
print(json.dumps({'nodes': len(graph['nodes']), 'ground_sections': graph['ground_section_count'], 'blocked': blocked['explanation'], 'released': released['explanation'], 'journal_unchanged': True}, indent=2))
