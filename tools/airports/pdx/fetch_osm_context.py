#!/usr/bin/env python3
"""Download a bounded PDX reference extract using OSM's map API."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import urllib.request

URL = 'https://api.openstreetmap.org/api/0.6/map?bbox=-122.610,45.581,-122.580,45.600'

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=Path('data/airport-context'))
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    raw, metadata = args.output/'osm.osm', args.output/'osm-source.json'
    if raw.exists() or metadata.exists():
        parser.error('Choose a fresh output directory to preserve downloaded evidence')
    request = urllib.request.Request(URL, headers={'User-Agent': 'ShadowTower-research/0.1 (local airport visualization)'})
    with urllib.request.urlopen(request, timeout=60) as response:
        body = response.read()
    raw.write_bytes(body)
    metadata.write_text(json.dumps({'url': URL, 'retrieved_at': datetime.now(timezone.utc).isoformat()}, indent=2)+'\n')
