"""rq3dm3 "Komsomolskaya Square" (Nizhny Novgorod) from OpenStreetMap.

Map data (c) OpenStreetMap contributors, ODbL
(https://www.openstreetmap.org/copyright), cached in
osm/komsomolskaya.json. The ground plan uses PLAN units per metre:
building footprints, roads, tram tracks, lawns, woods, kerbs, fences,
crossings, stops and parking lots are drawn where OSM has them. Objects
a player measures himself against (storeys, doors, cars, lamps, trees,
shelters) use the game's own scale, about 32 units per metre, or the
player could not fit through a door.

Decoration is detail (it does not split the BSP for vis); the sky box,
the boundary and the building cores are structural.
"""

import json
import math
import os
import random
import re

from mapgen import Map, Brush, box, face3, prism

PLAN = 20.0               # units per metre on the ground plan
LAT0, LON0 = 56.2988, 43.9451
BOUND = 3200              # playable half size (fence)
NEAR = BOUND + 256        # lightmapped part; past it surfaces use the rq3f/ shaders
HULL = 4400               # detailed part: the extent of osm/komsomolskaya.json
FAR = 13000               # sky box half size: the city around, osm/komsomolskaya-skyline.json
SKY = 2800
STOREY = 96
GROUND_ROAD = 2           # top of the asphalt
LAWN = 5                  # top of the lawns (a kerb's height)

ROAD_WIDTH = {            # metres
    "primary": 11.0, "secondary": 9.0, "tertiary": 8.0, "residential": 6.0,
    "unclassified": 6.0, "service": 4.0, "living_street": 5.0, "track": 3.0,
}
WALK_WIDTH = {"footway": 2.5, "path": 1.5, "pedestrian": 4.0, "cycleway": 2.0}   # metres, paving

# shaders that have a lightmap-free twin in rq3maps.shader for the far city
FAR_SHADER = {
    "rq3/pavement": "rq3f/ground", "rq3/paving": "rq3f/ground", "rq3/asphalt": "rq3f/asphalt",
    "rq3/marking": "rq3f/marking", "rq3/grass": "rq3f/grass", "rq3/foliage": "rq3f/foliage",
    "rq3/bark": "rq3f/bark", "rq3/panel": "rq3f/panel", "rq3/panel_dark": "rq3f/panel_dark",
    "rq3/glass": "rq3f/glass", "rq3/rail": "rq3f/rail", "gothic_wall/church_brick3": "rq3f/brick",
    "gothic_wall/slateroofc": "rq3f/roof", "base_wall/concrete": "rq3f/concrete",
    "base_wall/concrete_dark2": "rq3f/concrete", "base_floor/concrete": "rq3f/concrete",
    "base_wall/metaltech12final": "rq3f/metal",
}


# ---------------------------------------------------------------------------
# data

def load(name="komsomolskaya.json"):
    here = os.path.dirname(os.path.abspath(__file__))
    els = json.load(open(os.path.join(here, "osm", name)))["elements"]
    k = 111320.0 * PLAN
    c = math.cos(math.radians(LAT0))
    nodes = {}
    for e in els:
        if e["type"] == "node":
            nodes[e["id"]] = ((e["lon"] - LON0) * k * c, (e["lat"] - LAT0) * k, e.get("tags", {}))
    ways = []
    for e in els:
        if e["type"] == "way" and e.get("tags"):
            closed = len(e["nodes"]) > 3 and e["nodes"][0] == e["nodes"][-1]
            if all(i in nodes for i in e["nodes"]):
                ways.append((e["tags"], [nodes[i][:2] for i in e["nodes"]], closed))
            elif not closed:
                # an open way missing nodes: keep its unbroken runs
                run = []
                for i in e["nodes"] + [None]:
                    if i in nodes:
                        run.append(nodes[i][:2])
                    else:
                        if len(run) > 1:
                            ways.append((e["tags"], run, False))
                        run = []
            # a closed outline missing nodes would be a wrong shape: skipped
    points = [(x, y, t) for x, y, t in nodes.values() if t]
    return ways, points


# ---------------------------------------------------------------------------
# polygons

def area2(poly):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(poly, poly[1:] + poly[:1]))


def clean(poly, eps=3.0):
    """Counter-clockwise, without the closing point, near duplicates and
    collinear points."""
    if len(poly) > 1 and poly[0] == poly[-1]:
        poly = poly[:-1]
    if area2(poly) < 0:
        poly = poly[::-1]
    changed = True
    while changed and len(poly) >= 3:
        changed = False
        for i in range(len(poly)):
            a, b, c = poly[i - 1], poly[i], poly[(i + 1) % len(poly)]
            if math.dist(a, b) < eps or abs((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) < eps * math.dist(a, c):
                poly = poly[:i] + poly[i + 1:]
                changed = True
                break
    return poly


def convex(poly):
    n = len(poly)
    for i in range(n):
        a, b, c = poly[i - 1], poly[i], poly[(i + 1) % n]
        if (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) < -1e-6:
            return False
    return True


def inside_tri(p, a, b, c):
    def s(p1, p2, p3):
        return (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1])
    d1, d2, d3 = s(p, a, b), s(p, b, c), s(p, c, a)
    return not ((d1 < 0 or d2 < 0 or d3 < 0) and (d1 > 0 or d2 > 0 or d3 > 0))


def triangulate(poly):
    idx = list(range(len(poly)))
    tris = []
    guard = 0
    while len(idx) > 3 and guard < 10000:
        guard += 1
        for k in range(len(idx)):
            i0, i1, i2 = idx[k - 1], idx[k], idx[(k + 1) % len(idx)]
            a, b, c = poly[i0], poly[i1], poly[i2]
            if (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) <= 0:
                continue
            if any(inside_tri(poly[j], a, b, c) for j in idx if j not in (i0, i1, i2)):
                continue
            tris.append([i0, i1, i2])
            idx.pop(k)
            break
        else:
            break
    if len(idx) == 3:
        tris.append(idx)
    return tris


def convex_parts(poly):
    """Hertel-Mehlhorn: triangulate, then merge neighbours while convex."""
    poly = clean(poly)
    if len(poly) < 3:
        return []
    if convex(poly):
        return [poly]
    parts = triangulate(poly)
    merged = True
    while merged:
        merged = False
        for i in range(len(parts)):
            for j in range(i + 1, len(parts)):
                a, b = parts[i], parts[j]
                shared = [v for v in a if v in b]
                if len(shared) != 2:
                    continue
                # join along the shared edge
                ai = a.index(shared[0])
                if a[(ai + 1) % len(a)] != shared[1]:
                    shared = shared[::-1]
                    ai = a.index(shared[0])
                if a[(ai + 1) % len(a)] != shared[1]:
                    continue
                bi = b.index(shared[1])
                rest_b = [b[(bi + k) % len(b)] for k in range(1, len(b) - 1)]
                cand = a[:ai + 1] + rest_b + a[ai + 1:]
                if convex([poly[v] for v in cand]):
                    parts[i] = cand
                    parts.pop(j)
                    merged = True
                    break
            if merged:
                break
    return [[poly[v] for v in p] for p in parts]


def clip_box(poly, lim):
    """Sutherland-Hodgman against the square |x|, |y| <= lim."""
    for axis, sign in ((0, 1), (0, -1), (1, 1), (1, -1)):
        out = []
        for a, b in zip(poly, poly[1:] + poly[:1]):
            ina, inb = sign * a[axis] <= lim, sign * b[axis] <= lim
            if ina:
                out.append(a)
            if ina != inb:
                t = (lim - sign * a[axis]) / (sign * b[axis] - sign * a[axis])
                out.append((a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t))
        poly = out
        if len(poly) < 3:
            return []
    return poly


def centroid(poly):
    return (sum(p[0] for p in poly) / len(poly), sum(p[1] for p in poly) / len(poly))


def point_in(p, poly):
    c = False
    for a, b in zip(poly, poly[1:] + poly[:1]):
        if (a[1] > p[1]) != (b[1] > p[1]) and p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]):
            c = not c
    return c


def rect(cx, cy, length, width, ang):
    ux, uy = math.cos(ang), math.sin(ang)
    vx, vy = -uy, ux
    hl, hw = length / 2, width / 2
    return [(cx - ux * hl - vx * hw, cy - uy * hl - vy * hw), (cx + ux * hl - vx * hw, cy + uy * hl - vy * hw),
            (cx + ux * hl + vx * hw, cy + uy * hl + vy * hw), (cx - ux * hl + vx * hw, cy - uy * hl + vy * hw)]


def segments(pts):
    return [(a, b) for a, b in zip(pts, pts[1:]) if math.dist(a, b) > 2]


def seg_quad(a, b, w, ext=0.0):
    ang = math.atan2(b[1] - a[1], b[0] - a[0])
    length = math.dist(a, b) + 2 * ext
    return rect((a[0] + b[0]) / 2, (a[1] + b[1]) / 2, length, w, ang)


def pyramid(poly, z0, z1, apex_h, side, bottom):
    """A convex roof: the polygon at z1 rising to an apex apex_h above
    its centre (a hip roof)."""
    poly = [(int(round(x)), int(round(y))) for x, y in poly]
    cx, cy = centroid(poly)
    apex = (cx, cy, z1 + apex_h)
    inside = (cx, cy, z1 + apex_h / 4)
    faces = [face3((poly[0][0], poly[0][1], z1), (poly[1][0], poly[1][1], z1), (poly[2][0], poly[2][1], z1), inside, bottom)]
    for a, b in zip(poly, poly[1:] + poly[:1]):
        faces.append(face3((a[0], a[1], z1), (b[0], b[1], z1), apex, inside, side))
    xs = [p[0] for p in poly]
    ys = [p[1] for p in poly]
    return Brush(faces, bounds=((min(xs), min(ys), z1), (max(xs), max(ys), z1 + apex_h)))


# ---------------------------------------------------------------------------

def brush_extent(b):
    pts = [tuple(map(float, g.split())) for f in b.faces for g in re.findall(r"\(([^)]*)\)", f)]
    return (tuple(min(p[i] for p in pts) for i in range(3)),
            tuple(max(p[i] for p in pts) for i in range(3)))


FAR_DROP = {"rq3/marking", "rq3/rail", "base_trim/proto_fence", "base_trim/pewter", "rq3/signal"}


def is_far(lo, hi):
    return lo[0] > NEAR or hi[0] < -NEAR or lo[1] > NEAR or hi[1] < -NEAR


def far_face(f):
    head, tail = f.rsplit(")", 1)
    shader, rest = tail.split(None, 1)
    return head + ") " + FAR_SHADER.get(shader, shader) + " " + rest


class Builder:
    def __init__(self):
        self.m = Map({"classname": "worldspawn", "message": "Komsomolskaya Square", "ambient": "40",
                      "_color": "0.9 0.95 1", "gridsize": "192 192 256"})
        self.obstacles = []          # 2D boxes of solid things on the ground
        self.rng = random.Random(1932)

    def solid(self, b, detail=True, block=True):
        if b is None:
            return None
        lo, hi = b.bounds or brush_extent(b)
        if min(lo[0], lo[1]) < -(FAR - 8) or max(hi[0], hi[1]) > FAR - 8:
            return None              # past the sky box: it would only stretch the world bounds
        if is_far(lo, hi):
            # out of reach: no lightmap, and no part in vis
            if FAR_DROP.intersection(f.rsplit(")", 1)[1].split()[0] for f in b.faces):
                return None          # too small to see over the fence
            b.faces = [far_face(f) for f in b.faces]
            detail, block = True, False
        b.detail = detail
        self.m.add(b)
        if block and b.bounds:
            self.obstacles.append(b.bounds)
        return b

    def deco(self, b):
        return self.solid(b, True, False)

    def prism(self, poly, z0, z1, side, top=None, detail=True, block=True):
        poly = clean(poly, 1.0)
        if len(poly) < 3 or abs(area2(poly)) < 40 or not convex(poly):
            return None
        return self.solid(prism(poly, z0, z1, side, top), detail, block)

    def free(self, x, y, z, r=24):
        """The nearest point to (x, y) whose box around z is clear."""
        for k in range(0, 4000, 16):
            for ang in range(0, 360, 30) if k else (0,):
                px, py = x + k * math.cos(math.radians(ang)), y + k * math.sin(math.radians(ang))
                if abs(px) > BOUND - 64 or abs(py) > BOUND - 64:
                    continue
                if not any(px - r < o[1][0] and px + r > o[0][0] and py - r < o[1][1] and py + r > o[0][1]
                           and z - 24 < o[1][2] and z + 40 > o[0][2] for o in self.obstacles):
                    return (int(px), int(py), z)
        raise RuntimeError("no free spot near %d %d" % (x, y))


def build():
    ways, points = load()
    bld = Builder()
    m = bld.m
    m.hull((-FAR, -FAR, -1), (FAR, FAR, SKY), "rq3/sky", "rq3f/ground", "rq3/sky")
    bld.solid(box((-NEAR, -NEAR, -1), (NEAR, NEAR, 0), "common/caulk", top="rq3/pavement"), block=False)
    # the fence is low enough to jump: clip up to the sky
    for mins, maxs in [((-BOUND, BOUND - 16, 160), (BOUND, BOUND, SKY)), ((-BOUND, -BOUND, 160), (BOUND, -BOUND + 16, SKY)),
                       ((BOUND - 16, -BOUND, 160), (BOUND, BOUND, SKY)), ((-BOUND, -BOUND, 160), (-BOUND + 16, BOUND, SKY))]:
        bld.solid(box(mins, maxs, "common/clip"), detail=True, block=False)

    # boundary fence around the playable square (concrete with a grille top)
    for mins, maxs in [((-BOUND, BOUND - 16, 0), (BOUND, BOUND, 160)), ((-BOUND, -BOUND, 0), (BOUND, -BOUND + 16, 160)),
                       ((BOUND - 16, -BOUND, 0), (BOUND, BOUND, 160)), ((-BOUND, -BOUND, 0), (-BOUND + 16, BOUND, 160))]:
        bld.solid(box(mins, maxs, "base_wall/concrete_dark2"), detail=False)

    def visible(pts):
        return any(abs(x) < HULL and abs(y) < HULL for x, y in pts)

    roads = []
    # lawns and woods (raised a kerb above the pavement)
    trees_at = []
    for tags, pts, closed in ways:
        if not closed or not visible(pts):
            continue
        kind = tags.get("landuse") or tags.get("natural") or tags.get("leisure")
        if kind in ("grass", "grassland", "scrub", "wood", "park", "garden"):
            poly = clip_box(clean(pts), HULL - 8)
            for part in convex_parts(poly) if poly else []:
                bld.prism(part, 0, LAWN, "base_wall/concrete", top="rq3/grass", block=False)
            if kind in ("wood", "scrub") and poly:
                xs = [p[0] for p in poly]
                ys = [p[1] for p in poly]
                step = 9 * PLAN
                y = min(ys) + step / 2
                while y < max(ys):
                    x = min(xs) + step / 2
                    while x < max(xs):
                        jx, jy = bld.rng.uniform(-60, 60), bld.rng.uniform(-60, 60)
                        if point_in((x + jx, y + jy), poly):
                            trees_at.append((x + jx, y + jy, LAWN))
                        x += step
                    y += step
    for x, y, t in points:
        if t.get("natural") == "tree":
            trees_at.append((x, y, 0))

    # parking lots
    lots = []
    for tags, pts, closed in ways:
        if closed and tags.get("amenity") == "parking" and visible(pts):
            poly = clip_box(clean(pts), HULL - 8)
            if poly:
                lots.append(poly)
                for part in convex_parts(poly):
                    bld.prism(part, 0, GROUND_ROAD - 1, "rq3/asphalt", top="rq3/asphalt", block=False)

    # footpaths: paving a little above the pavement, under the roads
    for tags, pts, closed in ways:
        if tags.get("highway") in WALK_WIDTH and visible(pts) and tags.get("area") != "yes":
            w = WALK_WIDTH[tags["highway"]] * PLAN
            for a, b in segments(pts):
                bld.prism(seg_quad(a, b, w, ext=w / 2), 0, 1, "rq3/paving", block=False)

    # roads with lane markings
    for tags, pts, closed in ways:
        hw = tags.get("highway")
        if hw not in ROAD_WIDTH or not visible(pts) or tags.get("area") == "yes":
            continue
        lanes = int(tags.get("lanes", "0").split(";")[0] or 0) if tags.get("lanes", "").split(";")[0].isdigit() else 0
        width = float(tags["width"]) if tags.get("width", "").replace(".", "", 1).isdigit() else ROAD_WIDTH[hw]
        if lanes:
            width = max(width, lanes * 3.4)
        w = width * PLAN
        oneway = tags.get("oneway") == "yes" or tags.get("junction") == "roundabout"
        roads.append((pts, w, hw))
        for a, b in segments(pts):
            bld.prism(seg_quad(a, b, w, ext=w / 2 if hw != "service" else 0), 0, GROUND_ROAD, "rq3/asphalt", top="rq3/asphalt", block=False)
        if hw in ("primary", "secondary", "tertiary"):
            n = max(lanes, 2)
            offsets = [(-w / 2 + w * i / n) for i in range(1, n)]
            for a, b in segments(pts):
                length = math.dist(a, b)
                ux, uy = (b[0] - a[0]) / length, (b[1] - a[1]) / length
                for off in offsets:
                    solid_line = not oneway and abs(off) < 1
                    d = 0.0
                    while d < length:
                        dash = length - d if solid_line else min(3 * PLAN, length - d)
                        cx = a[0] + ux * (d + dash / 2) - uy * off
                        cy = a[1] + uy * (d + dash / 2) + ux * off
                        if dash > 8:
                            bld.prism(rect(cx, cy, dash, 3, math.atan2(uy, ux)), GROUND_ROAD, GROUND_ROAD + 1, "rq3/marking", block=False)
                        d += dash + (0 if solid_line else 9 * PLAN)

    def nearest_road(x, y):
        best = None
        for pts, w, hw in roads:
            for a, b in segments(pts):
                dx, dy = b[0] - a[0], b[1] - a[1]
                t = max(0.0, min(1.0, ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)))
                d = math.dist((x, y), (a[0] + dx * t, a[1] + dy * t))
                if best is None or d < best[0]:
                    best = (d, math.atan2(dy, dx), w)
        return best

    # zebra crossings
    for x, y, t in points:
        if t.get("highway") == "crossing" or t.get("crossing") in ("zebra", "marked", "uncontrolled"):
            r = nearest_road(x, y)
            if not r or r[0] > 200:
                continue
            _, ang, w = r
            nx, ny = -math.sin(ang), math.cos(ang)
            o = -w / 2 + 10
            while o < w / 2 - 6:
                bld.prism(rect(x + nx * o, y + ny * o, 64, 10, ang), GROUND_ROAD, GROUND_ROAD + 1, "rq3/marking", block=False)
                o += 20

    # tram tracks
    gauge = 1.524 * PLAN
    for tags, pts, closed in ways:
        if tags.get("railway") == "tram" and visible(pts):
            for a, b in segments(pts):
                ang = math.atan2(b[1] - a[1], b[0] - a[0])
                nx, ny = -math.sin(ang), math.cos(ang)
                for s in (-0.5, 0.5):
                    off = s * gauge
                    q = seg_quad((a[0] + nx * off, a[1] + ny * off), (b[0] + nx * off, b[1] + ny * off), 3, ext=1)
                    bld.prism(q, GROUND_ROAD, GROUND_ROAD + 2, "rq3/rail", block=False)

    # kerbs, fences, walls
    for tags, pts, closed in ways:
        barrier = tags.get("barrier")
        if not barrier or not visible(pts):
            continue
        spec = {"kerb": (6, LAWN + 1, "base_wall/concrete", False), "fence": (4, 72, "base_trim/proto_fence", True),
                "wall": (10, 64, "base_wall/concrete", True), "guard_rail": (4, 28, "base_trim/pewter", True)}.get(barrier)
        if not spec:
            continue
        w, h, tex, block = spec
        for a, b in segments(pts):
            bld.prism(seg_quad(a, b, w, ext=w / 2), 0, h, tex, block=block)

    def house_block(poly, tags):
        kind = tags.get("building")
        lv = tags.get("building:levels", "")
        levels = int(lv) if lv.isdigit() else {"apartments": 5, "residential": 5, "detached": 1, "house": 1,
                                                  "hangar": 2, "garages": 1, "construction": 2, "school": 2}.get(kind, 2)
        house = kind in ("detached", "house")
        brick = kind in ("detached", "house", "school") or levels <= 3
        wall = "gothic_wall/church_brick3" if brick else ("rq3/panel" if levels < 12 else "rq3/panel_dark")
        if kind == "hangar":
            wall = "base_wall/metaltech12final"
        height = min(levels * STOREY, SKY - 160)
        levels = height // STOREY
        parts = convex_parts(poly)
        xs = [p[0] for p in poly]
        ys = [p[1] for p in poly]
        if is_far((min(xs), min(ys)), (max(xs), max(ys))):
            # past the fence: one brush with a window texture per part
            facade = "rq3f/facade_brick" if brick else ("rq3f/facade" if levels < 12 else "rq3f/facade_dark")
            for part in parts:
                bld.prism(part, 0, height, facade, top="rq3f/concrete")
            if house:
                r = [(min(xs), min(ys)), (max(xs), min(ys)), (max(xs), max(ys)), (min(xs), max(ys))]
                bld.solid(pyramid(r, height, height, 96, "gothic_wall/slateroofc", "base_wall/concrete"), block=False)
            return
        for part in parts:
            # a structural core seals vis; facade bands are detail
            core = bld.prism(part, 0, height, "common/caulk", detail=False)
            if core is None:
                continue
            for lvl in range(levels):
                z = lvl * STOREY
                bld.prism(part, z, z + 56, wall, top=wall, block=False)
                bld.prism(part, z + 56, z + 88, "rq3/glass", block=False)
                bld.prism(part, z + 88, z + STOREY, wall, top="base_wall/concrete", block=False)
            bld.prism(part, height, height + 12, "base_wall/concrete_dark2", top="base_floor/concrete", block=False)
        if house:
            hull_poly = clean(poly)
            hx = [p[0] for p in hull_poly]
            hy = [p[1] for p in hull_poly]
            r = [(min(hx), min(hy)), (max(hx), min(hy)), (max(hx), max(hy)), (min(hx), max(hy))]
            bld.solid(pyramid(r, 0, height + 12, 96, "gothic_wall/slateroofc", "base_wall/concrete"), block=False)

    # buildings
    special = {}
    for tags, pts, closed in ways:
        if "building" not in tags or not closed or not visible(pts):
            continue
        name = tags.get("name", "")
        addr = (tags.get("addr:street", ""), tags.get("addr:housenumber", ""))
        poly = clean(pts)
        if len(poly) < 3:
            continue
        key = None
        if name == "Тайм-аут":
            key = "taimaut"
        elif name == "Rostic's":
            key = "rostics"
        elif addr == ("Электрическая улица", "2В"):
            key = "elektr"
        elif addr == ("Комсомольская площадь", "3А"):
            key = "pavilion"
        elif tags.get("building") == "roof":
            key = "canopy"
        if key:
            special[key] = clean(poly)
            continue
        house_block(poly, tags)


    # the city around, from the wider extract: what osm/komsomolskaya.json
    # does not reach. Past NEAR it is all rq3f/ (see Builder.solid).
    far_trees = []
    for tags, pts, closed in load("komsomolskaya-skyline.json")[0]:
        if visible(pts):
            continue
        if "building" in tags:
            if closed:
                house_block(clean(pts), tags)
        elif tags.get("highway") in ROAD_WIDTH:
            w = ROAD_WIDTH[tags["highway"]] * PLAN
            for a, b in segments(pts):
                bld.prism(seg_quad(a, b, w, ext=w / 2), 0, GROUND_ROAD, "rq3/asphalt", top="rq3/asphalt", block=False)
        elif closed:
            poly = clean(pts)
            for part in convex_parts(poly) if len(poly) >= 3 else []:
                bld.prism(part, 0, LAWN, "base_wall/concrete", top="rq3/grass", block=False)
            if tags.get("natural") == "wood" or tags.get("leisure") == "park":
                xs = [p[0] for p in poly]
                ys = [p[1] for p in poly]
                step = 16 * PLAN
                y = min(ys) + step / 2
                while y < max(ys):
                    x = min(xs) + step / 2
                    while x < max(xs):
                        if point_in((x, y), poly):
                            far_trees.append((x + bld.rng.uniform(-80, 80), y + bld.rng.uniform(-80, 80), LAWN))
                        x += step
                    y += step

    def enterable(poly, height, wall):
        """Walls along the outline with a door in the edge facing the ring,
        a flat roof and a light inside. Returns the roof height."""
        poly = clean(poly)
        cx, cy = centroid(poly)
        edges = list(zip(poly, poly[1:] + poly[:1]))
        door = min((e for e in edges if math.dist(*e) > 140), key=lambda e: math.hypot((e[0][0] + e[1][0]) / 2, (e[0][1] + e[1][1]) / 2))
        t = 12
        for a, b in edges:
            length = math.dist(a, b)
            ux, uy = (b[0] - a[0]) / length, (b[1] - a[1]) / length
            nx, ny = -uy, ux           # inwards for a counter-clockwise outline
            def piece(s0, s1, z0, z1):
                p = [(a[0] + ux * s0, a[1] + uy * s0), (a[0] + ux * s1, a[1] + uy * s1),
                     (a[0] + ux * s1 + nx * t, a[1] + uy * s1 + ny * t), (a[0] + ux * s0 + nx * t, a[1] + uy * s0 + ny * t)]
                bld.prism(p, z0, z1, wall)
            if (a, b) == door:
                mid = length / 2
                piece(0, mid - 52, 0, height)
                piece(mid + 52, length, 0, height)
                piece(mid - 52, mid + 52, 120, height)
            else:
                piece(0, length, 0, height)
        for part in convex_parts(poly):
            bld.prism(part, height, height + 12, "base_trim/pewter", top="base_floor/clang_floor")
        m.ent("light", (int(cx), int(cy), height - 24), light=240, _color="1 0.95 0.85")
        return height + 12, (cx, cy), door

    out = {}
    for key, wall in (("taimaut", "gothic_wall/church_brick3"), ("rostics", "rq3/panel"),
                      ("elektr", "gothic_wall/church_brick3b"), ("pavilion", "rq3/panel")):
        if key in special:
            out[key] = enterable(special[key], 160, wall)
    if "canopy" in special:
        poly = special["canopy"]
        for x, y in poly:
            cx, cy = centroid(poly)
            px, py = x + (cx - x) * 0.08, y + (cy - y) * 0.08
            bld.prism(rect(px, py, 14, 14, 0), 0, 200, "base_support/support1_1")
        for part in convex_parts(poly):
            bld.prism(part, 200, 214, "base_trim/pewter", top="base_floor/diamond2c")
        out["canopy"] = (214, centroid(poly), None)

    # street furniture
    def lamp(x, y, ang):
        ux, uy = math.cos(ang), math.sin(ang)
        bld.prism(rect(x, y, 8, 8, ang), 0, 256, "rq3/signal")
        bld.prism(rect(x + ux * 28, y + uy * 28, 56, 6, ang), 248, 256, "rq3/signal", block=False)
        bld.prism(rect(x + ux * 56, y + uy * 56, 24, 12, ang), 240, 250, "base_light/proto_light", block=False)
        m.ent("light", (int(x + ux * 56), int(y + uy * 56), 220), light=260, _color="1 0.88 0.7")

    for pts, w, hw in roads:
        if hw != "primary":
            continue
        acc = 0.0
        for a, b in segments(pts):
            length = math.dist(a, b)
            ux, uy = (b[0] - a[0]) / length, (b[1] - a[1]) / length
            d = (600 - acc) % 600
            while d < length:
                x, y = a[0] + ux * d, a[1] + uy * d
                # on the outer side of the ring, the arm over the road
                nx, ny = -uy, ux
                side = 1 if nx * x + ny * y > 0 else -1
                lx, ly = x + nx * side * (w / 2 + 24), y + ny * side * (w / 2 + 24)
                if abs(lx) < BOUND - 32 and abs(ly) < BOUND - 32:
                    lamp(lx, ly, math.atan2(-ny * side, -nx * side))
                d += 600
            acc = (acc + length) % 600

    for x, y, t in points:
        if abs(x) > BOUND or abs(y) > BOUND:
            continue
        if t.get("highway") == "traffic_signals":
            bld.prism(rect(x, y, 8, 8, 0), 0, 176, "rq3/signal")
            bld.prism(rect(x, y, 16, 16, 0), 136, 184, "rq3/signal", block=False)
        if t.get("highway") == "bus_stop" or t.get("railway") == "tram_stop" or t.get("public_transport") == "platform":
            r = nearest_road(x, y)
            ang = r[1] if r else 0.0
            nx, ny = -math.sin(ang), math.cos(ang)
            for s in (-1, 1):
                ux, uy = math.cos(ang) * s * 88, math.sin(ang) * s * 88
                bld.prism(rect(x + ux, y + uy, 8, 8, ang), 0, 112, "rq3/signal")
            bld.prism(rect(x - nx * 28, y - ny * 28, 192, 4, ang), 16, 104, "rq3/glass")
            bld.prism(rect(x, y, 200, 72, ang), 112, 120, "base_trim/pewter", block=False)
        if t.get("historic") == "memorial" and t.get("name") == "Колесная пара":
            out["memorial"] = (x, y)

    # the "Wheelset" memorial: pedestal, a rail pair and a wheelset
    if "memorial" in out:
        mx, my = out["memorial"]
        bld.solid(box((int(mx) - 110, int(my) - 50, 0), (int(mx) + 110, int(my) + 50, 40), "gothic_block/blocks15", top="base_wall/concrete"))
        for x in (mx - 48, mx + 48):
            bld.solid(box((int(x) - 4, int(my) - 50, 40), (int(x) + 4, int(my) + 50, 46), "rq3/rail"), block=False)
        for x in (mx - 52, mx + 44):
            from mapgen import disc_x
            bld.deco(disc_x(int(x), int(x) + 8, int(my), 86, 40, 16, "base_wall/metalblack03"))
        bld.deco(box((int(mx) - 44, int(my) - 5, 81), (int(mx) + 44, int(my) + 5, 91), "base_trim/pewter"))

    # cars: in the parking lots and standing on the ring
    colours = ["rq3/car_red", "rq3/car_blue", "rq3/car_white", "rq3/car_black", "rq3/car_silver", "rq3/car_white", "rq3/car_silver"]

    def car(x, y, ang):
        tex = bld.rng.choice(colours)
        bld.prism(rect(x, y, 118, 48, ang), 6, 30, tex)
        bld.prism(rect(x - math.cos(ang) * 6, y - math.sin(ang) * 6, 64, 42, ang), 30, 46, "rq3/glass", block=False)
        bld.prism(rect(x, y, 118, 48, ang), 0, 6, "rq3/car_black", block=False)

    for poly in lots:
        edges = list(zip(poly, poly[1:] + poly[:1]))
        a, b = max(edges, key=lambda e: math.dist(*e))
        ang = math.atan2(b[1] - a[1], b[0] - a[0])
        ux, uy, nx, ny = math.cos(ang), math.sin(ang), -math.sin(ang), math.cos(ang)
        xs = [(p[0] - a[0]) * ux + (p[1] - a[1]) * uy for p in poly]
        ys = [(p[0] - a[0]) * nx + (p[1] - a[1]) * ny for p in poly]
        v = min(ys) + 70
        while v < max(ys) - 60:
            s = min(xs) + 40
            while s < max(xs) - 40:
                px, py = a[0] + ux * s + nx * v, a[1] + uy * s + ny * v
                if point_in((px, py), poly) and bld.rng.random() < 0.6 and abs(px) < BOUND - 100 and abs(py) < BOUND - 100:
                    car(px, py, ang + math.pi / 2)
                s += 56
            v += 140
    ring = [(pts, w) for pts, w, hw in roads if hw == "primary"]
    for k in range(10):
        pts, w = ring[bld.rng.randrange(len(ring))]
        segs = segments(pts)
        if not segs:
            continue
        a, b = segs[bld.rng.randrange(len(segs))]
        t = bld.rng.random()
        ang = math.atan2(b[1] - a[1], b[0] - a[0])
        lane = bld.rng.choice((-1, 1)) * w / 4
        x = a[0] + (b[0] - a[0]) * t - math.sin(ang) * lane
        y = a[1] + (b[1] - a[1]) * t + math.cos(ang) * lane
        if abs(x) < BOUND - 100 and abs(y) < BOUND - 100:
            car(x, y, ang)

    # trees last, where there is room
    def tree(x, y, z):
        if abs(x) > FAR - 300 or abs(y) > FAR - 300:
            return
        if any(x - 20 < o[1][0] and x + 20 > o[0][0] and y - 20 < o[1][1] and y + 20 > o[0][1] for o in bld.obstacles):
            return
        s = bld.rng.uniform(0.8, 1.25)
        far = abs(x) > NEAR or abs(y) > NEAR
        bld.prism(rect(x, y, 14 * s, 14 * s, 0.4), z, z + 150 * s, "rq3/bark")
        tiers = ((120, 130, 240), (70, 240, 330)) if far else ((110, 130, 210), (90, 210, 280), (56, 280, 330))
        for r, z0, z1 in tiers:
            pts = [(x + r * s * math.cos(math.radians(a)), y + r * s * math.sin(math.radians(a)))
                   for a in range(0, 360, 90 if far else 45)]
            bld.prism(pts, z + z0 * s, z + z1 * s, "rq3/foliage", block=False)
    for x, y, z in trees_at[:260] + far_trees[:400]:
        tree(x, y, z)

    # ---------------------------------------------------------------- items
    def ent(cls, xy, z=24, **keys):
        x, y, zz = bld.free(xy[0], xy[1], z)
        m.ent(cls, (x, y, zz), **keys)

    def roof(key):
        h, c, _ = out[key]
        return (int(c[0]), int(c[1])), h

    def pad(key, dist):
        h, (cx, cy), door = out[key]
        if door:
            (ax, ay), (bx, by) = door
            mx, my = (ax + bx) / 2, (ay + by) / 2
        else:
            # no door: stand off towards the centre of the square
            mx, my = cx * 0.8, cy * 0.8
        dx, dy = mx - cx, my - cy
        n = math.hypot(dx, dy) or 1
        px, py, _ = bld.free(mx + dx / n * dist, my + dy / n * dist, 24, 56)
        m.jumppad((px, py), 96, 0, "sfx/launchpad_diamond;base_trim/pewter", (int(cx), int(cy), int(h + 48)), "pad_" + key)
        bld.obstacles.append(((px - 48, py - 48, 0), (px + 48, py + 48, 8)))

    if "memorial" in out:
        mx, my = out["memorial"]
        ent("weapon_rocketlauncher", (mx, my - 120))
        ent("ammo_rockets", (mx + 160, my - 120))
    if "canopy" in out:
        (cx, cy), h = roof("canopy")
        m.ent("weapon_railgun", (cx, cy, h + 24))
        pad("canopy", 220)
    if "pavilion" in out:
        (cx, cy), h = roof("pavilion")
        ent("item_armor_combat", (cx, cy), 30)
        m.ent("ammo_slugs", (cx, cy, h + 24))
        pad("pavilion", 160)
    for key, item in (("taimaut", "weapon_plasmagun"), ("rostics", "item_armor_body"), ("elektr", "weapon_shotgun")):
        if key in out:
            (cx, cy), h = roof(key)
            ent(item, (cx, cy), 30)
            pad(key, 160)
            m.ent("item_health", (cx, cy, h + 24))
    ent("item_health_mega", (0, 0), 30)
    for deg in range(0, 360, 60):
        a = math.radians(deg + 30)
        ent("item_armor_shard", (500 * math.cos(a), 500 * math.sin(a)), 30)
    for deg, item in ((20, "weapon_lightning"), (200, "ammo_lightning"), (110, "ammo_cells"), (290, "ammo_shells"),
                      (65, "item_health_large"), (245, "item_health_large"), (155, "ammo_rockets"), (335, "ammo_bullets")):
        a = math.radians(deg)
        ent(item, (2550 * math.cos(a), 2550 * math.sin(a)))
    for deg in range(0, 360, 36):
        a = math.radians(deg + 10)
        r = 1200 if deg % 72 else 2900
        x, y, z = bld.free(r * math.cos(a), r * math.sin(a), 40)
        m.ent("info_player_deathmatch", (x, y, z), angle=int((deg + 190) % 360))
    return m
