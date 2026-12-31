use ad_core::{InputState, Vec2, Vec3};
use ad_world::{ActorId, ComponentKind, PlayerComponent, RigidBodyMode, World, PLAYER_KEYS};
use rapier3d::control::KinematicCharacterController;
use rapier3d::prelude::*;

use crate::PhysicsRuntime;

const GRAVITY: f32 = -18.0;
const PITCH_LIMIT: f32 = 88.0;
/// Moving things lighter than this, in kilograms, are not in the way: loose ones are kicked
/// aside, and players can pass each other in a doorway.
const NOT_IN_THE_WAY: f32 = 5.0;

impl PhysicsRuntime {
    /// Applies input to every player: mouse look and collide-and-slide walking.
    /// Call after `sync_from_world`, so that the colliders exist.
    pub fn update_players(&mut self, world: &mut World, input: &InputState, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let ids: Vec<ActorId> = world
            .actors
            .iter()
            .filter(|a| a.enabled && !a.pending_destroy && !a.remote && a.is_player())
            .map(|a| a.id)
            .collect();

        for id in ids {
            let Some(actor) = world.find_actor_mut(id) else {
                continue;
            };
            let Some(mut player) = actor.components.iter().find_map(|c| match &c.kind {
                ComponentKind::Player(p) if c.active => Some(p.clone()),
                _ => None,
            }) else {
                continue;
            };

            player.shake.left = (player.shake.left - dt).max(0.0);
            player.keys = PLAYER_KEYS
                .iter()
                .enumerate()
                .filter(|(_, key)| input.is_key_down(key))
                .fold(0, |keys, (bit, _)| keys | 1 << bit);
            // Look: in third-person + free cursor mode, mouse is for UI/aiming unless frozen is false & !free_cursor.
            let look = if player.frozen || player.free_cursor {
                Default::default()
            } else {
                input.mouse_delta * player.mouse_sensitivity
            };
            if player.third_person {
                if !player.free_cursor && !player.frozen {
                    player.camera_yaw_deg -= look.x;
                    player.camera_pitch_deg = (player.camera_pitch_deg + look.y).clamp(10.0, 80.0);
                }
            } else {
                actor.root_transform.rotation_deg.y -= look.x;
                for comp in &mut actor.components {
                    let eyes = match &mut comp.kind {
                        ComponentKind::Camera(cam) => &mut cam.scene,
                        ComponentKind::PointLight(light) => &mut light.scene,
                        ComponentKind::SpotLight(light) => &mut light.scene,
                        _ => continue,
                    };
                    let pitch = &mut eyes.relative_transform.rotation_deg.x;
                    *pitch = (*pitch - look.y).clamp(-PITCH_LIMIT, PITCH_LIMIT);
                }
            }

            let move_yaw = if player.third_person && player.move_relative_to_camera {
                // Camera looks from offset (sin(yaw), cos(yaw)) toward origin, so forward is (-sin(yaw), 0, -cos(yaw)).
                player.camera_yaw_deg.to_radians()
            } else {
                actor.root_transform.rotation_deg.y.to_radians()
            };
            let forward = Vec3::new(-move_yaw.sin(), 0.0, -move_yaw.cos());
            let right = Vec3::new(move_yaw.cos(), 0.0, -move_yaw.sin());
            let frozen = player.frozen;
            let axis = |plus: &str, minus: &str, alt_plus: &str, alt_minus: &str| {
                if frozen {
                    return 0.0;
                }
                let p = input.is_key_down(plus) || input.is_key_down(alt_plus);
                let m = input.is_key_down(minus) || input.is_key_down(alt_minus);
                f32::from(u8::from(p)) - f32::from(u8::from(m))
            };
            let want_crouch = !frozen && !player.third_person && (input.is_key_down("CTRL") || input.is_key_down("C"));
            if want_crouch != player.crouching {
                let stand = 1.8;
                let crouch = player.crouch_height.max(1.0);
                let delta = (stand - crouch) * 0.5;
                if want_crouch {
                    actor.root_transform.position.y -= delta;
                    player.height = crouch;
                    player.eye_offset = 0.38;
                } else {
                    actor.root_transform.position.y += delta;
                    player.height = stand;
                    player.eye_offset = 0.7;
                }
                player.crouching = want_crouch;
            }

            let keys = Vec2::new(axis("D", "A", "RIGHT", "LEFT"), axis("W", "S", "UP", "DOWN")).normalize_or_zero();
            // A stick that is pushed a little makes the player walk slowly.
            let push = if frozen { Vec2::ZERO } else { (keys + input.stick).clamp_length_max(1.0) };
            let wish = forward * push.y + right * push.x;
            if player.third_person && wish.length_squared() > 0.01 && !frozen {
                let target_yaw = wish.x.atan2(wish.z).to_degrees();
                let mut diff = target_yaw - actor.root_transform.rotation_deg.y;
                while diff > 180.0 {
                    diff -= 360.0;
                }
                while diff < -180.0 {
                    diff += 360.0;
                }
                actor.root_transform.rotation_deg.y += diff * (12.0 * dt).min(1.0);
            }
            let mut speed = if input.is_key_down("SHIFT") && !player.crouching {
                player.sprint_speed
            } else {
                player.walk_speed
            };
            if player.crouching {
                speed *= 0.48;
            }
            let jump = !frozen
                && !player.free_cursor
                && input.is_key_down("SPACE")
                && !player.jump_held
                && player.grounded
                && !player.crouching;
            player.jump_held = input.is_key_down("SPACE");
            if jump {
                player.vertical_velocity = player.jump_speed;
                player.grounded = false;
            }
            // Within a longer step it falls so far that it gets into the ground and is stuck there.
            let steps = (dt * 60.0 - 0.01).ceil().max(1.0);
            let step = dt / steps;
            let mut grounded = false;
            for _ in 0..steps as u32 {
                player.vertical_velocity += GRAVITY * step;
                let desired = (wish * speed + Vec3::Y * player.vertical_velocity) * step;
                let moved;
                (moved, grounded) =
                    self.move_capsule(id, &player, actor.root_transform.position, desired, step);
                actor.root_transform.position += moved;
                if grounded {
                    player.vertical_velocity = 0.0;
                }
            }
            player.grounded = grounded;

            let gap = if grounded { self.feet_gap(id, &player, actor.root_transform.position) } else { 0.0 };
            // Softly, for the edges of steps and stones.
            player.feet_gap += (gap - player.feet_gap) * (1.0 - (-18.0 * dt).exp());

            player.stepped = false;
            let walking = grounded && wish.length_squared() > 0.0 && !frozen;
            if walking {
                player.stride += speed * push.length() * dt;
                let step_len = if player.crouching {
                    1.5
                } else if input.is_key_down("SHIFT") {
                    2.3
                } else {
                    1.8
                };
                if player.stride >= step_len {
                    player.stride = 0.0;
                    player.stepped = true;
                }
            } else {
                player.stride = 0.0;
            }

            let bob = if walking {
                (player.stride * 4.2).sin() * if player.crouching { 0.012 } else { 0.028 }
            } else {
                0.0
            };
            for comp in &mut actor.components {
                if let ComponentKind::Camera(cam) = &mut comp.kind {
                    cam.scene.relative_transform.position.y = player.eye_offset + bob;
                }
            }

            for comp in &mut actor.components {
                if let ComponentKind::Player(p) = &mut comp.kind {
                    *p = player.clone();
                }
            }
        }
    }

    /// What a player walks on and against.
    fn around_player(&self, id: ActorId) -> QueryFilter<'_> {
        let mut filter = QueryFilter::default().exclude_sensors();
        if let Some(record) = self.actor_bodies.get(&id) {
            filter = filter.exclude_rigid_body(record.body);
        }
        if let Some(record) = self.implicit_meshes.get(&id) {
            filter = filter.exclude_rigid_body(record.body);
        }
        filter
    }

    fn in_the_way(&self, collider: ColliderHandle) -> bool {
        let actor = self.collider_to_actor.get(&collider);
        let record = actor.and_then(|actor| self.actor_bodies.get(actor));
        !record.is_some_and(|r| r.mode != RigidBodyMode::Fixed && r.mass < NOT_IN_THE_WAY)
    }

    /// See `PlayerComponent::feet_gap`. Nothing when the middle is over an edge.
    fn feet_gap(&self, id: ActorId, player: &PlayerComponent, position: Vec3) -> f32 {
        const EDGE: f32 = 0.4;
        /// Half of a foot: on a slope its lower end is to touch the ground too.
        const FOOT: f32 = 0.1;
        let half = player.height * 0.5;
        let ray = Ray::new(Vector::new(position.x, position.y, position.z), -Vector::Y);
        let in_the_way = |collider: ColliderHandle, _: &Collider| self.in_the_way(collider);
        let filter = self.around_player(id).predicate(&in_the_way);
        let hit = self
            .world
            .query_pipeline_with_filter(filter)
            .cast_ray_and_get_normal(&ray, half + EDGE, true);
        let Some((_, hit)) = hit else {
            return 0.0;
        };
        let slope = (1.0 / hit.normal.y.clamp(0.5, 1.0).powi(2) - 1.0).sqrt();
        (hit.time_of_impact - half).max(0.0) + FOOT * slope
    }

    fn move_capsule(
        &self,
        id: ActorId,
        player: &PlayerComponent,
        position: Vec3,
        desired: Vec3,
        dt: f32,
    ) -> (Vec3, bool) {
        let half_height = (player.height * 0.5 - player.radius).max(0.05);
        let shape = Capsule::new_y(half_height, player.radius);
        let in_the_way = |collider: ColliderHandle, _: &Collider| self.in_the_way(collider);
        let filter = self.around_player(id).predicate(&in_the_way);
        let movement = KinematicCharacterController::default().move_shape(
            dt,
            &self.world.query_pipeline_with_filter(filter),
            &shape,
            &Pose::from_translation(Vector::new(position.x, position.y, position.z)),
            Vector::new(desired.x, desired.y, desired.z),
            |_| {},
        );
        let t = movement.translation;
        (Vec3::new(t.x, t.y, t.z), movement.grounded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ad_core::Transform;
    use ad_world::{Actor, RigidBodyComponent, RigidBodyMode};

    /// Floor, a wall with its face at z = 6.8 and a player at z = 4.
    fn test_room() -> World {
        let mut world = World::new("PlayerTest");
        for (centre, size) in [
            (Vec3::new(0.0, -0.5, 0.0), Vec3::new(18.0, 1.0, 14.0)),
            (Vec3::new(0.0, 1.5, 7.0), Vec3::new(18.0, 3.0, 0.4)),
        ] {
            let mut block = Actor::new("Block", "AStaticMeshActor")
                .with_transform(Transform::from_pos_rot_scale(centre, Vec3::ZERO, size));
            block.add_component(
                "Body",
                ComponentKind::RigidBody(RigidBodyComponent {
                    mode: RigidBodyMode::Fixed,
                    ..Default::default()
                }),
            );
            world.spawn_actor(block);
        }
        world.spawn_player_actor("Player", Vec3::new(0.0, 0.95, 4.0));
        world
    }

    fn run(world: &mut World, physics: &mut PhysicsRuntime, input: &InputState, frames: usize) {
        for _ in 0..frames {
            physics.sync_from_world(world);
            physics.update_players(world, input, 1.0 / 60.0);
            physics.step_world(world, 1.0 / 60.0);
        }
    }

    fn player_position(world: &World) -> Vec3 {
        world.find_actor_by_name("Player").unwrap().root_transform.position
    }

    #[test]
    fn the_feet_are_on_the_ground_on_a_floor_and_on_a_slope() {
        for tilt in [0.0_f32, 30.0] {
            let mut world = World::new("Feet");
            let turn = Vec3::new(0.0, 0.0, tilt);
            let mut floor = Actor::new("Floor", "AStaticMeshActor").with_transform(
                Transform::from_pos_rot_scale(Vec3::ZERO, turn, Vec3::new(40.0, 1.0, 40.0)),
            );
            floor.add_component(
                "Body",
                ComponentKind::RigidBody(RigidBodyComponent {
                    mode: RigidBodyMode::Fixed,
                    ..Default::default()
                }),
            );
            world.spawn_actor(floor);
            world.spawn_player_actor("Player", Vec3::new(0.0, 2.5, 0.0));
            run(&mut world, &mut PhysicsRuntime::new(), &InputState::default(), 180);
            let at = player_position(&world);
            let actor = world.local_player().unwrap();
            let player = actor.components.iter().find_map(|c| match &c.kind {
                ComponentKind::Player(p) => Some(p),
                _ => None,
            });
            let player = player.unwrap();
            let feet = at.y - player.height * 0.5 - player.feet_gap;
            let ground = at.x * tilt.to_radians().tan() + 0.5 / tilt.to_radians().cos();
            // A little deeper on the slope, for the lower end of the feet.
            assert!((-0.07..0.002).contains(&(feet - ground)), "{tilt}: {}", feet - ground);
        }
    }

    #[test]
    fn player_stands_on_floor_walks_and_stops_at_wall() {
        let mut world = test_room();
        let mut physics = PhysicsRuntime::new();
        let mut input = InputState::default();
        run(&mut world, &mut physics, &input, 60);
        let start = player_position(&world);
        assert!((start.y - 0.9).abs() < 0.1, "not standing on floor: {start}");

        input.set_key("S", true);
        run(&mut world, &mut physics, &input, 240);
        let end = player_position(&world);
        // Wall face is at z = 6.8 and the capsule radius is 0.35.
        assert!(end.z > start.z + 1.0 && end.z < 6.5, "bad stop: {end}");
        assert!((end.y - 0.9).abs() < 0.1, "left the floor: {end}");
    }

    #[test]
    fn mouse_turns_player_and_movement_follows() {
        let mut world = test_room();
        let mut physics = PhysicsRuntime::new();
        let mut input = InputState::default();
        world
            .find_actor_by_name_mut("Player")
            .unwrap()
            .add_component("Flashlight", ComponentKind::SpotLight(Default::default()));
        // 750 counts * 0.12 deg = 90 degrees to the right, facing +X; 250 counts = 30 up.
        input.mouse_delta.x = 750.0;
        input.mouse_delta.y = -250.0;
        run(&mut world, &mut physics, &input, 1);
        input.clear_frame_deltas();
        for comp in &world.find_actor_by_name("Player").unwrap().components {
            if let Some(scene) = comp.kind.scene_component() {
                let pitch = scene.relative_transform.rotation_deg.x;
                assert!((pitch - 30.0).abs() < 1e-3, "{} pitch {pitch}", comp.name);
            }
        }
        let start = player_position(&world);
        input.set_key("W", true);
        run(&mut world, &mut physics, &input, 30);
        let end = player_position(&world);
        assert!(end.x > start.x + 1.0, "did not walk towards +X: {start} -> {end}");
        assert!((end.z - start.z).abs() < 0.05);
    }

    #[test]
    fn player_jumps_and_lands_again() {
        let mut world = test_room();
        let mut physics = PhysicsRuntime::new();
        let mut input = InputState::default();
        run(&mut world, &mut physics, &input, 30);
        let floor = player_position(&world).y;
        input.set_key("SPACE", true);
        run(&mut world, &mut physics, &input, 8);
        input.set_key("SPACE", false);
        let air = player_position(&world).y;
        assert!(air > floor + 0.25, "did not jump: {floor} -> {air}");
        run(&mut world, &mut physics, &input, 90);
        let land = player_position(&world).y;
        assert!((land - floor).abs() < 0.12, "did not land: {land}");
    }
}
