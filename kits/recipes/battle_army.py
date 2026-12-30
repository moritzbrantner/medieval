"""The soldiers of a mass battle (kits/battle-army.md): a dressed, detailed soldier becomes a few rings of vertices.

A game draws thousands of them, so a soldier is one low surface laid along the joints: a tube for the coat, the head,
each arm and each leg, its rings where the outline bends most. Every vertex of every level lies where a ray from the
tube's middle leaves the detailed soldier, and the atlas holds, for every direction and height of a tube, what that ray
met: colour, relief, roughness and metal. The levels therefore share one atlas.

``generate`` writes one GLB: ``lod0`` to ``lod2`` on one skeleton whose joints rest unturned in the shared humanoid
stance, facing +Z. TEXCOORD_0 is the atlas; TEXCOORD_1 lays a side's arms over the coat and the shield, and the atlas'
alpha says where they show.
"""

import json
import math
import struct

import bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

ATLAS = 1024
TAU = 2 * math.pi
#: Islands of the atlas, in pixels: left, top, width, height.
ISLANDS = {
    "coat": (0, 0, 704, 512), "head": (704, 0, 320, 512), "arm": (0, 512, 512, 224), "leg": (512, 512, 512, 224),
    "hand": (0, 736, 224, 144), "foot": (0, 880, 224, 144), "shield": (224, 736, 288, 288), "wood": (512, 736, 256, 144),
    "steel": (768, 736, 256, 144), "leather": (512, 880, 256, 144), "cloth": (768, 880, 256, 144),
}
#: Directions and rings of each part, by level.
LEVELS = [
    {"coat": (14, 10), "head": (12, 9), "arm": (7, 6), "leg": (7, 6), "hand": (6, 3), "foot": (6, 4), "haft": 6, "shield": (4, 6)},
    {"coat": (8, 6), "head": (7, 5), "arm": (4, 4), "leg": (4, 4), "hand": (4, 2), "foot": (4, 2), "haft": 3, "shield": (2, 3)},
    {"coat": (8, 4), "head": (5, 3), "arm": (3, 3), "leg": (3, 3), "hand": None, "foot": None, "haft": 3, "shield": (1, 2)},
]
JOINTS = ["root", "pelvis", "spine_01", "spine_02", "spine_03", "neck_01", "Head"]
PARENT = {"root": None, "pelvis": "root", "spine_01": "pelvis", "spine_02": "spine_01", "spine_03": "spine_02", "neck_01": "spine_03", "Head": "neck_01"}
for _s in "lr":
    for _joint, _parent in (("clavicle", "spine_03"), ("upperarm", "clavicle"), ("lowerarm", "upperarm"), ("hand", "lowerarm"),
                            ("thigh", "pelvis"), ("calf", "thigh"), ("foot", "calf"), ("ball", "foot")):
        JOINTS.append(f"{_joint}_{_s}")
        PARENT[f"{_joint}_{_s}"] = _parent if _parent in PARENT else f"{_parent}_{_s}"
KNOWN = {"levy": ("spear",), "spearman": ("spear", "shield"), "archer": ("bow",), "knight": ("lance", "shield")}


def ease(t):
    t = np.clip(t, 0, 1)
    return t * t * (3 - 2 * t)


def unit(v):
    return v / max(np.linalg.norm(v), 1e-12)


# ---------------------------------------------------------------- the detailed soldier

class Dressed:
    """The detailed soldier's triangles with all that a ray may ask of them."""

    def __init__(self, objects):
        at, normal, uv, color, look, base = [], [], [], [], [], 0
        self.looks = []
        for o in objects:
            mesh = o.data
            mesh.calc_loop_triangles()
            n = len(mesh.loop_triangles)
            loops = np.zeros(n * 3, np.int32)
            mesh.loop_triangles.foreach_get("loops", loops)
            index = np.zeros(len(mesh.loops), np.int32)
            mesh.loops.foreach_get("vertex_index", index)
            v = np.zeros(len(mesh.vertices) * 3, np.float32)
            mesh.vertices.foreach_get("co", v)
            v = (np.c_[v.reshape(-1, 3), np.ones(len(mesh.vertices))] @ np.array(o.matrix_world).T)[:, :3]
            ln = np.zeros(len(mesh.loops) * 3, np.float32)
            mesh.corner_normals.foreach_get("vector", ln)
            ln = ln.reshape(-1, 3) @ np.array(o.matrix_world.to_3x3()).T
            t = np.zeros(len(mesh.loops) * 2, np.float32)
            if mesh.uv_layers:
                mesh.uv_layers[0].data.foreach_get("uv", t)
            c = np.ones((len(mesh.loops), 4), np.float32)
            if mesh.color_attributes:
                layer = mesh.color_attributes[0]
                raw = np.zeros(len(layer.data) * 4, np.float32)
                layer.data.foreach_get("color", raw)
                raw = raw.reshape(-1, 4)
                c = raw[index] if layer.domain == "POINT" else raw
            turned = lambda a: np.c_[a[:, 0], a[:, 2], -a[:, 1]]
            at.append(turned(v[index[loops]]))
            normal.append(turned(ln[loops]))
            uv.append(t.reshape(-1, 2)[loops])
            color.append(c[loops, :3])
            look.append(np.full(n, len(self.looks)))
            self.looks.append(Look(mesh.materials[0]))
            base += n
        self.at, self.normal = (np.concatenate(x).reshape(-1, 3, 3) for x in (at, normal))
        self.uv, self.color = np.concatenate(uv).reshape(-1, 3, 2), np.concatenate(color).reshape(-1, 3, 3)
        self.look = np.concatenate(look)
        self.middle = self.at.mean(1)

    def part(self, keep):
        return Part(self, np.nonzero(keep)[0])


class Look:
    """A material's maps as arrays."""

    def __init__(self, material):
        self.name = material.name.split(".")[0]
        self.maps = {}
        shader = next(n for n in material.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
        for socket in ("Base Color", "Roughness"):
            links, seen = [link.from_node for link in shader.inputs[socket].links], set()
            while links:
                node = links.pop()
                if node in seen:
                    continue
                seen.add(node)
                if node.type == "TEX_IMAGE" and node.image:
                    w, h = node.image.size
                    pixels = np.zeros(w * h * 4, np.float32)
                    node.image.pixels.foreach_get(pixels)
                    self.maps[socket] = pixels.reshape(h, w, 4)[..., :3]
                    break
                links += [link.from_node for i in node.inputs for link in i.links]

    def sample(self, which, uv):
        image = self.maps.get(which)
        if image is None:
            return None
        h, w = image.shape[:2]
        x, y = (uv[:, 0] % 1) * w - 0.5, (uv[:, 1] % 1) * h - 0.5
        x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int)
        fx, fy = (x - x0)[:, None], (y - y0)[:, None]
        g = lambda i, j: image[(y0 + j) % h, (x0 + i) % w]
        return (g(0, 0) * (1 - fx) + g(1, 0) * fx) * (1 - fy) + (g(0, 1) * (1 - fx) + g(1, 1) * fx) * fy


class Part:
    """Some of the triangles, for rays that must not meet the others."""

    def __init__(self, whole, index):
        self.whole, self.index = whole, index
        corners = whole.at[index].reshape(-1, 3)
        self.tree = BVHTree.FromPolygons([Vector(p) for p in corners], [(i, i + 1, i + 2) for i in range(0, len(corners), 3)], epsilon=1e-5)

    def leave(self, origin, direction, most):
        """Where a ray last leaves the part within ``most`` metres: the distance and the triangle."""
        d, o, gone, best = Vector(direction), Vector(origin), 0.0, None
        for _ in range(40):
            hit, _, face, far = self.tree.ray_cast(o, d, most - gone)
            if hit is None:
                break
            gone += far
            best = (gone, face, hit)
            gone += 5e-4
            o = Vector(origin) + d * gone
        return best


# ---------------------------------------------------------------- tubes

class Tube:
    """A part of the body as directions about a middle line. ``line(s)`` gives the middle and the frame at ``s`` in
    0..1: two axes across the line. Radii come from rays and are kept for a grid of directions and heights."""

    AROUND, ALONG = 96, 96

    def __init__(self, part, line, most, least=0.012, smooth=1, bare=0.0):
        # Above ``bare`` other clothes hide the part: it is there what it is where it comes out.
        self.part, self.line, self.most, self.bare = part, line, most, bare
        self.radius = np.zeros((self.ALONG + 1, self.AROUND))
        for j in range(self.ALONG + 1):
            for i in range(self.AROUND):
                hit = self.ray(i / self.AROUND, j / self.ALONG)
                self.radius[j, i] = hit[0] if hit else np.nan
        # A gap in the clothes: the neighbours' radius.
        for j in range(self.ALONG + 1):
            row = self.radius[j]
            good = np.nonzero(~np.isnan(row))[0]
            if len(good):
                row[:] = np.interp(np.arange(self.AROUND), np.r_[good - self.AROUND, good, good + self.AROUND], np.tile(row[good], 3))
        rows = np.nonzero(~np.isnan(self.radius[:, 0]))[0]
        for i in range(self.AROUND):
            self.radius[:, i] = np.interp(np.arange(self.ALONG + 1), rows, self.radius[rows, i])
        self.radius = np.maximum(self.radius, least)
        for _ in range(smooth):
            self.radius = (self.radius * 2 + np.roll(self.radius, 1, 1) + np.roll(self.radius, -1, 1)) / 4

    def direction(self, u, s):
        middle, a, b = self.line(s)
        angle = u * TAU
        return middle, a * math.cos(angle) + b * math.sin(angle)

    def ray(self, u, s):
        s = max(s, self.bare)
        middle, d = self.direction(u, s)
        most = self.most(u, s) if callable(self.most) else self.most
        return self.part.leave(middle, d, most)

    def reach(self, u, s):
        y = min(max(s, 0), 1) * self.ALONG
        j = min(int(y), self.ALONG - 1)
        x = (u % 1) * self.AROUND
        i = int(x)
        at = lambda jj, ii: self.radius[jj, ii % self.AROUND]
        low = at(j, i) * (1 - (x - i)) + at(j, i + 1) * (x - i)
        high = at(j + 1, i) * (1 - (x - i)) + at(j + 1, i + 1) * (x - i)
        return low + (high - low) * (y - j)

    def point(self, u, s, out=0.0):
        middle, d = self.direction(u, s)
        return middle + d * (self.reach(u, s) + out)

    def stations(self, count, always=()):
        """The ``count`` heights that keep the outline best, the ends and ``always`` among them."""
        chosen = sorted({0, self.ALONG, *(round(s * self.ALONG) for s in always)})
        while len(chosen) < count:
            worst, where = -1, None
            for low, high in zip(chosen, chosen[1:]):
                if high - low < 4:
                    continue
                t = (np.arange(low + 2, high - 1) - low)[:, None] / (high - low)
                off = np.abs(self.radius[low + 2:high - 1] - (self.radius[low] * (1 - t) + self.radius[high] * t)).max(1)
                if len(off) and off.max() + (high - low) * 2e-4 > worst:
                    worst, where = off.max() + (high - low) * 2e-4, low + 2 + int(off.argmax())
            if where is None:
                break
            chosen = sorted({*chosen, where})
        return [c / self.ALONG for c in chosen]


class Mesh:
    def __init__(self):
        self.at, self.uv, self.arms, self.weights, self.faces, self.normals = [], [], [], [], [], []

    def vertex(self, at, uv, weights, arms=(0.5, 0.5), normal=None):
        self.at.append(np.asarray(at, float))
        self.uv.append(uv)
        self.arms.append(arms)
        self.weights.append(weights)
        self.normals.append(normal)
        return len(self.at) - 1

    def face(self, *ids, out=None):
        a, b, c = (self.at[i] for i in ids[:3])
        if out is not None and np.cross(b - a, c - a) @ out < 0:
            ids = ids[::-1]
        for k in range(1, len(ids) - 1):
            a, b, c = (self.at[i] for i in (ids[0], ids[k], ids[k + 1]))
            if np.linalg.norm(np.cross(b - a, c - a)) > 1e-8:
                self.faces.append((ids[0], ids[k], ids[k + 1]))


def island(name, u, v):
    """A place in an island, half a texel inside its border."""
    x, y, w, h = ISLANDS[name]
    return ((x + 0.5 + u * (w - 1)) / ATLAS, (y + 0.5 + v * (h - 1)) / ATLAS)


def lay(mesh, tube, name, around, stations, weights, mirror=False, arms=None, close=(False, False), out=0.0):
    """The tube's rings and what closes its ends."""
    flip = np.array([-1.0, 1, 1]) if mirror else np.ones(3)
    rings = []
    for s in stations:
        ring = []
        for i in range(around + 1):
            u = i / around
            at = tube.point(u, s, out)
            ring.append(mesh.vertex(at * flip, island(name, u, s), weights(s, at, u), arms(u, s, at) if arms else (0.5, 0.5)))
        rings.append(ring)
    middles = [tube.line(s)[0] * flip for s in stations]
    for (low, high), (m0, m1) in zip(zip(rings, rings[1:]), zip(middles, middles[1:])):
        for i in range(around):
            ids = (low[i], low[i + 1], high[i + 1], high[i])
            mesh.face(*ids, out=sum(mesh.at[k] for k in ids) / 4 - (m0 + m1) / 2)
    for end, ring, s, inward in ((close[0], rings[0], stations[0], middles[1] - middles[0]), (close[1], rings[-1], stations[-1], middles[-2] - middles[-1])):
        if not end:
            continue
        middle = sum(mesh.at[k] for k in ring[:-1]) / around + unit(inward) * -end
        tip = mesh.vertex(middle, island(name, 0.5, s), weights(s, middle * flip, 0.5))
        for i in range(around):
            mesh.face(ring[i], ring[i + 1], tip, out=-inward)
    return rings


# ---------------------------------------------------------------- the atlas

class Atlas:
    def __init__(self):
        self.color = np.zeros((ATLAS, ATLAS, 4), np.float32)
        self.color[..., :3] = 0.1
        self.normal = np.tile(np.array([0.5, 0.5, 1.0], np.float32), (ATLAS, ATLAS, 1))
        self.surface = np.tile(np.array([1.0, 0.85, 0.0], np.float32), (ATLAS, ATLAS, 1))
        self.noise = np.random.default_rng(1187)

    def bake(self, name, tube, dressed):
        """For every texel of the tube's island what its ray met."""
        x0, y0, w, h = ISLANDS[name]
        hits, faces, spots, frames = [], [], [], []
        for y in range(h):
            for x in range(w):
                u, s = x / (w - 1), y / (h - 1)
                hit = tube.ray(u, s)
                if hit is None:
                    continue
                hits.append((y0 + y, x0 + x))
                faces.append(tube.part.index[hit[1]])
                spots.append(hit[2])
                frames.append((u, s))
        if not hits:
            raise ValueError(f"the rays of {name} met nothing")
        hits, faces, spots = np.array(hits), np.array(faces), np.array(spots)
        a, b, c = (dressed.at[faces][:, k] for k in range(3))
        area = np.cross(b - a, c - a)
        whole = np.maximum((area * area).sum(1), 1e-18)
        share = np.stack([(np.cross(c - b, spots - b) * area).sum(1) / whole, (np.cross(a - c, spots - c) * area).sum(1) / whole], 1)
        share = np.clip(np.c_[share, 1 - share.sum(1)], 0, 1)
        share /= share.sum(1, keepdims=True)
        mix = lambda values: (values[faces] * share[..., None]).sum(1)
        uv, tint, normal = mix(dressed.uv), mix(dressed.color), mix(dressed.normal)
        normal /= np.maximum(np.linalg.norm(normal, axis=1, keepdims=True), 1e-9)
        color, surface = np.ones((len(hits), 4), np.float32), np.tile(np.array([1.0, 0.85, 0.0], np.float32), (len(hits), 1))
        for k, look in enumerate(dressed.looks):
            mine = dressed.look[faces] == k
            if not mine.any():
                continue
            texel = look.sample("Base Color", uv[mine])
            color[mine, :3] = (linear(texel) if texel is not None else 1.0) * tint[mine]
            if look.name == "livery":
                # The cloth's weave and folds; the game gives it its colour.
                color[mine, :3] = color[mine, :3].mean(1, keepdims=True) * 1.05
            else:
                color[mine, 3] = 0
            rough = look.sample("Roughness", uv[mine])
            if rough is not None:
                surface[mine] = np.c_[np.ones(mine.sum()), rough[:, 1], rough[:, 2]]
        self.color[hits[:, 0], hits[:, 1]] = color
        self.surface[hits[:, 0], hits[:, 1]] = surface
        # The detailed normal in the frame of the smooth tube: around, up the texture, outwards.
        step = 0.012
        local = np.zeros((len(hits), 3), np.float32)
        for k, (u, s) in enumerate(frames):
            along_u = tube.point(u + step, s) - tube.point(u - step, s)
            along_s = tube.point(u, min(s + step, 1)) - tube.point(u, max(s - step, 0))
            out = tube.direction(u, s)[1]
            n = np.cross(along_u, along_s)
            n = unit(n if n @ out > 0 else -n)
            t = unit(along_u - n * (along_u @ n))
            v = unit(along_s - n * (along_s @ n))
            local[k] = normal[k] @ t, -(normal[k] @ v), max(normal[k] @ n, 0.25)
        local /= np.linalg.norm(local, axis=1, keepdims=True)
        self.normal[hits[:, 0], hits[:, 1]] = local * 0.5 + 0.5
        # Texels whose ray met nothing: the last one beside them that did.
        met = np.zeros((h, w), bool)
        met[hits[:, 0] - y0, hits[:, 1] - x0] = True
        for y in range(h):
            row = np.nonzero(met[y])[0]
            if len(row) in (0, w):
                continue
            near = row[np.abs(np.arange(w)[:, None] - row[None]).argmin(1)]
            for image in (self.color, self.normal, self.surface):
                image[y0 + y, x0:x0 + w] = image[y0 + y, x0 + near]

    def grain(self, w, h, across, along, deep):
        """Streaks along u."""
        n = self.noise.random((max(2, round(h / across)), max(2, round(w / along))))
        y, x = np.linspace(0, n.shape[0] - 1.001, h), np.linspace(0, n.shape[1] - 1.001, w)
        i, j, fy, fx = y.astype(int), x.astype(int), (y % 1)[:, None], (x % 1)[None]
        low = n[i][:, j] * (1 - fx) + n[i][:, j + 1] * fx
        high = n[i + 1][:, j] * (1 - fx) + n[i + 1][:, j + 1] * fx
        return 1 - deep + 2 * deep * (low * (1 - fy) + high * fy)

    def swatch(self, name, color, rough, metal, across, along, deep):
        x, y, w, h = ISLANDS[name]
        self.color[y:y + h, x:x + w, :3] = np.array(color) * self.grain(w, h, across, along, deep)[..., None]
        self.color[y:y + h, x:x + w, 3] = 0
        self.surface[y:y + h, x:x + w] = (1, rough, metal)

    def shield(self):
        """Boards under linen, a leather rim, an iron boss with its rivets."""
        x, y, w, h = ISLANDS["shield"]
        v, u = np.mgrid[0:h, 0:w]
        u, v = (u + 0.5) / w - 0.5, (v + 0.5) / h
        half = np.array([kite_half(t) for t in v[:, 0]])[:, None] / 0.56
        cloth = 0.9 * self.grain(w, h, 5, 60, 0.05) * self.grain(w, h, 60, 40, 0.06)
        color, rough, metal, livery = np.repeat(cloth[..., None], 3, 2), np.full((h, w), 0.8), np.zeros((h, w)), np.ones((h, w))
        rim = (np.abs(u) > half - 0.035) | (v < 0.03) | (v > 0.965)
        color[rim], livery[rim] = np.array([0.12, 0.06, 0.03]), 0
        boss = np.hypot(u * 0.56, (v - 0.36) * 0.86)
        iron = boss < 0.055
        color[iron], livery[iron], rough[iron], metal[iron] = np.array([0.42, 0.41, 0.40]) , 0, 0.42, 1
        color[(boss > 0.052) & (boss < 0.06)] *= 0.4
        color *= (0.72 + 0.28 * ease((v - 0.02) / 0.2))[..., None]
        self.color[y:y + h, x:x + w] = np.dstack([color, livery])
        self.surface[y:y + h, x:x + w] = np.dstack([np.ones((h, w)), rough, metal])


def linear(c):
    return np.where(c <= 0.04045, c / 12.92, ((np.maximum(c, 0) + 0.055) / 1.055) ** 2.4)


def srgb(c):
    c = np.clip(c, 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055)


# ---------------------------------------------------------------- arms and shields

def haft(mesh, sides, low, high, radius, place, joint, name="wood", taper=1.0):
    """A shaft along the grip's +Y."""
    rings = []
    for v, (y, r) in enumerate(((low, radius), (high, radius * taper))):
        rings.append([mesh.vertex(place(np.array([math.cos(i / sides * TAU) * r, y, math.sin(i / sides * TAU) * r])),
                                  island(name, v, i / sides), {joint: 1.0}) for i in range(sides + 1)])
    middle = place(np.array([0, (low + high) / 2, 0]))
    for i in range(sides):
        ids = (rings[0][i], rings[0][i + 1], rings[1][i + 1], rings[1][i])
        mesh.face(*ids, out=sum(mesh.at[k] for k in ids) / 4 - middle)


def leaf(mesh, low, high, half, thick, place, joint, name="steel"):
    """A blade: a flat diamond, thickest in its middle line."""
    broad = low + (high - low) * 0.32
    tip, foot = np.array([0, high, 0]), np.array([0, low, 0])
    for z in (thick, -thick):
        ids = [mesh.vertex(place(np.array(p, float)), island(name, u, v), {joint: 1.0}) for p, u, v in
               ((foot, 0.02, 0.5), ((half, broad, 0), 0.4, 0.05), (tip, 0.98, 0.5), ((-half, broad, 0), 0.4, 0.95), ((0, broad, z), 0.4, 0.5))]
        out = place(np.array([0, broad, z * 9])) - place(np.array([0, broad, 0]))
        for a, b in ((0, 1), (1, 2), (2, 3), (3, 0)):
            mesh.face(ids[a], ids[b], ids[4], out=out)


def kite_half(t):
    """Half the shield's width at a share of its height from the top."""
    return max(0.275 * (1 - float(ease((t - 0.18) / 0.95)) ** 1.35) if t > 0.18 else 0.275 * (0.88 + 0.12 * float(ease(t / 0.18))), 0.012)


def shield(mesh, columns, rows, place, joint):
    """A kite shield about its grip: its face along +Z, its top along +Y."""
    height = 0.86
    ids = {}
    for face, lift in ((1, 0.0), (-1, -0.014)):
        for j in range(rows + 1):
            t = j / rows
            for i in range(-1, 2) if columns == 1 else range(-columns // 2, columns // 2 + 1):
                x = kite_half(t) * i / max(columns / 2, 1)
                at = np.array([x, 0.36 - height * t + (0.03 * (1 - (x / 0.275) ** 2) if j == 0 else 0), 0.075 - 1.45 * x * x + lift])
                uv = island("shield", x / 0.56 + 0.5, t) if face > 0 else island("leather", 0.1 + 0.8 * (x / 0.56 + 0.5), t)
                ids[face, j, i] = mesh.vertex(place(at), uv, {joint: 1.0}, (x / 0.56 + 0.5, t))
    span = range(-1, 1) if columns == 1 else range(-columns // 2, columns // 2)
    ahead = place(np.array([0, 0, 1.0])) - place(np.zeros(3))
    for face in (1, -1):
        for j in range(rows):
            for i in span:
                mesh.face(ids[face, j, i], ids[face, j, i + 1], ids[face, j + 1, i + 1], ids[face, j + 1, i], out=ahead * face)


def bow(mesh, sides, place, joint):
    """A longbow at rest, its belly towards -Z, with its string."""
    count = 6 if sides > 3 else 2
    for side in (1, -1):
        last = None
        for k in range(count + 1):
            t = k / count
            at, r = np.array([0, side * 0.9 * t, 0.05 - 0.24 * t * t]), 0.019 * (1 - 0.55 * t)
            ring = [mesh.vertex(place(at + np.array([math.cos(i / 3 * TAU) * r, 0, math.sin(i / 3 * TAU) * r])), island("wood", t, i / 3), {joint: 1.0}) for i in range(4)]
            if last:
                for i in range(3):
                    ids = (last[1][i], last[1][i + 1], ring[i + 1], ring[i])
                    mesh.face(*ids, out=sum(mesh.at[q] for q in ids) / 4 - place((at + last[0]) / 2))
            last = (at, ring)
    tip = np.array([0, 0.9, -0.19])
    for x in (0.003, -0.003):
        ids = [mesh.vertex(place(tip * (1, s, 1) + (dx, 0, 0)), island("cloth", 0.5, 0.5), {joint: 1.0}) for s, dx in ((1, x), (-1, x), (-1, -x), (1, -x))]
        mesh.face(*ids, out=place(np.array([0, 0, x])) - place(np.zeros(3)))


def pennon(mesh, high, place, joint, small):
    """A forked cloth below the lance's head, in the side's arms."""
    for z in (0.004, -0.004):
        spots = [(0.0, high, 0), (0.0, high - 0.34, 0), (0.62, high - 0.17 + 0.1, 1), (0.62, high - 0.17 - 0.1, 1)] if not small else [(0.0, high, 0), (0.0, high - 0.34, 0), (0.62, high - 0.17, 1)]
        ids = [mesh.vertex(place(np.array([x, y, z])), island("shield", 0.3 + 0.35 * u, 0.55 + 0.1 * (high - y)), {joint: 1.0}, (u, (high - y) / 0.34)) for x, y, u in spots]
        order = (0, 1, 3, 2) if not small else (0, 1, 2)
        mesh.face(*(ids[k] for k in order), out=place(np.array([0, 0, z])) - place(np.zeros(3)))


# ---------------------------------------------------------------- one soldier

def tubes(dressed, joints):
    """The soldier's parts on the detailed one."""
    j = {k: np.array(v) for k, v in joints.items()}
    x, y, z = dressed.middle.T
    livery = np.array([look.name for look in dressed.looks])[dressed.look]
    wrist, elbow, shoulder = j["hand_l"], j["lowerarm_l"], j["upperarm_l"]
    neck = j["neck_01"][1]
    on_arm = (np.abs(x) > 0.215) & (y > 1.18)
    # The coat's lowest edge: what hangs wide about the legs.
    hanging = (y < 0.9) & (np.hypot(x, z) > 0.17) & (y > 0.3)
    hem = float(np.quantile(y[hanging], 0.01)) if hanging.any() else 0.7
    coat = dressed.part(~on_arm & (y > hem - 0.05) & (y < neck + 0.06))
    top = neck + 0.03
    middle = lambda s: (np.array([0, hem + (top - hem) * (1 - s), -0.015]), np.array([0, 0, 1.0]), np.array([1.0, 0, 0]))
    # u goes from the back round the left side to the front.
    trunk = Tube(coat, lambda s: (middle(s)[0], -middle(s)[1], middle(s)[2]), lambda u, s: 0.42 if s > 0.42 else 0.25, 0.05)
    crown = float(dressed.at[..., 1].max())
    head_part = dressed.part((y > neck - 0.04) & (np.abs(x) < 0.22) & (np.abs(z) < 0.3))
    low = neck - 0.01
    head = Tube(head_part, lambda s: (np.array([0, crown - 0.004 - (crown - 0.004 - low) * s, j["Head"][2] + 0.012]), np.array([0, 0, -1.0]), np.array([1.0, 0, 0])),
                lambda u, s: 0.24 if s < 0.72 else 0.125, 0.02)
    arm_part = dressed.part((x > 0.12) & (y > 1.2))
    start = np.array([0.15, shoulder[1] - 0.012, shoulder[2]])

    def along_arm(s):
        bend = np.linalg.norm(elbow - start) / (np.linalg.norm(elbow - start) + np.linalg.norm(wrist - elbow))
        at = start + (elbow - start) * (s / bend) if s < bend else elbow + (wrist - elbow) * ((s - bend) / (1 - bend))
        return at, np.array([0, -1.0, 0]), np.array([0, 0, 1.0])

    arm = Tube(arm_part, along_arm, lambda u, s: 0.13, 0.03)
    tip = wrist + (wrist - elbow) * 0.42
    hand = Tube(dressed.part(x > wrist[0] - 0.03), lambda s: (wrist + (tip - wrist) * s, np.array([0, -1.0, 0]), np.array([0, 0, 1.0])), 0.075, 0.022)
    knee, ankle = j["calf_l"], j["foot_l"]
    high = hem + 0.1
    leg_part = dressed.part((x > 0.005) & (y < hem + 0.02) & (np.hypot(x - knee[0], z) < 0.17) & (livery != "livery") & (y > ankle[1] - 0.05))

    def down_leg(s):
        at = np.array([knee[0], high + (ankle[1] - high) * s, 0.0])
        share = float(ease((knee[1] - at[1]) / max(knee[1] - ankle[1], 1e-6)))
        at[2] = knee[2] + (ankle[2] - knee[2]) * share + 0.012 * (1 - share)
        return at, np.array([0, 0, -1.0]), np.array([1.0, 0, 0])

    # Under the coat a ray would meet its lining.
    leg = Tube(leg_part, down_leg, 0.12, 0.045, bare=(high - hem + 0.13) / (high - ankle[1]))
    toe = float(dressed.at[(x > 0) & (y < 0.06)][..., 2].max()) - 0.004
    heel = float(dressed.at[(x > 0) & (y < 0.06)][..., 2].min()) + 0.004
    foot = Tube(dressed.part((x > 0) & (y < ankle[1] + 0.06)), lambda s: (np.array([ankle[0] + 0.012 * s, 0.045 - 0.012 * s, heel + (toe - heel) * s]), np.array([0, 1.0, 0]), np.array([1.0, 0, 0])), 0.085, 0.02)
    return {"coat": trunk, "head": head, "arm": arm, "hand": hand, "leg": leg, "foot": foot}, {"hem": hem, "top": top, "neck": neck, "high": high, "crown": crown}


def soldier(parts, size, joints, level, worn, grips):
    counts, mesh = LEVELS[level], Mesh()
    j = {k: np.array(v) for k, v in joints.items()}
    hem, top = size["hem"], size["top"]
    pelvis = j["pelvis"][1]

    def spread(pairs):
        pairs = {k: float(v) for k, v in pairs.items() if v > 1e-3}
        whole = sum(pairs.values())
        return {k: v / whole for k, v in pairs.items()}

    def coat_weights(s, at, u):
        y = at[1]
        if y < pelvis - 0.02:
            # Cloth over the thighs goes with them, more the lower it hangs.
            loose = float(ease((pelvis - y) / max(pelvis - hem, 0.2))) * 0.72
            left = float(ease(at[0] / 0.24 + 0.5))
            return spread({"pelvis": 1 - loose, "thigh_l": loose * left, "thigh_r": loose * (1 - left)})
        chain = ["pelvis", "spine_01", "spine_02", "spine_03", "neck_01"]
        heights = [j[k][1] for k in chain]
        heights[3] = min(heights[3], heights[4] - 0.12)
        k = max(0, min(len(chain) - 2, int(np.searchsorted(heights, y)) - 1))
        t = float(ease((y - heights[k]) / max(heights[k + 1] - heights[k], 1e-3)))
        return spread({chain[k]: 1 - t, chain[k + 1]: t})

    def arms_on_coat(u, s, at):
        # The front carries them, and the back again.
        across = 0.5 + 0.5 * math.sin((u - 0.5) * TAU) * (1 if 0.25 <= u <= 0.75 else -1)
        return across, float(np.clip(1 - (at[1] - hem) / (top - 0.1 - hem), 0, 1))

    def head_weights(s, at, u):
        t = float(ease((at[1] - j["neck_01"][1]) / 0.09))
        return spread({"neck_01": 1 - t, "Head": t})

    def arm_weights(side):
        def of(s, at, u):
            x = abs(at[0])
            shoulder = float(ease((x - 0.13) / 0.11))
            bend = float(ease((x - j["lowerarm_l"][0]) / 0.09 + 0.5))
            end = float(ease((x - j["hand_l"][0]) / 0.05 + 0.35))
            return spread({f"clavicle_{side}": (1 - shoulder) * 0.5, "spine_03": (1 - shoulder) * 0.5, f"upperarm_{side}": shoulder * (1 - bend),
                           f"lowerarm_{side}": shoulder * bend * (1 - end), f"hand_{side}": shoulder * bend * end})
        return of

    def leg_weights(side):
        def of(s, at, u):
            bend = float(ease((j["calf_l"][1] - at[1]) / 0.12 + 0.5))
            end = float(ease((j["foot_l"][1] - at[1]) / 0.06 + 0.4))
            return spread({f"thigh_{side}": 1 - bend, f"calf_{side}": bend * (1 - end), f"foot_{side}": bend * end})
        return of

    def foot_weights(side):
        def of(s, at, u):
            t = float(ease((at[2] - j["ball_l"][2]) / 0.05 + 0.5))
            return spread({f"foot_{side}": 1 - t, f"ball_{side}": t})
        return of

    coat, head, arm, leg = (parts[k] for k in ("coat", "head", "arm", "leg"))
    around, rings = counts["coat"]
    lay(mesh, coat, "coat", around, coat.stations(rings), coat_weights, arms=arms_on_coat, close=(0.02, -0.12))
    around, rings = counts["head"]
    lay(mesh, head, "head", around, head.stations(rings), head_weights, close=(0.012, False))
    knee = (size["high"] - j["calf_l"][1]) / (size["high"] - j["foot_l"][1])
    elbow = 0.0
    for k in range(101):
        if arm.line(k / 100)[0][0] < j["lowerarm_l"][0]:
            elbow = k / 100
    bent = lambda s, wide: (s,) if level else (max(s - wide, 0.05), s, min(s + wide, 0.95))
    for side, mirror in (("l", False), ("r", True)):
        around, rings = counts["arm"]
        stations = arm.stations(rings, bent(elbow, 0.12))
        if counts["hand"]:
            lay(mesh, arm, "arm", around, stations, arm_weights(side), mirror)
            around, rings = counts["hand"]
            lay(mesh, parts["hand"], "hand", around, parts["hand"].stations(rings), lambda s, at, u: {f"hand_{side}": 1.0}, mirror, close=(False, 0.012))
        else:
            lay(mesh, arm, "arm", around, stations, arm_weights(side), mirror, close=(0.06, 0.12))
        around, rings = counts["leg"]
        stations = leg.stations(rings, bent(knee, 0.1))
        lay(mesh, leg, "leg", around, stations, leg_weights(side), mirror)
        if counts["foot"]:
            around, rings = counts["foot"]
            lay(mesh, parts["foot"], "foot", around, parts["foot"].stations(rings, (0.62,) if rings > 2 else ()), foot_weights(side), mirror, close=(0.01, 0.012))
        else:
            # A wedge for the foot.
            flip = -1 if mirror else 1
            sole = [mesh.vertex((flip * (j["foot_l"][0] + dx), dy, dz), island("foot", 0.3 + dx * 3, 0.5 + dz * 2), {f"foot_{side}": 1.0}) for dx, dy, dz in
                    ((-0.045, 0.0, j["foot_l"][2] - 0.03), (0.045, 0.0, j["foot_l"][2] - 0.03), (0.0, 0.0, j["ball_l"][2] + 0.08), (0.0, 0.1, j["foot_l"][2] + 0.02))]
            core = sum(mesh.at[k] for k in sole) / 4
            for ids in ((0, 1, 3), (1, 2, 3), (2, 0, 3)):
                mesh.face(*(sole[k] for k in ids), out=sum(mesh.at[sole[k]] for k in ids) / 3 - core)
    for thing in worn:
        joint, turn, at = grips[thing]["joint"], np.array(grips[thing]["turn"]), np.array(grips[thing]["at"])
        place = lambda p, turn=turn, at=at: turn @ np.asarray(p, float) + at
        sides = counts["haft"]
        if thing == "spear":
            haft(mesh, sides, -0.95, 1.12, 0.019, place, joint, taper=0.8)
            leaf(mesh, 1.06, 1.36, 0.036, 0.012, place, joint)
        elif thing == "lance":
            haft(mesh, sides, -0.75, 2.1, 0.024, place, joint, taper=0.62)
            leaf(mesh, 2.06, 2.34, 0.032, 0.012, place, joint)
            pennon(mesh, 2.04, place, joint, level > 1)
        elif thing == "bow":
            bow(mesh, sides, place, joint)
        elif thing == "shield":
            shield(mesh, *counts["shield"], place, joint)
    return mesh


# ---------------------------------------------------------------- the file

def smooth_normals(mesh):
    """Area-weighted over the vertices that lie in one place and lean the same way."""
    at, faces = np.array(mesh.at), np.array(mesh.faces)
    face = np.cross(at[faces[:, 1]] - at[faces[:, 0]], at[faces[:, 2]] - at[faces[:, 0]])
    keys, spots = {}, np.zeros(len(at), int)
    for i, p in enumerate(np.round(at, 4)):
        spots[i] = keys.setdefault(tuple(p), len(keys))
    lean = face / np.maximum(np.linalg.norm(face, axis=1, keepdims=True), 1e-12)
    around = [[] for _ in keys]
    for f, ids in enumerate(faces):
        for i in ids:
            around[spots[i]].append(f)
    own = np.zeros_like(at)
    for f, ids in enumerate(faces):
        own[ids] += face[f]
    out = np.zeros_like(at)
    for i in range(len(at)):
        mine = unit(own[i])
        for f in around[spots[i]]:
            if lean[f] @ mine > 0.2:
                out[i] += face[f]
    size = np.linalg.norm(out, axis=1, keepdims=True)
    # A vertex no face kept.
    return np.where(size > 1e-12, out / np.maximum(size, 1e-12), [0.0, 1.0, 0.0])


class Glb:
    def __init__(self):
        self.bytes, self.views, self.accessors = bytearray(), [], []

    def view(self, raw, target=None):
        while len(self.bytes) % 4:
            self.bytes.append(0)
        self.views.append({"buffer": 0, "byteOffset": len(self.bytes), "byteLength": len(raw), **({"target": target} if target else {})})
        self.bytes += raw
        return len(self.views) - 1

    def add(self, a, kind, component, target=34962, normalized=False, bounds=False):
        x = {"bufferView": self.view(a.tobytes(), target), "componentType": component, "count": a.size if kind == "SCALAR" else len(a), "type": kind}
        if normalized:
            x["normalized"] = True
        if bounds:
            x["min"], x["max"] = ([float(v) for v in f(0)] for f in (a.min, a.max))
        self.accessors.append(x)
        return len(self.accessors) - 1


def png(pixels, data):
    """An array of 0..1 as PNG bytes, by Blender's own writer."""
    import os
    import tempfile
    h, w, channels = pixels.shape
    image = bpy.data.images.new("atlas", w, h, alpha=channels == 4, float_buffer=False)
    image.colorspace_settings.name = "Non-Color"
    image.alpha_mode = "CHANNEL_PACKED"
    full = np.ones((h, w, 4), np.float32)
    full[..., :channels] = pixels if data else np.dstack([srgb(pixels[..., :3]), pixels[..., 3:]])
    image.pixels.foreach_set(full[::-1].ravel())
    with tempfile.TemporaryDirectory() as folder:
        image.file_format = "PNG"
        image.filepath_raw = os.path.join(folder, "atlas.png")
        image.save()
        with open(image.filepath_raw, "rb") as f:
            out = f.read()
    bpy.data.images.remove(image)
    return out


def write(path, name, meshes, joints, atlas):
    g = Glb()
    index = {n: k for k, n in enumerate(JOINTS)}
    rest = np.array([[0.0, 0, 0] if n == "root" else joints[n] for n in JOINTS])
    nodes = [{"name": n, "translation": [float(v) for v in rest[k] - (rest[index[PARENT[n]]] if PARENT[n] else 0)]} for k, n in enumerate(JOINTS)]
    for k, n in enumerate(JOINTS):
        if PARENT[n]:
            nodes[index[PARENT[n]]].setdefault("children", []).append(k)
    out, roots = [], [0]
    for level, mesh in enumerate(meshes):
        at, faces = np.array(mesh.at, "<f4"), np.array(mesh.faces)
        joint, weight = np.zeros((len(at), 4), "<u1"), np.zeros((len(at), 4), int)
        for i, pairs in enumerate(mesh.weights):
            pairs = sorted(pairs.items(), key=lambda p: -p[1])[:4]
            whole = sum(w for _, w in pairs)
            for k, (n, w) in enumerate(pairs):
                joint[i, k], weight[i, k] = index[n], round(w / whole * 255)
            weight[i, 0] += 255 - weight[i].sum()
        joint[weight == 0] = 0
        out.append({"name": f"lod{level}", "primitives": [{"attributes": {
            "POSITION": g.add(at, "VEC3", 5126, bounds=True), "NORMAL": g.add(smooth_normals(mesh).astype("<f4"), "VEC3", 5126), "TEXCOORD_0": g.add(np.array(mesh.uv, "<f4"), "VEC2", 5126),
            "TEXCOORD_1": g.add(np.array(mesh.arms, "<f4"), "VEC2", 5126), "JOINTS_0": g.add(joint, "VEC4", 5121), "WEIGHTS_0": g.add(weight.astype("<u1"), "VEC4", 5121, normalized=True)},
            "indices": g.add(faces.astype("<u2").ravel(), "SCALAR", 5123, 34963), "material": 0}]})
        nodes.append({"name": f"lod{level}", "mesh": level, "skin": 0})
        roots.append(len(nodes) - 1)
    inverse = np.tile(np.eye(4), (len(JOINTS), 1, 1))
    inverse[:, 3, :3] = -rest
    bind = g.add(inverse.reshape(-1, 16).astype("<f4"), "MAT4", 5126, None)
    images = [{"name": f"{name}-{what}", "mimeType": "image/png", "bufferView": g.view(png(pixels, data))} for what, pixels, data in
              (("color", atlas.color, False), ("normal", atlas.normal, True), ("surface", atlas.surface, True))]
    document = {
        "asset": {"version": "2.0", "generator": "asset-tooling battle_army.py"}, "scene": 0, "scenes": [{"nodes": roots}], "nodes": nodes, "meshes": out,
        "skins": [{"joints": list(range(len(JOINTS))), "inverseBindMatrices": bind, "skeleton": 0}],
        "materials": [{"name": f"battle-army-{name}", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2}},
                       "normalTexture": {"index": 1}, "occlusionTexture": {"index": 2}}],
        "textures": [{"source": k, "sampler": 0} for k in range(3)], "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071}],
        "images": images, "accessors": g.accessors, "bufferViews": g.views, "buffers": [{"byteLength": len(g.bytes)}],
    }
    text = json.dumps(document, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    data = bytes(g.bytes) + b"\0" * (-len(g.bytes) % 4)
    with open(path, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, 28 + len(text) + len(data)))
        f.write(struct.pack("<II", len(text), 0x4E4F534A) + text + struct.pack("<II", len(data), 0x004E4942) + data)


def generate(output_path, arguments, inputs):
    if not isinstance(arguments, dict) or arguments.get("schemaVersion") != 1 or set(arguments) != {"schemaVersion", "figure", "grips"} or arguments["figure"] not in KNOWN:
        raise ValueError("battle army arguments must be exactly {schemaVersion: 1, figure, grips}")
    name, grips = arguments["figure"], arguments["grips"]
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=inputs["dressed"])
    objects = [o for o in bpy.context.scene.objects if o.type == "MESH" and o.name.split(".")[0] == name]
    if not objects:
        raise ValueError(f"the dressed soldiers have no {name}")
    joints = json.loads(objects[0]["joints"])
    dressed = Dressed(objects)
    parts, size = tubes(dressed, joints)
    atlas = Atlas()
    for part, tube in parts.items():
        atlas.bake(part, tube, dressed)
    atlas.swatch("wood", (0.30, 0.185, 0.09), 0.75, 0, 5, 90, 0.35)
    atlas.swatch("steel", (0.52, 0.52, 0.53), 0.38, 1, 4, 30, 0.12)
    atlas.swatch("leather", (0.13, 0.07, 0.035), 0.7, 0, 14, 20, 0.25)
    atlas.swatch("cloth", (0.62, 0.56, 0.44), 0.9, 0, 3, 5, 0.1)
    atlas.shield()
    meshes = [soldier(parts, size, joints, level, KNOWN[name], grips) for level in range(len(LEVELS))]
    write(output_path, name, meshes, joints, atlas)
    return {"recipe": "battle-army-v1", "unit": "meter", "axes": "right-handed-y-up", "facing": "+Z", "figure": name, "joints": joints,
            "triangles": [len(m.faces) for m in meshes], "size": {k: round(v, 4) for k, v in size.items()}}
