//! Picks what every view of a frame draws: the sun's shadow maps, the camera and the lamps' maps.
//! What no view sees is never sent to the GPU.

use std::collections::HashMap;
use std::ops::Range;

use ad_core::Vec3;
use glam::{Mat4, Vec4};

/// How many instances all views of a frame together may draw.
pub const MAX_DRAWN: usize = 1 << 18;

/// Something to draw, as a ball around it.
pub struct Item {
    pub center: Vec3,
    pub radius: f32,
    pub cast_shadow: bool,
    pub hidden_from_camera: bool,
    /// What it is a part of.
    pub owner: u32,
}

/// The part of a batch that a view sees: places in the list of instance numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub batch: usize,
    pub ids: Range<u32>,
    /// How far the nearest of them is from the camera.
    pub near: f32,
    /// How many indices of the mesh follow those of the batch: see [`join_parts`].
    pub more: u32,
}

/// A part of a mesh that is drawn with a material of its own.
#[derive(Clone, Copy)]
pub struct Part {
    pub mesh: u128,
    pub indices: (u32, u32),
}

/// Where only the shape counts, as in a shadow map, neighbouring parts of the same models are one
/// draw. `part` tells what a batch is, `same` whether two instances are parts of the same model.
pub fn join_parts(
    draws: Vec<Draw>,
    ids: &[u32],
    part: impl Fn(usize) -> Option<Part>,
    same: impl Fn(usize, usize) -> bool,
) -> Vec<Draw> {
    let of = |draw: &Draw| &ids[draw.ids.start as usize..draw.ids.end as usize];
    let mut joined: Vec<Draw> = Vec::with_capacity(draws.len());
    // The draws that a part starting there would go on.
    let mut open: HashMap<(u128, u32), usize> = HashMap::new();
    for draw in draws {
        let Some(Part { mesh, indices: (start, count) }) = part(draw.batch) else {
            joined.push(draw);
            continue;
        };
        let before = open.remove(&(mesh, start)).filter(|before| {
            let (a, b) = (of(&joined[*before]), of(&draw));
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(*a as usize, *b as usize))
        });
        let place = before.unwrap_or(joined.len());
        match before {
            Some(before) => joined[before].more += count,
            None => joined.push(draw),
        }
        open.insert((mesh, start + count), place);
    }
    joined
}

/// What can throw a shadow of the sun into the picture. Most of what a shadow map covers stands
/// behind the camera or beside it, and its shadows fall where nobody looks.
#[derive(Clone, Copy)]
pub struct Casters {
    /// What the shadow map covers.
    pub map: [Vec4; 6],
    /// The part of the picture that is lit by this map.
    pub seen: [Vec4; 6],
    /// Where the end of the longest shadow is, from what throws it.
    pub fall: Vec3,
}

impl Casters {
    /// Everything the map covers.
    pub fn all(map: [Vec4; 6]) -> Self {
        Self { map, seen: [Vec3::ZERO.extend(1.0); 6], fall: Vec3::ZERO }
    }

    pub fn sees(&self, center: Vec3, radius: f32) -> bool {
        // The ball and everything behind it, as seen from the sun, is a rod with round ends. It
        // is out of the picture if both its ends are on the far side of the same plane.
        sphere_visible(&self.map, center, radius)
            && self.seen.iter().all(|p| {
                let normal = p.truncate();
                normal.dot(center) + p.w + normal.dot(self.fall).max(0.0) >= -radius
            })
    }
}

pub enum View {
    /// What is smaller than a ball of radius `least` leaves no shadow in the map.
    Shadow { casters: Casters, least: f32 },
    /// Of what is `far` away, a ball of radius `far * least` is not even a pixel.
    Camera { planes: [Vec4; 6], from: Vec3, least: f32 },
    /// Nothing: its picture is kept from the frame before.
    Kept,
}

impl View {
    pub fn shadow(view_proj: Mat4) -> Self {
        Self::Shadow { casters: Casters::all(frustum_planes(view_proj)), least: 0.0 }
    }

    fn sees(&self, item: &Item) -> bool {
        match self {
            Self::Shadow { casters, least } => {
                item.cast_shadow && item.radius >= *least && casters.sees(item.center, item.radius)
            }
            Self::Camera { planes, from, least } => {
                !item.hidden_from_camera
                    && item.radius >= least * from.distance(item.center)
                    && sphere_visible(planes, item.center, item.radius)
            }
            Self::Kept => false,
        }
    }

    /// What `self` draws of `items`; `batches` says which of them belong together. The numbers of
    /// the instances are appended to `ids`.
    pub fn draws(&self, items: &[Item], batches: &[Range<usize>], ids: &mut Vec<u32>) -> Vec<Draw> {
        let mut draws = Vec::new();
        if matches!(self, Self::Kept) {
            return draws;
        }
        for (batch, range) in batches.iter().enumerate() {
            let start = ids.len();
            let mut near = f32::INFINITY;
            for i in range.clone().filter(|i| self.sees(&items[*i])) {
                if ids.len() == MAX_DRAWN {
                    break;
                }
                if let Self::Camera { from, .. } = self {
                    near = near.min(from.distance(items[i].center) - items[i].radius);
                }
                ids.push(i as u32);
            }
            if ids.len() > start {
                draws.push(Draw { batch, ids: start as u32..ids.len() as u32, near, more: 0 });
            }
        }
        draws
    }
}

pub fn frustum_planes(m: Mat4) -> [Vec4; 6] {
    let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
    [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2].map(|p| p / p.truncate().length().max(1e-6))
}

pub fn sphere_visible(planes: &[Vec4; 6], center: Vec3, radius: f32) -> bool {
    planes.iter().all(|p| p.truncate().dot(center) + p.w >= -radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(x: f32, cast_shadow: bool, hidden_from_camera: bool) -> Item {
        Item { center: Vec3::new(x, 0.0, 0.0), radius: 1.0, cast_shadow, hidden_from_camera, owner: 0 }
    }

    /// Sees everything from -10 to 10.
    fn planes() -> [Vec4; 6] {
        [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].map(|n| n.extend(10.0))
    }

    #[test]
    fn every_view_draws_only_what_it_sees() {
        let items = [
            item(0.0, true, false),
            item(50.0, true, false),
            item(5.0, false, false),
            item(-3.0, true, true),
            item(-90.0, true, false),
        ];
        let batches = [0..3, 3..4, 4..5];
        let mut ids = Vec::new();
        let camera = View::Camera { planes: planes(), from: Vec3::new(9.0, 0.0, 0.0), least: 0.0 };
        assert_eq!(camera.draws(&items, &batches, &mut ids), [Draw { batch: 0, ids: 0..2, near: 3.0, more: 0 }]);
        let shadow = View::Shadow { casters: Casters::all(planes()), least: 0.0 }.draws(&items, &batches, &mut ids);
        assert_eq!(shadow.iter().map(|d| (d.batch, d.ids.clone())).collect::<Vec<_>>(), [(0, 2..3), (1, 3..4)]);
        assert!(View::Kept.draws(&items, &batches, &mut ids).is_empty());
        assert_eq!(ids, [0, 2, 0, 3]);
    }

    #[test]
    fn only_shadows_that_fall_into_the_picture_count() {
        let far = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].map(|n| n.extend(100.0));
        // The sun is in the west: shadows are 30 long and point to +X.
        let casters = Casters { map: far, seen: planes(), fall: Vec3::new(30.0, 0.0, 0.0) };
        let sees = |x: f32, z: f32| casters.sees(Vec3::new(x, 0.0, z), 1.0);
        assert!(sees(0.0, 0.0) && sees(-38.0, 0.0) && sees(10.5, 0.0) && sees(-20.0, 10.5));
        assert!(!sees(-45.0, 0.0) && !sees(12.0, 0.0) && !sees(-20.0, 12.0));
        assert!(!casters.sees(Vec3::new(-120.0, 0.0, 0.0), 1.0));
        assert!(Casters::all(far).sees(Vec3::new(12.0, 0.0, 0.0), 1.0));
    }

    #[test]
    fn the_parts_of_a_model_throw_one_shadow() {
        let draw = |batch: usize, ids: Range<u32>| Draw { batch, ids, near: 0.0, more: 0 };
        // Two models of three parts; the last part of the second one is not there.
        let draws = vec![draw(0, 0..2), draw(1, 2..4), draw(2, 4..5), draw(3, 5..7)];
        let ids = [0, 1, 2, 3, 4, 5, 6];
        let owner = [7, 8, 7, 8, 7, 7, 8];
        let part = |batch: usize| (batch < 3).then(|| Part { mesh: 1, indices: (batch as u32 * 30, 30) });
        let joined = join_parts(draws, &ids, part, |a, b| owner[a] == owner[b]);
        let seen: Vec<_> = joined.iter().map(|d| (d.batch, d.more)).collect();
        assert_eq!(seen, [(0, 30), (2, 0), (3, 0)]);
    }

    #[test]
    fn what_is_smaller_than_a_pixel_is_left_out() {
        let items = [item(0.0, true, false), item(5.0, true, false)];
        let count = |view: View| view.draws(&items, &[0..1, 1..2], &mut Vec::new()).len();
        let from = Vec3::new(9.0, 0.0, 0.0);
        assert_eq!(count(View::Camera { planes: planes(), from, least: 0.1 }), 2);
        // Only the near one is big enough.
        assert_eq!(count(View::Camera { planes: planes(), from, least: 0.2 }), 1);
        assert_eq!(count(View::Shadow { casters: Casters::all(planes()), least: 0.9 }), 2);
        assert_eq!(count(View::Shadow { casters: Casters::all(planes()), least: 1.1 }), 0);
    }
}
