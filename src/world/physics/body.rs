use std::ops::Range;
use glam::{Mat3, Quat, Vec3};
use crate::InstanceId;
use super::{collide::{Pose, Shape}, contact::Material};
use crate::world::gravity::{Body, Motion};

pub type BodyId = usize;

pub(super) struct Assembly {
    pub(super) published_awake: usize,
    pub parts: Range<usize>,
    pub shapes: Range<usize>,
    pub world: InstanceId,
    pub root: InstanceId,
    pub valid: bool,
    pub invalid_rotation: bool,
    pub radius: f32,
    pub mass: f32,
    /// Multiplies the physical inverse mass to give the joint pose response m^-0.3.
    pub joint_pose_scale: f32,
    pub flight_shape: super::FlightShape,
    pub refresh: bool,
    pub first: bool,
    pub anchored: bool,
    /// True while this anchored body holds conservative placeholder box collider(s) awaiting
    /// lazy convex-hull expansion on first broadphase overlap.
    pub has_deferred: bool,
    pub visual_parts: usize,
    pub prepared: bool,
    pub near: bool,
    pub pair_epoch: u64,
    pub stride: usize,
    pub driven_rate: super::rate::DrivenRate,
    pub rate_change: Option<super::rows::RateChange>,
    pub min_edge: f32,
    pub through: usize,
    pub flight_end: usize,
    pub early_half_step: bool,
    pub flight_drift: crate::world::gravity::FlightDrift,
    pub contact: bool,
    /// Assembly carrying this body across its leg clearance.
    pub support: Option<BodyId>,
    pub constrained: bool,
    pub held: bool,
    pub reframe: bool,
    pub changed: bool,
    pub quiet: f32,
    pub recheck: bool,
    pub resized_asleep: bool,
    /// Duration applied to the last integrated pose correction, including any rate-change trim.
    pub last_pose_dt: f32,
    pub predicted: Motion,
    pub start: Vec3,
    pub start_rot: Quat,
    pub last_linear: Vec3,
    pub last_spin: Vec3,
    /// A single-part SkateboardPlatform assembly's own force (spec/skateboard.md).
    pub board: Option<super::skateboard::Board>,
    /// The board's controller after this frame's free-flight prediction, kept if the prediction is published.
    pub board_flight: Option<super::skateboard::Board>,
}

impl Assembly {
    /// Replace this assembly's contribution to Workspace:GetNumAwakeParts.
    pub fn publish_awake(&mut self, total: &mut usize, count: usize) {
        if self.published_awake != count {
            *total = *total - self.published_awake + count;
            self.published_awake = count;
        }
    }

    /// Studio 0.747 events/awake-visual-members counts every welded follower, including massless visual parts.
    pub fn member_count(&self) -> usize { self.parts.len() + self.visual_parts }
    pub fn clock(&self) -> super::rows::Clock {
        self.driven_rate.clock(super::rows::Clock { stride: self.stride, rate_change: self.rate_change })
    }
}

pub(super) enum FloorGeometry {
    Collider,
    /// One member represents the whole part for rays, including all of its sharp hulls.
    Mesh(Box<MeshFloor>),
    OtherMeshPiece,
    /// A piece of the Terrain's surface, with its cell's material (the Terrain's own Material says nothing of its cells).
    Terrain(crate::reflection::EnumItemId),
}

impl FloorGeometry {
    pub fn material(&self) -> Option<crate::reflection::EnumItemId> {
        if let Self::Terrain(material) = self { Some(*material) } else { None }
    }
}

pub(super) struct MeshFloor {
    pub size: Vec3,
    pub centre: Vec3,
    pub half: Vec3,
}

impl MeshFloor {
    pub fn bind(state: &crate::State, solid: &crate::world::query::Solid, pieces: &mut [Collider]) {
        let Some((first, rest)) = pieces.split_first_mut() else { return };
        let size = solid.half_extents() * 2.0;
        let Some((centre, extent)) = crate::meshes_collision::query_bounds(state, solid.part, size) else { return };
        first.floor_geometry = FloorGeometry::Mesh(Box::new(Self { size, centre, half: extent * 0.5 }));
        for piece in rest { piece.floor_geometry = FloorGeometry::OtherMeshPiece; }
    }
}

pub struct Collider {
    pub body: BodyId,
    pub part: InstanceId,
    pub serial: u32,
    pub entered: u64,
    pub shape: Shape,
    pub(super) floor_geometry: FloorGeometry,
    /// Origin and axes in the part's local frame. Convex pieces of a part have separate poses.
    pub(super) local: Pose,
    pub(super) from_body: Pose,
    pub pose: Pose,
    /// Index in the assembly's flat parts array, also addressing part_pose and part_shapes.
    pub part_index: usize,
    pub centre: Vec3,
    pub half: Vec3,
    pub group: u32,
    pub mask: u32,
    pub collidable: bool,
    pub can_touch: bool,
    pub interested: bool,
    /// Placeholder box collider for an anchored MeshPart whose convex hulls are decoded lazily on
    /// first broadphase overlap.
    pub deferred_mesh: bool,
    pub(super) material: Material,
}

impl Collider {
    pub fn allows(&self, other: &Self) -> bool {
        // An unregistered group has id -1. PhysicsService and WorldRoot queries allow such a pair.
        self.group == 0 || other.group == 0 || self.mask & other.group != 0 && other.mask & self.group != 0
    }
}

#[derive(Default)]
pub(super) struct Velocities {
    pub linear: Vec<Vec3>,
    pub spin: Vec<Vec3>,
}

const NONE: usize = usize::MAX;

#[derive(Default)]
struct Ranges(Vec<Range<usize>>);

impl Ranges {
    fn resize(&mut self, old: Range<usize>, len: usize, end: usize) -> Range<usize> {
        if old.len() == len { return old; }
        self.give(old);
        self.take(len, end)
    }

    fn take(&mut self, len: usize, end: usize) -> Range<usize> {
        if len != 0 && let Some(i) = self.0.iter().position(|r| r.len() >= len) {
            let start = self.0[i].start;
            self.0[i].start += len;
            if self.0[i].is_empty() { self.0.remove(i); }
            start..start + len
        } else { end..end + len }
    }

    fn give(&mut self, mut range: Range<usize>) {
        if range.is_empty() { return; }
        let mut i = self.0.partition_point(|r| r.start < range.start);
        if i > 0 && self.0[i - 1].end == range.start {
            i -= 1;
            range.start = self.0.remove(i).start;
        }
        if i < self.0.len() && self.0[i].start == range.end { range.end = self.0.remove(i).end; }
        self.0.insert(i, range);
    }
}

fn put<T>(items: &mut Vec<T>, at: usize, item: T) {
    if at == items.len() { items.push(item); } else { items[at] = item; }
}

fn cross_matrix(v: Vec3) -> Mat3 {
    Mat3::from_cols(Vec3::new(0.0, v.z, -v.y), Vec3::new(-v.z, 0.0, v.x), Vec3::new(v.y, -v.x, 0.0))
}

/// Solve v = dt * (spin + end_spin(v)) / 2 at fixed world angular momentum.
/// In the two seed-108 wedge takes this removed most of the orientation error on all 29 held-out steps.
fn trapezoidal_turn(spin: Vec3, momentum: Vec3, inverse: Mat3, dt: f32, explicit: Quat) -> Quat {
    const CORRECTIONS: usize = 2;
    let half_dt = 0.5 * dt;
    let end_spin = explicit * (inverse * (explicit.conjugate() * momentum));
    let mut v = (spin + end_spin) * half_dt;
    let mut best = explicit;
    let mut best_error = (v - spin * dt).length_squared();
    let momentum_cross = cross_matrix(momentum);
    for iteration in 0..=CORRECTIONS {
        let turn = Quat::from_scaled_axis(v);
        let rotation = Mat3::from_quat(turn);
        let end_inverse = rotation * inverse * rotation.transpose();
        let end_spin = end_inverse * momentum;
        let residual = v - (spin + end_spin) * half_dt;
        let error = residual.length_squared();
        if error < best_error {
            best = turn;
            best_error = error;
        }
        let angle2 = v.length_squared();
        if iteration == CORRECTIONS || !error.is_finite() || error <= 1e-12 * (1.0 + angle2) { break; }

        // The left Jacobian of exp(v) converts an increment of v to a world-space infinitesimal rotation.
        let (a, b) = if angle2 < 0.0001 {
            (0.5 - angle2 / 24.0, 1.0 / 6.0 - angle2 / 120.0)
        } else {
            let angle = angle2.sqrt();
            let (sin, cos) = angle.sin_cos();
            ((1.0 - cos) / angle2, (angle - sin) / (angle2 * angle))
        };
        let cross = cross_matrix(v);
        let left = Mat3::IDENTITY + cross * a + (cross * cross) * b;
        let derivative = Mat3::IDENTITY - ((end_inverse * momentum_cross - cross_matrix(end_spin)) * left) * half_dt;
        let det = derivative.determinant();
        if !det.is_finite() || det.abs() < 1e-8 { break; }
        let next = v - derivative.inverse() * residual;
        if !next.is_finite() { break; }
        v = next;
    }
    best
}

#[derive(Default)]
pub(super) struct Pieces {
    pub masses: Vec<crate::world::gravity::LocalMass>,
    pub poses: Vec<Pose>,
    pub ranges: Vec<Range<usize>>,
    pub colliders: Vec<Collider>,
}

impl Pieces {
    pub fn clear(&mut self) { self.masses.clear(); self.poses.clear(); self.ranges.clear(); self.colliders.clear(); }
}

#[derive(Default)]
pub(super) struct Bodies {
    pub pair_epoch: u64,
    pub observed: bool,
    pub endpoints: super::endpoint::Endpoints,
    pub mixed: usize,
    pub changes: Vec<super::rows::BodyChange>,
    pub meta: Vec<Assembly>,
    pub parts: Vec<InstanceId>,
    pub part_mass: Vec<crate::world::gravity::LocalMass>,
    pub part_pose: Vec<Pose>,
    pub part_shapes: Vec<Range<usize>>,
    pub shapes: Vec<Collider>,
    pub pos: Vec<Vec3>,
    pub rot: Vec<Quat>,
    pub rot_mat: Vec<Mat3>,
    pub velocity: Velocities,
    pub drive_samples: super::rows::DriveSamples,
    pub before_contact_forces: Velocities,
    pub correction: Velocities,
    pub inv_mass: Vec<f32>,
    pub inv_inertia: Vec<Mat3>,
    local_inverse: Vec<Mat3>,
    local_inertia: Vec<Mat3>,
    pub awake: Vec<BodyId>,
    awake_slot: Vec<usize>,
    vacant: Vec<BodyId>,
    /// Anchored assemblies made since the last frame end, which clears their `first` (physics/mod.rs `anchored_first_frame`).
    pub anchored_born: Vec<BodyId>,
    part_space: Ranges,
    shape_space: Ranges,
    pub by_part: Vec<Option<(InstanceId, BodyId, usize)>>,
    /// Number of live anchored assemblies currently holding deferred mesh placeholder colliders.
    pub deferred_count: usize,
}

#[inline(always)]
fn clean_f32(v: f32) -> bool {
    let bits = v.to_bits();
    (bits & 0x7fff_ffff) < 0x7f80_0000 && bits != 0x8000_0000
}

#[inline]
fn clean_vec3(v: Vec3) -> bool {
    clean_f32(v.x) && clean_f32(v.y) && clean_f32(v.z)
}

#[inline]
fn clean_mat3(m: Mat3) -> bool {
    clean_vec3(m.x_axis) && clean_vec3(m.y_axis) && clean_vec3(m.z_axis)
}

// integrate_pose_from switches to the trapezoidal turn above this squared
// deflection. Walkers hand that case back to the full integrator.
pub(super) const TRAPEZOID: f32 = 1e-12;

impl Bodies {
    pub fn notice(&mut self, body: BodyId, kind: super::rows::BodyChangeKind) {
        if self.observed {
            self.changes.push(super::rows::BodyChange { body, root: self.meta[body].root, kind });
        }
    }

    #[cfg(test)]
    pub fn add(&mut self, world: InstanceId, parts: &[InstanceId], body: Body, anchored: bool) -> BodyId {
        self.install(None, world, parts, body, anchored.then_some(parts[0]), &mut Pieces::default())
    }

    pub fn valid(body: &Body) -> bool {
        body.mass.is_finite() && body.mass > 0.0 && body.mass.recip().is_finite()
            && body.centre.is_finite() && body.inertia.is_finite()
    }

    pub fn install(&mut self, reuse: Option<BodyId>, world: InstanceId, members: &[InstanceId], body: Body,
        anchor: Option<InstanceId>, pieces: &mut Pieces) -> BodyId {
        let anchored = anchor.is_some();
        let id = reuse.or_else(|| self.vacant.pop()).unwrap_or(self.pos.len());
        let old_parts = reuse.map_or(0..0, |id| self.meta[id].parts.clone());
        let old_shapes = reuse.map_or(0..0, |id| self.meta[id].shapes.clone());
        let recheck = reuse.is_some_and(|id| self.meta[id].recheck && !anchored) && self.parts[old_parts.clone()] == *members;
        let quiet = reuse.filter(|_| recheck).map_or(0.0, |id| self.meta[id].quiet);
        let parts = self.part_space.resize(old_parts, members.len(), self.parts.len());
        let shapes = self.shape_space.resize(old_shapes, pieces.colliders.len(), self.shapes.len());
        let valid = Self::valid(&body) && pieces.poses.iter().all(|p| p.pos.is_finite() && p.rot.is_finite());
        let inverse_mass = if valid && !anchored { body.mass.recip() } else { 0.0 };
        let inverse = Self::inverse_inertia(inverse_mass, body.inertia);
        let root = anchor.unwrap_or_else(|| members[0]);
        let previous = reuse.map(|id| &self.meta[id]).filter(|m| m.root == root && m.anchored == anchored);
        let first = previous.is_none_or(|m| m.first);
        let rate_change = previous.and_then(|m| m.rate_change);
        let early_half_step = previous.is_some_and(|m| m.early_half_step);
        put(&mut self.meta, id, Assembly {
            published_awake: 0,
            support: None,
            root, mass: body.mass, joint_pose_scale: if inverse_mass > 0.0 { body.mass.powf(0.7) } else { 1.0 },
            valid, invalid_rotation: false, visual_parts: 0, world, parts: parts.clone(), shapes: shapes.clone(),
            first, anchored, has_deferred: false, refresh: true, prepared: false, near: false, pair_epoch: 0, stride: 1, driven_rate: Default::default(), rate_change, min_edge: f32::INFINITY, through: 0, flight_end: 0, contact: false, constrained: false, held: false,
            reframe: false, changed: false, quiet, recheck, resized_asleep: false, radius: 0.0,
            last_pose_dt: 0.0, flight_shape: super::FlightShape::Other, flight_drift: Default::default(), early_half_step, start: body.centre, start_rot: Quat::IDENTITY, last_linear: Vec3::ZERO, last_spin: Vec3::ZERO, board: None, board_flight: None,
            predicted: Motion { linear: Vec3::ZERO, omega: Vec3::ZERO, moved: Vec3::ZERO, single_position: None, turn: Quat::IDENTITY, centre: None },
        });
        if first && anchored { self.anchored_born.push(id); }
        put(&mut self.pos, id, body.centre);
        put(&mut self.rot, id, Quat::IDENTITY);
        put(&mut self.rot_mat, id, Mat3::IDENTITY);
        put(&mut self.velocity.linear, id, Vec3::ZERO);
        put(&mut self.velocity.spin, id, Vec3::ZERO);
        put(&mut self.before_contact_forces.linear, id, Vec3::ZERO);
        put(&mut self.before_contact_forces.spin, id, Vec3::ZERO);
        put(&mut self.correction.linear, id, Vec3::ZERO);
        put(&mut self.correction.spin, id, Vec3::ZERO);
        put(&mut self.inv_mass, id, inverse_mass);
        put(&mut self.local_inverse, id, inverse);
        put(&mut self.local_inertia, id, body.inertia);
        put(&mut self.inv_inertia, id, inverse);
        put(&mut self.awake_slot, id, NONE);
        for (index, &part) in parts.clone().zip(members) {
            put(&mut self.parts, index, part);
            let slot = part.index as usize;
            if self.by_part.len() <= slot { self.by_part.resize(slot + 1, None); }
            self.by_part[slot] = Some((part, id, index));
        }
        for (index, mass) in parts.clone().zip(pieces.masses.drain(..)) { put(&mut self.part_mass, index, mass); }
        for (index, pose) in parts.clone().zip(pieces.poses.drain(..)) { put(&mut self.part_pose, index, pose); }
        for (index, r) in parts.clone().zip(pieces.ranges.drain(..)) { put(&mut self.part_shapes, index, shapes.start + r.start..shapes.start + r.end); }
        for (index, mut c) in shapes.zip(pieces.colliders.drain(..)) {
            c.body = id;
            c.part_index += parts.start;
            put(&mut self.shapes, index, c);
        }
        if inverse_mass != 0.0 { self.activate(id); }
        id
    }

    pub fn activate(&mut self, id: BodyId) {
        if self.awake_slot[id] == NONE {
            self.awake_slot[id] = self.awake.len();
            self.awake.push(id);
        }
    }

    fn deactivate(&mut self, id: BodyId) {
        let at = std::mem::replace(&mut self.awake_slot[id], NONE);
        if at != NONE {
            self.awake.swap_remove(at);
            if let Some(&moved) = self.awake.get(at) { self.awake_slot[moved] = at; }
        }
    }

    pub fn invalidate(&mut self, id: BodyId) {
        self.meta[id].valid = false;
        self.deactivate(id);
    }

    pub fn compact_awake(&mut self, sleep: &super::sleep::Sleep) {
        let mut i = 0;
        while i < self.awake.len() {
            let id = self.awake[i];
            if sleep.sleeping(id) { self.deactivate(id); } else { i += 1; }
        }
    }

    pub fn visual_count(&mut self, id: BodyId, count: usize) {
        let previous = std::mem::replace(&mut self.meta[id].visual_parts, count);
        if count != 0 && previous == 0 { self.mixed += 1; }
        if count == 0 && previous != 0 { self.mixed -= 1; }
    }

    pub fn retire(&mut self, id: BodyId, reserved: bool) {
        self.visual_count(id, 0);
        self.drive_samples.discard(id);
        self.deactivate(id);
        let m = &mut self.meta[id];
        if m.has_deferred {
            m.has_deferred = false;
            self.deferred_count = self.deferred_count.saturating_sub(1);
        }
        for &part in &self.parts[m.parts.clone()] { self.by_part[part.index as usize] = None; }
        for s in &mut self.shapes[m.shapes.clone()] {
            s.shape = Shape::Box { half: Vec3::ZERO };
            s.floor_geometry = FloorGeometry::Collider;
            s.deferred_mesh = false;
        }
        m.valid = false;
        if !reserved {
            self.part_space.give(std::mem::replace(&mut m.parts, 0..0));
            self.shape_space.give(std::mem::replace(&mut m.shapes, 0..0));
            self.vacant.push(id);
        }
    }

    /// Replaces the collider range of an anchored deferred-mesh body with its expanded real hulls.
    pub fn replace_shapes(&mut self, id: BodyId, pieces: &mut Pieces) {
        let old_shapes = self.meta[id].shapes.clone();
        for s in &mut self.shapes[old_shapes.clone()] {
            s.shape = Shape::Box { half: Vec3::ZERO };
            s.floor_geometry = FloorGeometry::Collider;
            s.deferred_mesh = false;
        }
        let shapes = self.shape_space.resize(old_shapes, pieces.colliders.len(), self.shapes.len());
        let parts = self.meta[id].parts.clone();
        self.meta[id].shapes = shapes.clone();
        if self.meta[id].has_deferred {
            self.meta[id].has_deferred = false;
            self.deferred_count = self.deferred_count.saturating_sub(1);
        }
        for (index, r) in parts.clone().zip(pieces.ranges.drain(..)) {
            put(&mut self.part_shapes, index, shapes.start + r.start..shapes.start + r.end);
        }
        for (index, mut c) in shapes.zip(pieces.colliders.drain(..)) {
            c.body = id;
            c.part_index += parts.start;
            c.deferred_mesh = false;
            put(&mut self.shapes, index, c);
        }
        self.place_shapes(id);
    }

    pub fn find(&self, part: InstanceId) -> Option<BodyId> {
        self.slot(part).map(|(_, id, _)| id)
    }

    pub fn live(&self, id: BodyId) -> bool { self.meta.get(id).is_some_and(|m| m.valid) }

    pub fn slot(&self, part: InstanceId) -> Option<(InstanceId, BodyId, usize)> {
        self.by_part.get(part.index as usize).copied().flatten().filter(|(p, _, _)| *p == part)
    }

    #[inline]
    pub fn place_shapes(&mut self, id: BodyId) {
        let pos = self.pos[id];
        if self.rot[id].to_array().map(f32::to_bits) == Quat::IDENTITY.to_array().map(f32::to_bits) {
            for shape in &mut self.shapes[self.meta[id].shapes.clone()] {
                shape.pose = if clean_vec3(shape.from_body.pos) && clean_mat3(shape.from_body.rot) {
                    Pose { pos: pos + shape.from_body.pos, rot: shape.from_body.rot }
                } else {
                    Pose { pos: pos + Mat3::IDENTITY * shape.from_body.pos, rot: Mat3::IDENTITY * shape.from_body.rot }
                };
            }
        } else {
            let rot = self.rot_mat[id];
            let clean_rot = clean_mat3(rot);
            for shape in &mut self.shapes[self.meta[id].shapes.clone()] {
                shape.pose = if clean_rot && shape.from_body.pos == Vec3::ZERO && shape.from_body.rot == Mat3::IDENTITY {
                    Pose { pos: pos + Vec3::ZERO, rot }
                } else {
                    Pose { pos: pos + rot * shape.from_body.pos, rot: rot * shape.from_body.rot }
                };
            }
        }
    }

    /// Point velocity before this physical interval's gravity and angular damping.
    pub fn incoming_at(&self, id: BodyId, offset: Vec3) -> Vec3 {
        let v = if self.inv_mass[id] == 0.0 { &self.velocity } else { &self.before_contact_forces };
        v.linear[id] + v.spin[id].cross(offset)
    }

    #[inline]
    pub fn momentum(&self, id: BodyId) -> Vec3 {
        self.angular_impulse(id, self.velocity.spin[id])
    }

    pub fn angular_impulse(&self, id: BodyId, delta_world_spin: Vec3) -> Vec3 {
        let r = self.rot_mat[id];
        r * (self.local_inertia[id] * (r.transpose() * delta_world_spin))
    }

    /// Like `angular_impulse`, but through the diagonal of the inertia read in `frame` (a part's
    /// world axes), products of inertia dropped.
    pub fn diagonal_angular_impulse(&self, id: BodyId, frame: Mat3, delta_world_spin: Vec3) -> Vec3 {
        let r = frame.transpose() * self.rot_mat[id];
        let local = r * self.local_inertia[id] * r.transpose();
        let diagonal = Mat3::from_diagonal(Vec3::new(local.x_axis.x, local.y_axis.y, local.z_axis.z));
        frame * (diagonal * (frame.transpose() * delta_world_spin))
    }
    pub fn local_inverse(&self, id: BodyId) -> Mat3 { self.local_inverse[id] }

    /// The body-frame inertia (its principal moments for a single part).
    pub fn local_inertia(&self, id: BodyId) -> Mat3 { self.local_inertia[id] }

    pub fn world_body(&self, id: BodyId) -> Body {
        let r = Mat3::from_quat(self.rot[id]);
        Body { mass: self.meta[id].mass, centre: self.pos[id], inertia: r * self.local_inertia[id] * r.transpose() }
    }

    pub fn set_frame(&mut self, id: BodyId, body: Body) {
        self.meta[id].flight_end = 0;
        if self.meta[id].mass != body.mass {
            self.meta[id].mass = body.mass;
            self.meta[id].joint_pose_scale = if !self.meta[id].anchored && body.mass.is_finite() && body.mass > 0.0 { body.mass.powf(0.7) } else { 1.0 };
        }
        if !self.meta[id].anchored { self.inv_mass[id] = body.mass.recip(); }
        self.pos[id] = body.centre;
        self.rot[id] = Quat::IDENTITY;
        self.rot_mat[id] = Mat3::IDENTITY;
        self.local_inertia[id] = body.inertia;
        let inverse = Self::inverse_inertia(self.inv_mass[id], body.inertia);
        self.local_inverse[id] = inverse;
        self.inv_inertia[id] = inverse;
        self.meta[id].refresh = true;
        self.meta[id].quiet = 0.0;
    }

    fn inverse_inertia(inverse_mass: f32, inertia: Mat3) -> Mat3 {
        if inverse_mass == 0.0 { return Mat3::ZERO; }
        crate::world::gravity::finite_inverse_inertia(inertia).unwrap_or(Mat3::ZERO)
    }

    pub fn rotate(&mut self, id: BodyId, turn: Quat) {
        if turn == Quat::IDENTITY { return; }
        self.orientation(id, (turn * self.rot[id]).normalize());
    }

    /// The acceleration that takes gravity's place for this body: `g` itself unless it is a SkateboardPlatform.
    pub fn own_gravity(&self, id: BodyId, g: Vec3) -> Vec3 {
        match &self.meta[id].board {
            Some(board) => board.acceleration(self.rot_mat[id], g, self.velocity.linear[id], self.meta[id].mass),
            None => g,
        }
    }

    /// Advances a SkateboardPlatform's Steer controller by a solver step of `dt` from the spin at the start of the step.
    /// The impulse goes in after the step's damping: `add_steer`.
    pub fn steer(&mut self, id: BodyId, dt: f32) -> Option<Vec3> {
        let (rotation, spin) = (self.rot_mat[id], self.velocity.spin[id]);
        self.meta[id].board.as_mut()?.steer(rotation, spin, dt)
    }

    pub fn add_steer(&mut self, id: BodyId, impulse: Option<Vec3>) {
        if let Some(impulse) = impulse { self.velocity.spin[id] += self.inv_inertia[id] * impulse; }
    }

    pub fn apply_gravity(&mut self, id: BodyId, g: Vec3, dt: f32) {
        let parts = &self.meta[id].parts;
        let mass = (parts.len() == 1).then(|| (self.meta[id].mass, self.inv_mass[id]));
        self.velocity.linear[id] += crate::world::gravity::gravity_delta(g, dt, mass);
    }

    pub fn integrate_pose(&mut self, id: BodyId, dt: f32) {
        self.integrate_pose_from(id, self.pos[id], dt, dt);
    }

    pub fn integrate_pose_from(&mut self, id: BodyId, origin: Vec3, position_dt: f32, dt: f32) {
        self.meta[id].last_pose_dt = position_dt;
        self.pos[id] = origin + (self.velocity.linear[id] + self.correction.linear[id]) * position_dt;
        let spin = self.velocity.spin[id];
        let scaled = (spin + self.correction.spin[id]) * dt;
        let mut turn = Quat::from_scaled_axis(scaled);
        if turn != Quat::IDENTITY {
            let mut momentum = self.momentum(id);
            if self.meta[id].constrained && !self.meta[id].contact {
                if self.correction.spin[id] == Vec3::ZERO {
                    let deflection = self.inv_inertia[id] * spin.cross(momentum) * (0.5 * dt * dt);
                    if deflection.length_squared() > TRAPEZOID {
                        turn = trapezoidal_turn(spin, momentum, self.inv_inertia[id], dt, turn);
                    }
                } else {
                    // In articulation-frames the pose correction rotates the already projected spin.
                    // Subtract the ordinary physical rotation, which conserves world momentum.
                    let physical = Quat::from_scaled_axis(spin * dt);
                    let correction = turn * physical.conjugate();
                    momentum = correction * momentum;
                }
            }
            self.rotate(id, turn);
            self.velocity.spin[id] = self.inv_inertia[id] * momentum;
        }
        self.place_shapes(id);
    }

    pub fn orientation(&mut self, id: BodyId, rotation: Quat) {
        self.rot[id] = rotation;
        let r = Mat3::from_quat(rotation);
        self.rot_mat[id] = r;
        self.inv_inertia[id] = r * self.local_inverse[id] * r.transpose();
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_physics_angular_impulse_uses_the_current_world_inertia() {
        let mut bodies = Bodies::default();
        let world = InstanceId { index: 0, generation: 1 };
        let part = InstanceId { index: 1, generation: 1 };
        let inertia = Mat3::from_diagonal(Vec3::new(2.0, 3.0, 5.0));
        let id = bodies.add(world, &[part], Body { mass: 2.0, centre: Vec3::ZERO, inertia }, false);
        bodies.orientation(id, Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let spin = Vec3::new(2.0, -3.0, 4.0);
        let impulse = bodies.angular_impulse(id, spin);
        assert!(impulse.abs_diff_eq(Vec3::new(6.0, -6.0, 20.0), 0.00001));
        bodies.velocity.spin[id] = spin;
        assert_eq!(bodies.momentum(id), impulse);
    }

    #[test]
    fn rigid_physics_small_sphere_keeps_finite_angular_response() {
        // Studio 0.747 spring seed 173: the 0.2-stud Ice ball with an off-centre
        // attachment reached -3817.39111 rad/s around Y at PH1 in both native takes.
        let moment = 0.4 * 0.1_f32.powi(2) * (4.0 / 3.0 * std::f32::consts::PI * 0.1_f32.powi(3)) * 0.919;
        for scale in [moment, 1e-18, 1.0, 1e18] {
            let inertia = Mat3::from_diagonal(Vec3::splat(scale));
            let inverse = Bodies::inverse_inertia(1.0, inertia);
            assert!((inverse * (inertia * Vec3::Y)).abs_diff_eq(Vec3::Y, 2e-6));
            assert_eq!(Bodies::inverse_inertia(0.0, inertia), Mat3::ZERO);
        }
        for inertia in [Mat3::ZERO, Mat3::from_diagonal(Vec3::new(moment, 0.0, moment)), Mat3::NAN] {
            assert_eq!(Bodies::inverse_inertia(1.0, inertia), Mat3::ZERO);
        }
    }

    #[test]
    fn rigid_physics_joint_pose_correction_carries_projected_spin() {
        let mut bodies = Bodies::default();
        let world = InstanceId { index: 0, generation: 1 };
        let part = InstanceId { index: 1, generation: 1 };
        let inertia = Mat3::from_diagonal(Vec3::splat(16.0 / 3.0));
        let id = bodies.add(world, &[part], Body { mass: 8.0, centre: Vec3::ZERO, inertia }, false);
        bodies.meta[id].constrained = true;
        // The parallel universal in two Studio 0.747 takes has adjacent samples at ticks 4 and 5.
        let first = Quat::from_xyzw(0.020854205, 0.014972163, -0.10257747, 0.9943937).normalize();
        let next = Quat::from_xyzw(0.029124992, 0.018326089, -0.12739718, 0.9912547).normalize();
        let before = Vec3::new(1.6206509, 1.5084229, 0.26097682);
        let expected = Vec3::new(1.6877705, 1.4202597, 0.31674507);
        let dt: f32 = 1.0 / 240.0;
        let blocked = Vec3::Y.cross(first * Vec3::Y).normalize();
        let projected = (before - blocked * before.dot(blocked)) * (-0.051295 * dt).exp();
        bodies.orientation(id, first);
        bodies.velocity.spin[id] = projected;
        bodies.correction.spin[id] = (next * first.conjugate()).normalize().to_scaled_axis() / dt - projected;
        bodies.integrate_pose(id, dt);
        assert!(bodies.rot[id].dot(next).abs() > 0.9999998);
        assert!(bodies.velocity.spin[id].abs_diff_eq(expected, 0.000003), "spin {:?}", bodies.velocity.spin[id]);
    }

    #[test]
    fn rigid_physics_fast_wedge_matches_the_next_native_pose_at_fixed_angular_momentum() {
        let mut bodies = Bodies::default();
        let world = InstanceId { index: 0, generation: 1 };
        let part = InstanceId { index: 1, generation: 1 };
        let (volume, _, tensor) = crate::world::convex::mass_properties(crate::world::convex::Kind::Wedge, Vec3::new(0.5, 0.75, 0.1));
        let inertia = crate::world::convex::inertia_matrix(&tensor, 0.015 / volume);
        let id = bodies.add(world, &[part], Body { mass: 0.015, centre: Vec3::ZERO, inertia }, false);
        // Both Studio 0.747 seed-108 takes agree at f1 and f2. The torque is in world coordinates.
        let q1 = Quat::from_xyzw(-0.31192268, 0.2718215, 0.50904435, 0.7547789).normalize();
        bodies.orientation(id, q1);
        bodies.meta[id].constrained = true;
        bodies.velocity.spin[id] = Vec3::new(530.61945, -118.80778, 45.74881);
        let mut momentum = bodies.momentum(id);
        assert!(momentum.abs_diff_eq(Vec3::new(0.69967955, -0.08745993, 0.05830662), 0.000002));
        let dt: f32 = 1.0 / 240.0;
        let damping = (-0.051295 * dt).exp();
        let impulse = Vec3::new(24.0, -3.0, 2.0) * dt;
        for _ in 0..4 {
            momentum = momentum * damping + impulse;
            bodies.velocity.spin[id] = bodies.inv_inertia[id] * momentum;
            bodies.integrate_pose(id, dt);
            assert!(bodies.momentum(id).abs_diff_eq(momentum, 0.000002));
        }
        let q2 = Quat::from_xyzw(-0.40476647, 0.33313856, 0.46864334, 0.71102476).normalize();
        let spin2 = Vec3::new(833.83105, -171.39352, 104.19725);
        assert!(bodies.rot[id].angle_between(q2) < 0.002, "orientation {:?}", bodies.rot[id]);
        assert!(bodies.velocity.spin[id].distance(spin2) < 0.25, "angular velocity {:?}", bodies.velocity.spin[id]);
    }

    #[test]
    fn rigid_physics_invalid_mass_has_no_active_or_static_collider() {
        let world = InstanceId { index: 0, generation: 1 };
        let part = InstanceId { index: 1, generation: 1 };
        for mass in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut bodies = Bodies::default();
            let id = bodies.add(world, &[part], Body { mass, centre: Vec3::ZERO, inertia: Mat3::IDENTITY }, false);
            assert!(!bodies.live(id));
            assert_eq!(bodies.inv_mass[id], 0.0);
            assert!(bodies.awake.is_empty());
            assert!(bodies.meta[id].shapes.is_empty());
            assert_eq!(bodies.find(part), Some(id));
        }
    }

    #[test]
    fn rigid_physics_place_shapes_propagates_non_finite_components_like_compose() {
        let world = InstanceId { index: 0, generation: 1 };
        let part = InstanceId { index: 1, generation: 1 };
        let mut bodies = Bodies::default();
        let id = bodies.add(world, &[part], Body { mass: 1.0, centre: Vec3::new(1.0, 2.0, 3.0), inertia: Mat3::IDENTITY }, false);
        bodies.shapes.push(Collider {
            part,
            serial: part.index,
            entered: 0,
            collidable: true,
            can_touch: true,
            interested: false,
            deferred_mesh: false,
            body: id,
            shape: Shape::Ball { r: 1.0 },
            floor_geometry: FloorGeometry::Collider,
            local: Pose::IDENTITY,
            from_body: Pose { pos: Vec3::new(f32::NAN, 128.0, 12.0), rot: Mat3::IDENTITY },
            pose: Pose::IDENTITY,
            part_index: 0,
            centre: Vec3::ZERO,
            half: Vec3::ONE,
            group: 0,
            mask: u32::MAX,
            material: Material::from_properties([1.0, 0.3, 0.5, 1.0, 1.0, 0.0]),
        });
        bodies.meta[id].shapes = 0..1;
        bodies.place_shapes(id);
        let expected = Pose { pos: bodies.pos[id], rot: Mat3::from_quat(bodies.rot[id]) }.compose(bodies.shapes[0].from_body);
        assert!(bodies.shapes[0].pose.pos.x.is_nan() && expected.pos.x.is_nan());
        assert!(bodies.shapes[0].pose.pos.y.is_nan() && expected.pos.y.is_nan());
        assert!(bodies.shapes[0].pose.pos.z.is_nan() && expected.pos.z.is_nan());

        bodies.shapes[0].from_body = Pose::IDENTITY;
        bodies.orientation(id, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0));
        bodies.place_shapes(id);
        assert!(bodies.shapes[0].pose.pos.x.is_nan() && bodies.shapes[0].pose.pos.y.is_nan() && bodies.shapes[0].pose.pos.z.is_nan());
    }
}
