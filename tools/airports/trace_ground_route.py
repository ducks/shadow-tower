#!/usr/bin/env python3
"""Convert reviewed image-pixel paths to geographic ground routes and an overlay.

Offline and provider-neutral. The agent/human supplies traced pixels; this tool
does coordinate conversion, not automatic segmentation or route authorization.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from geometry import covered, validate_ring
from pavement import pixel


def geographic(point, image):
    x, y = point
    if not (0 <= x <= image['width'] and 0 <= y <= image['height']):
        raise ValueError('Trace point outside image')
    west, south, east, north = image['bounds']
    lon = west + x / image['width'] * (east - west)
    lat = north - y / image['height'] * (north - south)
    if image['crs'] == 'EPSG:3857':
        lon = math.degrees(lon / 6378137)
        lat = math.degrees(2 * math.atan(math.exp(lat / 6378137)) - math.pi / 2)
    elif image['crs'] != 'EPSG:4326':
        raise ValueError('Unsupported image CRS')
    return {'latitude_deg': lat, 'longitude_deg': lon}


def build(trace):
    if trace['version'] != 1 or trace['image']['version'] != 1:
        raise ValueError('Unsupported trace version')
    if trace['approach_pixels'][-1] != trace['lineup_pixels'][0]:
        raise ValueError('Approach must meet lineup at hold point')
    routes = {}
    features = []
    rings = []
    for surface in trace.get('pavement_pixels', []):
        ring = surface['ring']
        validate_ring(ring)
        points = [geographic(p, trace['image']) for p in ring]
        coordinates = [[p['longitude_deg'], p['latitude_deg']] for p in points]
        # Pixel y grows downward; normalize exported exterior to counterclockwise.
        if sum(a[0]*b[1]-b[0]*a[1] for a, b in zip(coordinates, coordinates[1:])) < 0:
            coordinates.reverse()
        rings.append(ring)
        features.append({'type': 'Feature', 'properties': {
            'kind': 'taxiway_pavement_proposal', 'name': surface['name'],
            'basis': 'agent-traced visible pavement boundary',
            'extent': 'partial study area', 'clip_edges': surface.get('clip_edges', []),
            'review_status': 'visual-review-only'},
            'geometry': {'type': 'Polygon', 'coordinates': [coordinates]}})
    for feature in trace.get('reference_pavement', {}).get('features', []):
        geometry = feature['geometry']
        if geometry['type'] != 'Polygon' or len(geometry['coordinates']) != 1:
            raise ValueError('Coverage currently supports simple exterior polygons only')
        ring = [pixel(p, trace['image']) for p in geometry['coordinates'][0]]
        validate_ring(ring)
        rings.append(ring)
    coverage = {'method': 'segment-boundary-interval-union-v1', 'coordinate_space': 'image pixels',
                'scope': 'planned centerline only; no aircraft footprint or operational validation',
                'segments_checked': 0, 'outside_segments': []}
    for stage in ['approach', 'lineup']:
        points = [geographic(p, trace['image']) for p in trace[stage + '_pixels']]
        if len(points) < 2 or any(a == b for a, b in zip(points, points[1:])):
            raise ValueError('Route must have distinct consecutive points')
        routes[stage] = {'version': 1, 'speed_mps': trace['speed_mps'], 'waypoints': points}
        if trace.get('pavement_pixels'):
            for index, (a, b) in enumerate(zip(trace[stage+'_pixels'], trace[stage+'_pixels'][1:])):
                coverage['segments_checked'] += 1
                if not covered(a, b, rings):
                    coverage['outside_segments'].append({'stage': stage, 'segment': index})
        features.append({'type': 'Feature', 'properties': {'stage': stage, 'name': trace['name'],
                                                         'basis': 'aerial trace; diagram identification'},
                         'geometry': {'type': 'LineString', 'coordinates':
                                      [[p['longitude_deg'], p['latitude_deg']] for p in points]}})
    if coverage['outside_segments']:
        raise ValueError(f"Route leaves modeled pavement: {coverage['outside_segments']}")
    return {'version': 1, 'airport_id': trace['airport_id'], 'route_id': trace['route_id'],
            'name': trace['name'], 'provenance': {'imagery': trace['image']['source'], **trace['evidence']},
            'departure_offset_m': trace['departure_offset_m'], **routes,
            'pavement_coverage': coverage if trace.get('pavement_pixels') else None,
            'reference_pavement': trace.get('reference_pavement'),
            'display': {'type': 'FeatureCollection', 'features': features}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('trace', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--image', type=Path)
    parser.add_argument('--overlay', type=Path)
    args = parser.parse_args()
    trace = json.loads(args.trace.read_text())
    result = build(trace)
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    if args.overlay:
        from PIL import Image, ImageDraw, ImageFont
        if hashlib.sha256(args.image.read_bytes()).hexdigest() != trace['evidence']['imagery_sha256']:
            raise ValueError('Image does not match traced evidence')
        image = Image.open(args.image).convert('RGB')
        if image.size != (trace['image']['width'], trace['image']['height']):
            raise ValueError('Image dimensions do not match trace')
        draw = ImageDraw.Draw(image)
        for surface in trace.get('pavement_pixels', []):
            draw.line([tuple(p) for p in surface['ring']], fill='#74e6a0', width=3)
        for stage, color in [('approach', '#00ffff'), ('lineup', '#ffb44b')]:
            points = [tuple(p) for p in trace[stage + '_pixels']]
            draw.line(points, fill=color, width=5)
            for x, y in points:
                draw.ellipse((x-4, y-4, x+4, y+4), fill=color)
        x, y = trace['approach_pixels'][-1]
        draw.ellipse((x-9, y-9, x+9, y+9), outline='white', width=3)
        font = ImageFont.load_default(size=22)
        draw.rectangle((0, 0, image.width, 85), fill='#101827')
        draw.text((18, 12), trace['name'] + ' | agent-traced pavement and centerline proposals', font=font, fill='white')
        draw.text((18, 46), 'Green: partial pavement | Cyan: taxi to hold | Orange: lineup | ' + trace['image']['source']['name'],
                  font=ImageFont.load_default(size=20), fill='white')
        image.save(args.overlay)


if __name__ == '__main__':
    main()
