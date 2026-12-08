#!/usr/bin/python3
"""Generates the .map sources of the project's original Quake III maps.

    /usr/bin/python3 -I maps/mapgen.py OUT_DIR

writes rq3dm1.map (gothic, "Ashen Cloister"), rq3dm2.map (tech base,
"Coolant Works") and rq3dm3.map ("Komsomolskaya Square", Nizhny Novgorod,
laid out from OpenStreetMap data). The layouts are original. The maps reference retail
shaders by name only; no game data is stored here. maps/build.sh compiles
them with q3map and bspc.

Brushes use the classic Quake III .map format: each face is three points
on its plane, ordered so that (p0 - p1) x (p2 - p1) is the outward normal
(q3map `PlaneFromPoints`), followed by the shader name without the
"textures/" prefix, the texture shift, rotation and scale, and the
content, surface and value flags.
"""

import math
import os
import sys

TEX_SCALE = 0.5


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def add(a, b):
    return (a[0] + b[0], a[1] + b[1], a[2] + b[2])


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def face(normal, point, tex):
    """A face line for the plane through `point` with outward `normal`
    (integer vectors keep the points exact)."""
    axis = (0, 0, 1) if abs(normal[2]) < max(abs(normal[0]), abs(normal[1])) else (1, 0, 0)
    u = cross(normal, axis)
    v = cross(normal, u)
    # (p0 - p1) x (p2 - p1) = u x v = normal * |u|^2
    p1 = point
    p0 = add(point, u)
    p2 = add(point, v)
    pts = " ".join("( %d %d %d )" % p for p in (p0, p1, p2))
    return "%s %s 0 0 0 %g %g 0 0 0" % (pts, tex, TEX_SCALE, TEX_SCALE)


class Brush:
    def __init__(self, faces, bounds=None):
        self.faces = faces
        self.bounds = bounds  # (mins, maxs) of a box brush

    def text(self):
        return "{\n" + "\n".join(self.faces) + "\n}\n"


def box(mins, maxs, tex, **sides):
    """An axis-aligned box. `sides` overrides the shader of single faces:
    top, bottom, north (+y), south (-y), east (+x), west (-x)."""
    x0, y0, z0 = mins
    x1, y1, z1 = maxs
    assert x0 < x1 and y0 < y1 and z0 < z1, (mins, maxs)
    t = lambda k: sides.get(k, tex)
    solid = tex not in ("common/trigger", "common/clip")
    return Brush(bounds=(mins, maxs) if solid else None, faces=[
        face((0, 0, 1), (x0, y0, z1), t("top")),
        face((0, 0, -1), (x0, y0, z0), t("bottom")),
        face((0, 1, 0), (x0, y1, z0), t("north")),
        face((0, -1, 0), (x0, y0, z0), t("south")),
        face((1, 0, 0), (x1, y0, z0), t("east")),
        face((-1, 0, 0), (x0, y0, z0), t("west")),
    ])


def ramp(x0, x1, ya, yb, za, zb, tex, top=None):
    """A wedge over x0..x1 whose top rises from (ya, za) to (yb, zb);
    ya may be greater than yb. The bottom is at za."""
    assert zb > za
    top = top or tex
    dy, dz = yb - ya, zb - za
    sign = 1 if dy > 0 else -1
    bounds = ((x0, min(ya, yb), za), (x1, max(ya, yb), zb)) if tex != "common/clip" else None
    return Brush(bounds=bounds, faces=[
        face((0, -dz * sign, abs(dy)) if sign > 0 else (0, dz, abs(dy)), (x0, ya, za), top),
        face((0, 0, -1), (x0, ya, za), tex),
        face((0, sign, 0), (x0, yb, za), tex),
        face((1, 0, 0), (x1, ya, za), tex),
        face((-1, 0, 0), (x0, ya, za), tex),
    ])


def ramp_x(y0, y1, xa, xb, za, zb, tex, top=None):
    """Like `ramp`, rising along x from (xa, za) to (xb, zb) over y0..y1."""
    assert zb > za
    top = top or tex
    dx, dz = xb - xa, zb - za
    sign = 1 if dx > 0 else -1
    return Brush([
        face((-dz, 0, abs(dx)) if sign > 0 else (dz, 0, abs(dx)), (xa, y0, za), top),
        face((0, 0, -1), (xa, y0, za), tex),
        face((sign, 0, 0), (xb, y0, za), tex),
        face((0, 1, 0), (xa, y1, za), tex),
        face((0, -1, 0), (xa, y0, za), tex),
    ])


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def face3(p0, p1, p2, inside, tex):
    """A face through three points, ordered so that `inside` (a point
    inside the brush) is behind the plane."""
    n = cross(sub(p0, p1), sub(p2, p1))
    if dot(n, sub(inside, p1)) > 0:
        p0, p2 = p2, p0
    pts = " ".join("( %d %d %d )" % tuple(int(round(c)) for c in p) for p in (p0, p1, p2))
    return "%s %s 0 0 0 %g %g 0 0 0" % (pts, tex, TEX_SCALE, TEX_SCALE)


def prism(poly, z0, z1, side, top=None, bottom=None):
    """A vertical prism over the convex 2D polygon `poly` (integer
    points, any winding) from z0 to z1."""
    poly = [(int(round(x)), int(round(y))) for x, y in poly]
    cx = sum(p[0] for p in poly) / len(poly)
    cy = sum(p[1] for p in poly) / len(poly)
    inside = (cx, cy, (z0 + z1) / 2)
    faces = [
        face3((poly[0][0], poly[0][1], z1), (poly[1][0], poly[1][1], z1), (poly[2][0], poly[2][1], z1), inside, top or side),
        face3((poly[0][0], poly[0][1], z0), (poly[1][0], poly[1][1], z0), (poly[2][0], poly[2][1], z0), inside, bottom or side),
    ]
    for (ax, ay), (bx, by) in zip(poly, poly[1:] + poly[:1]):
        if (ax, ay) != (bx, by):
            faces.append(face3((ax, ay, z0), (bx, by, z0), (ax, ay, z1), inside, side))
    xs = [p[0] for p in poly]
    ys = [p[1] for p in poly]
    return Brush(faces, bounds=((min(xs), min(ys), z0), (max(xs), max(ys), z1)))


def polar(r, deg):
    a = math.radians(deg)
    return (r * math.cos(a), r * math.sin(a))


def circle(cx, cy, r, n, start=0.0):
    return [(cx + p[0], cy + p[1]) for p in (polar(r, start + 360.0 * i / n) for i in range(n))]


def ring_segment(r0, r1, a0, a1):
    return [polar(r0, a0), polar(r1, a0), polar(r1, a1), polar(r0, a1)]


def strip(r0, r1, deg, width):
    """A straight strip along bearing `deg` from radius r0 to r1."""
    (ux, uy), (px, py) = polar(1, deg), polar(width / 2, deg + 90)
    return [(ux * r0 + px, uy * r0 + py), (ux * r1 + px, uy * r1 + py), (ux * r1 - px, uy * r1 - py), (ux * r0 - px, uy * r0 - py)]


def disc_x(x0, x1, cy, cz, r, n, tex):
    """A disc (n-gon prism) whose axis runs along x, from x0 to x1."""
    pts = [(cy + r * math.cos(2 * math.pi * i / n), cz + r * math.sin(2 * math.pi * i / n)) for i in range(n)]
    pts = [(int(round(y)), int(round(z))) for y, z in pts]
    inside = ((x0 + x1) / 2, cy, cz)
    faces = [
        face3((x1, pts[0][0], pts[0][1]), (x1, pts[1][0], pts[1][1]), (x1, pts[2][0], pts[2][1]), inside, tex),
        face3((x0, pts[0][0], pts[0][1]), (x0, pts[1][0], pts[1][1]), (x0, pts[2][0], pts[2][1]), inside, tex),
    ]
    for (ay, az), (by, bz) in zip(pts, pts[1:] + pts[:1]):
        faces.append(face3((x0, ay, az), (x0, by, bz), (x1, ay, az), inside, tex))
    return Brush(faces, bounds=((x0, cy - r, cz - r), (x1, cy + r, cz + r)))


class Map:
    def __init__(self, worldspawn):
        self.world = dict(worldspawn)
        self.brushes = []
        self.entities = []

    def add(self, *brushes):
        self.brushes.extend(brushes)

    def ent(self, classname, origin=None, brushes=(), **keys):
        e = {"classname": classname}
        if origin is not None:
            e["origin"] = "%d %d %d" % origin
        e.update({k: str(v) for k, v in keys.items()})
        self.entities.append((e, list(brushes)))

    def hull(self, mins, maxs, wall, floor, ceiling, t=32):
        """A sealed room: six slabs of thickness `t` around mins..maxs. Only
        the inner faces are visible; the rest are caulk."""
        x0, y0, z0 = mins
        x1, y1, z1 = maxs
        c = "common/caulk"
        self.add(
            box((x0 - t, y0 - t, z0 - t), (x1 + t, y1 + t, z0), c, top=floor),
            box((x0 - t, y0 - t, z1), (x1 + t, y1 + t, z1 + t), c, bottom=ceiling),
            box((x0 - t, y1, z0), (x1 + t, y1 + t, z1), c, south=wall),
            box((x0 - t, y0 - t, z0), (x1 + t, y0, z1), c, north=wall),
            box((x1, y0, z0), (x1 + t, y1, z1), c, west=wall),
            box((x0 - t, y0, z0), (x0, y1, z1), c, east=wall),
        )

    def stairs_y(self, x0, x1, y_start, z_start, steps, rise, run, tex, top=None):
        """Steps climbing along y (run > 0 north, run < 0 south) with a
        player clip ramp over them."""
        for i in range(steps):
            ya = y_start + i * run
            yb = ya + run
            lo, hi = min(ya, yb), max(ya, yb)
            far = y_start + steps * run
            # each step extends to the end so there are no gaps underneath
            self.add(box((x0, min(lo, far), z_start), (x1, max(hi, far), z_start + (i + 1) * rise), tex, top=top or tex))
        # the clip ramp passes through the step nosings
        self.add(ramp(x0, x1, y_start - run, y_start + (steps - 1) * run, z_start, z_start + steps * rise, "common/clip"))

    def jumppad(self, center, size, z, pad_tex, target, name):
        cx, cy = center
        h = size // 2
        self.add(box((cx - h, cy - h, z), (cx + h, cy + h, z + 8), pad_tex.split(";")[1] if ";" in pad_tex else "common/caulk", top=pad_tex.split(";")[0]))
        trig = box((cx - h + 8, cy - h + 8, z + 8), (cx + h - 8, cy + h - 8, z + 40), "common/trigger")
        self.ent("trigger_push", brushes=[trig], target=name)
        self.ent("target_position", target, targetname=name)

    def check(self):
        """Entities whose bounding box starts inside a box brush (players
        -15..15 x -24..32, items -15..15 around the origin)."""
        bad = []
        for e, _ in self.entities:
            cls = e["classname"]
            if "origin" not in e or not (cls.startswith(("item_", "weapon_", "ammo_", "info_player"))):
                continue
            o = [int(v) for v in e["origin"].split()]
            # one unit wider than the game's boxes: touching a wall counts
            lo, hi = ((-16, -16, -24), (16, 16, 32)) if cls.startswith("info_player") else ((-16, -16, -15), (16, 16, 15))
            for b in self.brushes:
                if b.bounds is None:
                    continue
                bmin, bmax = b.bounds
                if all(o[i] + lo[i] < bmax[i] and o[i] + hi[i] > bmin[i] for i in range(3)):
                    bad.append("%s at %s overlaps brush %s-%s" % (cls, e["origin"], bmin, bmax))
                    break
        return bad

    def text(self):
        out = ["// Generated by maps/mapgen.py. Original layout; shaders referenced by name.\n", "{\n"]
        out += ['"%s" "%s"\n' % kv for kv in self.world.items()]
        out += [b.text() for b in self.brushes]
        out.append("}\n")
        for e, brushes in self.entities:
            out.append("{\n")
            out += ['"%s" "%s"\n' % kv for kv in e.items()]
            out += [b.text() for b in brushes]
            out.append("}\n")
        return "".join(out)


def mirror4(points):
    """The points mirrored into all four quadrants (x, y), (-x, -y)..."""
    out = []
    for x, y in points:
        out += [(x, y), (-x, -y)]
    return out


# ---------------------------------------------------------------------------
# rq3dm1: Ashen Cloister (gothic)
#
# A square cloister open to a red sky. A balcony runs around all four walls
# on stone piers; two staircases and two jump pads lead up. A raised altar
# with the rocket launcher stands in the middle between four tall pillars,
# with low walls for cover in each quadrant.

def gothic():
    m = Map({"classname": "worldspawn", "message": "Ashen Cloister", "ambient": "8", "_color": "1 0.85 0.8", "gridsize": "64 64 128"})
    W = 768          # half size
    H = 640          # sky height
    BAL = 160        # balcony floor height
    BW = 192         # balcony width
    wall = "gothic_block/blocks18c"
    floor = "gothic_floor/largerblock3b"
    trim = "gothic_trim/baseboard09_c3"
    pillar = "gothic_block/blocks15"
    bal_floor = "gothic_floor/q1metal7_99"
    m.hull((-W, -W, 0), (W, W, H), wall, floor, "skies/tim_hell")

    # the balcony: a slab along each wall, with a trim edge
    inner = W - BW
    for (mins, maxs, edge) in [
        ((-W, inner, BAL - 16), (W, W, BAL), "south"),
        ((-W, -W, BAL - 16), (W, -inner, BAL), "north"),
        ((inner, -inner, BAL - 16), (W, inner, BAL), "west"),
        ((-W, -inner, BAL - 16), (-inner, inner, BAL), "east"),
    ]:
        m.add(box(mins, maxs, trim, top=bal_floor))
    # railing along the inner edge, open in front of stairs and pads
    rail = "gothic_trim/baseboard09_e"
    for x0, x1 in [(-inner, -96), (96, inner)]:
        m.add(box((x0, inner, BAL), (x1, inner + 8, BAL + 32), rail))
        m.add(box((x0, -inner - 8, BAL), (x1, -inner, BAL + 32), rail))
    for y0, y1 in [(-inner, -inner + 8), (64, inner)]:
        m.add(box((inner - 8, y0, BAL), (inner, y1, BAL + 32), rail))
    for y0, y1 in [(-inner, -64), (inner - 8, inner)]:
        m.add(box((-inner, y0, BAL), (-inner + 8, y1, BAL + 32), rail))

    # piers under the balcony edge
    for p in (-inner + 32, -192, 192, inner - 32):
        for x, y in [(p, inner), (p, -inner), (inner, p), (-inner, p)]:
            if (x, y) in [(inner, -192), (-inner, 192)]:
                continue  # the staircases stand there
            m.add(box((x - 24, y - 24, 0), (x + 24, y + 24, BAL - 16), pillar))

    # stairs: east side climbing north to the east balcony edge, west side
    # climbing south; 10 steps of 16 units
    m.stairs_y(inner - 128, inner - 8, -320, 0, 10, 16, 32, "gothic_block/blocks17", top="gothic_floor/blocks17floor2")
    m.stairs_y(-inner + 8, -inner + 128, 320, 0, 10, 16, -32, "gothic_block/blocks17", top="gothic_floor/blocks17floor2")

    # central altar and four pillars
    m.add(box((-128, -128, 0), (128, 128, 24), "gothic_block/blocks17", top="gothic_floor/pent_metalbridge06"))
    m.add(box((-160, -160, 0), (160, 160, 8), "gothic_block/blocks17", top="gothic_floor/largeblockfloor3"))
    for x, y in [(256, 256), (-256, 256), (256, -256), (-256, -256)]:
        m.add(box((x - 32, y - 32, 0), (x + 32, y + 32, 448), pillar))
        m.add(box((x - 40, y - 40, 448), (x + 40, y + 40, 480), trim))
        m.add(box((x - 40, y - 40, 0), (x + 40, y + 40, 16), trim))

    # low cover walls in each quadrant
    for x, y in [(420, 120), (-420, -120)]:
        m.add(box((x - 16, y - 96, 0), (x + 16, y + 96, 72), "gothic_block/blocks18b", top=trim))
    for x, y in [(120, -420), (-120, 420)]:
        m.add(box((x - 96, y - 16, 0), (x + 96, y + 16, 72), "gothic_block/blocks18b", top=trim))

    # jump pads to the north and south balconies
    m.jumppad((0, 360), 96, 0, "sfx/bouncepad01block18b;gothic_block/blocks18b", (0, inner + 112, BAL + 48), "pad_n")
    m.jumppad((0, -360), 96, 0, "sfx/bouncepad01block18b;gothic_block/blocks18b", (0, -inner - 112, BAL + 48), "pad_s")

    # lights: braziers under the balcony and over the altar
    for p in (-448, 0, 448):
        for x, y in [(p, W - 96), (p, -W + 96), (W - 96, p), (-W + 96, p)]:
            m.ent("light", (x, y, BAL - 40), light=260, _color="1 0.6 0.35")
            m.ent("light", (x, y, BAL + 96), light=200, _color="1 0.55 0.4")
    m.ent("light", (0, 0, 200), light=400, _color="1 0.4 0.3")
    for x, y in [(256, 256), (-256, 256), (256, -256), (-256, -256)]:
        m.ent("light", (x, y, 520), light=250, _color="1 0.5 0.3")
    for x, y in [(380, -200), (-380, 200), (200, 380), (-200, -380)]:
        m.ent("light", (x, y, 96), light=180, _color="0.9 0.6 0.5")

    # spawns
    for (x, y, z, a) in [
        (-470, -470, 24, 45), (470, 470, 24, 225), (470, -470, 24, 135), (-470, 470, 24, 315),
        (0, W - 96, BAL + 24, 270), (0, -W + 96, BAL + 24, 90), (W - 96, 400, BAL + 24, 180), (-W + 96, -400, BAL + 24, 0),
    ]:
        m.ent("info_player_deathmatch", (x, y, z), angle=a)

    # weapons, armour, health
    m.ent("weapon_rocketlauncher", (0, 0, 48))
    m.ent("ammo_rockets", (-200, 0, 24))
    m.ent("ammo_rockets", (200, 0, 24))
    m.ent("weapon_railgun", (0, W - 64, BAL + 24))
    m.ent("ammo_slugs", (-160, W - 64, BAL + 24))
    m.ent("weapon_shotgun", (0, -W + 64, BAL + 24))
    m.ent("ammo_shells", (160, -W + 64, BAL + 24))
    m.ent("weapon_lightning", (W - 96, -448, 24))
    m.ent("ammo_lightning", (W - 96, -560, 24))
    m.ent("weapon_plasmagun", (-W + 96, 448, 24))
    m.ent("ammo_cells", (-W + 96, 560, 24))
    m.ent("item_armor_body", (W - 96, W - 96, BAL + 24))
    m.ent("item_armor_combat", (-W + 96, -W + 96, BAL + 24))
    m.ent("item_health_mega", (-W + 96, W - 96, BAL + 24))
    for x, y in [(-380, 0), (380, 0), (0, 560), (0, -560)]:
        m.ent("item_health", (x, y, 24))
    for x, y in [(W - 96, -64), (-W + 96, 64), (W - 64, 300), (-W + 64, -300)]:
        m.ent("item_health_large" if abs(y) == 64 else "item_health", (x, y, BAL + 24))
    for x, y in [(340, 340), (-340, -340), (340, -340), (-340, 340)]:
        m.ent("item_armor_shard", (x, y, 24))
    return m


# ---------------------------------------------------------------------------
# rq3dm2: Coolant Works (tech base)
#
# An enclosed facility in three bays split by two bulkheads. Catwalks run
# along the north and south walls through all three bays; ramps in the side
# bays lead up. The central bay holds a raised reactor platform reached by
# jump pads, and a teleporter links the west bay floor to the east catwalk.

def tech():
    m = Map({"classname": "worldspawn", "message": "Coolant Works", "ambient": "6", "_color": "0.8 0.85 1", "gridsize": "64 64 128"})
    X, Y, H = 1024, 768, 384
    CAT = 144       # catwalk height
    CW = 160        # catwalk width
    wall = "base_wall/basewall01"
    floor = "base_floor/clang_floor"
    ceiling = "base_wall/atech1_a"
    metal = "base_trim/pewter"
    grate = "base_floor/diamond2c"
    m.hull((-X, -Y, 0), (X, Y, H), wall, floor, ceiling)

    # catwalks along the north and south walls
    for y0, y1 in [(Y - CW, Y), (-Y, -Y + CW)]:
        m.add(box((-X, y0, CAT - 16), (X, y1, CAT), metal, top=grate))
    # railings, open where the ramps arrive
    for x0, x1 in [(-X, -96), (96, X - 160)]:
        m.add(box((x0, Y - CW - 8, CAT), (x1, Y - CW, CAT + 32), "base_trim/border11"))
    for x0, x1 in [(-X + 160, -96), (96, X)]:
        m.add(box((x0, -Y + CW, CAT), (x1, -Y + CW + 8, CAT + 32), "base_trim/border11"))

    # two bulkheads at x = +-384 with a floor doorway, the catwalk
    # passages and a window
    BX = 384
    t = "base_wall/bluemetal2"
    for s in (-1, 1):
        x0, x1 = (BX - 16, BX + 16) if s > 0 else (-BX - 16, -BX + 16)
        def seg(y0, y1, z0, z1):
            m.add(box((x0, y0, z0), (x1, y1, z1), t))
        # below the catwalks the bulkhead is solid except for the doorway
        seg(-Y + CW, -96, 0, CAT + 128)
        seg(96, Y - CW, 0, CAT + 128)
        seg(-96, 96, 128, CAT + 128)
        # above the catwalk passages and doorway
        seg(-Y, Y, CAT + 128, H)
        # under the catwalks
        seg(-Y, -Y + CW, 0, CAT - 16)
        seg(Y - CW, Y, 0, CAT - 16)
        # door frame
        m.add(box((x0 - 8, -104, 0), (x1 + 8, -96, 128), "base_trim/border11"))
        m.add(box((x0 - 8, 96, 0), (x1 + 8, 104, 128), "base_trim/border11"))

    # side bay ramps up to the catwalks: west bay climbs south along the
    # west wall, east bay climbs north along the east wall
    m.add(ramp(-X, -X + 160, -160, -Y + CW, 0, CAT, metal, top=grate))
    m.add(ramp(X - 160, X, 160, Y - CW, 0, CAT, metal, top=grate))

    # central reactor platform with a coolant core above it
    m.add(box((-128, -128, 0), (128, 128, 96), "base_wall/atech1_b", top="base_floor/diamond2cspot"))
    m.add(box((-48, -48, 288), (48, 48, H), "base_light/geolight"))
    m.add(box((-136, -136, 96), (136, 136, 104), "base_trim/border11"))
    m.jumppad((0, 240), 96, 0, "sfx/launchpad_diamond;base_trim/pewter", (0, 72, 152), "pad_cn")
    m.jumppad((0, -240), 96, 0, "sfx/launchpad_diamond;base_trim/pewter", (0, -72, 152), "pad_cs")

    # crates in the side bays
    # a low and a high crate: the red armour sits on the high one, two
    # jumps up (a jump clears about 45 units)
    for x, y, h in [(-700, 220, 80), (-640, 330, 40), (700, -220, 80), (640, -330, 40), (-560, -560, 64), (560, 560, 64)]:
        m.add(box((x - 32, y - 32, 0), (x + 32, y + 32, h), "base_support/wplat1_1", top="base_support/metal1_1"))

    # support pillars in the central bay
    for x, y in [(240, 400), (-240, 400), (240, -400), (-240, -400)]:
        m.add(box((x - 24, y - 24, 0), (x + 24, y + 24, H), "base_support/support1_1"))

    # ceiling light panels, slightly recessed into the ceiling slab
    for x in (-768, -512, 0, 512, 768):
        for y in (-320, 0, 320):
            if x == 0 and y == 0:
                continue
            m.add(box((x - 32, y - 32, H - 8), (x + 32, y + 32, H), "base_light/proto_light_2k"))
    for x in (-896, -640, -256, 256, 640, 896):
        for y in (Y - 80, -Y + 80):
            m.add(box((x - 24, y - 24, H - 8), (x + 24, y + 24, H), "base_light/proto_light"))

    # teleporter: west bay corner pad to the east catwalk
    m.add(box((-X + 48, Y - CW - 176, 0), (-X + 144, Y - CW - 80, 8), metal, top="base_floor/diamond2cspot"))
    trig = box((-X + 56, Y - CW - 168, 8), (-X + 136, Y - CW - 88, 72), "common/trigger")
    m.ent("trigger_teleport", brushes=[trig], target="tele_e")
    m.ent("misc_teleporter_dest", (X - 240, -Y + 80, CAT + 24), targetname="tele_e", angle=180)
    m.ent("light", (-X + 96, Y - CW - 128, 64), light=200, _color="0.4 0.7 1")

    # extra fill light
    for x in (-700, 0, 700):
        for y in (-Y + 80, Y - 80):
            m.ent("light", (x, y, CAT - 40), light=180, _color="0.7 0.8 1")
    for x, y in [(0, 0)]:
        m.ent("light", (x, y, 200), light=300, _color="0.5 1 0.8")

    # spawns
    for (x, y, z, a) in [
        (-880, 0, 24, 0), (880, 0, 24, 180), (-520, -500, 24, 90), (520, 500, 24, 270),
        (0, Y - 80, CAT + 24, 270), (0, -Y + 80, CAT + 24, 90), (-600, Y - 80, CAT + 24, 0), (600, -Y + 80, CAT + 24, 180),
    ]:
        m.ent("info_player_deathmatch", (x, y, z), angle=a)

    # items
    m.ent("weapon_rocketlauncher", (0, 0, 120))
    m.ent("weapon_railgun", (0, Y - 80, CAT + 24))
    m.ent("ammo_slugs", (-200, Y - 80, CAT + 24))
    m.ent("weapon_shotgun", (0, -Y + 80, CAT + 24))
    m.ent("ammo_shells", (200, -Y + 80, CAT + 24))
    m.ent("weapon_lightning", (-700, -100, 24))
    m.ent("ammo_lightning", (-560, -100, 24))
    m.ent("weapon_plasmagun", (700, 100, 24))
    m.ent("ammo_cells", (560, 100, 24))
    m.ent("ammo_rockets", (-700, 600, 24))
    m.ent("ammo_rockets", (700, -600, 24))
    m.ent("item_armor_body", (-700, 220, 104))
    m.ent("item_armor_combat", (X - 80, Y - 80, CAT + 24))
    m.ent("item_health_mega", (-X + 80, -Y + 80, CAT + 24))
    for x, y in [(-520, 0), (520, 0), (-700, -560), (700, 560)]:
        m.ent("item_health", (x, y, 24))
    for x, y in [(-300, Y - 80), (300, -Y + 80)]:
        m.ent("item_health_large", (x, y, CAT + 24))
    for x, y in [(160, 160), (-160, -160), (160, -160), (-160, 160)]:
        m.ent("item_armor_shard", (x, y, 24))
    return m


# ---------------------------------------------------------------------------
# rq3dm3: Komsomolskaya Square (Nizhny Novgorod), from OpenStreetMap
#
# Layout from OSM data (c) OpenStreetMap contributors, ODbL: the round
# square, a ring road of ~108 m radius around a park, the streets leaving
# it, the pavilion and canopy in the north of the park, the "Wheelset"
# memorial, the one-storey buildings around the ring and the high-rises
# that frame the square. Plan positions are scaled 10 units per metre
# (about 3.2 times smaller than life) and the outer buildings are pulled
# in towards the ring; heights use game scale (a storey is 128 units).

STREETS = [0, 48, 105, 140, 225, 250]   # bearings of the streets, degrees


def near_street(deg, tol):
    return any(abs((deg - s + 180) % 360 - 180) < tol for s in STREETS)


def komsomolskaya():
    m = Map({"classname": "worldspawn", "message": "Komsomolskaya Square", "ambient": "12", "_color": "0.9 0.95 1", "gridsize": "128 128 256"})
    B = 1700            # half size of the playable square
    PARK = 980          # park kerb radius
    ROAD = 1170         # outer edge of the ring road
    G = 8               # height of the park, pavements and plazas
    grass = "rq3/grass"         # maps/scripts/rq3maps.shader
    paving = "gothic_wall/streetbricks10"
    kerb = "base_wall/concrete"
    asphalt = "rq3/asphalt"
    m.hull((-B - 64, -B - 64, 0), (B + 64, B + 64, 1600), "skies/pj_dm9sky", asphalt, "skies/pj_dm9sky")
    obstacles = []

    def solid(b):
        m.add(b)
        obstacles.append(b.bounds)
        return b

    # park: a raised lawn with a paved edge and a circular alley
    m.add(prism(circle(0, 0, PARK, 48), 0, G, kerb, top=grass))
    for i in range(48):
        a0, a1 = i * 7.5, (i + 1) * 7.5
        m.add(prism(ring_segment(PARK - 40, PARK, a0, a1), G, G + 2, kerb, top=paving))
        m.add(prism(ring_segment(500, 540, a0, a1), G, G + 2, kerb, top=paving))
    for deg in STREETS:
        m.add(prism(strip(540, PARK - 40, deg, 64), G, G + 2, kerb, top=paving))
    for deg in (70, 200, 320):
        m.add(prism(strip(200, 500, deg, 48), G, G + 2, kerb, top=paving))
    # flower mound in the centre
    for r, z in ((200, 24), (150, 40), (100, 56)):
        solid(prism(circle(0, 0, r, 16, 11.25), G, z, "organics/dirt", top=grass))

    # plazas and pavements outside the ring, cut by the streets
    for i in range(60):
        a0, a1 = i * 6, (i + 1) * 6
        if near_street((a0 + a1) / 2, 8):
            continue
        m.add(prism(ring_segment(ROAD, 2500, a0, a1), 0, G, kerb, top=paving))

    # boundary: a concrete fence inside the sky box
    for mins, maxs in [((-B, B - 16, 0), (B, B, 128)), ((-B, -B, 0), (B, -B + 16, 128)),
                       ((B - 16, -B, 0), (B, B, 128)), ((-B, -B, 0), (-B + 16, B, 128))]:
        m.add(box(mins, maxs, "base_wall/concrete_dark2"))

    def house(x0, y0, x1, y1, height, wall, doors, roof="base_floor/clang_floor", inner_floor="base_floor/tilefloor7"):
        """A one-storey building with door openings: `doors` maps a side
        (n, s, e, w) to the door centre along that side."""
        t, z0, z1 = 16, G, G + height
        dw, dh = 48, 112
        def wall_with_door(side, a0, a1, fixed0, fixed1, along_x):
            c = doors.get(side)
            spans = [(a0, a1)] if c is None else [(a0, c - dw), (c + dw, a1)]
            for s0, s1 in spans:
                mins, maxs = ((s0, fixed0, z0), (s1, fixed1, z1)) if along_x else ((fixed0, s0, z0), (fixed1, s1, z1))
                m.add(box(mins, maxs, wall))
            if c is not None:
                mins, maxs = ((c - dw, fixed0, z0 + dh), (c + dw, fixed1, z1)) if along_x else ((fixed0, c - dw, z0 + dh), (fixed1, c + dw, z1))
                m.add(box(mins, maxs, wall))
        wall_with_door("s", x0, x1, y0, y0 + t, True)
        wall_with_door("n", x0, x1, y1 - t, y1, True)
        wall_with_door("w", y0 + t, y1 - t, x0, x0 + t, False)
        wall_with_door("e", y0 + t, y1 - t, x1 - t, x1, False)
        m.add(box((x0, y0, z1), (x1, y1, z1 + 16), "base_trim/pewter", top=roof))
        m.add(box((x0 + t, y0 + t, z0), (x1 - t, y1 - t, z0 + 2), "base_trim/pewter", top=inner_floor))
        obstacles.append(((x0, y0, z0), (x1, y1, z1 + 16)))
        m.ent("light", ((x0 + x1) // 2, (y0 + y1) // 2, z1 - 24), light=220, _color="1 0.95 0.85")
        return z1 + 16

    def tower(x0, y0, x1, y1, height, side, top="base_floor/concrete"):
        solid(box((x0, y0, 0), (x1, y1, height), side, top=top))

    # the pavilion (Komsomolskaya Square 3A) with stairs to its roof and
    # the long canopy north of it
    roof = house(0, 620, 256, 780, 128, "base_wall/concrete", {"s": 128, "w": 700})
    m.stairs_y(264, 360, 484, G, 9, 16, 32, kerb, top=paving)
    obstacles.append(((264, 452, G), (360, 772, roof)))
    for x, y in [(48, 800), (208, 800), (48, 896), (208, 896)]:
        solid(box((x - 8, y - 8, G), (x + 8, y + 8, 176), "base_support/support1_1"))
    solid(box((32, 790, 176), (224, 910, 192), "base_trim/pewter", top="base_floor/diamond2c"))
    m.jumppad((-160, 860), 96, G, "sfx/launchpad_diamond;base_trim/pewter", (128, 850, 236), "pad_canopy")

    # the "Wheelset" memorial: a pedestal with rails and a wheel pair
    MX, MY = 414, 1274
    solid(box((MX - 114, MY - 44, G), (MX + 114, MY + 44, 56), "gothic_block/blocks15", top="base_wall/concrete"))
    for x in (MX - 72, MX + 72):
        m.add(box((x - 10, MY - 44, 56), (x + 10, MY + 44, 64), "base_trim/pewter"))
    for x in (MX - 82, MX + 70):
        m.add(disc_x(x, x + 12, MY, 136, 72, 12, "base_wall/metalblack03"))
    m.add(box((MX - 70, MY - 8, 128), (MX + 70, MY + 8, 144), "base_trim/pewter"))

    # one-storey buildings around the ring
    taimaut = house(-769, 1124, -545, 1348, 128, "gothic_wall/church_brick3", {"s": -657, "e": 1236})
    rostics = house(1094, 587, 1382, 843, 128, "base_wall/basewall04", {"w": 715, "s": 1238})
    house(1111, -749, 1303, -589, 128, "gothic_wall/church_brick3b", {"n": 1207, "w": -669})
    m.jumppad((-507, 954), 96, 0, "sfx/launchpad_diamond;base_trim/pewter", (-657, 1236, taimaut + 40), "pad_taimaut")
    m.jumppad((935, 540), 96, 0, "sfx/launchpad_diamond;base_trim/pewter", (1238, 715, rostics + 40), "pad_rostics")
    # Komsomolskaya 1B (two storeys), the hangar and the memorial plaque
    tower(-1564, -378, -1308, -26, 288, "base_wall/concrete", top="base_floor/clang_floor")
    tower(-1341, -726, -1021, -582, 160, "base_wall/metaltech12final")
    solid(box((-1311, 169, G), (-1263, 193, 120), "gothic_block/blocks15"))

    # high-rises framing the square
    tower(1250, -1700, 1700, -1250, 1400, "base_wall/atech1_a")     # Bugrov residential complex
    tower(1450, -1250, 1700, -950, 1400, "base_wall/atech1_a")
    tower(-1550, -1700, -650, -1450, 560, "base_wall/basewall04")   # KomsoMOLka mall
    tower(-1700, 1250, -1250, 1700, 960, "base_wall/concrete")      # Michurina St
    tower(600, 1450, 1300, 1700, 320, "base_wall/bluemetal2")       # Lenta store
    tower(-1700, -1000, -1580, -560, 640, "base_wall/concrete_dark2")  # Leader office
    tower(-1700, -540, -1590, 40, 400, "gothic_wall/church_brick3b")
    tower(-1700, 150, -1560, 1000, 480, "gothic_wall/church_brick3")
    for x in (-150, 20, 190):
        tower(x - 60, 1560, x + 60, 1700, 192, "gothic_wall/church_brick3")

    # stylised trees: a trunk and a two-tier crown
    def tree(x, y, z):
        b = ((x - 72, y - 72, z), (x + 72, y + 72, z + 224))
        if any(all(b[0][i] < o[1][i] and b[1][i] > o[0][i] for i in range(2)) for o in obstacles):
            return
        solid(box((x - 12, y - 12, z), (x + 12, y + 12, z + 112), "base_support/support1rust"))
        m.add(prism(circle(x, y, 72, 8, 22.5), z + 112, z + 176, "rq3/foliage"))
        m.add(prism(circle(x, y, 48, 8, 22.5), z + 176, z + 224, "rq3/foliage"))
    for deg in range(0, 360, 20):
        if not near_street(deg, 9) and not 40 <= deg <= 105:
            tree(*(int(c) for c in polar(760, deg)), G)
    for deg in (22, 112, 157, 247, 292):
        tree(*(int(c) for c in polar(380, deg)), G)
    for deg in range(10, 360, 30):
        if not near_street(deg, 14):
            tree(*(int(c) for c in polar(1290, deg)), G)

    # spawns
    for (x, y, z, a) in [
        (0, -700, 40, 90), (-700, 0, 40, 0), (700, 0, 40, 180), (-1080, 0, 24, 0), (0, -1080, 24, 90),
        (-700, 1300, 40, 270), (1150, -400, 32, 160), (900, 1350, 32, 240), (900, -1100, 32, 120), (-1250, 400, 32, 330),
    ]:
        m.ent("info_player_deathmatch", (x, y, z), angle=a)

    # weapons and items
    m.ent("weapon_rocketlauncher", (MX, 1180, 32))
    m.ent("ammo_rockets", (250, 1200, 32))
    m.ent("ammo_rockets", (-1096, -1096, 24))
    m.ent("weapon_railgun", (128, 850, 216))
    m.ent("ammo_slugs", (60, 650, roof + 24))
    m.ent("weapon_plasmagun", (-610, 1200, 40))
    m.ent("ammo_cells", (-720, 1290, 40))
    m.ent("item_armor_body", (1238, 715, 40))
    m.ent("item_health", (1150, 650, 40))
    m.ent("weapon_shotgun", (1207, -669, 40))
    m.ent("ammo_shells", (1240, -660, 40))
    m.ent("weapon_lightning", (-1250, -202, 32))
    m.ent("ammo_lightning", (-1250, -90, 32))
    m.ent("item_armor_combat", (128, 700, 40))
    m.ent("item_health_mega", (0, 0, 80))
    for deg in (0, 90, 180, 270):
        m.ent("item_health", tuple(int(c) for c in polar(520, deg + 45)) + (40,))
    for deg in range(0, 360, 60):
        m.ent("item_armor_shard", tuple(int(c) for c in polar(260, deg + 30)) + (40,))
    for deg, item in [(105, "item_health_large"), (225, "item_health_large"), (0, "ammo_bullets"), (250, "ammo_shells")]:
        m.ent(item, tuple(int(c) for c in polar(1500, deg)) + (24,))

    # interior and street lighting
    m.ent("light", (128, 850, 160), light=200, _color="1 1 0.9")
    m.ent("light", (MX, MY, 260), light=250, _color="1 0.9 0.7")
    return m


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "."
    os.makedirs(out, exist_ok=True)
    for name, build in [("rq3dm1", gothic), ("rq3dm2", tech), ("rq3dm3", komsomolskaya)]:
        m = build()
        bad = m.check()
        for line in bad:
            print("%s: %s" % (name, line), file=sys.stderr)
        if bad:
            sys.exit(1)
        with open(os.path.join(out, name + ".map"), "w") as f:
            f.write(m.text())
        print(os.path.join(out, name + ".map"))


if __name__ == "__main__":
    main()
