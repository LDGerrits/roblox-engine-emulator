//! Free flight: an assembly in the Workspace with no anchored part and nothing that can collide flies from the
//! simulation step after it is there, as Roblox's physics moves it (play mode only: edit mode simulates nothing): under
//! Workspace.Gravity, at the velocity and with the spin a script gives any of its parts (AssemblyLinearVelocity or the legacy
//! Velocity, AssemblyAngularVelocity or RotVelocity; ApplyImpulse, ApplyImpulseAtPosition and ApplyAngularImpulse take effect
//! at its next step).
//!
//! Measured in a playing client (Studio 0.744; notes/macro flyprobe.luau, bodyprobe.luau): each step updates the
//! velocity, then moves the assembly by it (semi-implicit Euler), four steps of 1/240 s in an assembly's first simulated
//! frame and one of 1/60 s a frame after: a dropped part, a thrown spinning cube, a thrown spinning brick and a thrown welded
//! pair follow it within 0.0001 studs over their first ten frames, where the exact parabola r-engine flew was 0.25 studs off. A
//! velocity set on either part of a welded pair flies the pair; one set before the part is in the Workspace holds. Spin
//! turns an assembly about its centre of mass as a free rigid body: its angular momentum is kept while its inertia turns
//! with it, and decays 5.2% a second (a 2-stud cube spun at 6 rad/s read 5.995, 5.990, 5.903 and 5.800 at its 2nd, 3rd, 20th
//! and 40th frames). Mass is volume times density, CustomPhysicalProperties' or else the Material's (Plastic 0.7, Slate
//! 2.691, Metal 7.85, a 0.1-stud cube 0.0007, no minimum), a Ball's volume a sphere's, a mesh-less MeshPart's its box; a
//! Massless part's Mass reads 0 and adds nothing to its assembly's, but as the assembly's root (alone, anchored, the best of an
//! all-Massless assembly) or outside every world, where it weighs what it would (Studio 0.747, tools/parity/probes/
//! assembly_mass.luau, as an anchored assembly's AssemblyMass reading inf). An impulse is divided by the assembly's mass, an angular
//! one by its inertia (a cube's spin from ApplyAngularImpulse(m * (0, 4, 0)) read 6 rad/s less one frame's decay), and both
//! add to a velocity a script set.
//!
//! Measured in a capture Studio (presence, 2026-10-17): a 4 x 1 x 4 unanchored CanCollide-false Part
//! parented to the Workspace by a playtest's client, and an effect scene cloned there by the
//! client (its unanchored scene mesh), fall from their first frame at 196.2 studs/s² (37.5 studs
//! at 0.62 s, 99.8 at 0.99), near the character, 600 and 2,000 studs off, 2,048 up, the camera on
//! them or not; Run mode (the server) alike.
//!
//! A place that streams (Workspace.StreamingEnabled) simulates only near its replication foci: with
//! it on, the same client parts stand still 2,900 studs off and 1,104 off (StreamingTargetRadius
//! 1,024) and fall 905 off, the camera and its Focus moved onto them or not. The foci here: the
//! local character's PrimaryPart (else HumanoidRootPart), Player.ReplicationFocus and the parts
//! Player:AddReplicationFocus adds (a server sets them; a harness stands in); with none, nothing is
//! held (not measured). How far (`reach`, measured 2026-10-17 in a playtest client of a place with
//! StreamingTargetRadius 400, PauseOutsideLoadedArea, Opportunistic): an assembly whose bounding
//! sphere starts about a focus simulates while its centre's distance plus its radius stays within
//! the target radius cut to a whole 64 studs (384) for the character and a ReplicationFocus part, 32
//! less (352) for an added focus, and then stands still keeping its velocity (cubes 100-400 studs
//! froze at 384.0-384.15 and 351.6-352.3; an effect's 400-stud sphere cage about its focus anchor
//! falls 5.9 studs in 0.21 s in Studio, another's, 170, about 205); one that
//! starts clear of every focus falls on wherever it goes (4-stud cubes 300-380 out and a 200-stud one
//! 200 out past 530), and starts within that reach about the character (380 out does, 390 does not),
//! within the target radius about an added focus (400 out does).
//!
//! A server simulates every assembly, streaming or not: holding to foci is a client's (measured
//! 2026-11-30 on Roblox 0.747 server, a place with the game's streaming settings and one
//! without, four sessions: 4-stud cubes 600 studs over the character, beside a focus the server
//! added 3,000 studs off, 4,200 and 12,700 studs from every focus, a welded pair and mesh-less
//! MeshParts grown 4 and 70 times their InitialSize all fell alike from the same frame, owned by the
//! server; their client, as measured before, held its own copies past its reach and never received
//! the far ones).
//!
//! LockedToPart particles do not follow what physics moves (measured: four locked particles, their
//! emitters enabled or not, TimeScale 1 or 0.125, stayed where they were while their parts fell 27
//! studs; a CFrame write carries them): the recorder marks a part's motion from the frame physics
//! first moved it (`physicsFrom`), and a renderer leaves its locked particles behind from there.
//!
//! Not modelled: collisions (an assembly with a part that can collide stays where it is, as before), Humanoids (a part
//! beside one), constraints and body movers under its parts, FallenPartsDestroyHeight; the steps a client adds when a frame runs long (five 1/240 s steps in a slow
//! first frame) or the 1/120 s ones its adaptive stepping gave a fast thrown part for a while in one session; and a thrown
//! part without spin that took half a frame more of gravity on its third frame in one session (0.12 studs by its 11th).
//! With physics enabled, part_body uses a mesh's saved mass properties or those of its EditableMesh.
//! A mesh-less part and a saved mesh without mass fields take their mass and inertia from Size.

mod compound;
pub(super) use compound::CompoundMass;

use std::rc::Rc;

use mlua::prelude::*;

use glam::{Affine3A, Mat3, Quat, Vec3};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{frame, joints};
use rbx_dom_weak::types::Variant;

use crate::{ClassId, Engine, Hooks, InstanceId, NameId, Reflection, State, reflection::EnumItemId, value::Value};

/// Names and classes, resolved once at install.
pub(super) struct Setup {
    anchored: NameId,
    can_collide: NameId,
    cframe: NameId,
    velocity: NameId,
    gravity: NameId,
    streaming: Option<NameId>,
    radius: Option<NameId>,
    character: Option<NameId>,
    primary_part: Option<NameId>,
    focus: Option<NameId>,
    mesh_id: Option<NameId>,
    size: Option<NameId>,
    initial_size: Option<NameId>,
    mesh_part: Option<ClassId>,
    base_part: ClassId,
    world_root: ClassId,
    workspace: ClassId,
    humanoid: Option<ClassId>,
    attachment: Option<ClassId>,
    /// Constraint, BodyMover: what pushes an assembly besides gravity
    movers: Vec<ClassId>,
    assembly_linear: Option<NameId>,
    assembly_angular: Option<NameId>,
    rot_velocity: Option<NameId>,
    material: Option<NameId>,
    custom_physical: Option<NameId>,
    /// What a part's MaterialVariant resolves through (derived::material_variant_properties).
    variant: Option<crate::derived::VariantNames>,
    massless: Option<NameId>,
    shape: Option<NameId>,
    /// Material defaults in the order returned by PhysicalProperties.new(material).
    materials: FxHashMap<EnumItemId, [f32; 6]>,
    ball: Option<EnumItemId>,
    cylinder: Option<EnumItemId>,
    wedge_shape: Option<EnumItemId>,
    corner_shape: Option<EnumItemId>,
    wedge_part: Option<ClassId>,
    corner_part: Option<ClassId>,
}

// Values for the DOM parts that have published motion. Page the slot index so a late-created loose
// part in a large static scene needs just one page. Live values themselves remain dense.
const PART_PAGE: usize = 128;

#[derive(Default)]
struct PartMap<T> {
    pages: Vec<Option<Box<[u32; PART_PAGE]>>>,
    rows: Vec<(InstanceId, T)>,
}

impl<T> PartMap<T> {
    fn index(&self, id: &InstanceId) -> Option<usize> {
        let slot = id.index as usize;
        let page = self.pages.get(slot / PART_PAGE)?.as_deref()?;
        let row = page[slot % PART_PAGE].checked_sub(1)? as usize;
        (self.rows[row].0 == *id).then_some(row)
    }

    fn get(&self, id: &InstanceId) -> Option<&T> { self.index(id).map(|row| &self.rows[row].1) }
    fn contains_key(&self, id: &InstanceId) -> bool { self.index(id).is_some() }
    fn is_empty(&self) -> bool { self.rows.is_empty() }
    fn len(&self) -> usize { self.rows.len() }
    fn keys(&self) -> impl Iterator<Item = &InstanceId> { self.rows.iter().map(|(id, _)| id) }

    fn remove(&mut self, id: &InstanceId) -> Option<T> {
        let row = self.index(id)?;
        let slot = id.index as usize;
        self.pages[slot / PART_PAGE].as_mut()?[slot % PART_PAGE] = 0;
        let (_, value) = self.rows.swap_remove(row);
        if let Some((moved, _)) = self.rows.get(row) {
            let slot = moved.index as usize;
            self.pages[slot / PART_PAGE].as_mut().expect("live part page")[slot % PART_PAGE] = row as u32 + 1;
        }
        Some(value)
    }
}

impl<T: Default> PartMap<T> {
    fn get_or_default(&mut self, id: InstanceId) -> &mut T {
        let slot = id.index as usize;
        let page = slot / PART_PAGE;
        if page >= self.pages.len() { self.pages.resize_with(page + 1, || None); }
        let page = self.pages[page].get_or_insert_with(|| Box::new([0; PART_PAGE]));
        let index = &mut page[slot % PART_PAGE];
        if *index == 0 {
            self.rows.push((id, T::default()));
            *index = self.rows.len() as u32;
        }
        let (owner, value) = &mut self.rows[*index as usize - 1];
        if *owner != id {
            *owner = id;
            *value = T::default();
        }
        value
    }

    fn insert(&mut self, id: InstanceId, value: T) { *self.get_or_default(id) = value; }
}

#[cfg(test)]
mod part_map_tests {
    use super::*;

    #[test]
    fn published_motion_follows_a_reused_slot_and_a_moved_dense_row() {
        let a = InstanceId { index: 3, generation: 1 };
        let b = InstanceId { index: 100_003, generation: 7 };
        let next = InstanceId { generation: 8, ..b };
        let mut map = PartMap::<u8>::default();
        map.insert(a, 2);
        map.insert(b, 5);
        assert_eq!(map.remove(&a), Some(2));
        assert_eq!(map.get(&b), Some(&5));
        assert_eq!(*map.get_or_default(next), 0);
        assert_eq!(map.remove(&b), None);
        assert_eq!(map.keys().copied().collect::<Vec<_>>(), [next]);
        assert_eq!(map.remove(&next), Some(0));
        assert!(map.is_empty());
    }
}

/// The free-fall state of one engine (in [`State`]).
#[derive(Default)]
pub struct Gravity {
    pub(super) setup: Option<Rc<Setup>>,
    // The last unshared CFrame removed by write-back. Script and recorder snapshots retain their own values.
    frame_spare: Option<Rc<Variant>>,
    /// Whether the parts already in the Workspace at the first step have been listed
    pub(super) scanned: bool,
    /// Unanchored parts that entered the Workspace, in order (checked each step)
    loose: Vec<InstanceId>,
    listed: FxHashSet<InstanceId>,
    /// Each falling part's assembly linear velocity and world spin. Presence marks its first step complete.
    flight: PartMap<(Vec3, Vec3)>,
    /// Falling parts something else moved too (a script's CFrame write, a joint carrying them)
    steered: PartMap<()>,
    /// While the step writes its own moves
    stepping: bool,
    /// Player:AddReplicationFocus, in order, scoped to the player that requested each part.
    added: Vec<(InstanceId, InstanceId)>,
    /// Server: the places Player:RequestStreamAroundAsync named, by player, with the frame each stops being a focus
    requested: Vec<(InstanceId, Vec3, u64)>,
    /// Falling parts whose assembly started about a focus (held to its reach)
    bounded: PartMap<()>,
    /// Impulses applied since the last step, by part: linear (ApplyImpulse) and angular
    impulses: PartMap<PendingImpulse>,
    /// Each part's own motion, as a client's physics body keeps it: the velocity of its position and the spin. A velocity write
    /// sets its assembly root's ([`assign`]), a simulation step each part's it moves ([`fly`]); none reads zero. An assembly reads its
    /// motion from its root's, so a part that leaves its root's assembly, or becomes its assembly's root, takes what its own body
    /// holds ([`assemblies_changed`])
    bodies: PartMap<(Vec3, Vec3)>,
    /// The parts whose velocities, spin or body are not all zero (world/joints.rs `motion` follows whether there is any)
    moving: PartMap<()>,
    /// The parts a client works out again at the next read of where one is or how it moves ([`placed_read`]), and why: [`STALE_STEP`]
    /// (a simulation step moved its assembly), [`STALE_MOTION`] (a velocity write, a join, a split or a re-root changed its assembly's
    /// motion, so its body may not hold it)
    stale: PartMap<u8>,
    /// Reusable per-step scratch buffers ([`step`])
    step_candidates: Vec<InstanceId>,
    step_visited: Vec<(u32, u32)>,
    step_epoch: u32,
    step_humanoid: FxHashMap<InstanceId, bool>,
    step_gone: Vec<InstanceId>,
    step_foci: Vec<Focus>,
    step_spheres: Vec<(Vec3, f32)>,
}

/// A part a simulation step moved: its place and motion are worked out again at its next placed read ([`Gravity::stale`])
const STALE_STEP: u8 = 1;
/// A part whose assembly's motion changed: its next placed read keeps the root's motion in its body ([`Gravity::stale`])
const STALE_MOTION: u8 = 2;

impl Gravity {
    /// Whether the physics step is currently publishing moves.
    #[inline]
    pub(crate) fn is_stepping(&self) -> bool {
        self.stepping
    }

    /// As while a step is under way.
    #[cfg(test)]
    pub(crate) fn set_stepping(&mut self, on: bool) {
        self.stepping = on;
    }

    /// Whether physics has moved a part.
    pub fn moved(&self, id: InstanceId) -> bool {
        self.flight.contains_key(&id)
    }

    /// Whether a part physics moves was also moved by something else since.
    pub fn steered(&self, id: InstanceId) -> bool {
        self.steered.contains_key(&id)
    }
}

pub fn install(engine: &Rc<Engine>) {
    let reflection = &engine.reflection;
    let name = |text: &str| reflection.name_id(text);
    let class = |text: &str| reflection.class_id(text);
    let (Some(anchored), Some(can_collide), Some(cframe), Some(velocity), Some(gravity), Some(base_part), Some(world_root), Some(workspace)) = (
        name("Anchored"), name("CanCollide"), name("CFrame"), name("Velocity"), name("Gravity"),
        class("BasePart"), class("WorldRoot"), class("Workspace"),
    ) else {
        return;
    };
    let setup = Rc::new(Setup {
        anchored,
        can_collide,
        cframe,
        velocity,
        gravity,
        streaming: name("StreamingEnabled"),
        radius: name("StreamingTargetRadius"),
        character: name("Character"),
        primary_part: name("PrimaryPart"),
        focus: name("ReplicationFocus"),
        mesh_id: name("MeshId"),
        size: name("Size"),
        initial_size: name("InitialSize"),
        mesh_part: class("MeshPart"),
        base_part,
        world_root,
        workspace,
        humanoid: class("Humanoid"),
        attachment: class("Attachment"),
        movers: ["Constraint", "BodyMover"].iter().filter_map(|text| class(text)).collect(),
        assembly_linear: name("AssemblyLinearVelocity"),
        assembly_angular: name("AssemblyAngularVelocity"),
        rot_velocity: name("RotVelocity"),
        material: name("Material"),
        custom_physical: name("CustomPhysicalProperties"),
        variant: crate::derived::VariantNames::of(reflection),
        massless: name("Massless"),
        shape: name("Shape"),
        materials: crate::derived::MATERIAL_PHYSICAL_PROPERTIES.iter().filter_map(|&(name, values)| reflection.enum_item("Material", name).map(|id| (id, values))).collect(),
        ball: reflection.enum_item("PartType", "Ball"),
        cylinder: reflection.enum_item("PartType", "Cylinder"),
        wedge_shape: reflection.enum_item("PartType", "Wedge"),
        corner_shape: reflection.enum_item("PartType", "CornerWedge"),
        wedge_part: class("WedgePart"),
        corner_part: class("CornerWedgePart"),
    });
    engine.state.borrow_mut().gravity.setup = Some(setup.clone());
    let body_setup = setup.clone();
    let mut hooks = engine.hooks.borrow_mut();
    let entered = setup.clone();
    let legacy_flight = !engine.options.physics || engine.options.edit_mode();
    let reflection_for_parent = engine.reflection.clone();
    hooks.hierarchy_changed.push(Box::new(move |state, id, old, new| {
        // (a tree that was in the Workspace's world already, once the first step listed what was there, holds nothing to list:
        // its loose parts were listed as they came, or as they were let go there, and a step drops only what left or was anchored)
        let stayed = state.gravity.scanned
            && old.is_some_and(|old| {
                let Some(instance) = state.dom.get(old) else { return false };
                let world = if reflection_for_parent.class(instance.class).is_a(entered.world_root) {
                    Some(old)
                } else {
                    super::world_root_of(state, &reflection_for_parent, entered.world_root, old)
                };
                world.is_some_and(|world| reflection_for_parent.class(state.dom.at(world).class).is_a(entered.workspace))
            });
        if new.is_some() && !stayed && in_workspace(state, &reflection_for_parent, &entered, id) {
            let mut nodes = vec![id];
            nodes.extend(state.dom.descendants(id));
            for node in nodes {
                if legacy_flight {
                    note(state, &reflection_for_parent, &entered, node);
                }
                // (a Humanoid's state machine starts over)
                super::humanoid::entered(state, &reflection_for_parent, node, node != id);
            }
        }
    }));
    let reflection_for_property = engine.reflection.clone();
    if legacy_flight {
        let setup_anchored = setup.clone();
        let reflection_anchored = reflection_for_property.clone();
        hooks.add_property_hook_for(&[setup.anchored], Box::new(move |state, id, _| {
            if in_workspace(state, &reflection_anchored, &setup_anchored, id) {
                note(state, &reflection_anchored, &setup_anchored, id);
            }
        }));
    }
    let mut watched = Vec::with_capacity(5);
    watched.extend([setup.cframe, setup.velocity]);
    watched.extend([setup.assembly_linear, setup.assembly_angular, setup.rot_velocity].into_iter().flatten());
    hooks.add_gravity_stepping_property_hook(&watched, Box::new(move |state, id, name| {
        if state.gravity.stepping {
            return;
        }
        if legacy_flight && name == setup.anchored && in_workspace(state, &reflection_for_property, &setup, id) {
            note(state, &reflection_for_property, &setup, id);
        } else if name == setup.cframe && state.gravity.flight.contains_key(&id) {
            state.gravity.steered.insert(id, ());
        } else if name == setup.velocity || Some(name) == setup.assembly_linear {
            assign(state, &reflection_for_property, &setup, id, name, false);
        } else if Some(name) == setup.assembly_angular || Some(name) == setup.rot_velocity {
            assign(state, &reflection_for_property, &setup, id, name, true);
        }
    }));
    hooks.instance_freed.push(Box::new(|state, id| {
        state.ownership.forget(id);
        let gravity = &mut state.gravity;
        if gravity.listed.remove(&id) {
            gravity.loose.retain(|&part| part != id);
        }
        gravity.flight.remove(&id);
        gravity.steered.remove(&id);
        gravity.bounded.remove(&id);
        gravity.impulses.remove(&id);
        gravity.added.retain(|&(owner, focus)| owner != id && focus != id);
        gravity.bodies.remove(&id);
        gravity.stale.remove(&id);
        if gravity.moving.remove(&id).is_some() {
            state.joints.motion = !state.gravity.moving.is_empty();
        }
    }));
    drop(hooks);
    install_body(engine, &body_setup);

    // Player:AddReplicationFocus / RemoveReplicationFocus: the server's extra foci, which a harness calls in the client
    let Some(player_class) = reflection.class_id("Player") else { return };
    let mut behaviors = engine.behaviors.borrow_mut();
    if let Some(add) = name("AddReplicationFocus") {
        behaviors.add_method(player_class, add, crate::services::method(|_, engine, player, args| {
            if let Some(part) = args.instance(1) {
                let mut state = engine.state.borrow_mut();
                if !state.gravity.added.contains(&(player, part)) {
                    state.gravity.added.push((player, part));
                    if let Some(log) = state.loopback_log.as_mut() {
                        log.push(crate::loopback::replicate::Change::Focus);
                    }
                }
            }
            Ok(crate::lua::none())
        }));
    }
    if let Some(remove) = name("RemoveReplicationFocus") {
        behaviors.add_method(player_class, remove, crate::services::method(|_, engine, player, args| {
            if let Some(part) = args.instance(1) {
                let mut state = engine.state.borrow_mut();
                state.gravity.added.retain(|&pair| pair != (player, part));
                if let Some(log) = state.loopback_log.as_mut() {
                    log.push(crate::loopback::replicate::Change::Focus);
                }
            }
            Ok(crate::lua::none())
        }));
    }
}

/// Whether an instance is in the Workspace's own world (not a WorldModel's): its nearest WorldRoot, from the homes the dom
/// keeps (world/mod.rs world_root_of), is a Workspace. No walk up the tree, so each step asks it of every loose part.
fn in_workspace(state: &State, reflection: &Reflection, setup: &Setup, id: InstanceId) -> bool {
    super::world_root_of(state, reflection, setup.world_root, id).is_some_and(|world| reflection.class(state.dom.at(world).class).is_a(setup.workspace))
}

/// Lists an unanchored part for the step.
fn note(state: &mut State, reflection: &Reflection, setup: &Setup, id: InstanceId) {
    if !reflection.class(state.dom.at(id).class).is_a(setup.base_part) || state.dom.boolean(id, setup.anchored) != Some(false) {
        return;
    }
    if state.gravity.listed.insert(id) {
        state.gravity.loose.push(id);
    }
}

/// Whether anything but gravity acts on a part: it can collide, sits beside a Humanoid, or holds a
/// constraint or body mover (on itself or an attachment of it). `beside_humanoid` keeps, for one step, whether
/// each parent asked about holds a Humanoid, so a step looks through a parent's children once however many loose
/// parts it holds.
fn held(state: &State, reflection: &Reflection, setup: &Setup, part: InstanceId, beside_humanoid: &mut FxHashMap<InstanceId, bool>) -> bool {
    if state.dom.boolean(part, setup.can_collide) != Some(false) {
        return true;
    }
    if let (Some(humanoid), Some(parent)) = (setup.humanoid, state.dom.parent_of(part))
        && *beside_humanoid.entry(parent).or_insert_with(|| state.dom.find_child_of_class(parent, humanoid).is_some()) {
        return true;
    }
    let mover = |id: InstanceId| {
        let class = reflection.class(state.dom.at(id).class);
        setup.movers.iter().any(|&kind| class.is_a(kind))
    };
    state.dom.children_of(part).iter().any(|&child| {
        mover(child)
            || setup.attachment.is_some_and(|attachment| reflection.class(state.dom.at(child).class).is_a(attachment))
                && state.dom.children_of(child).iter().any(|&inner| mover(inner))
    })
}

/// A MeshPart without a mesh grown to 5 times its InitialSize or more on any axis, which a streaming
/// place's client never simulates (measured: an effect's FX.Emit part, saved mesh-less at InitialSize 1 and
/// Size 70, cloned in a streaming playtest's client, stands still at 70, 48, 5 and 70 x 1 x 1 and falls
/// at 4.5, 4 and 2, beside the character or 2,000 studs off once a focus reaches it, where a new
/// MeshPart of 70 and Parts of 70 fall; without streaming it falls).
fn unsimulated_in_stream(state: &State, setup: &Setup, part: InstanceId) -> bool {
    let (Some(mesh_part), Some(mesh_id), Some(size), Some(initial)) = (setup.mesh_part, setup.mesh_id, setup.size, setup.initial_size) else {
        return false;
    };
    if state.dom.at(part).class != mesh_part {
        return false;
    }
    let meshless = match state.dom.raw_get(part, mesh_id) {
        None => true,
        Some(value) => value.as_str().is_some_and(|text| text.is_empty()),
    };
    if !meshless {
        return false;
    }
    let vector = |value: Option<&Value>| match value {
        Some(Value::Vector3(v)) => Some(Vec3::new(v.x, v.y, v.z)),
        _ => None,
    };
    let (Some(initial), Some(size)) = (vector(state.dom.raw_get(part, initial)), vector(state.dom.raw_get(part, size))) else {
        return false;
    };
    initial.max_element() > 0.0 && (size / initial.max(Vec3::splat(1e-6))).max_element() >= 5.0
}

/// A replication focus and how far its streamed area holds an assembly's bounding sphere.
pub(super) struct Focus {
    at: Vec3,
    /// An assembly starting with its bounding sphere about this focus simulates while its centre's
    /// distance plus its radius stays within this
    reach: f32,
    /// Player:AddReplicationFocus's: an assembly clear of it starts while its centre is within the
    /// target radius (the character's and Player.ReplicationFocus's start within `reach`)
    added: bool,
}

/// Where a streaming place simulates: its foci and target radius (None: everywhere). The character's
/// and Player.ReplicationFocus's reach is StreamingTargetRadius cut down to a whole 64 studs, an added
/// focus's 32 less (measured in a playtest client of a streaming place: target 400 holds
/// bounding spheres to 384 about the character and a ReplicationFocus part, 352 about one
/// AddReplicationFocus adds; target 1,024 to 1,024). A server simulates everywhere (module documentation).
pub(super) fn reach(state: &State, reflection: &Reflection, setup: &Setup, engine: &Engine, foci: &mut Vec<Focus>) -> Option<f32> {
    foci.clear();
    let world = engine.world();
    let streams = setup.streaming.is_some_and(|name| state.dom.boolean(world.workspace, name) == Some(true));
    if !streams || engine.options.server() {
        return None;
    }
    let radius = setup.radius.and_then(|name| state.dom.number(world.workspace, name)).unwrap_or(1024.0) as f32;
    let whole = (radius / 64.0).floor() * 64.0;
    let position = |id: InstanceId| {
        let alive = state.dom.get(id).is_some_and(|instance| reflection.class(instance.class).is_a(setup.base_part));
        alive.then(|| Vec3::from(frame::affine_of(state.dom.raw_get(id, setup.cframe)).translation))
    };
    let reference = |id: InstanceId, name: Option<NameId>| name.and_then(|name| state.dom.raw_get(id, name)).and_then(|value| value.as_instance());
    if let Some(player) = world.local_player {
        if let Some(character) = reference(player, setup.character).filter(|&id| state.dom.get(id).is_some()) {
            let root = reference(character, setup.primary_part).or_else(|| state.dom.find_child(character, b"HumanoidRootPart"));
            foci.extend(root.and_then(position).map(|at| Focus { at, reach: whole, added: false }));
        }
        foci.extend(reference(player, setup.focus).and_then(position).map(|at| Focus { at, reach: whole, added: false }));
    }
    foci.extend(state.gravity.added.iter().filter(|&&(player, _)| Some(player) == world.local_player).filter_map(|&(_, id)| position(id)).map(|at| Focus { at, reach: whole - 32.0, added: true }));
    (!foci.is_empty()).then_some(radius)
}

/// The places Player:RequestStreamAroundAsync has the server stream around for `player` now ([`request_focus`])
pub(crate) fn requested_foci(state: &State, player: InstanceId) -> impl Iterator<Item = Vec3> + '_ {
    let now = state.sched.heartbeat_count;
    state.gravity.requested.iter().filter(move |&&(owner, _, until)| owner == player && until > now).map(|&(_, at, _)| at)
}

/// Player:RequestStreamAroundAsync on a server: `at` is a focus of the player's for a while ("The effect of this call will be
/// temporary", Roblox's documentation, which names no length: 10 seconds here)
pub(crate) fn request_focus(engine: &Engine, player: InstanceId, at: Vec3) {
    let mut state = engine.state.borrow_mut();
    let now = state.sched.heartbeat_count;
    state.gravity.requested.retain(|&(_, _, until)| until > now);
    state.gravity.requested.push((player, at, now + 600));
    if let Some(log) = state.loopback_log.as_mut() {
        log.push(crate::loopback::replicate::Change::Focus);
    }
}

/// Server replication uses the same additional focus parts as client simulation.
pub(crate) fn added_foci(state: &State, player: InstanceId) -> impl Iterator<Item = InstanceId> + '_ {
    state.gravity.added.iter().filter_map(move |&(owner, part)| (owner == player).then_some(part))
}

/// An assembly's bounding sphere: each part's is its centre and half its Size's diagonal, whatever its
/// rotation (a turned sphere cage starts as its unturned size does); several are wrapped about
/// their centres' middle.
fn bounds(state: &State, setup: &Setup, component: &[InstanceId], spheres: &mut Vec<(Vec3, f32)>) -> (Vec3, f32) {
    spheres.clear();
    for &part in component {
        let centre = Vec3::from(frame::affine_of(state.dom.raw_get(part, setup.cframe)).translation);
        let radius = match setup.size.and_then(|name| state.dom.raw_get(part, name)) {
            Some(Value::Vector3(v)) => Vec3::new(v.x, v.y, v.z).length() * 0.5,
            _ => 0.0,
        };
        spheres.push((centre, radius));
    }
    let (low, high) = spheres.iter().fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(low, high), (centre, _)| (low.min(*centre), high.max(*centre)));
    let middle = (low + high) * 0.5;
    (middle, spheres.iter().map(|(centre, radius)| centre.distance(middle) + radius).fold(0.0, f32::max))
}

pub(super) fn within_reach(state: &mut State, setup: &Setup, component: &[InstanceId], part: InstanceId,
    reach_radius: Option<f32>, foci: &[Focus], spheres: &mut Vec<(Vec3, f32)>) -> bool {
    if let Some(radius) = reach_radius {
        if component.iter().any(|&other| unsimulated_in_stream(state, setup, other)) {
            return false;
        }
        // one that started about a focus is held to that focus's reach, one that started clear of
        // every focus falls on wherever it goes (measured: cubes about the character froze with
        // their velocity as centre distance + half diagonal passed 384, 4-stud ones and a 200-stud
        // one 200 off fell on past 530)
        let (centre, radius_of) = bounds(state, setup, component, spheres);
        let within = |focus: &Focus| focus.at.distance(centre) + radius_of <= focus.reach;
        let simulates = if state.gravity.flight.contains_key(&part) {
            !state.gravity.bounded.contains_key(&part) || foci.iter().any(within)
        } else {
            let starts = foci.iter().any(|focus| within(focus) || focus.added && focus.at.distance(centre) >= radius_of && focus.at.distance(centre) <= radius);
            if starts && foci.iter().any(|focus| focus.at.distance(centre) < radius_of) {
                for &member in component { state.gravity.bounded.insert(member, ()); }
            }
            starts
        };
        if !simulates {
            return false;
        }
    }
    true
}

/// Whether the simulation step has no part to list or move (scheduler.rs skip_idle). It holds anchored assemblies where their roots
/// are, which a frame that wrote nothing left as it found them.
pub(crate) fn idle(state: &State) -> bool {
    let gravity = &state.gravity;
    gravity.setup.is_none() || (gravity.scanned && gravity.loose.is_empty() && gravity.impulses.is_empty())
}

/// The simulation step: every free assembly falls for `delta` seconds.
pub fn step(engine: &Engine, delta: f64) {
    let hooks = engine.hooks.borrow();
    let mut state = engine.state.borrow_mut();
    let Some(setup) = state.gravity.setup.clone() else { return };
    let reflection = &engine.reflection;
    let workspace = engine.world().workspace;
    if !state.gravity.scanned {
        state.gravity.scanned = true;
        for node in state.dom.descendants(workspace) {
            if in_workspace(&state, reflection, &setup, node) {
                note(&mut state, reflection, &setup, node);
            }
        }
    }
    if delta > 0.0 && !state.gravity.bodies.is_empty() {
        hold_anchored(&mut state, reflection, &setup);
    }
    if state.gravity.loose.is_empty() || delta <= 0.0 {
        return;
    }
    let g = Vec3::new(0.0, -(state.dom.number(workspace, setup.gravity).unwrap_or(196.2) as f32), 0.0);
    let mut foci = std::mem::take(&mut state.gravity.step_foci);
    let reach_radius = reach(&state, reflection, &setup, engine, &mut foci);
    let dt = delta as f32;
    let mut candidates = std::mem::take(&mut state.gravity.step_candidates);
    candidates.clear();
    candidates.extend_from_slice(&state.gravity.loose);
    let mut visited = std::mem::take(&mut state.gravity.step_visited);
    state.gravity.step_epoch = state.gravity.step_epoch.wrapping_add(1);
    if state.gravity.step_epoch == 0 {
        state.gravity.step_epoch = 1;
        visited.fill((0, 0));
    }
    let epoch = state.gravity.step_epoch;
    let mut beside_humanoid = std::mem::take(&mut state.gravity.step_humanoid);
    if !beside_humanoid.is_empty() {
        let held = beside_humanoid.len();
        crate::dom::clear_map(&mut beside_humanoid, held);
    }
    let mut gone = std::mem::take(&mut state.gravity.step_gone);
    gone.clear();
    let mut spheres = std::mem::take(&mut state.gravity.step_spheres);
    // (ready the joints index once for the whole step: gravity::step mutates no hierarchy or joints)
    if state.joints.created > 0 {
        joints::ready(&mut state, reflection);
    }
    for &part in &candidates {
        if visited.get(part.index as usize).copied() == Some((epoch, part.generation)) {
            continue;
        }
        if state.dom.get(part).is_none()
            || state.dom.boolean(part, setup.anchored) != Some(false)
            || (state.dom.home(part) != Some(workspace) && !in_workspace(&state, reflection, &setup, part))
        {
            gone.push(part);
            continue;
        }
        let linked = joints::linked_parts_and_anchored_ready(&mut state, reflection, part);
        let component = linked.as_slice();
        if matches!(linked, joints::Linked::Alone(_)) {
            if held(&state, reflection, &setup, part, &mut beside_humanoid) {
                continue;
            }
        } else {
            for &other in component {
                let slot = other.index as usize;
                if visited.len() <= slot {
                    visited.resize(slot + 1, (0, 0));
                }
                visited[slot] = (epoch, other.generation);
            }
            if linked.has_anchored() {
                continue;
            }
            if component.iter().any(|&other| state.dom.boolean(other, setup.anchored) != Some(false) || held(&state, reflection, &setup, other, &mut beside_humanoid)) {
                continue;
            }
        }
        if !within_reach(&mut state, &setup, component, part, reach_radius, &foci, &mut spheres) {
            continue;
        }
        fly(&mut state, reflection, &hooks, &setup, component, part, g, dt);
    }
    if !gone.is_empty() {
        let gravity = &mut state.gravity;
        for &part in &gone {
            gravity.listed.remove(&part);
            gravity.left_flight(part);
        }
        let listed = &gravity.listed;
        gravity.loose.retain(|part| listed.contains(part));
    }
    candidates.clear();
    if candidates.capacity() <= 4096 {
        state.gravity.step_candidates = candidates;
    }
    state.gravity.step_visited = visited;
    state.gravity.step_humanoid = beside_humanoid;
    gone.clear();
    if gone.capacity() <= 4096 {
        state.gravity.step_gone = gone;
    }
    foci.clear();
    if foci.capacity() <= 256 {
        state.gravity.step_foci = foci;
    }
    spheres.clear();
    if spheres.capacity() <= 4096 {
        state.gravity.step_spheres = spheres;
    }
}

impl Gravity {
    /// Repeated publication often sees all four tables in the same insertion
    /// order. Match every full id first: placed reads remove stale entries,
    /// and a slot can be reused after a destruction.
    #[inline]
    fn repeat_move(&mut self, part: InstanceId, velocity: Vec3, linear: Vec3, spin: Vec3) -> bool {
        if spin == Vec3::ZERO && velocity == Vec3::ZERO { return false; }
        let Some(i) = self.flight.index(&part) else { return false };
        let Some((id, body)) = self.bodies.rows.get_mut(i) else { return false };
        if *id != part || self.moving.rows.get(i) != Some(&(part, ())) { return false; }
        let Some((id, bits)) = self.stale.rows.get_mut(i) else { return false };
        if *id != part { return false; }
        self.flight.rows[i].1 = (linear, if spin == Vec3::ZERO { Vec3::ZERO } else { spin });
        *body = (velocity, spin);
        *bits = STALE_STEP;
        true
    }

    fn record_flight(&mut self, part: InstanceId, linear: Vec3, spin: Vec3) {
        self.flight.insert(part, (linear, if spin == Vec3::ZERO { Vec3::ZERO } else { spin }));
    }

    pub(super) fn left_flight(&mut self, part: InstanceId) {
        self.flight.remove(&part);
        self.bounded.remove(&part);
    }
}

/// A free assembly's spin decays this much a second: 0.99913 a 60 Hz frame (notes/macro flyprobe.luau: a 2-stud cube spun at
/// 6 rad/s read 5.995, 5.990, 5.903 and 5.800 at its 2nd, 3rd, 20th and 40th frames).
const SPIN_DECAY: f32 = 0.05222;

/// A free body's spin damping in a physical step, the same as a contact step's. Unverified: it was fitted to a Studio 0.749
/// simulator probe from before 2026-12-17, which is not an allowed source.
pub(super) fn physical_spin_damping(dt: f32) -> f32 { (-0.051295 * dt).exp() }

/// Whether a part is Massless: it weighs nothing in its assembly unless it is the root (its own, alone), and outside every world it
/// weighs what it would ([`own_mass`]).
fn massless(state: &State, setup: &Setup, part: InstanceId) -> bool {
    setup.massless.is_some_and(|name| state.dom.boolean(part, name) == Some(true))
}

/// A part's own mass centre, mass and Massless flag before any joint or world transform.
pub(super) fn part_local_point(state: &State, part: InstanceId) -> joints::Point {
    let setup = state.gravity.setup.as_ref().expect("installed gravity");
    let (mass, _, centre) = part_body::<false>(state, setup, part);
    (centre, mass, massless(state, setup, part))
}

pub(super) fn part_point(state: &State, setup: &Setup, part: InstanceId) -> joints::Point {
    let (centre, mass, massless) = part_local_point(state, part);
    let at = frame::affine_of(state.dom.raw_get(part, setup.cframe));
    let point = if centre == Vec3::ZERO { Vec3::from(at.translation) } else { at.transform_point3(centre) };
    (point, mass, massless)
}

/// Convert an offset from the root's centre of mass into an offset from the root's part position.
fn from_root(state: &State, setup: &Setup, root: InstanceId, offset: Vec3) -> Vec3 {
    let (_, _, centre) = part_body::<false>(state, setup, root);
    if centre == Vec3::ZERO {
        return offset;
    }
    let at = frame::affine_of(state.dom.raw_get(root, setup.cframe));
    offset + (at.transform_point3(centre) - Vec3::from(at.translation))
}

/// A part's Mass and GetMass(): its mass ([`part_body`]), or 0 when it is Massless in an assembly another part roots (a Massless
/// part alone, anchored, at the root of an all-Massless assembly or outside every world reads its mass: Studio 0.747, client and
/// server, tools/parity/probes/assembly_mass.luau).
fn own_mass(state: &mut State, reflection: &Reflection, setup: &Setup, part: InstanceId) -> f32 {
    let mass = part_body::<false>(state, setup, part).0;
    if massless(state, setup, part) && joints::root_part(state, reflection, part).is_some_and(|root| root != part) { 0.0 } else { mass }
}

pub(super) fn physical_properties(state: &State, setup: &Setup, part: InstanceId) -> [f32; 6] {
    let read = |value: Option<&Value>| match value {
        Some(Value::Dom(variant)) => match &**variant {
            Variant::PhysicalProperties(rbx_dom_weak::types::PhysicalProperties::Custom(custom)) => Some(*custom),
            _ => None,
        },
        // (a script's PhysicalProperties.new(...) is kept as it was given)
        Some(Value::Lua(value)) => match &**value {
            LuaValue::UserData(data) => data
                .borrow::<lune_roblox::datatypes::types::PhysicalProperties>()
                .ok()
                .map(|properties| rbx_dom_weak::types::CustomPhysicalProperties::from(*properties)),
            _ => None,
        },
        _ => None,
    };
    // A part's own CustomPhysicalProperties, else its MaterialVariant's.
    let custom = setup.custom_physical.and_then(|name| read(state.dom.raw_get(part, name)))
        .or_else(|| setup.variant.and_then(|names| read(crate::derived::material_variant_properties(&state.dom, &names, part))));
    if let Some(custom) = custom {
        return [custom.density(), custom.friction(), custom.elasticity(), custom.friction_weight(), custom.elasticity_weight(), custom.acoustic_absorption()];
    }
    let item = setup.material.and_then(|name| state.dom.raw_get(part, name)).and_then(Value::as_enum);
    item.and_then(|id| setup.materials.get(&id).copied()).unwrap_or(crate::derived::MATERIAL_PHYSICAL_PROPERTIES[0].1)
}

/// What PhysicalProperties.new(material) gives, for a terrain cell of that material
pub(super) fn material_properties(setup: &Setup, material: EnumItemId) -> [f32; 6] {
    setup.materials.get(&material).copied().unwrap_or(crate::derived::MATERIAL_PHYSICAL_PROPERTIES[0].1)
}

/// The smallest extent a primitive part's mass properties count along each axis: "Size dimensions below 0.05 will be
/// physically simulated as if the part's dimensions are 0.05, while visual rendering preserves the actual size" (BasePart.Size's
/// reference page). So a Block, Ball, Cylinder, WedgePart or CornerWedgePart 0.001 to 0.02 studs thick, on one axis or all
/// three, has the Mass, GetMass, AssemblyMass, centre of mass and AngularAccelerationToTorque of the same part 0.05 thick:
/// a 0.001 x 1 x 1 plastic cylinder weighs 0.0274889357, a 0.005 cube 8.75e-5. Size itself reads back unchanged.
const MASS_MIN_SIZE: f32 = 0.05;

/// A part's mass, Massless or not ([`massless`] says when it counts), its inertia tensor about its centre of mass and that centre,
/// in its own frame: a box's from its Size, a sphere's for a Ball, a cylinder's (along X) for a Cylinder, each about the part's
/// position; a wedge's and a corner wedge's own, half and a third of the box's volume, about their own centres (world/convex.rs
/// mass_properties: measured, Studio 0.747, client and server). A primitive counts each axis as at least [`MASS_MIN_SIZE`].
fn part_body<const SCALED_INERTIA: bool>(state: &State, setup: &Setup, part: InstanceId) -> (f32, Mat3, Vec3) {
    let size = match setup.size.and_then(|name| state.dom.raw_get(part, name)) {
        Some(Value::Vector3(v)) => Vec3::new(v.x, v.y, v.z),
        _ => Vec3::ONE,
    };
    let density = physical_properties(state, setup, part)[0];
    let class = state.dom.at(part).class;
    if let Some(properties) = crate::meshes_collision::mass(state, part, size, density) {
        return properties;
    }
    let size = size.max(Vec3::splat(MASS_MIN_SIZE));
    let shape = setup.shape.and_then(|name| state.dom.raw_get(part, name)).and_then(|value| match value {
        Value::EnumItem(item) => Some(*item),
        _ => None,
    });
    let boxed = Vec3::new(size.y * size.y + size.z * size.z, size.x * size.x + size.z * size.z, size.x * size.x + size.y * size.y) / 12.0;
    let volume = size.x * size.y * size.z;
    // (a wedge's or corner wedge's own inertia and centre, per unit of its volume)
    let own = |kind: super::convex::Kind, mass: f32| {
        let (exact, centre, inertia) = super::convex::mass_properties(kind, (size * 0.5).max(Vec3::ZERO));
        let scale = if exact > 0.0 { f64::from(mass) / exact } else { 0.0 };
        (mass, super::convex::inertia_matrix(&inertia, scale), centre.as_vec3())
    };
    // The float32 order of a ball's and a corner wedge's mass and a wedge's centre: a ball d³·(π/6)·ρ, a corner wedge
    // (x·y·z·f32(1/3))·ρ, a wedge's centre (0, −y·f32(1/6), z·f32(1/6)). Unverified: it was fitted to Studio 0.749 simulator
    // probes from before 2026-12-17, which are not an allowed source.
    let (volume, moments, dimensions, unit) = if shape.is_some() && shape == setup.ball {
        let r = size.min_element() * 0.5;
        let d = size.min_element();
        let volume = (d * d * d) * (std::f32::consts::PI / 6.0);
        (volume, Vec3::splat(0.4 * r * r), Vec3::splat(2.0 * r),
            Vec3::splat((std::f32::consts::PI / 6.0) * 0.1))
    } else if shape.is_some() && shape == setup.cylinder {
        let (r, h) = (size.y.min(size.z) * 0.5, size.x);
        let across = (3.0 * r * r + h * h) / 12.0;
        let unit_mass = std::f32::consts::FRAC_PI_4;
        let unit_across = unit_mass * 1.75 / 12.0;
        (std::f32::consts::PI * r * r * h, Vec3::new(0.5 * r * r, across, across), Vec3::new(h, 2.0 * r, 2.0 * r),
            Vec3::new(unit_mass * 0.125, unit_across, unit_across))
    } else if (shape.is_some() && shape == setup.wedge_shape) || (shape.is_none() && Some(class) == setup.wedge_part) {
        let (mass, inertia, centre) = own(super::convex::Kind::Wedge, (volume * 0.5) * density);
        let sixth = 1.0f32 / 6.0;
        return (mass, inertia, Vec3::new(centre.x, -(size.y * sixth), size.z * sixth));
    } else if (shape.is_some() && shape == setup.corner_shape) || (shape.is_none() && Some(class) == setup.corner_part) {
        let mass = (volume * (1.0 / 3.0)) * density;
        return own(super::convex::Kind::CornerWedge, mass);
    } else {
        (volume, boxed, size, Vec3::splat(1.0 / 6.0))
    };
    let mass = volume * density;
    let diagonal = if SCALED_INERTIA { scaled_inertia(unit, dimensions) * density } else { moments * mass };
    (mass, Mat3::from_diagonal(diagonal), Vec3::ZERO)
}

/// Scale the unit-density primitive's second moments about its centre, then recover its principal moments.
/// Studio 0.747 events/inertia: a 2×4×6 brick gives 207.9999847, 159.9999847 and 79.99999237.
/// Both torque conversions and an explosion's first angular impulse use these moments.
pub(in crate::world) fn scaled_inertia(unit: Vec3, size: Vec3) -> Vec3 {
    if size == Vec3::ONE { return unit; }
    let half_trace = (unit.x + unit.y + unit.z) * 0.5;
    let second = (Vec3::splat(half_trace) - unit) * size * size;
    Vec3::new(second.y + second.z, second.x + second.z, second.x + second.y) * (size.x * size.y * size.z)
}

/// Both 0.747 events/inertia takes give 0.006868132390 about X for the density-0.7 brick.
/// The rotated branch in welded-mesh-roots distinguishes the first row from the first column by one float step.
fn inverse_inertia(inertia: Mat3) -> Mat3 {
    let cofactors = Mat3::from_cols(
        inertia.y_axis.cross(inertia.z_axis),
        inertia.z_axis.cross(inertia.x_axis),
        inertia.x_axis.cross(inertia.y_axis),
    );
    let determinant = inertia.row(0).dot(cofactors.row(0));
    cofactors.transpose() * determinant.recip()
}

/// An assembly's mass, centre of mass and inertia about it (world axes).
#[derive(Clone, Copy)]
pub(super) struct Body {
    pub mass: f32,
    pub centre: Vec3,
    pub inertia: Mat3,
}

/// A body's moment falls with the fifth power of its linear size. The paired
/// 0.2-stud cylinder impulse at density 2.872 still produces finite spin.
pub(super) fn finite_inverse_inertia(inertia: Mat3) -> Option<Mat3> {
    let det = inertia.determinant();
    if det.is_normal() && det > 0.0 {
        let inverse = inertia.inverse();
        if inverse.is_finite() { return Some(inverse); }
    }
    // The determinant can leave binary32's range while the inverse still fits.
    let wide = inertia.as_dmat3();
    let det = wide.determinant();
    if !det.is_finite() || det <= 0.0 { return None; }
    let inverse = wide.inverse().as_mat3();
    inverse.is_finite().then_some(inverse)
}

/// What an assembly's turn starts from in [`flight_steps`], with no twist: its inverse inertia and its momentum. The spin it starts
/// with is their product and not the spin it had: the round trip is part of the step.
pub(super) fn flight_momentum(body: &Body, spin: Vec3) -> Option<(Mat3, Vec3)> {
    let inverse = finite_inverse_inertia(body.inertia)?;
    // (the zero is the twist's: it clears a -0)
    Some((inverse, body.inertia * spin + Vec3::ZERO))
}

/// The body of an assembly's parts (`assembly`, its root first: joints::assembly_parts), each counted as the assembly reads count
/// it (a Massless part but the root weighs nothing), its centre worked out about the root as they work it out (joints::mass_centre).
pub(super) fn body_of(state: &State, setup: &Setup, assembly: &[InstanceId]) -> Body {
    body_with_scratch(state, setup, assembly, &mut Vec::new(), |i, p| local_mass(state, setup, i, p))
}

pub(super) type LocalMass = (f32, Mat3, Vec3);
pub(super) type MassParts = Vec<(Affine3A, Vec3, f32, Mat3)>;

pub(super) fn local_mass(state: &State, setup: &Setup, index: usize, part: InstanceId) -> LocalMass {
    if index > 0 && massless(state, setup, part) { (0.0, Mat3::ZERO, Vec3::ZERO) } else { part_body::<false>(state, setup, part) }
}

fn mass_part(at: Affine3A, (mass, own, centre): LocalMass) -> (Affine3A, Vec3, f32, Mat3) {
    let point = if centre == Vec3::ZERO { Vec3::from(at.translation) } else { at.transform_point3(centre) };
    (at, point, mass, own)
}

#[derive(Default)]
pub(super) struct TorqueParts {
    compound: CompoundMass,
    tensors: Vec<Mat3>,
}

pub(super) fn body_for_torque(state: &mut State, reflection: &Reflection, setup: &Setup, assembly: &[InstanceId], parts: &mut TorqueParts) -> Body {
    let Some(&root) = assembly.first() else { return body_properties::<true>(state, &[]); };
    let root_frame = frame::affine_of(state.dom.raw_get(root, setup.cframe));
    if assembly.len() == 1 {
        return body_properties::<true>(state, &[mass_part(root_frame, part_body::<true>(state, setup, root))]);
    }

    parts.compound.clear();
    parts.tensors.clear();
    joints::visit_assembly_edges(state, reflection, root, |state, part, edge, order| {
        let (mass, own, centre) = if edge.is_some() && massless(state, setup, part) {
            (0.0, Mat3::ZERO, Vec3::ZERO)
        } else { part_body::<true>(state, setup, part) };
        parts.compound.push(edge, centre, mass, order);
        parts.tensors.push(own);
    });
    let (mass, centre, _) = parts.compound.reduce();
    let inertia = parts.compound.inertia(&mut parts.tensors);
    let rotation = Mat3::from(root_frame.matrix3);
    Body { mass, centre: root_frame.transform_point3(centre), inertia: rotation * inertia * rotation.transpose() }
}

pub(super) fn body_for_blast(state: &State, setup: &Setup, assembly: &[InstanceId], parts: &mut MassParts) -> Body {
    body_with_scratch(state, setup, assembly, parts, |i, p| {
        if i > 0 && massless(state, setup, p) { (0.0, Mat3::ZERO, Vec3::ZERO) } else { part_body::<true>(state, setup, p) }
    })
}

pub(super) fn body_with_scratch(state: &State, setup: &Setup, assembly: &[InstanceId], parts: &mut MassParts,
    local: impl Fn(usize, InstanceId) -> LocalMass) -> Body {
    let sample = |i, part| mass_part(state.dom.part_frame(part, setup.cframe), local(i, part));
    if let [root] = assembly { return body_properties::<false>(state, &[sample(0, *root)]); }
    parts.clear();
    parts.extend(assembly.iter().enumerate().map(|(i, &part)| sample(i, part)));
    body_properties::<false>(state, parts)
}

/// Mass, centre and inertia expressed in the common frame of the supplied poses.
fn body_properties<const TORQUE: bool>(state: &State, parts: &[(Affine3A, Vec3, f32, Mat3)]) -> Body {
    let (mass, offset) = joints::mass_centre(state, parts.iter().map(|(_, point, part_mass, _)| (*point, *part_mass)));
    let origin = parts.first().map_or(Vec3::ZERO, |(_, point, ..)| *point);
    let centre = origin + offset;
    let mut inertia = Mat3::ZERO;
    for (at, point, part_mass, own) in parts.iter() {
        let rotation = Mat3::from(at.matrix3);
        let rotated = rotation * *own * rotation.transpose();
        if TORQUE {
            // In both massless-members takes the complete welded tetrahedron reads I*(1,2,-3)
            // as (8.2380943,38.761906,-62.428574). The shift uses the root-relative centre.
            let r = (*point - origin) - offset;
            inertia += compound::shifted(rotated, r, *part_mass);
        } else {
            inertia += rotated;
            let r = *point - centre;
            inertia += (Mat3::IDENTITY * r.length_squared() - Mat3::from_cols(r * r.x, r * r.y, r * r.z)) * *part_mass;
        }
    }
    Body { mass, centre, inertia }
}

/// A script set a part's velocity or spin: its assembly (not the parts welded to it beyond an anchored part: joints::assembly_parts)
/// takes it, as a client keeps an assembly's motion, the velocity of its root's position and its spin (Studio 0.747, client and
/// server, tools/parity/probes/assembly_mass.luau): AssemblyLinearVelocity is the velocity of its centre of mass (the root's plus
/// the spin across the centre's offset from the root: joints::assembly_frame), the legacy Velocity each part's own position's, and
/// AssemblyAngularVelocity and RotVelocity the spin, on each of its parts, anchored or not. AssemblyLinearVelocity sets the
/// centre's velocity and keeps the spin; Velocity sets the root's, whichever part it is written to; AssemblyAngularVelocity sets
/// the spin and keeps the centre's velocity; RotVelocity sets the spin and keeps the root's. Each is worked out in floats as the
/// client works it (a velocity written and a spin after it read back 1.99999988 for 2), so the written name reads back what the
/// client's does, not always what was written. The motion is the root's body's ([`Gravity::bodies`]): the write sets the root's alone,
/// as a client's does (a part welded to the root and split off later reads its own body, not the write: [`assemblies_changed`]). A
/// flying assembly flies on with it.
fn assign(state: &mut State, reflection: &Reflection, setup: &Setup, id: InstanceId, name: NameId, angular: bool) {
    if state.dom.get(id).is_none() || !reflection.class(state.dom.at(id).class).is_a(setup.base_part) {
        return;
    }
    let Some(value) = state.dom.raw_get(id, name).and_then(frame::vector_of) else { return };
    let flying = state.gravity.flight.contains_key(&id);
    // (a script's write sets the assembly: each other part of it costs a client 4.5 ns, cost.rs ASSEMBLY_VELOCITY_PART)
    if !state.quiet_write {
        let others = joints::assembly_size(state, reflection, id) - 1;
        if others > 0 {
            let work = others as f64 * crate::cost::ASSEMBLY_VELOCITY_PART;
            state.sched.charge(work);
            crate::boundary::add_cost(work);
        }
    }
    let (parts, offset) = joints::assembly_frame(state, reflection, id, |state, part| part_point(state, setup, part));
    let root = parts[0];
    let offset = from_root(state, setup, root, offset);
    let vector = |state: &State, part: InstanceId, name: Option<NameId>| name.and_then(|name| state.dom.raw_get(part, name)).and_then(frame::vector_of).unwrap_or(Vec3::ZERO);
    // (the motion before the write, from what it left: the root's Velocity is its position's, and of the two names of the spin the
    // one not written still holds it)
    let (at_root, spin) = if !angular {
        let spin = vector(state, id, setup.assembly_angular);
        (if name == setup.velocity { value } else { value - spin.cross(offset) }, spin)
    } else if Some(name) == setup.rot_velocity {
        (vector(state, root, Some(setup.velocity)), value)
    } else {
        // (the root's velocity moved by the change of spin across the centre's offset, which keeps the centre's: in that order, as a
        // client rounds it, 24 of 24 spin pairs where the other orders read a float step apart)
        let before = vector(state, id, setup.rot_velocity);
        (vector(state, root, Some(setup.velocity)) + (before - value).cross(offset), value)
    };
    if !joints::is_anchored(state, root) {
        let before = state.gravity.bodies.get(&root).copied().unwrap_or((Vec3::ZERO, Vec3::ZERO));
        state.ownership.velocity_written(root, before);
    }
    set_body(state, root, at_root, spin);
    write_motion(state, setup, &parts, offset, flying);
}

pub(super) fn restore_replica_velocity(state: &mut State, reflection: &Reflection, root: InstanceId, linear: Vec3, spin: Vec3) {
    let Some(setup) = state.gravity.setup.clone() else { return };
    let (parts, offset) = joints::assembly_frame(state, reflection, root, |s, p| part_point(s, &setup, p));
    if parts.first() != Some(&root) { return; }
    let offset = from_root(state, &setup, root, offset);
    set_body(state, root, linear, spin);
    write_motion(state, &setup, &parts, offset, false);
}

/// Apply an authoritative root frame to every rigid member using the ordinary physics writeback.
pub(super) fn receive_motion(engine: &Engine, state: &mut State, root: InstanceId, target: Affine3A, linear: Vec3, omega: Vec3) {
    let Some(setup) = state.gravity.setup.clone() else { return };
    let (parts, offset) = joints::assembly_frame(state, &engine.reflection, root, |s, p| part_point(s, &setup, p));
    let before = frame::affine_of(state.dom.raw_get(root, setup.cframe));
    let turn = if target.matrix3 == before.matrix3 { Quat::IDENTITY } else {
        Quat::from_mat3a(&target.matrix3) * Quat::from_mat3a(&before.matrix3).inverse()
    };
    // The turn is a rotation. Quat::from_mat3a takes the frames as orthonormal; when the stored frame has drifted off that,
    // its quaternion is off unit length and the write maps every part's frame by I + |turn|²(R - I) on each received pose. A spinning
    // ball owned by a loopback client grew its axes to 1e6 studs over about a hundred frames that way, and its world box asked
    // the spatial grid for 4e9 cells (loopback-ownership/character-hits-balls under L4-HUMANOID's 2-tick pairs). A turn within
    // 1e-4 of unit length is kept as it is, so an ordinary received pose writes the same bits as before.
    let turn = if (turn.length_squared() - 1.0).abs() > 1e-4 { turn.normalize() } else { turn };
    let offset = from_root(state, &setup, root, offset);
    let centre = Vec3::from(before.translation) + offset;
    let moved = Vec3::from(target.translation - before.translation) + (turn * offset - offset);
    publish(state, &engine.reflection, &engine.hooks.borrow(), &setup, &parts, root,
        Motion { linear, omega, moved, single_position: None, turn, centre: (turn != Quat::IDENTITY || omega != Vec3::ZERO).then_some(centre) });
    if let Some(scene) = &mut state.physics { scene.motion_changed(root); }
}

/// Motion at a point on a fixed assembly, relative to its authored root position.
pub(super) fn anchored_point_velocity(state: &State, root: InstanceId, point: Vec3) -> (Vec3, Vec3) {
    let Some(&(linear, spin)) = state.gravity.bodies.get(&root) else { return (Vec3::ZERO, Vec3::ZERO) };
    if spin == Vec3::ZERO { return (linear, spin); }
    let setup = state.gravity.setup.as_ref().expect("installed gravity");
    let origin = Vec3::from(frame::affine_of(state.dom.raw_get(root, setup.cframe)).translation);
    (linear + spin.cross(point - origin), spin)
}

/// Sets `part`'s body ([`Gravity::bodies`]).
fn set_body(state: &mut State, part: InstanceId, velocity: Vec3, spin: Vec3) {
    if velocity == Vec3::ZERO && spin == Vec3::ZERO {
        state.gravity.bodies.remove(&part);
    } else {
        state.gravity.bodies.insert(part, (velocity, spin));
    }
}

/// Each of `parts` (an assembly, its root first; `offset` its centre of mass's from the root) reads the motion of the root's body, as a
/// client reads an assembly's: AssemblyLinearVelocity the velocity of its centre of mass, the legacy Velocity each part's own
/// position's, AssemblyAngularVelocity and RotVelocity the spin, worked out in floats as a client works them. A flying assembly
/// (`flying`) flies on with it.
fn write_motion(state: &mut State, setup: &Setup, parts: &[InstanceId], offset: Vec3, flying: bool) {
    let root = parts[0];
    if let Some(scene) = &mut state.physics && parts.len() > 1 && state.dom.boolean(root, setup.anchored) == Some(true) {
        scene.conveyor_changed(root);
    }
    let (at_root, spin) = state.gravity.bodies.get(&root).copied().unwrap_or((Vec3::ZERO, Vec3::ZERO));
    let position = |state: &State, part: InstanceId| Vec3::from(frame::affine_of(state.dom.raw_get(part, setup.cframe)).translation);
    let linear = at_root + spin.cross(offset);
    let root_at = position(state, root);
    for &part in parts {
        let own = at_root + spin.cross(position(state, part) - root_at);
        for (target, written) in [(Some(setup.velocity), own), (setup.assembly_linear, linear), (setup.assembly_angular, spin), (setup.rot_velocity, spin)] {
            if let Some(target) = target {
                // (the client works the motion out from the body at each read, so a held -0 does not survive an equal +0: Studio
                // 0.747 events/fall-readmission-late, Stored and Fresh read X as 0 after writing -Vector3.yAxis * 60)
                if state.dom.raw_get(part, target).and_then(frame::vector_of)
                    .is_some_and(|held| held == written && held.to_array().map(f32::to_bits) != written.to_array().map(f32::to_bits)) {
                    state.dom.exchange(part, target, Value::Nil);
                }
                state.dom.exchange(part, target, frame::vector_value(written));
            }
        }
        state.dom.bump_version(part);
        if flying {
            state.gravity.record_flight(part, linear, spin);
        }
        let still = own == Vec3::ZERO && linear == Vec3::ZERO && spin == Vec3::ZERO && !state.gravity.bodies.contains_key(&part);
        if still {
            state.gravity.moving.remove(&part);
        } else {
            state.gravity.moving.insert(part, ());
        }
        // (its assembly's motion changed: a client works it out again at the part's next placed read, keeping it in its body)
        *state.gravity.stale.get_or_default(part) |= STALE_MOTION;
    }
    state.joints.motion = !state.gravity.moving.is_empty();
}

/// A joint started a link: a client works out the motion of the joint's end on the side that keeps its root, and keeps it in the body
/// of each part from the root down to that end (`path`, the root first: world/joints.rs root_path), from the root's motion as it is now
/// (Studio 0.747, a playing client and its server: a chain welded on a part at a time to a moving part, then a part of it anchored or
/// split off, reads the motion the join left in it, and a part beyond that end none; a later write to the root leaves it as the join
/// left it; tools/parity/probes/assembly_motion.luau). A script's read of where a part is or how it moves keeps its motion in its
/// body the same way ([`placed_read`]).
pub(crate) fn hold_path(state: &mut State, path: &[InstanceId]) {
    let Some(setup) = state.gravity.setup.clone() else { return };
    let Some((&root, rest)) = path.split_first() else { return };
    hold(state, &setup, root, rest);
}

/// Each of `parts` (of `root`'s assembly) keeps in its body the motion the root's body gives it, the velocity at its own position and
/// the spin ([`hold_path`]); they are worked out ([`Gravity::stale`]), the root with them.
pub(super) fn hold(state: &mut State, setup: &Setup, root: InstanceId, parts: &[InstanceId]) {
    let (at_root, spin) = state.gravity.bodies.get(&root).copied().unwrap_or((Vec3::ZERO, Vec3::ZERO));
    let position = |state: &State, part: InstanceId| Vec3::from(frame::affine_of(state.dom.raw_get(part, setup.cframe)).translation);
    let root_at = position(state, root);
    state.gravity.stale.remove(&root);
    for &part in parts {
        let own = at_root + spin.cross(position(state, part) - root_at);
        set_body(state, part, own, spin);
        if state.gravity.bodies.contains_key(&part) {
            state.gravity.moving.insert(part, ());
        }
        state.gravity.stale.remove(&part);
    }
    state.joints.motion = !state.gravity.moving.is_empty();
}

/// A simulation step: an anchored assembly that moves (an anchored root a script gave a velocity, as a conveyor) keeps its root's
/// motion in each of its parts' bodies, as a client's step does (Studio 0.747, a playing client and its server: a part welded to an
/// anchored part moving at 1 stud/s and split off in the next frame reads the motion, with no read in between, where one split off in
/// the frame of the weld reads none; tools/parity/probes/assembly_reads.luau). Nothing is left for a later read to work out (a client's
/// first read of such a part in the frame costs what an anchored still one's does).
fn hold_anchored(state: &mut State, reflection: &Reflection, setup: &Setup) {
    let mut roots: Vec<InstanceId> = state
        .gravity
        .bodies
        .keys()
        .copied()
        .filter(|&part| state.dom.get(part).is_some() && state.dom.boolean(part, setup.anchored) == Some(true) && in_workspace(state, reflection, setup, part))
        .collect();
    roots.sort_unstable();
    for root in roots {
        let parts = joints::assembly_parts(state, reflection, root);
        if parts.len() > 1 && parts[0] == root {
            hold(state, setup, root, &parts[1..]);
        }
    }
}

/// A Clone made `pairs` (each template instance and its copy): each copied part's body holds the motion its copied Velocity and
/// RotVelocity hold, as a client's copy does (Studio 0.747, a playing client and its server: a clone of a part of a moving assembly,
/// put in the Workspace alone, reads its own Velocity as its AssemblyLinearVelocity, not the template's assembly's;
/// tools/parity/probes/assembly_reads.luau). The assembly it forms on entering a world reads its root's ([`assemblies_changed`]).
pub(crate) fn cloned(engine: &Engine, pairs: &[(InstanceId, InstanceId)]) {
    let mut state = engine.state.borrow_mut();
    let Some(setup) = state.gravity.setup.clone() else { return };
    let vector = |state: &State, part: InstanceId, name: Option<NameId>| name.and_then(|name| state.dom.raw_get(part, name)).and_then(frame::vector_of).unwrap_or(Vec3::ZERO);
    for &(_, copy) in pairs {
        if state.dom.get(copy).is_none() || !engine.reflection.class(state.dom.at(copy).class).is_a(setup.base_part) {
            continue;
        }
        let (velocity, spin) = (vector(&state, copy, Some(setup.velocity)), vector(&state, copy, setup.rot_velocity));
        if velocity != Vec3::ZERO || spin != Vec3::ZERO {
            set_body(&mut state, copy, velocity, spin);
            state.gravity.moving.insert(copy, ());
            state.joints.motion = true;
        }
    }
}

/// Whether a script's read of `class`'s property `name` is a placed read ([`placed_read`]): a BasePart's CFrame, Position,
/// Orientation, Rotation, Velocity, RotVelocity or AssemblyAngularVelocity (lua/raw.rs compute_member, once per member).
pub(crate) fn placed_member(engine: &Engine, class: ClassId, name: NameId) -> bool {
    let reflection = &engine.reflection;
    reflection.class_id("BasePart").is_some_and(|base_part| reflection.class(class).is_a(base_part))
        && matches!(reflection.name(name), "CFrame" | "Position" | "Orientation" | "Rotation" | "Velocity" | "RotVelocity" | "AssemblyAngularVelocity")
}

/// GetPivot's placed read ([`placed_read`]): a part's own, a Model's PrimaryPart's (measured likewise; what a Model without one reads
/// of its parts is not).
pub(crate) fn pivot_read(engine: &Engine, id: InstanceId) {
    let part = {
        let state = engine.state.borrow();
        let primary = state.gravity.setup.as_ref().and_then(|setup| setup.primary_part);
        match primary.filter(|_| state.dom.get(id).is_some()).and_then(|name| state.dom.raw_get(id, name)) {
            Some(Value::Instance(part)) => *part,
            _ => id,
        }
    };
    placed_read_charged(engine, part);
}

/// [`placed_read`] for a part `id` the engine reads as a client would read it (Clone's source parts, a tween's target, GetPivot),
/// charged to the work clock; nothing for an instance that is no BasePart.
pub(crate) fn placed_read_charged(engine: &Engine, id: InstanceId) {
    let mut state = engine.state.borrow_mut();
    let Some(setup) = state.gravity.setup.clone() else { return };
    if state.gravity.stale.is_empty() || state.dom.get(id).is_none() || !engine.reflection.class(state.dom.at(id).class).is_a(setup.base_part) {
        return;
    }
    let walk = placed_read(&mut state, &engine.reflection, id);
    if walk > 0.0 {
        // (GetPivot's Luau prices its own call, muted: the walk is charged beside its price)
        if state.sched.is_muted() {
            state.sched.charge_priced(walk);
        } else {
            state.sched.charge(walk);
            crate::boundary::add_cost(walk);
        }
    }
}

/// A script read where `part` is or how it moves (BasePart.CFrame, Position, Orientation, Velocity, RotVelocity,
/// AssemblyAngularVelocity or GetPivot; a Clone of it, a tween made on one of them): what a client spends working the part out again,
/// and its motion kept in the body of each part on its path from the root (Studio 0.747, a playing client and its server alike,
/// tools/parity/probes/assembly_reads.luau). AssemblyLinearVelocity, AssemblyCenterOfMass, AssemblyMass, AssemblyRootPart, Size,
/// GetVelocityAtPosition and a changed-signal connection read neither.
///
/// - What is kept: the motion the root's body gives each part on the path (zero included: a part that moved on its own and was welded
///   to a still assembly reads nothing once a read worked it out), as it is at the read: a later write to the root does not reach it,
///   a read after the write keeps the new motion. Parts beside the path keep what they held.
/// - What it costs: a client works out a part again after a simulation step moved its assembly, or a velocity write (or a join, split
///   or re-root) changed its assembly's motion ([`Gravity::stale`]), at its first such read: from the part up its path to the first part
///   already worked out. The walk's price is [`crate::cost::placed_walk`] for the parts above the read one; after a motion change alone
///   (the places still worked out) it is [`crate::cost::MOTION_WALK_FREE`] of that in a free assembly and [`crate::cost::MOTION_WALK_ANCHORED`]
///   in an anchored one. A second read, a still or anchored assembly's read and any other read pay nothing.
pub(crate) fn placed_read(state: &mut State, reflection: &Reflection, part: InstanceId) -> f64 {
    if !state.gravity.stale.contains_key(&part) {
        return 0.0;
    }
    let path = joints::root_path(state, reflection, part);
    let (mut walked, mut why) = (0usize, 0u8);
    for at in path.iter().rev() {
        match state.gravity.stale.remove(at) {
            Some(bits) => {
                walked += 1;
                why |= bits;
            }
            None => break,
        }
    }
    let anchored = state.gravity.setup.clone().is_some_and(|setup| state.dom.boolean(path[0], setup.anchored) == Some(true));
    if why & STALE_MOTION != 0 {
        hold_path(state, &path);
    }
    let walk = crate::cost::placed_walk(walked.saturating_sub(1));
    if why & STALE_STEP != 0 {
        walk
    } else if anchored {
        walk * crate::cost::MOTION_WALK_ANCHORED
    } else {
        walk * crate::cost::MOTION_WALK_FREE
    }
}

/// The assemblies a write joined, split or rooted elsewhere (world/joints.rs `regrouped`: the parts whose assembly it may have
/// changed) read their motion from their roots' bodies ([`write_motion`]), as a client's do (Studio 0.747, a playing client and its
/// server alike, tools/parity/probes/assembly_motion.luau): the parts a weld or an Anchored write joins to an assembly take its root's
/// velocity and spin, the joined centre's velocity with them, whichever assembly they came from; a piece split off takes what the body
/// of its new root holds (its point velocity and the spin when a simulation step or a velocity write as that piece's root set it,
/// else nothing: a piece split off in the frame a script set the velocity reads zero) and the piece that keeps the root keeps the
/// motion, its centre's velocity worked out again; a part that becomes its assembly's root (anchored, or ranked above the root) gives
/// the assembly its own body's motion. While no part moves, nothing is looked at.
/// Whether [`assemblies_changed`] works out each assembly's offset once, passing over the other parts of it the move named
/// (`R_ENGINE_REGROUP_ONCE`, on unless `0`). Off, each such part's works it out again, as before.
fn regroup_once() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::env_track::cached(crate::env_track::Key::R_ENGINE_REGROUP_ONCE, &ON, |value| value != Some("0"))
}

pub(crate) fn assemblies_changed(state: &mut State, reflection: &Reflection) {
    if state.joints.regrouped.is_empty() {
        return;
    }
    let seeds = std::mem::take(&mut state.joints.regrouped);
    let Some(setup) = state.gravity.setup.clone() else { return };
    let mut done: FxHashSet<InstanceId> = FxHashSet::default();
    // (the parts of the assemblies looked at so far: another seed among them is in one of those, whose offset is not worked out
    // again only to be passed over; joints::assembly_offset gives each part of an assembly the same parts, root first, from its
    // memo, and a second call changes nothing)
    let once = regroup_once();
    let mut covered: FxHashSet<InstanceId> = FxHashSet::default();
    for &seed in &seeds {
        if state.gravity.moving.is_empty() {
            break;
        }
        if state.dom.get(seed).is_none() || !reflection.class(state.dom.at(seed).class).is_a(setup.base_part) || super::world_root_of(state, reflection, setup.world_root, seed).is_none() {
            continue;
        }
        if once && covered.contains(&seed) {
            continue;
        }
        let (parts, offset) = joints::assembly_offset(state, reflection, seed, |state, part| part_point(state, &setup, part));
        if !done.insert(parts[0]) {
            continue;
        }
        if once && parts.len() > 1 {
            covered.extend(parts.iter().copied());
        }
        let offset = from_root(state, &setup, parts[0], offset);
        // (an assembly that does not move and holds no part that moved has nothing to change)
        let gravity = &state.gravity;
        let still = !gravity.bodies.contains_key(&parts[0])
            && if gravity.moving.len() < parts.len() {
                let set: FxHashSet<InstanceId> = parts.iter().copied().collect();
                !gravity.moving.keys().any(|part| set.contains(part))
            } else {
                !parts.iter().any(|part| gravity.moving.contains_key(part))
            };
        if still {
            continue;
        }
        let flying = parts.iter().any(|part| state.gravity.flight.contains_key(part));
        write_motion(state, &setup, &parts, offset, flying);
    }
    let mut seeds = seeds;
    seeds.clear();
    if state.joints.regrouped.is_empty() {
        state.joints.regrouped = seeds;
    }
}

/// One simulation step of a free assembly (`part` one of `component`'s): the velocity and spin it has (a first step reads the
/// ones a script set), plus the impulses since the last step, then four steps of 1/240 s on its first frame and one of 1/60 s
/// after (each: velocity, then the move by it), the spin turning it about its centre of mass as a free rigid body.
#[allow(clippy::too_many_arguments)]
fn fly(state: &mut State, reflection: &Reflection, hooks: &Hooks, setup: &Setup, component: &[InstanceId], part: InstanceId, g: Vec3, dt: f32) {
    let input = take_motion::<false>(state, setup, component, part);
    let turning = input.spin != Vec3::ZERO || input.twist != Vec3::ZERO;
    let body = (input.push != Vec3::ZERO || turning).then(|| {
        if component.len() == 1 { return body_of(state, setup, component); }
        let assembly = joints::assembly_parts(state, reflection, part);
        body_of(state, setup, &assembly)
    });
    let (motion, _, _) = free_flight(input, body, g, dt);
    publish(state, reflection, hooks, setup, component, part, motion);
}

#[derive(Clone, Copy, Default)]
struct PendingImpulse {
    linear: Vec3,
    angular: Vec3,
    blast_angular: Vec3,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Input {
    pub linear: Vec3,
    pub spin: Vec3,
    pub push: Vec3,
    pub twist: Vec3,
    pub blast_twist: Vec3,
    pub first: bool,
    /// A SkateboardPlatform whose Steer controller turns it (physics::skateboard).
    pub steering: bool,
}

pub(super) fn take_motion<const RIGID: bool>(state: &mut State, setup: &Setup, component: &[InstanceId], part: InstanceId) -> Input {
    let flight = state.gravity.flight.get(&part).copied();
    let read = |state: &State, name: Option<NameId>| name.and_then(|name| state.dom.raw_get(part, name)).and_then(frame::vector_of);
    let (linear, spin) = flight.unwrap_or_else(|| {
        // A spinning corner wedge can have a stationary centre of mass and a moving part origin.
        // A legacy place can also supply only the origin velocity, leaving the assembly field at its class default.
        let linear = read(state, setup.assembly_linear).filter(|v| *v != Vec3::ZERO
            || RIGID && setup.assembly_linear.is_some_and(|name| state.dom.at(part).stored(name).is_some()))
            .or_else(|| read(state, Some(setup.velocity))).unwrap_or(Vec3::ZERO);
        let spin = read(state, setup.assembly_angular).filter(|v| *v != Vec3::ZERO).or_else(|| read(state, setup.rot_velocity)).unwrap_or(Vec3::ZERO);
        (linear, spin)
    });
    let mut impulses = PendingImpulse::default();
    for other in component {
        if let Some(pending) = state.gravity.impulses.remove(other) {
            impulses.linear += pending.linear;
            impulses.angular += pending.angular;
            impulses.blast_angular += pending.blast_angular;
        }
    }
    Input { linear, spin, push: impulses.linear, twist: impulses.angular, blast_twist: impulses.blast_angular, first: flight.is_none(), steering: false }
}

#[derive(Clone, Copy)]
pub(super) struct Motion {
    pub linear: Vec3,
    pub omega: Vec3,
    pub moved: Vec3,
    /// Integrated absolute origin for a single part whose origin is its mass centre.
    pub single_position: Option<Vec3>,
    pub turn: Quat,
    pub centre: Option<Vec3>,
}

/// State of a single freely moving part on the rigid solver's physical clock.
#[derive(Clone, Copy)]
pub(super) struct SinglePartFlight {
    pub centre: Vec3,
    pub mass: f32,
    pub isotropic: bool,
    pub centred: bool,
}

/// Last physical translation, retained if a faster step starts before its end.
#[derive(Clone, Copy, Default)]
pub(super) struct FlightDrift {
    start: Vec3,
    dt: f32,
}

#[inline]
pub(super) fn gravity_delta(g: Vec3, dt: f32, mass: Option<(f32, f32)>) -> Vec3 {
    match mass {
        Some((mass, inverse)) => (g * mass) * dt * inverse,
        None => g * dt,
    }
}

/// The flight and the two velocities after applying pending impulses, before integrating gravity.
fn free_flight(input: Input, body: Option<Body>, g: Vec3, dt: f32) -> (Motion, Vec3, Vec3) {
    let steps = if input.first { 4 } else { 1 };
    let mut ticks = std::iter::repeat_n(dt / steps as f32, steps);
    flight_steps::<false>(input, body, (|_, _| g, |_, _, _| None), None, &mut FlightDrift::default(), None, |_, _| ticks.next().map(|dt| (dt, 0.0)))
}

/// The body's own forces: the acceleration in place of gravity for the step's turn and velocity, and the angular impulse of a
/// SkateboardPlatform's Steer for the turn, the spin at the start of the step and its length.
pub(super) fn flight_steps<const RIGID: bool>(input: Input, body: Option<Body>,
    (mut gravity, mut steer): (impl FnMut(Quat, Vec3) -> Vec3, impl FnMut(Quat, Vec3, f32) -> Option<Vec3>),
    part: Option<SinglePartFlight>, drift: &mut FlightDrift,
    aero: Option<super::aero::Flight<'_>>, mut next: impl FnMut(Vec3, Vec3) -> Option<(f32, f32)>) -> (Motion, Vec3, Vec3) {
    let Input { mut linear, spin, push, twist, mut blast_twist, steering, .. } = input;
    // (an aerodynamic body turns under its torque whether or not it started spinning)
    let wants_spin = spin != Vec3::ZERO || twist != Vec3::ZERO || blast_twist != Vec3::ZERO || aero.is_some() || steering;
    if let Some(body) = &body && push != Vec3::ZERO && body.mass > 0.0 {
        linear += push / body.mass;
    }
    // (an assembly with no inertia to turn, all of it Massless, does not spin)
    let inverse = body.as_ref().filter(|_| wants_spin).and_then(|body| {
        if RIGID { finite_inverse_inertia(body.inertia) }
        else { (body.inertia.determinant().abs() > 1e-12).then(|| body.inertia.inverse()) }
    });
    let turning = body.as_ref().filter(|_| inverse.is_some());
    let inverse = inverse.unwrap_or(Mat3::ZERO);
    let mut momentum = turning.map(|body| body.inertia * spin + twist).unwrap_or(Vec3::ZERO);
    let plain_scalar = part.is_some_and(|p| p.isotropic) && turning.is_some();
    // A fluid-forced body carries its angular velocity from step to step and takes the aero torque through the
    // world inverse inertia (unverified in Studio: fitted to recordings removed in 59575c969).
    // Carrying its world momentum with an explicit turn instead
    // turns any torque along a thin rod into spin about its tiny long-axis inertia: 0.4x12x0.4 rod-spin reached
    // 850 rad/s by frame 9.
    let scalar_spin = plain_scalar || (aero.is_some() && turning.is_some());
    let mut free_spin = spin;
    let initial_linear = linear;
    let mut angular_kick = if scalar_spin && twist != Vec3::ZERO { inverse * twist } else { Vec3::ZERO };
    let initial_spin = if turning.is_some() && blast_twist != Vec3::ZERO { inverse * (momentum + blast_twist) }
        else if scalar_spin { free_spin + angular_kick } else if turning.is_some() { inverse * momentum } else { Vec3::ZERO };
    let mut prior_spin = initial_spin;

    // The 5.6-mass cube in both world-roots takes distinguishes force * dt * inverse mass
    // from g * dt at gravity 24. At gravity 196.2 the same order retains all seed/spinning-cube velocities.
    let origin = part.map_or(Vec3::ZERO, |p| p.centre);
    let mass = part.map(|p| (p.mass, p.mass.recip()));
    let mut position = origin;
    let mut turn = Quat::IDENTITY;
    let spin_at = |turn: Quat, momentum: Vec3| {
        let rotation = Mat3::from_quat(turn);
        rotation * (inverse * (rotation.transpose() * momentum))
    };
    while let Some((h, overlap)) = next(linear, prior_spin) {
        let step_linear = linear;
        if overlap > 0.0 {
            // Studio interpolates between the two rounded physical poses. The
            // earlier gravity and damping impulses still span the whole old step.
            let fraction = 1.0 - overlap / drift.dt;
            position = drift.start + (position - drift.start) * fraction;
            if prior_spin != Vec3::ZERO {
                turn = (Quat::from_scaled_axis(-prior_spin * overlap) * turn).normalize();
            }
        }
        *drift = FlightDrift { start: position, dt: h };
        let g = gravity(turn, linear);
        linear += gravity_delta(g, h, mass);
        // Aerodynamics (world/aero.rs): implicit, at the velocities this step ends with.
        let mut aero_impulse = (Vec3::ZERO, Vec3::ZERO);
        if let Some(flight) = &aero {
            let rotation = Mat3::from_quat(turn) * flight.start_rot;
            let centre = flight.start_centre + (position - origin);
            let rho = flight.air.density_at(centre.y);
            let wind = flight.air.wind_at(centre.y);
            let world_inverse = if turning.is_some() { let r = Mat3::from_quat(turn); r * inverse * r.transpose() } else { Mat3::ZERO };
            let end_spin = if turning.is_none() { Vec3::ZERO } else if scalar_spin {
                free_spin + angular_kick
            } else {
                let factor = (-SPIN_DECAY * h).exp();
                spin_at(turn, momentum * factor + blast_twist)
            };
            let (buoyancy, lift) = flight.body.buoyancy(rotation, g, rho);
            let inverse_mass = flight.mass.recip();
            // Shielding (aero.rs) acts at the step's starting state, outside the implicit solve.
            let shielded = flight.shield && flight.body.is_shielded();
            let lagged = shielded && super::aero::shield_lag_enabled();
            let loss = if lagged {
                let (f, t) = flight.body.shield_loss(rotation, step_linear, prior_spin, wind, rho);
                (f * h, t * h)
            } else { (Vec3::ZERO, Vec3::ZERO) };
            for _ in 0..12 {
                let (v, w) = (linear + aero_impulse.0 * inverse_mass, end_spin + world_inverse * aero_impulse.1);
                let (force, torque) = if shielded && !lagged { flight.body.evaluate(rotation, v, w, wind, rho) }
                    else { flight.body.evaluate_unshielded(rotation, v, w, wind, rho) };
                let impulse = ((force + buoyancy) * h + loss.0, (torque + lift) * h + loss.1);
                let settled = (impulse.0 - aero_impulse.0).length() <= 1e-7 * impulse.0.length().max(1e-12)
                    && (impulse.1 - aero_impulse.1).length() <= 1e-7 * impulse.1.length().max(1e-12);
                aero_impulse = impulse;
                if settled { break; }
            }
            linear += aero_impulse.0 * inverse_mass;
        }
        position += linear * h;
        if turning.is_some() {
            // (a SkateboardPlatform's Steer torque, from the spin at the start of the step, enters after the damping)
            let steer = steer(turn, prior_spin, h);
            let factor = if scalar_spin {
                // Legacy free-spin-40 measured these three multipliers and the first undamped impulse.
                if h == 1.0 / 240.0 { f32::from_bits(0x3f7ff1fd) }
                else if h == 1.0 / 120.0 { f32::from_bits(0x3f7fe3fd) }
                else if h == 1.0 / 60.0 { f32::from_bits(0x3f7fc7fd) }
                else { physical_spin_damping(h) }
            } else { (-SPIN_DECAY * h).exp() };
            // Damp, then add the pending impulse, then turn: one order for both turn methods.
            let omega = if scalar_spin {
                free_spin = free_spin * factor + std::mem::take(&mut angular_kick);
                if let Some(impulse) = steer {
                    let rotation = Mat3::from_quat(turn);
                    free_spin += rotation * (inverse * (rotation.transpose() * impulse));
                }
                if aero_impulse.1 != Vec3::ZERO {
                    let r = Mat3::from_quat(turn);
                    free_spin += r * inverse * r.transpose() * aero_impulse.1;
                }
                free_spin
            } else {
                momentum *= factor;
                if let Some(impulse) = steer { momentum += impulse; }
                // Studio 0.747 events/explosion-joints: the first impulse enters after damping.
                if blast_twist != Vec3::ZERO { momentum += std::mem::take(&mut blast_twist); }
                momentum += aero_impulse.1;
                spin_at(turn, momentum)
            };
            prior_spin = omega;
            let angle = omega.length() * h;
            if angle > 0.0 {
                turn = (Quat::from_axis_angle(omega / omega.length(), angle) * turn).normalize();
            }
        }
    }
    let omega = if scalar_spin { free_spin + angular_kick } else if turning.is_some() { spin_at(turn, momentum) } else { Vec3::ZERO };
    let moved = position - origin;
    let single_position = part.filter(|p| p.centred && !wants_spin && position.is_finite()).map(|_| position);
    let centre = turning.map(|body| body.centre);
    (Motion { linear, omega, moved, single_position, turn, centre }, initial_linear, initial_spin)
}

/// How the quiet writes of one finish_frame are told to the property hooks,
/// worked out at the first: whether any hook has a use for a part's motion.
#[derive(Default)]
pub(super) struct Publication {
    dispatch: Option<Dispatch>,
}

#[derive(Clone, Copy, PartialEq)]
enum Dispatch {
    Ordered,
    Quiet,
    Check,
}

impl Publication {
    pub(super) fn publish(&mut self, state: &mut State, reflection: &Reflection, hooks: &Hooks,
        setup: &Setup, assembly: (InstanceId, &[InstanceId]), motion: Motion) {
        publish_motion::<false>(state, reflection, hooks, setup, assembly, motion, Some(self));
    }

    fn dispatch(&mut self, state: &State, hooks: &Hooks, setup: &Setup, mode: crate::MotionHooks) -> Dispatch {
        use crate::MotionHooks;
        static DENSE: std::sync::OnceLock<MotionHooks> = std::sync::OnceLock::new();
        let dispatch = *self.dispatch.get_or_insert_with(|| {
            let switch = crate::env_track::cached(crate::env_track::Key::R_ENGINE_DENSE_MOTION, &DENSE, |v| match v {
                Some("0") => MotionHooks::All,
                Some("check") => MotionHooks::Check,
                _ => MotionHooks::Filtered,
            });
            let (Some(al), Some(aa), Some(rv)) = (setup.assembly_linear, setup.assembly_angular, setup.rot_velocity)
                else { return Dispatch::Ordered };
            if mode == MotionHooks::All || switch == MotionHooks::All
                || !hooks.motion_is_unobserved(state, [setup.cframe, setup.velocity, al, aa, rv]) {
                return Dispatch::Ordered;
            }
            if mode == MotionHooks::Check || switch == MotionHooks::Check { Dispatch::Check } else { Dispatch::Quiet }
        });
        debug_assert!(dispatch == Dispatch::Ordered || state.physics.is_none() && state.quiet_write && state.gravity.is_stepping());
        dispatch
    }
}

pub(super) fn publish(state: &mut State, reflection: &Reflection, hooks: &Hooks, setup: &Setup,
    component: &[InstanceId], part: InstanceId, motion: Motion) {
    publish_motion::<false>(state, reflection, hooks, setup, (part, component), motion, None);
}

pub(super) fn publish_invalid_rotation(state: &mut State, reflection: &Reflection, hooks: &Hooks, setup: &Setup,
    root: InstanceId, motion: Motion) {
    publish_motion::<true>(state, reflection, hooks, setup, (root, std::slice::from_ref(&root)), motion, None);
}

fn publish_motion<const INVALID_ROTATION: bool>(state: &mut State, reflection: &Reflection, hooks: &Hooks, setup: &Setup,
    (part, component): (InstanceId, &[InstanceId]), motion: Motion, publication: Option<&mut Publication>) {
    let Motion { mut linear, mut omega, moved, single_position, turn, centre } = motion;
    if INVALID_ROTATION { linear = Vec3::NAN; omega = Vec3::NAN; }
    // (a step that moves the assembly leaves its parts for a client to work out again at their next placed read: placed_read)
    let moves = INVALID_ROTATION || moved != Vec3::ZERO || turn != Quat::IDENTITY;
    state.gravity.stepping = true;
    state.quiet_write = true;
    // simulate owns the scene through writeback. Without its installed
    // Humanoid controller (including simple flight), keep ordinary dispatch.
    // The local mode cannot escape this call, even on an early exit.
    use crate::MotionHooks;
    static MODE: std::sync::OnceLock<MotionHooks> = std::sync::OnceLock::new();
    let mode = if state.physics.is_none() && state.humanoids.control.is_some() {
        crate::env_track::cached(crate::env_track::Key::R_ENGINE_MOTION_HOOKS, &MODE, |value| match value {
            Some("0") => MotionHooks::All,
            Some("check") => MotionHooks::Check,
            _ => MotionHooks::Filtered,
        })
    } else { MotionHooks::All };
    let dispatch = publication.map_or(Dispatch::Ordered, |p| p.dispatch(state, hooks, setup, mode));
    let observed = dispatch != Dispatch::Quiet;
    let hook_cf = observed && hooks.has_active_property_hooks(state, setup.cframe);
    let hook_vel = observed && hooks.has_active_property_hooks(state, setup.velocity);
    let hook_al = observed && setup.assembly_linear.is_some_and(|name| hooks.has_active_property_hooks(state, name));
    let hook_aa = observed && setup.assembly_angular.is_some_and(|name| hooks.has_active_property_hooks(state, name));
    let hook_rv = observed && setup.rot_velocity.is_some_and(|name| hooks.has_active_property_hooks(state, name));
    let any_hooks = hook_cf || hook_vel || hook_al || hook_aa || hook_rv;
    let has_joints = state.joints.has_components();
    let placing_joints = has_joints && state.joints.is_placing();
    let mut cframe_changed_count = 0u32;
    let mut first_cframe_changed = part;
    let mut frame_spare = state.gravity.frame_spare.take();
    static SLOTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let cache = crate::env_track::cached(crate::env_track::Key::R_ENGINE_MOTION_SLOTS, &SLOTS, |value| value != Some("0"));
    let mut previous_unit = None;
    let delta = centre.filter(|_| cache && component.len() > 1).map(|c| crate::dom::assembly_turn(c, moved, turn));
    let mut remaining = component;
    if dispatch == Dispatch::Quiet && !placing_joints && moves && single_position.is_none()
        && let (Some(transform), Some(c), Some(al), Some(aa), Some(rv)) =
            (&delta, centre, setup.assembly_linear, setup.assembly_angular, setup.rot_velocity)
    {
        let names = [setup.cframe, setup.velocity, al, aa, rv];
        // Scratch space for a batch of parts. Larger assemblies continue
        // in order, and any unconverted suffix uses the general writer.
        let mut results = [(0, Vec3::ZERO); 16];
        while !remaining.is_empty() {
            let count = state.dom.write_assembly(remaining, names, transform, (c, moved), (linear, omega), &mut results);
            let (done, rest) = remaining.split_at(count);
            for (&other, &(mask, velocity)) in done.iter().zip(&results) {
                if mask & crate::dom::MOTION_CFRAME != 0 {
                    if cframe_changed_count == 0 { first_cframe_changed = other; }
                    cframe_changed_count += 1;
                    super::broadphase::part_moved(state, other, setup.cframe, &mut previous_unit);
                }
                record_motion(state, other, velocity, linear, omega, true, true);
            }
            remaining = rest;
            if count < results.len() { break; }
        }
    }
    for &other in remaining {
        let (mask, velocity) = state.dom.write_part_motion::<INVALID_ROTATION>(
            other,
            setup.cframe,
            setup.velocity,
            setup.assembly_linear,
            setup.assembly_angular,
            setup.rot_velocity,
            moved,
            single_position,
            turn,
            centre,
            linear,
            omega,
            &mut frame_spare,
            delta.as_ref(),
        );
        if mask & crate::dom::MOTION_CFRAME != 0 {
            if cframe_changed_count == 0 {
                first_cframe_changed = other;
            }
            cframe_changed_count += 1;
            if cache && !any_hooks && !placing_joints {
                super::broadphase::part_moved(state, other, setup.cframe, &mut previous_unit);
            } else {
                super::broadphase::stored(state, reflection, other, setup.cframe);
            }
            if placing_joints {
                joints::stored(state, other, setup.cframe, None);
            }
        }
        if any_hooks && mask != 0 {
            if hook_cf && mask & crate::dom::MOTION_CFRAME != 0 {
                hooks.publish_property(state, other, setup.cframe, mode);
            }
            if hook_vel && mask & crate::dom::MOTION_VELOCITY != 0 {
                hooks.publish_property(state, other, setup.velocity, mode);
            }
            if hook_al && mask & crate::dom::MOTION_ASSEMBLY_LINEAR != 0 && let Some(name) = setup.assembly_linear {
                hooks.publish_property(state, other, name, mode);
            }
            if hook_aa && mask & crate::dom::MOTION_ASSEMBLY_ANGULAR != 0 && let Some(name) = setup.assembly_angular {
                hooks.publish_property(state, other, name, mode);
            }
            if hook_rv && mask & crate::dom::MOTION_ROT_VELOCITY != 0 && let Some(name) = setup.rot_velocity {
                hooks.publish_property(state, other, name, mode);
            }
        }
        record_motion(state, other, velocity, linear, omega, cache, moves);
    }
    state.gravity.frame_spare = frame_spare;
    state.joints.motion = true;
    state.quiet_write = false;
    state.gravity.stepping = false;
    // (the centres of mass read since the last step, worked out again where the step left the parts)
    if has_joints {
        joints::published_assembly(state, part, first_cframe_changed, cframe_changed_count);
    }
}

#[inline]
fn record_motion(state: &mut State, other: InstanceId, velocity: Vec3, linear: Vec3, omega: Vec3, cache: bool, moves: bool) {
    if cache && moves && state.gravity.repeat_move(other, velocity, linear, omega) { return; }
    state.gravity.record_flight(other, linear, omega);
    set_body(state, other, velocity, omega);
    state.gravity.moving.insert(other, ());
    if moves {
        state.gravity.stale.insert(other, STALE_STEP);
    } else if !state.gravity.stale.is_empty() {
        state.gravity.stale.remove(&other);
    }
}

/// The motion of `id`'s assembly at `point` as GetVelocityAtPosition reads it: its velocity there (its root's velocity, the root's
/// Velocity, and its spin across the point's offset from the root, as a client keeps an assembly's motion) and its spin.
fn motion_at(lua: &Lua, engine: &Rc<Engine>, setup: &Setup, id: InstanceId, point: Vec3) -> Result<(Vec3, Vec3), crate::lua::Flow> {
    let read = |text: &str, id: InstanceId| -> Result<Vec3, crate::lua::Flow> {
        let Some(property) = engine.reflection.name_id(text) else { return Ok(Vec3::ZERO) };
        let class = engine.state.borrow().dom.at(id).class;
        let getter = engine.behaviors.borrow().find_getter(&engine.reflection, class, property).cloned();
        // (a getter's answer, else the stored value scripts read)
        Ok(match getter {
            Some(getter) => super::vector_arg(&getter(lua, engine, id)?).unwrap_or(Vec3::ZERO),
            None => engine.state.borrow().dom.raw_get(id, property).and_then(frame::vector_of).unwrap_or(Vec3::ZERO),
        })
    };
    let root = joints::root_part(&mut engine.state.borrow_mut(), &engine.reflection, id).unwrap_or(id);
    let (velocity, spin) = (read("Velocity", root)?, read("AssemblyAngularVelocity", root)?);
    let pose = frame::affine_of(engine.state.borrow().dom.raw_get(root, setup.cframe));
    let offset = point - Vec3::from(pose.translation);
    // Both Studio 0.747 events/point-velocity takes round the displacement through
    // the root's axes. At (310, 60, 40) the common point reads X = 0.312244773.
    let offset = if engine.options.physics {
        let axes = Mat3::from(pose.matrix3);
        axes * (axes.transpose() * offset)
    } else { offset };
    Ok((velocity + spin.cross(offset), spin))
}

/// Where `part`'s assembly's centre of mass is (AssemblyCenterOfMass), for Animator:ApplyJointVelocities (animation/mod.rs
/// apply_joint_velocity); None before the world is installed.
pub(crate) fn assembly_centre(engine: &Engine, part: InstanceId) -> Option<Vec3> {
    let setup = engine.state.borrow().gravity.setup.clone()?;
    let mut state = engine.state.borrow_mut();
    Some(joints::assembly_body(&mut state, &engine.reflection, part, true, |state, part| part_point(state, &setup, part)).1)
}

/// `part`'s assembly's motion at `point` ([`motion_at`]: the velocity there and the spin), for Animator:ApplyJointVelocities.
pub(crate) fn assembly_motion_at(lua: &Lua, engine: &Rc<Engine>, part: InstanceId, point: Vec3) -> Result<(Vec3, Vec3), crate::lua::Flow> {
    let Some(setup) = engine.state.borrow().gravity.setup.clone() else { return Ok((Vec3::ZERO, Vec3::ZERO)) };
    motion_at(lua, engine, &setup, part, point)
}

/// BasePart's mass and impulses: Mass, AssemblyMass, AssemblyCenterOfMass and GetMass() read the masses above; ApplyImpulse,
/// ApplyImpulseAtPosition and ApplyAngularImpulse act at an unanchored part's next physics step (read back after it), as measured.
fn install_body(engine: &Rc<Engine>, setup: &Rc<Setup>) {
    let reflection = &engine.reflection;
    let Some(base_part) = reflection.class_id("BasePart") else { return };
    let name = |text: &str| reflection.name_id(text);
    let mut behaviors = engine.behaviors.borrow_mut();
    let number = |value: f32| Ok(LuaValue::Number(value as f64));
    if let Some(mass) = name("Mass") {
        let setup = setup.clone();
        behaviors.add_getter(base_part, mass, crate::services::getter(move |_, engine, id| number(own_mass(&mut engine.state.borrow_mut(), &engine.reflection, &setup, id))));
    }
    if let Some(get_mass) = name("GetMass") {
        let setup = setup.clone();
        behaviors.add_method(base_part, get_mass, crate::services::method(move |_, engine, id, _| {
            Ok(crate::lua::values([LuaValue::Number(own_mass(&mut engine.state.borrow_mut(), &engine.reflection, &setup, id) as f64)]))
        }));
    }
    // CenterOfMass: the part's own mass centre in its local frame, in studs (its float32 order is unverified: see
    // `part_body`); before this the reflection default for the class's default size was returned
    if let Some(own_centre) = name("CenterOfMass") {
        behaviors.add_getter(base_part, own_centre, crate::services::getter(move |lua, engine, id| {
            let (centre, _, _) = part_local_point(&engine.state.borrow(), id);
            Ok(crate::lua::convert::to_lua(lua, engine, &frame::vector_value(centre))?)
        }));
    }
    // (the assembly's mass and centre, kept with its component while its parts stay where they are: joints::assembly_body)
    let assembly = |engine: &Rc<Engine>, setup: &Setup, id: InstanceId, centre: bool| {
        let mut state = engine.state.borrow_mut();
        let (mass, centre) = joints::assembly_body(&mut state, &engine.reflection, id, centre, |state, part| part_point(state, setup, part));
        Body { mass, centre, inertia: Mat3::ZERO }
    };
    if let Some(assembly_mass) = name("AssemblyMass") {
        let setup = setup.clone();
        behaviors.add_getter(base_part, assembly_mass, crate::services::getter(move |_, engine, id| number(assembly(engine, &setup, id, false).mass)));
    }
    if let Some(centre_of_mass) = name("AssemblyCenterOfMass") {
        let setup = setup.clone();
        behaviors.add_getter(base_part, centre_of_mass, crate::services::getter(move |lua, engine, id| {
            let centre = assembly(engine, &setup, id, true).centre;
            Ok(crate::lua::convert::to_lua(lua, engine, &frame::vector_value(centre))?)
        }));
    }
    // AngularAccelerationToTorque(acceleration, spin = 0) and TorqueToAngularAcceleration(torque, spin = 0): through the assembly's
    // inertia about its centre of mass, I a + w x (I w) and its inverse; an anchored assembly, or a part outside every world, answers
    // inf and 0 (Studio 0.747, a playing client and its server: a lone block, a welded pair turned, a Ball, a Massless part alone;
    // tools/parity/probes/part_methods.luau)
    for (method_name, to_torque) in [("AngularAccelerationToTorque", true), ("TorqueToAngularAcceleration", false)] {
        let Some(method_id) = name(method_name) else { continue };
        let setup = setup.clone();
        behaviors.add_method(base_part, method_id, crate::services::method(move |lua, engine, id, args| {
            let given = super::parts::vector_argument(engine, args, 1)?;
            let spin = if args.get(2).is_nil() { Vec3::ZERO } else { super::parts::vector_argument(engine, args, 2)? };
            let inertia = {
                let mut state = engine.state.borrow_mut();
                let root = joints::root_part(&mut state, &engine.reflection, id);
                match root {
                    Some(root) if state.dom.boolean(root, setup.anchored) != Some(true) => {
                        let parts = joints::assembly_parts(&mut state, &engine.reflection, id);
                        let inertia = if engine.options.physics {
                            let body = body_for_torque(&mut state, &engine.reflection, &setup, &parts, &mut TorqueParts::default());
                            // A welded partial record gives both methods the identity tensor, even on a
                            // Massless follower. A lone partial record still gives NaN before retirement.
                            if parts.len() > 1 && (!body.inertia.is_finite() || parts[1..].iter().any(|&part| {
                                massless(&state, &setup, part) && !part_body::<true>(&state, &setup, part).1.is_finite()
                            })) { Mat3::IDENTITY } else { body.inertia }
                        } else { body_of(&state, &setup, &parts).inertia };
                        Some(inertia)
                    }
                    _ => None,
                }
            };
            let answer = match inertia {
                Some(inertia) if to_torque => inertia * given + spin.cross(inertia * spin),
                Some(inertia) => {
                    let inverse = if engine.options.physics { inverse_inertia(inertia) } else { inertia.inverse() };
                    inverse * (given - spin.cross(inertia * spin))
                }
                None if to_torque => Vec3::splat(f32::INFINITY),
                None => Vec3::ZERO,
            };
            Ok(crate::lua::values([crate::lua::convert::to_lua(lua, engine, &frame::vector_value(answer))?]))
        }));
    }
    // GetVelocityAtPosition(point): the assembly's velocity at the point, its root's velocity (the root's Velocity) and its spin across
    // the point's offset from the root, as a client keeps an assembly's motion (measured as above)
    if let Some(method_id) = name("GetVelocityAtPosition") {
        let setup = setup.clone();
        behaviors.add_method(base_part, method_id, crate::services::method(move |lua, engine, id, args| {
            let point = super::parts::vector_argument(engine, args, 1)?;
            let (answer, _) = motion_at(lua, engine, &setup, id, point)?;
            Ok(crate::lua::values([crate::lua::convert::to_lua(lua, engine, &frame::vector_value(answer))?]))
        }));
    }
    let vector = |args: &crate::lua::Args, index: usize| frame::vector_of(&crate::lua::convert::from_lua(args.get(index)));
    for (method, kind) in [("ApplyImpulse", 0u8), ("ApplyAngularImpulse", 1), ("ApplyImpulseAtPosition", 2)] {
        let Some(method_name) = name(method) else { continue };
        let setup = setup.clone();
        behaviors.add_method(base_part, method_name, crate::services::method(move |_, engine, id, args| {
            let Some(impulse) = vector(args, 1) else { return crate::lua::raise("Argument 1 missing or nil") };
            let at = if kind == 2 {
                let Some(at) = vector(args, 2) else { return crate::lua::raise("Argument 2 missing or nil") };
                Some(at)
            } else {
                None
            };
            let centre = at.map(|_| {
                if !engine.options.physics { return assembly(engine, &setup, id, true).centre; }
                // The impulse uses the centre of the physical body at its published poses.
                let mut state = engine.state.borrow_mut();
                let parts = joints::assembly_parts(&mut state, &engine.reflection, id);
                let root = parts[0];
                let points = parts.iter().map(|&part| {
                    let (at, mass, massless) = part_point(&state, &setup, part);
                    (at, if part != root && massless { 0.0 } else { mass })
                });
                let origin = part_point(&state, &setup, root).0;
                origin + joints::mass_centre(&state, points).1
            });
            let mut state = engine.state.borrow_mut();
            if let Some(pending) = pending_impulse(&mut state, &engine.reflection, &setup, id) {
                match (kind, at, centre) {
                    (0, ..) => pending.linear += impulse,
                    (1, ..) => pending.angular += impulse,
                    (_, Some(at), Some(centre)) => {
                        pending.linear += impulse;
                        pending.angular += (at - centre).cross(impulse);
                    }
                    _ => {}
                }
            }
            Ok(crate::lua::none())
        }));
    }
}

fn pending_impulse<'a>(state: &'a mut State, reflection: &Reflection, setup: &Setup, part: InstanceId) -> Option<&'a mut PendingImpulse> {
    if state.dom.boolean(part, setup.anchored) != Some(false) { return None; }
    // A visual excluded from the solver still transmits an impulse to its mobile carrier.
    let target = if state.physics.as_ref().is_some_and(|scene| scene.untracked_visual(&state.dom, part)) {
        let root = joints::grid_root(state, reflection, part);
        if state.dom.boolean(root, setup.anchored) == Some(true) { return None; }
        root
    } else { part };
    if let Some(physics) = &mut state.physics { physics.motion_changed(target); }
    Some(state.gravity.impulses.get_or_default(target))
}

pub(super) fn blast_impulse(state: &mut State, reflection: &Reflection, setup: &Setup, part: InstanceId, linear: Vec3, angular: Vec3) {
    if let Some(pending) = pending_impulse(state, reflection, setup, part) {
        pending.linear += linear;
        pending.blast_angular += angular;
    }
}
