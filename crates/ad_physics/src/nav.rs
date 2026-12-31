//! Path finding around the static parts of a level (fixed bodies and terrain).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use ad_core::Vec3;
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::*;

use crate::PhysicsRuntime;

/// Spacing of the search grid in metres.
const CELL: f32 = 0.3;
/// Highest step a walker can take. Anything lower does not count as an obstacle.
const MAX_STEP: f32 = 0.35;
/// How far from the goal the path may end if the goal itself is too tight to stand in.
const GOAL_SLACK: f32 = 1.5;
/// Gives up on longer searches, for example when the goal is walled off.
const MAX_VISITED: usize = 20_000;

/// Grid column and storey, so that floors above each other stay separate.
type Cell = (i32, i32, i32);

struct Node {
    position: Vec3,
    cost: f32,
    parent: Option<Cell>,
    done: bool,
}

impl PhysicsRuntime {
    /// Way from `from` to `to` for an upright body, as points to visit in order. The start is
    /// left out. Returns `None` if there is no way.
    ///
    /// Only fixed bodies and terrain block the way: moving things are up to the caller.
    pub fn find_path(&self, from: Vec3, to: Vec3, radius: f32, height: f32) -> Option<Vec<Vec3>> {
        let walker = Walker::new(self, radius, height);
        let start = walker.drop_to_ground(from)?;
        let goal = walker.standing_place_near(walker.drop_to_ground(to)?)?;
        if walker.can_go_straight(start, goal) {
            return Some(vec![goal]);
        }
        let mut path = walker.search(start, goal)?;
        path.push(goal);
        Some(walker.straighten(start, path))
    }
}

/// The body that has to fit through, and the level it moves in.
struct Walker<'a> {
    level: QueryPipeline<'a>,
    /// A cylinder, so that low obstacles are kept at full distance too.
    body: Cylinder,
    /// Height of the body's centre above the ground. Its lowest point is one step up.
    lift: f32,
}

impl<'a> Walker<'a> {
    fn new(physics: &'a PhysicsRuntime, radius: f32, height: f32) -> Self {
        let radius = radius.max(0.05);
        let half = ((height - MAX_STEP) * 0.5).max(0.05);
        Self {
            level: physics
                .world
                .query_pipeline_with_filter(QueryFilter::only_fixed().exclude_sensors()),
            body: Cylinder::new(half, radius),
            lift: MAX_STEP + half,
        }
    }

    /// Ground at (x, z) within `reach` below `top`. `None` over a drop or inside an obstacle.
    fn ground(&self, x: f32, z: f32, top: f32, reach: f32) -> Option<f32> {
        let ray = Ray::new(Vector::new(x, top, z), Vector::new(0.0, -1.0, 0.0));
        let (_, distance) = self.level.cast_ray(&ray, reach, true)?;
        (distance > 0.0).then_some(top - distance)
    }

    fn drop_to_ground(&self, p: Vec3) -> Option<Vec3> {
        let y = self.ground(p.x, p.z, p.y + MAX_STEP, 3.0)?;
        Some(Vec3::new(p.x, y, p.z))
    }

    /// Ground at (x, z) if the body can step there from height `y` and fits.
    fn step_to(&self, x: f32, z: f32, y: f32) -> Option<Vec3> {
        let ground = self.ground(x, z, y + MAX_STEP + 0.01, 2.0 * MAX_STEP + 0.02)?;
        let place = Vec3::new(x, ground, z);
        self.fits(place).then_some(place)
    }

    fn body_at(&self, ground: Vec3) -> Pose {
        Pose::from_translation(Vector::new(ground.x, ground.y + self.lift, ground.z))
    }

    fn fits(&self, ground: Vec3) -> bool {
        self.level
            .intersect_shape(self.body_at(ground), &self.body)
            .next()
            .is_none()
    }

    fn standing_place_near(&self, p: Vec3) -> Option<Vec3> {
        if self.fits(p) {
            return Some(p);
        }
        let rings = (GOAL_SLACK / CELL) as i32;
        let mut offsets: Vec<(i32, i32)> = (-rings..=rings)
            .flat_map(|x| (-rings..=rings).map(move |z| (x, z)))
            .collect();
        offsets.sort_by_key(|(x, z)| x * x + z * z);
        offsets
            .into_iter()
            .find_map(|(x, z)| self.step_to(p.x + x as f32 * CELL, p.z + z as f32 * CELL, p.y))
    }

    /// True if the body can slide from `a` to `b` in a line with ground under it all the way.
    fn can_go_straight(&self, a: Vec3, b: Vec3) -> bool {
        let way = b - a;
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: false,
        };
        let motion = Vector::new(way.x, way.y, way.z);
        if self
            .level
            .cast_shape(&self.body_at(a), motion, &self.body, options)
            .is_some()
        {
            return false;
        }
        let steps = (way.length() / CELL).ceil().max(1.0) as i32;
        let mut y = a.y;
        for i in 1..=steps {
            let p = a + way * (i as f32 / steps as f32);
            match self.ground(p.x, p.z, y + MAX_STEP + 0.01, 2.0 * MAX_STEP + 0.02) {
                Some(ground) => y = ground,
                None => return false,
            }
        }
        true
    }

    /// A* over the grid. Returns the visited cells between start and goal.
    fn search(&self, start: Vec3, goal: Vec3) -> Option<Vec<Vec3>> {
        let cell_of = |p: Vec3| -> Cell {
            (
                (p.x / CELL).round() as i32,
                (p.z / CELL).round() as i32,
                p.y.round() as i32,
            )
        };
        let mut nodes: HashMap<Cell, Node> = HashMap::new();
        // What stepping onto a grid column from a given storey leads to.
        let mut steps: HashMap<Cell, Option<Vec3>> = HashMap::new();
        let mut open = BinaryHeap::new();

        let first = cell_of(start);
        nodes.insert(
            first,
            Node {
                position: start,
                cost: 0.0,
                parent: None,
                done: false,
            },
        );
        open.push(Reverse((0u32, first)));

        while let Some(Reverse((_, cell))) = open.pop() {
            let node = nodes.get_mut(&cell)?;
            if std::mem::replace(&mut node.done, true) {
                continue;
            }
            let (position, cost) = (node.position, node.cost);
            if position.distance_squared(goal) <= CELL * CELL {
                let mut path = Vec::new();
                let mut at = cell;
                while let Some(parent) = nodes[&at].parent {
                    path.push(nodes[&at].position);
                    at = parent;
                }
                path.reverse();
                return Some(path);
            }
            if steps.len() > MAX_VISITED {
                return None;
            }

            for (dx, dz) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let (x, z) = (cell.0 + dx, cell.1 + dz);
                let place = *steps.entry((x, z, cell.2)).or_insert_with(|| {
                    self.step_to(x as f32 * CELL, z as f32 * CELL, position.y)
                });
                let Some(place) = place else {
                    continue;
                };
                let next = (x, z, place.y.round() as i32);
                let next_cost = cost + position.distance(place);
                if nodes.get(&next).is_some_and(|n| n.cost <= next_cost) {
                    continue;
                }
                nodes.insert(
                    next,
                    Node {
                        position: place,
                        cost: next_cost,
                        parent: Some(cell),
                        done: false,
                    },
                );
                let estimate = next_cost + place.distance(goal);
                open.push(Reverse(((estimate * 1000.0) as u32, next)));
            }
        }
        None
    }

    /// Drops the points that can be skipped by going straight.
    fn straighten(&self, start: Vec3, path: Vec<Vec3>) -> Vec<Vec3> {
        let mut out = Vec::new();
        let mut from = start;
        let mut i = 0;
        while i < path.len() {
            while i + 1 < path.len() && self.can_go_straight(from, path[i + 1]) {
                i += 1;
            }
            from = path[i];
            out.push(from);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Transform;
    use ad_world::{Actor, ComponentKind, RigidBodyComponent, RigidBodyMode, World};

    const RADIUS: f32 = 0.6;

    /// Physics for a level made of boxes given as (centre, size).
    fn level(boxes: &[([f32; 3], [f32; 3])]) -> PhysicsRuntime {
        let mut world = World::new("NavTest");
        for (centre, size) in boxes {
            let mut actor =
                Actor::new("Box", "AActor").with_transform(Transform::from_pos_rot_scale(
                    Vec3::from_array(*centre),
                    Vec3::ZERO,
                    Vec3::from_array(*size),
                ));
            actor.add_component(
                "Body",
                ComponentKind::RigidBody(RigidBodyComponent {
                    mode: RigidBodyMode::Fixed,
                    ..Default::default()
                }),
            );
            world.spawn_actor(actor);
        }
        let mut physics = PhysicsRuntime::new();
        physics.sync_from_world(&mut world);
        physics
    }

    const FLOOR: ([f32; 3], [f32; 3]) = ([0.0, -0.5, 0.0], [20.0, 1.0, 20.0]);

    fn length(start: Vec3, path: &[Vec3]) -> f32 {
        let mut total = 0.0;
        let mut at = start;
        for p in path {
            total += at.distance(*p);
            at = *p;
        }
        total
    }

    #[test]
    fn open_floor_gives_a_straight_line() {
        let physics = level(&[FLOOR]);
        let goal = Vec3::new(5.0, 0.0, -3.0);
        let path = physics.find_path(Vec3::ZERO, goal, RADIUS, 2.0).unwrap();
        assert_eq!(path.len(), 1);
        assert!(path[0].distance(goal) < 1e-3);
    }

    #[test]
    fn goes_around_walls_high_and_low_without_touching_them() {
        keeps_clear_of_a_wall(2.0);
        keeps_clear_of_a_wall(0.5);
    }

    fn keeps_clear_of_a_wall(height: f32) {
        // A wall 8 m wide between start and goal.
        let physics = level(&[FLOOR, ([0.0, height * 0.5, 0.0], [8.0, height, 0.4])]);
        let start = Vec3::new(0.0, 0.0, 3.0);
        let goal = Vec3::new(0.5, 0.0, -3.0);
        let path = physics.find_path(start, goal, RADIUS, 2.0).unwrap();
        assert!(path.last().unwrap().distance(goal) < 1e-3);
        assert!(path.len() < 8, "not straightened: {path:?}");
        // Shortest possible is about 10.6 m around the wall's end.
        let total = length(start, &path);
        assert!((10.0..12.5).contains(&total), "{total} m: {path:?}");

        let mut at = start;
        for p in &path {
            for i in 0..=50 {
                let q = at.lerp(*p, i as f32 / 50.0);
                let dx = (q.x.abs() - 4.0).max(0.0);
                let dz = (q.z.abs() - 0.2).max(0.0);
                assert!(dx.hypot(dz) > RADIUS - 0.02, "touches the wall at {q}");
            }
            at = *p;
        }
    }

    #[test]
    fn walled_off_goal_has_no_path() {
        let physics = level(&[
            FLOOR,
            ([5.0, 1.0, 2.0], [4.4, 2.0, 0.4]),
            ([5.0, 1.0, -2.0], [4.4, 2.0, 0.4]),
            ([3.0, 1.0, 0.0], [0.4, 2.0, 4.4]),
            ([7.0, 1.0, 0.0], [0.4, 2.0, 4.4]),
        ]);
        let inside = Vec3::new(5.0, 0.0, 0.0);
        assert!(physics.find_path(Vec3::ZERO, inside, 0.3, 2.0).is_none());
    }

    #[test]
    fn ends_beside_a_goal_that_is_too_tight() {
        let physics = level(&[FLOOR, ([0.0, 1.0, -5.0], [10.0, 2.0, 0.4])]);
        // Right against the wall, where a wide body cannot stand.
        let goal = Vec3::new(1.0, 0.5, -4.6);
        let path = physics.find_path(Vec3::ZERO, goal, RADIUS, 2.0).unwrap();
        let end = *path.last().unwrap();
        assert!(end.distance(Vec3::new(1.0, 0.0, -4.6)) < 0.8, "{end}");
        assert!(end.z > -4.8 + RADIUS, "inside the wall: {end}");
    }

    #[test]
    fn climbs_low_steps_but_not_a_table() {
        let stairs = [
            FLOOR,
            ([3.0, 0.1, 0.0], [2.0, 0.2, 20.0]),
            ([7.0, 0.2, 0.0], [6.0, 0.4, 20.0]),
        ];
        let goal = Vec3::new(6.0, 0.4, 0.0);
        let path = level(&stairs)
            .find_path(Vec3::ZERO, goal, 0.3, 1.8)
            .unwrap();
        assert!((path.last().unwrap().y - 0.4).abs() < 0.01);

        let table = [FLOOR, ([6.0, 0.4, 0.0], [8.0, 0.8, 20.0])];
        let on_table = Vec3::new(6.0, 0.8, 0.0);
        assert!(level(&table)
            .find_path(Vec3::ZERO, on_table, 0.3, 1.8)
            .is_none());
    }

    #[test]
    fn does_not_leave_the_floor() {
        // Two floors with a 1 m gap between them.
        let physics = level(&[
            ([-5.0, -0.5, 0.0], [9.0, 1.0, 6.0]),
            ([5.0, -0.5, 0.0], [9.0, 1.0, 6.0]),
        ]);
        let path = physics.find_path(
            Vec3::new(-3.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            0.3,
            1.8,
        );
        assert!(path.is_none());
    }
}
