//! Shapes no kit has, made in place: a banner's pole and cloth, stakes and ladders.

use glam::{Quat, Vec3};

use crate::art::{ModelVertex, Nodes, Part};

/// 1 m long from its hoist at x = 0, 0.62 m high about y = 0.
pub(crate) const CLOTH: &str = "shape.cloth";
/// A turned pole, 1 m high and 1 m across.
pub(crate) const POLE: &str = "shape.pole";
/// A sharpened log, 1 m high and 1 m across, in two cuts.
pub(crate) const STAKE: &str = "shape.stake";
/// A ladder leaning towards +X: 1 m high, its foot at x = 0.
pub(crate) const LADDER: &str = "shape.ladder";

const WOOD: [f32; 3] = [0.20, 0.135, 0.08];

#[derive(Default)]
struct Shaper {
    part: Option<Part>,
}

impl Shaper {
    fn part(&mut self) -> &mut Part {
        self.part.get_or_insert(Part {
            material: 0,
            vertices: Vec::new(),
            indices: Vec::new(),
        })
    }

    /// A tapering prism of `sides` from `from` to `to`, closed at the top.
    fn log(&mut self, from: Vec3, to: Vec3, radii: [f32; 2], sides: u32, color: [f32; 3]) {
        let along = (to - from).normalize_or(Vec3::Y);
        let turn = Quat::from_rotation_arc(Vec3::Y, along);
        let part = self.part();
        for side in 0..sides {
            let first = part.vertices.len() as u32;
            let at = |number: u32| {
                let angle = number as f32 / sides as f32 * std::f32::consts::TAU;
                turn * Vec3::new(angle.cos(), 0.0, angle.sin())
            };
            // Each log's sides differ a little, as hewn wood does.
            let shade = 0.82 + 0.3 * ((side * 7 + 3) % 5) as f32 / 5.0;
            let color = [color[0] * shade, color[1] * shade, color[2] * shade, 1.0];
            for (number, v) in [(side, 0), (side + 1, 0), (side + 1, 1), (side, 1)] {
                let out = at(number);
                let (center, radius) = if v == 0 {
                    (from, radii[0])
                } else {
                    (to, radii[1])
                };
                part.vertices.push(ModelVertex {
                    position: center + out * radius,
                    normal: out,
                    uv: [number as f32 / sides as f32, v as f32],
                    color,
                });
            }
            part.indices
                .extend([0, 2, 1, 0, 3, 2].map(|index| first + index));
            if radii[1] > 0.0 {
                let cap = part.vertices.len() as u32;
                for position in [to, to + at(side + 1) * radii[1], to + at(side) * radii[1]] {
                    part.vertices.push(ModelVertex {
                        position,
                        normal: along,
                        uv: [0.5; 2],
                        color: [color[0] * 1.5, color[1] * 1.5, color[2] * 1.4, 1.0],
                    });
                }
                part.indices.extend([cap, cap + 1, cap + 2]);
            }
        }
    }

    fn finish(self) -> Vec<Part> {
        self.part.into_iter().collect()
    }
}

fn cloth() -> Vec<Part> {
    const LENGTH: u32 = 10;
    const HEIGHT: u32 = 4;
    let vertices = (0..=HEIGHT)
        .flat_map(|row| {
            (0..=LENGTH).map(move |column| {
                let (u, v) = (column as f32 / LENGTH as f32, row as f32 / HEIGHT as f32);
                ModelVertex {
                    position: Vec3::new(u, (0.5 - v) * 0.62, 0.0),
                    normal: Vec3::Z,
                    uv: [u, v],
                    color: [1.0; 4],
                }
            })
        })
        .collect();
    let mut indices = Vec::new();
    for row in 0..HEIGHT {
        for column in 0..LENGTH {
            let first = row * (LENGTH + 1) + column;
            let below = first + LENGTH + 1;
            indices.extend([first, below, below + 1, first, below + 1, first + 1]);
        }
    }
    vec![Part {
        material: 0,
        vertices,
        indices,
    }]
}

pub(super) fn all() -> Vec<(String, Nodes)> {
    let mut pole = Shaper::default();
    pole.log(Vec3::ZERO, Vec3::Y, [0.5, 0.42], 7, WOOD);
    let stakes = [0.86, 0.9].map(|shoulder| {
        let mut stake = Shaper::default();
        let bark = [0.17, 0.12, 0.08];
        stake.log(Vec3::ZERO, Vec3::Y * shoulder, [0.5, 0.47], 7, bark);
        stake.log(
            Vec3::Y * shoulder,
            Vec3::Y,
            [0.47, 0.04],
            7,
            [0.42, 0.31, 0.19],
        );
        stake.finish()
    });
    let mut ladder = Shaper::default();
    let lean = Vec3::new(0.34, 1.0, 0.0);
    for side in [-0.06, 0.06] {
        let rail = Vec3::Z * side;
        ladder.log(rail, rail + lean, [0.009, 0.008], 5, WOOD);
    }
    for rung in 1..15 {
        let at = lean * (rung as f32 / 15.0);
        ladder.log(
            at - Vec3::Z * 0.06,
            at + Vec3::Z * 0.06,
            [0.005, 0.005],
            4,
            WOOD,
        );
    }
    vec![
        (CLOTH.to_owned(), vec![cloth()]),
        (POLE.to_owned(), vec![pole.finish()]),
        (STAKE.to_owned(), stakes.into()),
        (LADDER.to_owned(), vec![ladder.finish()]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_look_outwards() {
        for (name, nodes) in all().into_iter().filter(|(name, _)| name != CLOTH) {
            for part in nodes.iter().flatten() {
                for face in part.indices.as_chunks::<3>().0 {
                    let [a, b, c] = face.map(|index| part.vertices[index as usize]);
                    let out = (b.position - a.position).cross(c.position - a.position);
                    assert!(out.dot(a.normal + b.normal + c.normal) > 0.0, "{name}");
                }
            }
        }
    }
}
