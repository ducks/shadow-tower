"""Generate a fictional rotated/relocated test package; not a real airport."""
import copy
import json
import math
from pathlib import Path
import tomllib

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT/'tests/fixtures/alternate-airport'
ANGLE = math.radians(45)
OLD_LAT, OLD_LON = 45.5898, -122.5951
LAT, LON, ELEVATION = 35.25, -106.5, 250.0

def point(lat, lon):
    x=(lon-OLD_LON)*math.cos(math.radians(OLD_LAT))
    y=lat-OLD_LAT
    # Clockwise rotation in the local tangent plane.
    xx=x*math.cos(ANGLE)+y*math.sin(ANGLE)
    yy=y*math.cos(ANGLE)-x*math.sin(ANGLE)
    return LAT+yy, LON+xx/math.cos(math.radians(LAT))

def route(spec):
    result=copy.deepcopy(spec)
    for p in result['waypoints']:
        p['latitude_deg'],p['longitude_deg']=point(p['latitude_deg'],p['longitude_deg'])
        if 'altitude_m_msl' in p:
            p['altitude_m_msl']+=ELEVATION-10
    return result

def write(name,value):
    (OUT/name).write_text(json.dumps(value,indent=2)+'\n')

def build():
    OUT.mkdir(parents=True,exist_ok=True)
    read=lambda n:json.loads((ROOT/'config'/n).read_text())
    manifest=read('kpdx-scenario.json')
    manifest.update(id='fictional-alternate-round-trip-v1',airport='airport.toml',
        pavement=None,context=None,departure_taxi='departure.json',traced_taxi=None,
        circuit='circuit.json',arrival_taxi='arrival.json',runway_geometry='16 / 34',
        callsign='TEST77',elevation_m=ELEVATION,
        radio=dict(airport='XTS1',facility='Testfield',runway='16',stand='B7',
                   hold_point='N3',departure_route='apron, M, N3',exit='E2',
                   arrival_route='M and the apron'))
    write('scenario.json',manifest)
    airport=tomllib.loads((ROOT/'config/kpdx.toml').read_text())
    runways=[]
    # Active runway deliberately second: catches runways[0] assumptions.
    for old,name in zip([airport['runways'][1],airport['runways'][0]],['UNUSED','16 / 34']):
        a=point(old['a_lat'],old['a_lon']);b=point(old['b_lat'],old['b_lon'])
        runways.append(dict(name=name,a_lat=a[0],a_lon=a[1],b_lat=b[0],b_lon=b[1],
                            heading_true=(old['heading_true']+45)%360))
    text=f'icao = "XTS1"\nname = "Fictional Testfield"\nlatitude = {LAT}\nlongitude = {LON}\nradius_km = 50.0\n'
    for runway in runways:
        text+='\n[[runways]]\n'+''.join(f'{k} = {json.dumps(v)}\n' for k,v in runway.items())
    (OUT/'airport.toml').write_text(text)
    original=read('kpdx-c12-departure.json')
    departure=dict(version=1,airport_id='XTS1',route_id='testfield-b7-n3-v1',
                   name='Fictional B7 departure',disconnect_seconds=10,
                   provenance={'kind':'synthetic_test_fixture','method':'rotated and relocated PDX movement geometry; not real airport data'})
    for key in ['pushback','approach','lineup']:
        departure[key]=route(original[key])
    write('departure.json',departure)
    circuit=route(read('kpdx-local-circuit.json'))
    circuit.update(id='testfield-circuit-v1',airport_id='XTS1',
                   source={'kind':'synthetic_test_fixture'},
                   limitations='Fictional rotated test geometry, not navigation data.')
    write('circuit.json',circuit)
    original=read('kpdx-arrival-taxi.json')
    arrival=dict(version=1,id='testfield-e2-b7-v1',runway='16',stand='B7',
                 exit=route(original['exit']),taxi=route(original['taxi']),
                 elevation_m=ELEVATION,provenance={'kind':'synthetic_test_fixture'},
                 runway_checks={'note':'synthetic fixture; no real airport clearance claim'})
    write('arrival.json',arrival)

if __name__=='__main__':
    build()
