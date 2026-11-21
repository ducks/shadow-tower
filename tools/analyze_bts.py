#!/usr/bin/env python3
"""Summarize PDX reporting-carrier traffic in a BTS monthly PREZIP download."""
import collections
import csv
import hashlib
import io
import json
import sys
import zipfile
from pathlib import Path

path=Path(sys.argv[1])
hash_value=hashlib.file_digest(path.open('rb'), 'sha256').hexdigest()
z=zipfile.ZipFile(path)
files=[n for n in z.namelist() if n.lower().endswith('.csv')]
if len(files)!=1: raise ValueError('expected one CSV in archive')
hours={'arrival':collections.Counter(),'departure':collections.Counter()}
days=collections.defaultdict(lambda:collections.Counter())
routes={'arrival':collections.Counter(),'departure':collections.Counter()}
counts=collections.Counter()
with z.open(files[0]) as binary:
    reader=csv.DictReader(io.TextIOWrapper(binary,encoding='utf-8-sig',newline=''))
    for row in reader:
        date=row['FlightDate']; days[date]  # Include days with no matching flights.
        for direction,airport,timefield,other in [('departure','Origin','CRSDepTime','Dest'),('arrival','Dest','CRSArrTime','Origin')]:
            if row[airport]!='PDX': continue
            counts[direction]+=1; days[date][direction]+=1; routes[direction][row[other]]+=1
            raw=row[timefield].strip()
            if raw:
                value=int(float(raw)); hour=(value//100)%24
                if hour<24 and value%100<60: hours[direction][hour]+=1
            if row['Cancelled'].strip() in ('1','1.00'): counts[direction+'_cancelled']+=1
output={'source_file':path.name,'sha256':hash_value,'days_in_data':len(days),'counts':dict(counts),
        'mean_scheduled_per_day':{d:round(counts[d]/len(days),1) for d in hours},
        'hourly_average_local':{f'{h:02d}:00':{d:round(hours[d][h]/len(days),1) for d in hours} for h in range(24)},
        'top_routes':{d:routes[d].most_common(5) for d in routes},
        'daily_scheduled_range':{d:[min(v[d] for v in days.values()),max(v[d] for v in days.values())] for d in hours}}
print(json.dumps(output,indent=2))
