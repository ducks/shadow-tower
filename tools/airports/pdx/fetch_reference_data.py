#!/usr/bin/env python3
"""Download and normalize PDX inputs; the pavement tool itself is offline and provider-neutral."""
import argparse
import csv
from datetime import datetime, timezone
import io
import json
from pathlib import Path
import urllib.parse
import urllib.request

IMAGERY = 'https://imagery.oregonexplorer.info/arcgis/rest/services/OSIP_2024/OSIP_2024_WM/ImageServer'


def fetch_pdx(directory):
    """Explicit network step; normal generation uses saved inputs offline."""
    directory.mkdir(parents=True, exist_ok=True)
    targets = [directory / n for n in ['runways-source.json', 'imagery.json', 'aerial.jpg']]
    if any(p.exists() for p in targets):
        raise ValueError('Fetch requires a fresh input directory to preserve existing evidence')
    url = 'https://raw.githubusercontent.com/davidmegginson/ourairports-data/main/runways.csv'
    with urllib.request.urlopen(url, timeout=45) as response:
        records = [r for r in csv.DictReader(io.StringIO(response.read().decode()))
                   if r['airport_ident'] == 'KPDX']
    if len(records) != 3:
        raise ValueError('Expected three PDX runways; inspect source changes before proceeding')
    fetched = datetime.now(timezone.utc).isoformat()
    source = {'url': url, 'retrieved_at': fetched, 'records': records}
    params = {'bbox': '-122.63,45.575,-122.555,45.602', 'bboxSR': 4326,
              'imageSR': 3857, 'size': '2400,1240', 'format': 'jpg', 'f': 'json'}
    request = IMAGERY + '/exportImage?' + urllib.parse.urlencode(params)
    with urllib.request.urlopen(request, timeout=60) as response:
        metadata = json.load(response)
    if 'href' not in metadata:
        raise ValueError(f'Imagery export failed: {metadata}')
    metadata.update(request_url=request, retrieved_at=fetched,
                    attribution='Oregon Statewide Imagery Program (OSIP), summer 2024')
    with urllib.request.urlopen(metadata['href'], timeout=60) as response:
        image = response.read()
    targets[0].write_text(json.dumps(source, indent=2) + '\n')
    targets[1].write_text(json.dumps(metadata, indent=2) + '\n')
    targets[2].write_bytes(image)



def normalize(directory):
    source = json.loads((directory / 'runways-source.json').read_text())
    raw = json.loads((directory / 'imagery.json').read_text())
    runways = []
    for row in source['records']:
        runways.append({
            'id': row['id'], 'name': row['le_ident'] + '/' + row['he_ident'],
            'a': [float(row['le_longitude_deg']), float(row['le_latitude_deg'])],
            'b': [float(row['he_longitude_deg']), float(row['he_latitude_deg'])],
            'width_m': float(row['width_ft']) * 0.3048,
            'reported_length_m': float(row['length_ft']) * 0.3048,
            'a_threshold_m': float(row.get('le_displaced_threshold_ft') or 0) * 0.3048,
            'b_threshold_m': float(row.get('he_displaced_threshold_ft') or 0) * 0.3048,
            'surface': row['surface'], 'closed': row['closed'] == '1',
        })
    model = {'version': 1, 'airport': 'KPDX',
             'source': {'name': 'OurAirports', 'url': source['url'],
                        'retrieved_at': source.get('retrieved_at', '2026-11-25')},
             'runways': runways}
    extent = raw['extent']
    image = {'version': 1, 'image': 'aerial.jpg', 'crs': 'EPSG:3857',
             'bounds': [extent[k] for k in ['xmin', 'ymin', 'xmax', 'ymax']],
             'width': raw['width'], 'height': raw['height'],
             'source': {'name': 'Oregon OSIP 2024', 'url': IMAGERY,
                        'request_url': raw['request_url'],
                        'retrieved_at': raw.get('retrieved_at', '2026-11-25')}}
    (directory / 'runway-input.json').write_text(json.dumps(model, indent=2) + '\n')
    (directory / 'image-input.json').write_text(json.dumps(image, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=Path('data/pavement'))
    parser.add_argument('--normalize-only', action='store_true', help='Use previously downloaded raw inputs')
    args = parser.parse_args()
    if not args.normalize_only:
        fetch_pdx(args.output)
    normalize(args.output)


if __name__ == '__main__':
    main()
