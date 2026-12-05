#!/usr/bin/env python3
"""Extract selected PDX branches from FAA CIFP ARINC 424-18 (132 columns).

No vector stitching, restriction inference, or continuation-record flattening.
Input is a downloaded FAA ZIP; output is deterministic and network-free.
"""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

SELECTED = {('D', 'LAVAA7'), ('F', 'R10LY')}
SOURCE = 'https://aeronav.faa.gov/Upload_313-d/cifp/CIFP_261126.zip'


def coordinate(value):
    digits = 2 if value[0] in 'NS' else 3
    degrees = int(value[1:1 + digits])
    minutes = int(value[1 + digits:3 + digits])
    seconds = int(value[3 + digits:]) / 100
    if minutes >= 60 or seconds >= 60:
        raise ValueError('invalid DMS coordinate')
    return (-1 if value[0] in 'SW' else 1) * (degrees + minutes / 60 + seconds / 3600)


def extract(archive):
    blob = archive.read_bytes()
    if hashlib.sha256(blob).hexdigest() != '9bf85e1d01882b215b0d4b0e3ed3c056034d24f453c8cbf9554aa84337ea8e64':
        raise ValueError('expected pinned FAA cycle 2612 archive; review source before updating')
    with zipfile.ZipFile(archive) as z:
        data = z.read('FAACIFP18')
    lines = data.decode('ascii').splitlines()
    if any(len(s) != 132 for s in lines if s.startswith('S')):
        raise ValueError('expected 132-column CIFP records')
    fixes = {}
    for s in lines:
        if not s.startswith('S'):
            continue
        section = s[4:6]
        scope = ''
        if section == 'EA':
            ident, region, kind = s[13:18].strip(), s[19:21], 'EA'
        elif s[4] == 'P' and s[12] in 'CG':
            ident, region, kind = s[13:18].strip(), s[10:12], 'P' + s[12]
            scope = s[6:10]
        elif section == 'D ':
            ident, region, kind = s[13:17].strip(), s[19:21], 'D'
        else:
            continue
        if s[32] not in 'NS' or s[41] not in 'EW':
            continue
        fix = dict(id=ident, latitude_deg=coordinate(s[32:41]),
                   longitude_deg=coordinate(s[41:51]), raw_record=s)
        key = (ident, region, kind, scope)
        if key in fixes and fixes[key] != fix:
            raise ValueError(f'ambiguous fix {key}')
        fixes[key] = fix
    branches = {}
    for s in lines:
        if not s.startswith('SUSAP KPDXK1') or (s[12], s[13:19].strip()) not in SELECTED:
            continue
        key = (s[12], s[13:19].strip(), s[19], s[20:25].strip())
        branch = branches.setdefault(key, dict(
            id='/'.join(key), procedure=key[1], kind='departure' if key[0] == 'D' else 'approach',
            route_type=key[2], transition=key[3], legs=[]))
        if s[38] not in '01':
            if not branch['legs'] or branch['legs'][-1]['sequence'] != int(s[26:29]):
                raise ValueError('orphan continuation')
            branch['legs'][-1]['continuations'].append(s)
            continue
        ident, region, kind = s[29:34].strip(), s[34:36], s[36:38].strip()
        fix = fixes.get((ident, region, kind, 'KPDX' if kind.startswith('P') else ''))
        if ident and fix is None:
            raise ValueError(f'unresolved fix {ident}/{region}/{kind}')
        branch['legs'].append(dict(sequence=int(s[26:29]), path_terminator=s[47:49],
            fix=fix, waypoint_description=s[39:43], turn_direction=s[43].strip(),
            magnetic_course=s[70:74].strip(), distance_or_time=s[74:78].strip(),
            altitude_description=s[82].strip(), altitude_1=s[84:89].strip(),
            altitude_2=s[89:94].strip(), speed_limit=s[99:102].strip(),
            vertical_angle=s[102:106].strip(), raw_record=s, continuations=[]))
    if {key[:2] for key in branches} != SELECTED:
        raise ValueError('missing selected procedure')
    return dict(version=1, airport_id='KPDX', cycle='2612',
        source_url=SOURCE, archive_sha256=hashlib.sha256(blob).hexdigest(),
        data_sha256=hashlib.sha256(data).hexdigest(),
        effective_from='2026-11-26', effective_until='2026-12-24',
        limitations='Published procedure knowledge, not a navigation database. Raw ARINC fields and continuations are retained. No terrain, performance, airspace, vertical guidance or missed-approach execution is implemented. No connections between branches are inferred.',
        charts=['https://aeronav.faa.gov/d-tpp/2612/00330lavaa.pdf',
                'https://aeronav.faa.gov/d-tpp/2612/00330ry10l.pdf'],
        notes=[
            'LAVAA7 is for jet aircraft; RNAV 1 and DME/DME/IRU or GPS are required. Non-GPS aircraft require radar.',
            'LAVAA7 top altitude is assigned by ATC, not inferred from a blank leg restriction or the 18000-foot transition-altitude field.',
            'LAVAA7 runway 10L: heading 103 degrees magnetic to intercept the course to RIVRR. The chart rounds that course to 082 degrees; CIFP retains 082.2.',
            'LAVAA7 runway 10L/R takeoff climb requirement: at least 500 feet per nautical mile to 540 feet. Performance compliance is not evaluated here.',
            'R10LY common approach: BUXOM at or above 3000 feet, TRAYL at or above 2900, BLAZR at or above 2000. These are restrictions, not a selected vertical profile.',
            'R10LY missed approach: climb to 800 feet, then climbing left turn toward BTG and hold at 4200 feet. Stored for context; not executed.',
            'Charts contain additional equipment, weather, minima and operating conditions not normalized by this extract.'
        ],
        branches=[branches[k] for k in sorted(branches)])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    args.output.write_text(json.dumps(extract(args.archive), indent=2) + '\n')


if __name__ == '__main__':
    main()
