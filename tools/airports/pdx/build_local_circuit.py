"""Build an explicitly fictional return-route proposal; no published fixes/procedures."""
import hashlib
import json
import math
from pathlib import Path
import tomllib

ROOT = Path(__file__).resolve().parents[3]
airport_path = ROOT / 'config/kpdx.toml'
ground_path = ROOT / 'config/kpdx-c12-departure.json'
airport = tomllib.loads(airport_path.read_text())
runway = airport['runways'][0]
ground = json.loads(ground_path.read_text())
origin = ground['lineup']['waypoints'][-1]
lat, lon = origin['latitude_deg'], origin['longitude_deg']
north = (runway['b_lat']-lat)*111_195
east = (runway['b_lon']-lon)*111_195*math.cos(math.radians(lat))
length = math.hypot(east, north)
forward = (east/length, north/length)
right = (forward[1], -forward[0])

def point(name, along, across, altitude):
    e = forward[0]*along+right[0]*across
    n = forward[1]*along+right[1]*across
    return {'id': name, 'latitude_deg': lat+n/111_195,
            'longitude_deg': lon+e/(111_195*math.cos(math.radians(lat))),
            'altitude_m_msl': altitude, 'speed_mps': 80.0}

route = {'version': 1, 'id': 'kpdx-fictional-c12-return-v2', 'airport_id': 'KPDX',
         'turn_trim_m': 1500.0,
         'source': {'kind': 'fictional_simulation', 'generator': 'tools/airports/pdx/build_local_circuit.py',
                    'inputs': {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest() for p in (airport_path,ground_path)}},
         'limitations': 'Illustrative circuit. SIM-prefixed points are invented, not published navigation fixes. Corners use quadratic rounding with a 1500 m maximum trim, capped at 45% of adjacent legs. No aircraft performance, terrain, airspace or procedure validation. Ends before runway 10L; no approach or landing clearance.',
         'waypoints': [point('SIM-CLIMB-END',3.7*length,0,560),
                       point('SIM-OUTBOUND',3.7*length+3000,0,700),
                       point('SIM-CROSSWIND',3.7*length+3000,4000,700),
                       point('SIM-DOWNWIND',-6000,4000,700),
                       point('SIM-BASE',-6000,0,500),
                       point('SIM-FINAL-ENTRY',-3000,0,300)]}
output = ROOT / 'config/kpdx-local-circuit.json'
output.write_text(json.dumps(route,indent=2)+'\n')
print(output.relative_to(ROOT))
