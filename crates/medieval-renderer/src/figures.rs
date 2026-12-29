//! The soldiers of asset-tooling's `battle-army` kit: their meshes by level of detail, and their
//! clips baked into one table of joint turns and places the GPU looks poses up in.

use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use gltf::animation::util::ReadOutputs;
use medieval_core::UnitKind;
use serde::Deserialize;

use crate::art::{Art, Files, Texels, beside, file, unpack};

/// Poses a second in the table.
pub(crate) const POSE_RATE: f32 = 30.0;
pub(crate) const LEVELS: usize = 3;

/// The figures, in the order of [`Figure::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Figure {
    Levy,
    Spearman,
    Archer,
    Knight,
}

impl Figure {
    pub(crate) const ALL: [Self; 4] = [Self::Levy, Self::Spearman, Self::Archer, Self::Knight];

    /// Core's unit kind alone decides what a soldier looks like.
    pub(crate) const fn of(kind: Option<UnitKind>) -> Self {
        match kind {
            Some(UnitKind::Levy) | None => Self::Levy,
            Some(UnitKind::Spearmen) => Self::Spearman,
            Some(UnitKind::Archers) => Self::Archer,
            Some(UnitKind::Knights) => Self::Knight,
        }
    }

    pub(crate) const fn mounted(self) -> bool {
        matches!(self, Self::Knight)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Levy => "levy",
            Self::Spearman => "spearman",
            Self::Archer => "archer",
            Self::Knight => "knight",
        }
    }
}

/// What a soldier can do. A figure without one of them does the nearest thing it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Idle,
    Shift,
    Ready,
    Walk,
    Trot,
    Canter,
    Run,
    Charge,
    Attack,
    Attack2,
    Hit,
    Shoot,
    Rout,
    Cheer,
    Climb,
    Death,
    Death2,
    Death3,
    Death4,
}

impl Act {
    pub(crate) const COUNT: usize = 19;
    /// Each act's clip, then the act that stands in for it.
    const CLIPS: [(&'static str, Self); Self::COUNT] = [
        ("idle", Self::Idle),
        ("idle2", Self::Idle),
        ("ready", Self::Idle),
        ("walk", Self::Idle),
        ("trot", Self::Walk),
        ("canter", Self::Run),
        ("run", Self::Walk),
        ("charge", Self::Run),
        ("attack", Self::Ready),
        ("attack2", Self::Attack),
        ("hit", Self::Ready),
        ("shoot", Self::Attack),
        ("rout", Self::Run),
        ("cheer", Self::Idle),
        ("climb", Self::Walk),
        ("death", Self::Hit),
        ("death2", Self::Death),
        ("death3", Self::Death2),
        ("death4", Self::Death),
    ];
}

/// A clip in the pose table.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Clip {
    /// The first pose's row.
    pub(crate) row: u32,
    pub(crate) seconds: f32,
    pub(crate) loops: bool,
    /// The speed at which its feet hold the ground, in metres a second.
    pub(crate) speed: f32,
    /// When a blow lands.
    pub(crate) strike: f32,
}

/// Every figure's clips by [`Act`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Clips(pub(crate) [[Clip; Act::COUNT]; 4]);

impl Clips {
    pub(crate) fn of(&self, figure: Figure, act: Act) -> &Clip {
        &self.0[figure as usize][act as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FigureVertex {
    pub(crate) position: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) uv: [f32; 2],
    /// Where the side's arms lie on it.
    pub(crate) arms: [f32; 2],
    pub(crate) joints: [u8; 4],
    pub(crate) weights: [u8; 4],
}

#[derive(Clone, Debug)]
pub(crate) struct FigurePart {
    /// Its number in [`Art::materials`].
    pub(crate) material: usize,
    pub(crate) vertices: Vec<FigureVertex>,
    pub(crate) indices: Vec<u32>,
}

/// A turn (quaternion) and a place that take a joint's part of the mesh at rest to a pose.
type JointPose = [[f32; 4]; 2];

/// The army as it goes to the GPU.
#[derive(Clone, Debug, Default)]
pub(crate) struct Army {
    /// By figure and level.
    pub(crate) levels: Vec<[Vec<FigurePart>; LEVELS]>,
    pub(crate) clips: Clips,
    /// Joints a row.
    pub(crate) joints: u32,
    pub(crate) poses: Vec<JointPose>,
}

#[derive(Deserialize)]
struct Descriptor {
    soldiers: HashMap<String, DescribedSoldier>,
}

#[derive(Deserialize)]
struct DescribedSoldier {
    key: String,
    clips: Vec<DescribedClip>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DescribedClip {
    name: String,
    r#loop: bool,
    metres_per_second: f32,
    strike_seconds: Option<f32>,
}

impl Army {
    /// Reads the pack; its materials go to `art`.
    ///
    /// # Errors
    ///
    /// If the bytes are not that pack.
    pub(crate) fn read(art: &mut Art, tar: &[u8], texels: Texels) -> Result<Self, String> {
        let files = unpack(tar)?;
        let descriptor: Descriptor =
            serde_json::from_slice(file(&files, "battle-army-descriptor.json")?)
                .map_err(|error| format!("battle-army-descriptor.json: {error}"))?;
        let mut army = Self::default();
        let mut tables: Vec<(usize, Vec<_>)> = Vec::new();
        let mut rows = 0;
        for figure in Figure::ALL {
            let soldier = descriptor
                .soldiers
                .get(figure.name())
                .ok_or_else(|| format!("no {}", figure.name()))?;
            let path = format!("scenes/{}/default.gltf", soldier.key);
            let table = army
                .figure(art, &files, &path, (figure, rows), &soldier.clips, texels)
                .map_err(|error| format!("{}: {error}", figure.name()))?;
            rows += (table.1.len() / table.0) as u32;
            tables.push(table);
        }
        army.joints = tables.iter().map(|table| table.0).max().unwrap_or(0) as u32;
        for (joints, poses) in tables {
            for row in poses.chunks(joints) {
                army.poses.extend(row);
                army.poses.extend(std::iter::repeat_n(
                    [[0.0, 0.0, 0.0, 1.0], [0.0; 4]],
                    army.joints as usize - joints,
                ));
            }
        }
        Ok(army)
    }

    pub(crate) fn rows(&self) -> u32 {
        (self.poses.len() / self.joints.max(1) as usize) as u32
    }

    /// Reads a figure's meshes and clips, whose poses begin at row `first`; returns its joint
    /// count and poses.
    fn figure(
        &mut self,
        art: &mut Art,
        files: &Files<'_>,
        path: &str,
        (figure, first): (Figure, u32),
        described: &[DescribedClip],
        texels: Texels,
    ) -> Result<(usize, Vec<JointPose>), String> {
        let gltf = gltf::Gltf::from_slice_without_validation(file(files, path)?)
            .map_err(|error| error.to_string())?;
        let buffers = gltf
            .buffers()
            .map(|buffer| match buffer.source() {
                gltf::buffer::Source::Uri(uri) => file(files, &beside(path, uri)),
                gltf::buffer::Source::Bin => Err("a buffer inside the scene".to_owned()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut known = HashMap::new();
        let worn = gltf
            .materials()
            .map(|material| art.material(files, path, &gltf, &material, texels, &mut known))
            .collect::<Result<Vec<_>, _>>()?;
        let mut levels: [Vec<FigurePart>; LEVELS] = Default::default();
        for node in gltf.nodes() {
            let (Some(mesh), Some(name)) = (node.mesh(), node.name()) else {
                continue;
            };
            let Some(level) = name
                .strip_prefix("lod")
                .and_then(|level| level.parse::<usize>().ok())
                .and_then(|level| levels.get_mut(level))
            else {
                continue;
            };
            for primitive in mesh.primitives() {
                level.push(part(&primitive, &buffers, &worn)?);
            }
        }
        if levels.iter().any(Vec::is_empty) {
            return Err("a level is missing".to_owned());
        }
        self.levels.push(levels);

        let skeleton = Skeleton::read(&gltf, &buffers)?;
        let mut poses = Vec::new();
        let clips = &mut self.clips.0[figure as usize];
        let mut has = [false; Act::COUNT];
        for animation in gltf.animations() {
            let name = animation.name().unwrap_or_default();
            let Some(act) = Act::CLIPS.iter().position(|(clip, _)| *clip == name) else {
                continue;
            };
            let said = described
                .iter()
                .find(|clip| clip.name == name)
                .ok_or_else(|| format!("{name} is not described"))?;
            let row = first + (poses.len() / skeleton.joints.len()) as u32;
            let seconds = skeleton.bake(&animation, &buffers, &mut poses)?;
            has[act] = true;
            clips[act] = Clip {
                row,
                seconds,
                loops: said.r#loop,
                speed: said.metres_per_second,
                strike: said.strike_seconds.unwrap_or(seconds * 0.45),
            };
        }
        // Each act before the ones it stands in for, so one look is enough.
        for _ in 0..3 {
            for act in 0..Act::COUNT {
                let instead = Act::CLIPS[act].1 as usize;
                if !has[act] && has[instead] {
                    clips[act] = clips[instead];
                    has[act] = true;
                }
            }
        }
        if has.contains(&false) {
            return Err("it cannot even stand".to_owned());
        }
        Ok((skeleton.joints.len(), poses))
    }
}

fn part(
    primitive: &gltf::Primitive<'_>,
    buffers: &[&[u8]],
    worn: &[usize],
) -> Result<FigurePart, String> {
    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).copied());
    let positions = reader.read_positions().ok_or("no positions")?;
    let normals = reader.read_normals().ok_or("no normals")?;
    let uvs = reader
        .read_tex_coords(0)
        .ok_or("no coordinates")?
        .into_f32();
    let arms = reader.read_tex_coords(1).ok_or("no arms")?.into_f32();
    let joints = reader.read_joints(0).ok_or("no joints")?.into_u16();
    let weights = reader.read_weights(0).ok_or("no weights")?.into_u8();
    Ok(FigurePart {
        material: primitive
            .material()
            .index()
            .and_then(|index| worn.get(index).copied())
            .ok_or("a mesh without a material")?,
        vertices: positions
            .zip(normals)
            .zip(uvs.zip(arms))
            .zip(joints.zip(weights))
            .map(
                |(((position, normal), (uv, arms)), (joints, weights))| FigureVertex {
                    position,
                    normal,
                    uv,
                    arms,
                    joints: joints.map(|joint| joint as u8),
                    weights,
                },
            )
            .collect(),
        indices: reader
            .read_indices()
            .ok_or("no indices")?
            .into_u32()
            .collect(),
    })
}

struct Joint {
    /// Its place among the nodes, parents first.
    node: usize,
    unbind: Mat4,
}

struct Skeleton {
    /// Every node: its parent and how it lies in it at rest.
    nodes: Vec<(Option<usize>, Vec3, Quat)>,
    /// The nodes with every parent before its children.
    order: Vec<usize>,
    joints: Vec<Joint>,
}

impl Skeleton {
    fn read(gltf: &gltf::Gltf, buffers: &[&[u8]]) -> Result<Self, String> {
        let skin = gltf.skins().next().ok_or("no skeleton")?;
        let mut nodes: Vec<_> = gltf
            .nodes()
            .map(|node| {
                let (place, turn, _) = node.transform().decomposed();
                (None, Vec3::from(place), Quat::from_array(turn))
            })
            .collect();
        for node in gltf.nodes() {
            for child in node.children() {
                nodes[child.index()].0 = Some(node.index());
            }
        }
        let mut order: Vec<_> = (0..nodes.len())
            .filter(|&node| nodes[node].0.is_none())
            .collect();
        let mut next = 0;
        while let Some(&parent) = order.get(next) {
            order.extend((0..nodes.len()).filter(|&node| nodes[node].0 == Some(parent)));
            next += 1;
        }
        let unbinds = skin
            .reader(|buffer| buffers.get(buffer.index()).copied())
            .read_inverse_bind_matrices()
            .ok_or("no bind matrices")?;
        Ok(Self {
            nodes,
            order,
            joints: skin
                .joints()
                .zip(unbinds)
                .map(|(joint, unbind)| Joint {
                    node: joint.index(),
                    unbind: Mat4::from_cols_array_2d(&unbind),
                })
                .collect(),
        })
    }

    /// Appends the clip's poses, a row of joints each, and returns its length in seconds.
    fn bake(
        &self,
        animation: &gltf::Animation<'_>,
        buffers: &[&[u8]],
        poses: &mut Vec<JointPose>,
    ) -> Result<f32, String> {
        enum Track {
            Place(Vec<Vec3>),
            Turn(Vec<Quat>),
        }
        let mut tracks = Vec::new();
        let mut end = 0.0_f32;
        for channel in animation.channels() {
            let reader = channel.reader(|buffer| buffers.get(buffer.index()).copied());
            let times: Vec<f32> = reader.read_inputs().ok_or("no times")?.collect();
            let track = match reader.read_outputs().ok_or("no poses")? {
                ReadOutputs::Translations(places) => Track::Place(places.map(Vec3::from).collect()),
                ReadOutputs::Rotations(turns) => {
                    Track::Turn(turns.into_f32().map(Quat::from_array).collect())
                }
                _ => continue,
            };
            end = end.max(times.last().copied().unwrap_or(0.0));
            tracks.push((channel.target().node().index(), times, track));
        }
        let frames = (end * POSE_RATE).round().max(1.0) as usize;
        for frame in 0..=frames {
            let time = frame as f32 / POSE_RATE;
            let mut local: Vec<_> = self
                .nodes
                .iter()
                .map(|(_, place, turn)| (*place, *turn))
                .collect();
            for (node, times, track) in &tracks {
                let after = times.partition_point(|&at| at <= time);
                let (from, to) = (after.saturating_sub(1), after.min(times.len() - 1));
                let share = if to > from {
                    ((time - times[from]) / (times[to] - times[from])).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                match track {
                    Track::Place(places) => {
                        local[*node].0 = places[from].lerp(places[to], share);
                    }
                    Track::Turn(turns) => local[*node].1 = turns[from].slerp(turns[to], share),
                }
            }
            let mut world = vec![(Vec3::ZERO, Quat::IDENTITY); self.nodes.len()];
            for &node in &self.order {
                let (place, turn) = local[node];
                world[node] = match self.nodes[node].0 {
                    Some(parent) => {
                        let (above, turned) = world[parent];
                        (above + turned * place, (turned * turn).normalize())
                    }
                    None => (place, turn),
                };
            }
            for joint in &self.joints {
                let (place, turn) = world[joint.node];
                let (_, unturn, unplace) = joint.unbind.to_scale_rotation_translation();
                let at = place + turn * unplace;
                poses.push([
                    (turn * unturn).normalize().to_array(),
                    [at.x, at.y, at.z, 0.0],
                ]);
            }
        }
        Ok(frames as f32 / POSE_RATE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_core_unit_kind_has_its_own_figure() {
        let kinds = [
            UnitKind::Levy,
            UnitKind::Spearmen,
            UnitKind::Archers,
            UnitKind::Knights,
        ];
        assert_eq!(kinds.map(|kind| Figure::of(Some(kind))), Figure::ALL);
        assert!(Figure::Knight.mounted() && !Figure::Archer.mounted());
    }

    #[test]
    fn acts_name_their_clips_in_order() {
        for (act, clip) in [
            (Act::Idle, "idle"),
            (Act::Charge, "charge"),
            (Act::Shoot, "shoot"),
            (Act::Climb, "climb"),
            (Act::Death4, "death4"),
        ] {
            assert_eq!(Act::CLIPS[act as usize].0, clip);
        }
    }
}
