#!/usr/bin/env python3
"""Build reviewable runway rectangles from provider-neutral local inputs.

Geometry uses a local WGS84 tangent-plane approximation, suitable for this small
airport experiment. It is a source-derived proposal, not image segmentation.
Python 3.11+, Pillow (rendering only). See docs/airport-data.md.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path

R = 6378137.0
E2 = 6.69437999014e-3
def local_frame(lon, lat):
    phi = math.radians(lat)
    den = 1 - E2 * math.sin(phi) ** 2
    east = R / math.sqrt(den) * math.cos(phi) * math.pi / 180
    north = R * (1 - E2) / den ** 1.5 * math.pi / 180
    return (
        lambda p: ((p[0] - lon) * east, (p[1] - lat) * north),
        lambda p: [lon + p[0] / east, lat + p[1] / north],
    )


def rectangle(row):
    a = list(map(float, row['a']))
    b = list(map(float, row['b']))
    width = float(row['width_m'])
    length = float(row.get('reported_length_m', 0))
    if not all(math.isfinite(x) for x in a + b + [width, length]):
        raise ValueError('Non-finite runway dimensions')
    if any(not (-180 <= p[0] <= 180 and -85 < p[1] < 85) for p in [a, b]):
        raise ValueError('Coordinates outside supported range')
    if width <= 0 or length < 0:
        raise ValueError('Runway dimensions must be positive')
    project, inverse = local_frame((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
    x, y = project(a), project(b)
    dx, dy = y[0] - x[0], y[1] - x[1]
    measured = math.hypot(dx, dy)
    if measured < 1:
        raise ValueError('Coincident runway endpoints')
    along = (dx / measured, dy / measured)
    normal = (-along[1] * width / 2, along[0] * width / 2)

    def cross(point):
        return [inverse((point[0] + s * normal[0], point[1] + s * normal[1]))
                for s in [-1, 1]]

    # Counterclockwise exterior ring, longitude then latitude (GeoJSON).
    ring = [cross(x)[0], cross(y)[0], cross(y)[1], cross(x)[1]]
    ring.append(ring[0])
    thresholds = []
    for prefix, point, sign in [('a', x, 1), ('b', y, -1)]:
        offset = float(row.get(prefix + '_threshold_m', 0))
        if not math.isfinite(offset) or not 0 <= offset < measured:
            raise ValueError('Invalid displaced threshold')
        if offset:
            thresholds.append({'end': prefix, 'offset_m': offset,
                               'coordinates': cross((point[0] + sign * along[0] * offset,
                                                     point[1] + sign * along[1] * offset))})
    return ring, thresholds, {
        'width_m': width, 'reported_length_m': length or None,
        'endpoint_length_m': measured,
        'length_difference_m': measured - length if length else None,
        'derived_heading_true': math.degrees(math.atan2(dx, dy)) % 360,
    }


def pixel(coordinate, metadata):
    lon, lat = coordinate
    if metadata['crs'] == 'EPSG:3857':
        x = R * math.radians(lon)
        y = R * math.log(math.tan(math.pi / 4 + math.radians(lat) / 2))
    elif metadata['crs'] == 'EPSG:4326':
        x, y = lon, lat
    else:
        raise ValueError('Supported image CRS: EPSG:3857 and EPSG:4326')
    west, south, east, north = metadata['bounds']
    if not all(math.isfinite(v) for v in metadata['bounds']) or east <= west or north <= south:
        raise ValueError('Invalid image extent')
    return ((x - west) / (east - west) * metadata['width'],
            (north - y) / (north - south) * metadata['height'])


def build(source):
    if source['version'] != 1:
        raise ValueError('Unsupported runway input version')
    airport = source['airport']
    features = []
    for row in source['runways']:
        ring, thresholds, dimensions = rectangle(row)
        name = row['name']
        common = {'airport': airport, 'runway': name, 'source': source['source'],
                  'source_record_id': row['id'], 'review_status': 'unreviewed',
                  'method': 'endpoint-width-rectangle-v1'}
        features.append({'type': 'Feature', 'geometry': {'type': 'Polygon', 'coordinates': [ring]},
                         'properties': {**common, **dimensions, 'kind': 'runway_pavement_proposal',
                                        'surface': row.get('surface'), 'closed': row.get('closed'),
                                        'limitations': ['Rectangular approximation; shoulders and blast pads excluded.',
                                                        'Not segmented from imagery; source dates may differ.']}})
        for t in thresholds:
            features.append({'type': 'Feature', 'geometry': {'type': 'LineString', 'coordinates': t['coordinates']},
                             'properties': {**common, 'kind': 'displaced_threshold',
                                            'end': t['end'], 'offset_m': t['offset_m']}})
    if not features:
        raise ValueError('No matching runway records')
    return {'type': 'FeatureCollection', 'features': features}


def render(collection, metadata, image_path, output):
    from PIL import Image, ImageDraw, ImageFont
    base = Image.open(image_path).convert('RGBA')
    if base.size != (metadata['width'], metadata['height']):
        raise ValueError('Image dimensions do not match georeferencing metadata')
    if metadata['version'] != 1:
        raise ValueError('Unsupported image input version')
    overlay = Image.new('RGBA', base.size)
    draw = ImageDraw.Draw(overlay)
    font = ImageFont.load_default(size=22)
    labels = []
    for f in collection['features']:
        p, g = f['properties'], f['geometry']
        coords = g['coordinates'][0] if g['type'] == 'Polygon' else g['coordinates']
        points = [pixel(c, metadata) for c in coords]
        if g['type'] == 'Polygon':
            draw.polygon(points, fill=(0, 220, 255, 45))
            draw.line(points, fill=(0, 240, 255, 255), width=3)
            labels.append((points[0], p['runway']))
        else:
            draw.line(points, fill=(255, 215, 0, 255), width=4)
    for (x, y), name in labels:
        draw.text((x + 10, y - 30), name, font=font, fill='white', stroke_width=2, stroke_fill='black')
    result = Image.alpha_composite(base, overlay).convert('RGB')
    draw = ImageDraw.Draw(result)
    draw.rectangle((0, 0, result.width, 76), fill='#101827')
    airport = collection['features'][0]['properties']['airport']
    draw.text((18, 10), airport + ' | Source-derived runway proposals (visual review)', font=font, fill='white')
    draw.text((18, 42), 'Cyan: runway rectangles   Yellow: displaced thresholds   Imagery: ' + metadata['source']['name'],
              font=ImageFont.load_default(size=18), fill='#cddae8')
    result.save(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--input', type=Path, default=Path('data/pavement'))
    parser.add_argument('--output', type=Path, default=Path('data/pavement/review'))
    args = parser.parse_args()
    source_path = args.input / 'runway-input.json'
    metadata_path = args.input / 'image-input.json'
    source = json.loads(source_path.read_text())
    metadata = json.loads(metadata_path.read_text())
    image_path = args.input / metadata['image']
    collection = build(source)
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / 'runways.geojson').write_text(json.dumps(collection, indent=2) + '\n')
    render(collection, json.loads(metadata_path.read_text()), image_path, args.output / 'overlay.png')
    files = [source_path, image_path, metadata_path, Path(__file__)]
    manifest = {'version': 1, 'airport': source['airport'], 'imagery_source': metadata['source'],
                'inputs_sha256': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in files},
                'status': 'source-derived proposals; visual review required',
                'runways': [f['properties'] for f in collection['features'] if f['geometry']['type'] == 'Polygon']}
    (args.output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(json.dumps(manifest['runways'], indent=2))


if __name__ == '__main__':
    main()
