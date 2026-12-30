"""Pictures of the battle army (kits/battle-army.md):

    bun kits/battle-army-png.ts <unpacked kit> <directory>
    <blender> -b --factory-startup -P kits/recipes/battle_army_review.py -- <directory> review/battle-army

``soldiers.jpg``: a row for each kind, shaded from two sides, then the wireframe of every level with its triangle count.
``movements.jpg``: a row for each kind, one moment of eight clips. The liveries are white: a game lays the side's arms over them."""
import math
import os
import sys
import tempfile

import bpy
import numpy as np
from mathutils import Vector

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "scripts"))
from review_wireframe import wireframe_tile  # noqa: E402

source, out = sys.argv[sys.argv.index("--") + 1:]
FOOT = (("idle", .3), ("walk", .1), ("run", .1), ("attack", .45), ("hit", .4), ("death", .99), ("rout", .2), ("cheer", .4))
MOVES = {
    "levy": FOOT, "spearman": FOOT,
    "archer": (("idle", .3), ("walk", .1), ("shoot", .3), ("shoot", .6), ("attack", .45), ("death2", .99), ("rout", .2), ("climb", .3)),
    "knight": (("idle", .3), ("walk", .2), ("trot", .2), ("canter", .3), ("charge", .4), ("attack", .5), ("death", .9), ("cheer", .4)),
}


def stage(soldier):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.view_settings.view_transform = "AgX"
    world = bpy.data.worlds.new("sky")
    sky = next(n for n in world.node_tree.nodes if n.type == "BACKGROUND")
    sky.inputs["Color"].default_value, sky.inputs["Strength"].default_value = (.5, .62, .8, 1), .8
    scene.world = world
    sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
    sun.data.energy = 3.6
    sun.rotation_euler = (math.radians(48), 0, math.radians(35))
    scene.collection.objects.link(sun)
    bpy.ops.mesh.primitive_plane_add(size=60)
    turf = bpy.data.materials.new("turf")
    next(n for n in turf.node_tree.nodes if n.type == "BSDF_PRINCIPLED").inputs["Base Color"].default_value = (.2, .24, .12, 1)
    bpy.context.object.data.materials.append(turf)
    scene.camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    scene.collection.objects.link(scene.camera)
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=os.path.join(source, f"{soldier}.glb"))
    new = [o for o in bpy.data.objects if o not in before]
    levels = sorted((o for o in new if o.type == "MESH" and o.name.startswith("lod")), key=lambda o: o.name)
    for o in new:
        o.hide_render = o.type == "MESH"
    return scene, next(o for o in new if o.type == "ARMATURE"), levels


def look(scene, mounted, turn, size):
    camera, far = scene.camera, 6.3 if mounted else 4.2
    at, turn = Vector((0, 0, 1.3 if mounted else 1.02)), math.radians(turn)
    camera.location = at + far * Vector((math.sin(turn), -math.cos(turn), .13))
    camera.rotation_euler = (at - camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.lens = 60
    scene.render.resolution_x = scene.render.resolution_y = size


def pixels(path, size):
    image = bpy.data.images.load(path)
    values = np.empty(size * size * 4, dtype=np.float32)
    image.pixels.foreach_get(values)
    bpy.data.images.remove(image)
    return values.reshape(size, size, 4)


def shoot(scene, size, folder):
    scene.render.filepath = os.path.join(folder, "tile.png")
    bpy.ops.render.render(write_still=True)
    return pixels(scene.render.filepath, size)


def play(armature, clip, share):
    action = bpy.data.actions[clip]
    data = armature.animation_data_create()
    for track in data.nla_tracks:
        track.mute = True
    data.action, data.action_slot = action, action.slots[0]
    for bone in armature.pose.bones:  # a joint a clip leaves alone rests
        bone.matrix_basis.identity()
    first, last = action.frame_range
    frame = first + (last - first) * share
    bpy.context.scene.frame_set(int(frame), subframe=frame % 1)


def save(rows, name):
    sheet = np.concatenate([np.concatenate(row, 1) for row in reversed(rows)], 0)
    image = bpy.data.images.new(name, sheet.shape[1], sheet.shape[0])
    image.pixels.foreach_set(sheet.reshape(-1))
    image.filepath_raw, image.file_format = os.path.join(out, name), "JPEG"
    image.save(quality=88)


os.makedirs(out, exist_ok=True)
kinds, movements = [], []
with tempfile.TemporaryDirectory() as folder:
    for soldier, moves in MOVES.items():
        scene, armature, levels = stage(soldier)
        mounted = soldier == "knight"
        levels[0].hide_render = False
        row = []
        for clip, share in moves:
            play(armature, clip, share)
            look(scene, mounted, 55, 300)
            row.append(shoot(scene, 300, folder))
        movements.append(row)
        row = []
        play(armature, "idle", .5)
        for turn in (30, 200):
            look(scene, mounted, turn, 480)
            row.append(shoot(scene, 480, folder))
        look(scene, mounted, 30, 480)
        for level in levels:
            for other in levels:
                other.hide_render = other != level
            wireframe_tile([level], os.path.join(folder, "wire.png"))
            row.append(pixels(os.path.join(folder, "wire.png"), 480))
        kinds.append(row)
    save(kinds, "soldiers.jpg")
    save(movements, "movements.jpg")
