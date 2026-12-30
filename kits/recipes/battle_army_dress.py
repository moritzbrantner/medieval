"""Dresses the soldiers of the battle army (kits/battle-army.md) and writes them as one GLB, `kits/sources/dressed.glb`:

    <blender> -b --python kits/recipes/battle_army_dress.py -- <crusader>/art/figures kits/sources/stance.json OUT.glb

The body, the garments and how they have fallen are Crusader's (art/figures: a MakeHuman body, first-party clothes). Every soldier
stands in the stance of the shared humanoid skeleton (stance.json: its joints' places at rest) and looks along +Z. The kit's own
build only reads the result."""

import json
import os
import sys

argv = sys.argv[sys.argv.index("--") + 1:]
FIGURES, REST, OUT = argv[0], json.load(open(argv[1])), argv[2]
sys.path.insert(0, FIGURES)

import bpy
import numpy as np

import dress as d  # noqa: E402
from body import man  # noqa: E402
from dress import BROWN, DARK_BROWN, TAN, Tailor
from kit import decimate, occlusion, srgb, to_object
from outfits import BUFF, THIGH, UNDYED, coat, spurs, armed
from textures import TILES


def hide(worn):
    """Leaves out what later layers cover on the trunk, arms and head: it would only poke through."""
    out = []
    for i, p in enumerate(worn):
        covers = [q for q in worn[i + 1:] if len(q.f) > 350 and q.mat != "void"]
        if covers and p.mat not in ("steel", "eye", "void"):
            p = Tailor.strip(None, p, *covers, low=1.0)
        if p.f:
            out.append(p)
    return out


ART = os.path.join(FIGURES, "../../crates/crusader-client/assets/figures")
#: What bears a side's colours: white here, tinted by the game.
LIVERY = np.array([0.93, 0.93, 0.93])


def liveried(pieces, room=0.0):
    for p in pieces:
        if room:
            p.inflate(room)
        p.mat, p.color = "livery", np.tile(LIVERY, (len(p.v), 1))
    return pieces


def levy(b):
    """A farmer with a spear: wool, bare hands, a hood in his lord's colour."""
    t = Tailor(b)
    out = [t.legs("cloth", 0.008, srgb(0x7A6A50), smooth=3, high=THIGH), t.boots(0.22, BROWN)]
    out += coat(t, "crossbowman", 0.63, 0.12, 0.012, seed=2, split=(0,), mat="quilt", color=UNDYED, livery=False, sleeve=1.93, rows=14, n=80,
                over=0.012, cloth="quilt", cuff=0.02)
    for p in out[2:4]:
        p.mat, p.color = "cloth", np.tile(srgb(0x9A8258), (len(p.v), 1))
    out += t.belt(1.03, color=BROWN)
    out += [t.hands("skin")]
    out += liveried([t.mantle("cloth", (1, 1, 1), cloth="wool")] + t.hood(0.013, low=-57, face=(52, 1.52, 1.705), mat="cloth", smooth=5)[:1])
    out += t.face(1.47) + [t.beard(srgb(0x4A3420), 0.012)]
    return out


def spearman(b):
    """Mail under a quilted coat's skirts, a tabard in the side's colour, a kettle hat."""
    t = Tailor(b)
    sleeves = t.cut(lambda c, arm: arm > 0.35 and t.along_arm(c)[0] < 1.95, 0.011, 4, "quilt", srgb(0x8A7A5C))
    out = [sleeves, t.legs("cloth", 0.008, BUFF * 0.8, smooth=3, high=THIGH), t.boots(0.3, BROWN)]
    skirt = dict(split=(0, 180), rows=14, n=72)
    quilt = t.skirt(1.03, 0.55, 0.02, 0.1, 0.01, seed=4, mat="quilt", color=srgb(0x8A7A5C), fall="sergeant.quilt", over=0.008, cloth="quilt", **skirt)
    out += [t.beneath(quilt, 0.62, 0.02, slits=(0, 180))]
    mail = t.garment("sergeant.mail", "mail", ease_=0.036, sleeve=0.92, low=0.99, over=0.012, cloth="mail")
    t.wear(mail)
    hauberk = t.skirt(1.045, 0.62, 0.028, 0.1, 0.012, seed=2, mat="mail", fall="sergeant.hauberk", over=0.016, cloth="mail", **skirt)
    out += [mail, t.beneath(hauberk, 0.7, 0.02, slits=(90, 270))]
    out += liveried(coat(t, "sergeant", 0.7, 0.12, 0.01, room=0.055, sleeve=0.05, seed=6, split=(90, 270), n=80, rows=14, over=0.024), 0.014)
    out += t.belt(1.035, color=BROWN)
    out += [t.hands("leather", BROWN, 0.003), t.mantle(over=0.042, name="mantle.wide")] + t.hood(0.01, low=-57, face=(50, 1.528, 1.705), mat="mail")
    out += t.face(1.49) + [t.beard(srgb(0x6A4526), 0.012)]
    out += t.rigid(*d.kettle_hat(srgb(0xC4C3BF)))
    return out


def archer(b):
    """A padded jack in the side's colour, an iron cap over a linen coif, a quiver."""
    t = Tailor(b)
    out = [t.legs("cloth", 0.008, srgb(0x5E5A40), smooth=3, high=THIGH), t.boots(0.26, DARK_BROWN)]
    jack = coat(t, "crossbowman", 0.63, 0.12, 0.012, seed=2, split=(0,), mat="quilt", color=UNDYED, livery=False, sleeve=1.93, rows=14, n=80,
                over=0.012, cloth="quilt", cuff=0.02)
    # The body of the jack is livery, its sleeves are linen.
    top = jack[0]
    arms = top.where(lambda c: abs(c[0]) > 0.235)
    out += [arms] + liveried([top.where(lambda c: abs(c[0]) <= 0.235), jack[1]])
    out += t.belt(1.03, color=BROWN)
    bracer = t.cut(lambda c, arm: arm > 0.4 and c[0] < 0 and 1.25 < t.along_arm(c)[0] < 1.86, 0.026, 4, "leather", BROWN)
    out += [bracer, t.hands("skin")]
    out += [t.hood(0.01, low=-50, face=(56, 1.5, 1.70), mat="cloth", color=UNDYED * 0.95, smooth=5)[0]]
    out += t.face(1.47) + [t.beard(srgb(0x3B2A1C), 0.006)]
    out += t.rigid(*d.nasal_helm(color=srgb(0xA9A7A2), trim=srgb(0x8C8A84)))
    out += d.quiver(t, color=TAN * 0.8)
    return out


def knight(b):
    """Mail from head to foot under a surcoat, and a great helm."""
    t = Tailor(b)
    out = armed(t)
    out += liveried(coat(t, "knight", 0.4, 0.2, seed=3))
    out += t.belt(1.035) + t.scabbard(0.8) + spurs(t)
    out += [t.mantle()] + t.hood(0.011, low=-57, face=(38, 1.55, 1.70))
    out += t.rigid(*d.great_helm())
    return out


JOINTS = {"pelvis": "pelvis", "belly": "spine_01", "ribs": "spine_02", "chest": "spine_03", "neck": "neck_01", "head": "Head"}
for s in "rl":
    JOINTS.update({f"clavicle.{s}": f"clavicle_{s}", f"shoulder.{s}": f"upperarm_{s}", f"upperarm.{s}": f"upperarm_{s}", f"forearm.{s}": f"lowerarm_{s}",
                   f"wrist.{s}": f"hand_{s}", f"hand.{s}": f"hand_{s}", f"thigh.{s}": f"thigh_{s}", f"shin.{s}": f"calf_{s}", f"foot.{s}": f"foot_{s}", f"toe.{s}": f"ball_{s}"})
AROUND = np.array([-1.0, 1.0, -1.0])  # half a turn about the vertical: they look along +Z


def frame(along, aside):
    x = along / np.linalg.norm(along)
    z = np.cross(x, aside)
    z /= np.linalg.norm(z)
    return np.c_[x, np.cross(z, x), z]


def stance(b):
    """Per joint of the body a turn and a place that bring it into the shared stance; and the shared
    joints' places on this body."""
    at = {n: b.rest[i] * AROUND for i, n in enumerate(b.names)}
    rest = {k: np.array(v) for k, v in REST.items()}
    turn, place = {}, {}
    for n in b.names:
        parent = b.parents[b.index[n]]
        up = b.names[parent] if parent >= 0 else None
        r = turn[up] if up else np.eye(3)
        base, side = n.split(".")[0], n.split(".")[-1]
        if base in ("shoulder", "upperarm"):
            r = frame(at[f"forearm.{side}"] - at[n], [0, 1, 0])
            r = frame(rest[f"lowerarm_{side}"] - rest[f"upperarm_{side}"], [0, 1, 0]) @ r.T
        elif base == "forearm":
            a = frame(at[f"hand.{side}"] - at[n], at[f"index1.{side}"] - at[f"little1.{side}"])
            q = frame(rest[f"hand_{side}"] - rest[f"lowerarm_{side}"], rest[f"index_01_{side}"] - rest[f"pinky_01_{side}"])
            r = q @ a.T
        elif base in ("wrist", "hand"):
            a = frame(at[f"middle1.{side}"] - at[n], at[f"index1.{side}"] - at[f"little1.{side}"])
            q = frame(rest[f"middle_01_{side}"] - rest[f"hand_{side}"], rest[f"index_01_{side}"] - rest[f"pinky_01_{side}"])
            r = q @ a.T
        elif base in ("thigh", "shin"):
            below, name = {"thigh": ("shin", "calf"), "shin": ("foot", "foot")}[base]
            own = {"thigh": "thigh", "shin": "calf"}[base]
            r = frame(rest[f"{name}_{side}"] - rest[f"{own}_{side}"], [0, 0, 1]) @ frame(at[f"{below}.{side}"] - at[n], [0, 0, 1]).T
        elif base == "foot":
            r = frame(rest[f"ball_{side}"] - rest[f"foot_{side}"], [0, 1, 0]) @ frame(at[f"toe.{side}"] - at[n], [0, 1, 0]).T
        turn[n] = r
        place[n] = at[n] if up is None else place[up] + turn[up] @ (at[n] - at[up])
    # Both feet on the ground.
    return at, turn, place


def pose(b, pieces):
    at, turn, place = stance(b)
    moves = np.array([np.c_[turn[n], place[n] - turn[n] @ at[n]] for n in b.names])
    for p in pieces:
        w = p.w / np.maximum(p.w.sum(1, keepdims=True), 1e-9)
        v = np.c_[p.v * AROUND, np.ones(len(p.v))]
        p.v = np.einsum("ij,jab,ib->ia", w, moves, v)
    low = min(p.v[:, 1].min() for p in pieces)
    for p in pieces:
        p.v[:, 1] -= low
    names = {}
    for n in b.names:
        if n in JOINTS and not n.startswith(("shoulder", "wrist")):
            names[JOINTS[n]] = [round(float(x), 5) for x in place[n] - (0, low, 0)]
    return names


def game_material(name):
    m = bpy.data.materials.get(name)
    if m:
        return m
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    t = m.node_tree
    bs = next(n for n in t.nodes if n.type == "BSDF_PRINCIPLED")
    base = {"livery": "cloth"}.get(name, name)
    bs.inputs["Roughness"].default_value = 0.85

    def image(file, data):
        path = os.path.join(ART, file)
        if not os.path.exists(path):
            return None
        n = t.nodes.new("ShaderNodeTexImage")
        n.image = bpy.data.images.load(path, check_existing=True)
        if data:
            n.image.colorspace_settings.name = "Non-Color"
        return n

    color = image(base + ".webp", False)
    if color:
        t.links.new(color.outputs[0], bs.inputs["Base Color"])
    if base in TILES:
        n = image(base + "_n.webp", True)
        nm = t.nodes.new("ShaderNodeNormalMap")
        t.links.new(n.outputs[0], nm.inputs["Color"])
        t.links.new(nm.outputs[0], bs.inputs["Normal"])
        orm = image(base + "_r.webp", True)
        split = t.nodes.new("ShaderNodeSeparateColor")
        t.links.new(orm.outputs[0], split.inputs[0])
        t.links.new(split.outputs[1], bs.inputs["Roughness"])
        t.links.new(split.outputs[2], bs.inputs["Metallic"])
    return m


def main():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    b = man()
    scene = bpy.context.scene
    joints = {}
    for name, make in {"levy": levy, "spearman": spearman, "archer": archer, "knight": knight}.items():
        pieces = hide(sorted(make(b), key=lambda p: p.mat not in ("skin", "eye", "hair")))
        occlusion(pieces, 40)
        count = sum(len(f) - 2 for p in pieces for f in p.f)
        joints[name] = pose(b, pieces)
        parts = {}
        for p in pieces:
            p.color = p.color * (0.35 + 0.65 * (p.ao if p.ao is not None else np.ones(len(p.v))))[:, None]
            p.ao = None
            tile = TILES.get("cloth" if p.mat == "livery" else p.mat)
            if tile:
                p.uv = [uv / tile for uv in p.uv]
            n = sum(len(f) - 2 for f in p.f)
            parts.setdefault(p.mat, []).append(decimate(p, 0.62) if n > 300 else p)
        for mat, all_ in parts.items():
            objects = []
            for p in all_:
                o = to_object(p, f"{name}.{mat}")
                for poly in o.data.polygons:
                    poly.use_smooth = True
                try:
                    o.data.set_sharp_from_angle(angle=np.radians(p.sharp))
                except AttributeError:
                    pass
                o.data.materials.clear()
                o.data.materials.append(game_material(mat))
                objects.append(o)
            for o in scene.objects:
                o.select_set(o in objects)
            bpy.context.view_layer.objects.active = objects[0]
            if len(objects) > 1:
                bpy.ops.object.join()
            objects[0].name = objects[0].data.name = f"{name}.{mat}"
            objects[0]["joints"] = json.dumps(joints[name])
        print(name, count, "triangles", sum(len(o.data.polygons) for o in scene.objects if o.name.startswith(name)))
    for o in scene.objects:
        o.select_set(True)
        # to_object keeps the game's axes; Blender's exporter turns +Z up into +Y up.
        o.data.transform(__import__("mathutils").Matrix(((1, 0, 0, 0), (0, 0, -1, 0), (0, 1, 0, 0), (0, 0, 0, 1))))
    bpy.ops.export_scene.gltf(filepath=OUT, export_format="GLB", use_selection=True, export_yup=True, export_vertex_color="ACTIVE", export_all_vertex_colors=False,
                              export_animations=False, export_skins=False, export_image_format="WEBP", export_image_quality=90, export_extras=True)
    print("wrote", OUT, os.path.getsize(OUT) // 1024, "KB")


main()
