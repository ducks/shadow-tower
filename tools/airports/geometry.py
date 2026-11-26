"""Small planar checks for simple polygon rings and line coverage.

Boundary points count as covered. These checks describe centerlines, not an
aircraft footprint, turning envelope, or operational permission.
"""
import math

EPS = 1e-8


def cross(a, b):
    return a[0] * b[1] - a[1] * b[0]


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1])


def intersections(a, b, c, d):
    """Parameters on AB where it intersects CD, including collinear overlap."""
    r, s, q = sub(b, a), sub(d, c), sub(c, a)
    denom = cross(r, s)
    if abs(denom) > EPS:
        t, u = cross(q, s) / denom, cross(q, r) / denom
        return [max(0., min(1., t))] if -EPS <= t <= 1+EPS and -EPS <= u <= 1+EPS else []
    if abs(cross(q, r)) > EPS:
        return []
    length = r[0]**2 + r[1]**2
    if length <= EPS:
        raise ValueError('Zero-length segment')
    ts = [sum(x*y for x, y in zip(sub(p, a), r)) / length for p in [c, d]]
    lo, hi = max(0., min(ts)), min(1., max(ts))
    return [lo, hi] if lo <= hi + EPS else []


def validate_ring(ring):
    if len(ring) < 4 or ring[0] != ring[-1]:
        raise ValueError('Polygon ring must be closed with at least three vertices')
    if any(len(p) != 2 or not all(math.isfinite(x) for x in p) for p in ring):
        raise ValueError('Invalid polygon coordinate')
    edges = list(zip(ring, ring[1:]))
    if any(a == b for a, b in edges):
        raise ValueError('Duplicate consecutive polygon vertices')
    if abs(sum(cross(a, b) for a, b in edges)) < EPS:
        raise ValueError('Polygon has zero area')
    for i, (a, b) in enumerate(edges):
        for j, (c, d) in enumerate(edges[i+1:], i+1):
            if j == i+1 or (i == 0 and j == len(edges)-1):
                # Adjacent collinear segments may meet but may not backtrack.
                values = intersections(a, b, c, d)
                if values and max(values)-min(values) > EPS:
                    raise ValueError('Polygon edges overlap')
                continue
            if intersections(a, b, c, d):
                raise ValueError('Polygon self-intersects')


def ring_contains(point, ring):
    x, y = point
    inside = False
    for a, b in zip(ring, ring[1:]):
        if abs(cross(sub(point, a), sub(b, a))) < EPS and all(min(a[i], b[i])-EPS <= point[i] <= max(a[i], b[i])+EPS for i in [0, 1]):
            return True
        if (a[1] > y) != (b[1] > y) and x < (b[0]-a[0])*(y-a[1])/(b[1]-a[1])+a[0]:
            inside = not inside
    return inside


def covered(a, b, rings):
    """Check the whole segment against a union of simple exterior rings.

Split at every boundary crossing and test each open interval. Unlike sampling
vertices (or a fixed spacing), this detects crossing even a narrow grass gap.
"""
    cuts = {0., 1.}
    for ring in rings:
        for c, d in zip(ring, ring[1:]):
            cuts.update(intersections(a, b, c, d))
    cuts = sorted(cuts)
    values = cuts + [(u+v)/2 for u, v in zip(cuts, cuts[1:])]
    return all(any(ring_contains((a[0]+t*(b[0]-a[0]), a[1]+t*(b[1]-a[1])), ring) for ring in rings) for t in values)
