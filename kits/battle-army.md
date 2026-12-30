# Battle army

Four soldiers for battles of thousands: a levy with a spear, a spearman with a kite shield, an archer and a mounted knight. Each is one skinned mesh with one skeleton, at three levels of detail, and carries its own movements. Medieval draws its battles with them.

Built to the [kit standard](https://github.com/moritzbrantner/asset-tooling/blob/main/docs/kit-standard.md).


## What is in it

| Key | Triangles (`lod0`, `lod1`, `lod2`) | Joints | Materials |
| --- | --- | --- | --- |
| `battle-army.levy` | 940, 325, 169 | 23 | `battle-army-levy` |
| `battle-army.spearman` | 1,036, 349, 185 | 23 | `battle-army-spearman` |
| `battle-army.archer` | 996, 339, 183 | 23 | `battle-army-archer` |
| `battle-army.knight` | 1,972, 711, 351 | 52 | `battle-army-knight`, `battle-army-horse` |

Metres, +Y up, looking along +Z, the origin on the ground under the figure. The nodes `lod0`, `lod1` and `lod2` share one skin: draw one of them. Weapons and shields are part of the mesh.

A soldier's colour, normal and occlusion-roughness-metal maps are 1024 px as KTX2. All levels use the same maps. A game that draws thousands can leave out the largest mip.

### A side's arms

Hoods, tabards, shields, the caparison and the pennon are white. In a material with `extras.arms: true`, the base colour's alpha is 1 where a side's colours belong and 0 elsewhere: multiply the arms there. `TEXCOORD_1` lays them out, 0 to 1 across and down each piece of cloth, so a halved or quartered coat needs no texture of its own. The material is opaque: the alpha is only this mask.

### Movements

Clips have the same names on every soldier, so a game picks one by what the soldier does. They play in place. A walk or run holds the ground within 1 cm when the game moves the soldier at `metresPerSecond`; at other speeds play it at `speed / metresPerSecond`. A joint a clip has no channel for stays at rest.

| Clips | Levy, spearman, archer | Knight |
| --- | --- | --- |
| standing | `idle`, `idle2`, `ready` | `idle`, `idle2`, `ready` |
| moving | `walk` 1.24 m/s, `run` 4.53 m/s, `rout` 5.04 m/s, `climb` | `walk` 1.51 m/s, `trot` 3.48 m/s, `canter` 5.08 m/s, `run`, `charge` and `rout` 8.15 m/s |
| fighting | `attack`, `attack2`, `hit`; the archer also `shoot` | `attack`, `attack2`, `hit` |
| the end | `death`, `death2`, `death3`, `death4`, `cheer` | `death`, `death2`, `cheer` |

The attachment `battle-army-descriptor` lists each clip with its length, whether it loops, its speed and the second a blow lands.

## Build

```sh
ASSET_TOOLING_BLENDER=<blender> ASSET_TOOLING_KTX=<ktx> bun kits/battle-army.ts [--only levy,knight]
```

It takes about two minutes. The build fails when a planted foot slides more than 3 cm.

| Step | File |
| --- | --- |
| lays rings along the skeleton onto the detailed soldier and bakes its look into one atlas | [`battle_army.py`](recipes/battle_army.py) |
| makes the movements, the caparison and the horseman's one skeleton | [`battle-army-figures.ts`](battle-army-figures.ts) |

It reads three files from `sources/`, pinned in `ARMY_SOURCES`:

| File | From |
| --- | --- |
| `dressed.glb` | the detailed soldiers: Crusader's body (MakeHuman, CC0) and first-party clothes, dressed by [`battle_army_dress.py`](recipes/battle_army_dress.py) in the stance `stance.json` |
| `motions.glb` | the clips the soldiers use out of the [humanoid animation kit](https://github.com/moritzbrantner/asset-tooling/blob/main/docs/humanoid-animations.md), picked by [`pick-battle-army-motions.ts`](pick-battle-army-motions.ts) |
| `horse.glb` | the horse of the [animal animation kit](https://github.com/moritzbrantner/asset-tooling/blob/main/docs/animal-animations.md)'s release, with the clips a horseman needs |

After a change of one of them, put its new hash into `ARMY_SOURCES`.

The pictures: `bun kits/battle-army-png.ts <unpacked kit> <directory>`, then [`battle_army_review.py`](recipes/battle_army_review.py).
