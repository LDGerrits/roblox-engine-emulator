//! Terrain voxels (R_ENGINE_TERRAIN_VOXELS): the Workspace's Terrain as a sparse grid of 4-stud cells, each a material and an
//! occupancy, written by `FillBlock`, `FillBall`, `FillWedge`, `FillRegion`, `WriteVoxels` and an explosion's crater, read by
//! `ReadVoxels` and counted by `CountCells`. What moves stands on its surface
//! (world/physics/terrain.rs); no query meets it yet.
//!
//! Every rule below gives the cells unmodified Studio 0.751 reads back one by one with ReadVoxels, in five scenes of documented
//! terrain calls recorded on a server, two sessions alike each (eng-api-2/studio-terrain-voxels: studio_terrain_voxels_fillblock,
//! _fillball, _crater and _fillwedge; eng-api-2/studio-terrain-edges: studio_terrain_count_cells_edges): in float32
//! arithmetic, all 53,497 cells those dumps hold exactly (the crater's with physics on, which explosions need).
//!
//! - **A cell** holds a material and an occupancy byte `b` (0 to 255). ReadVoxels reads `(b + 1) / 256`, and a cell with `b`
//!   0 is empty: Air at 0 (measured: every occupancy Studio returned is k/256 with k = 0 or 2 to 256).
//! - **A fill's occupancy** at a cell is a float `v` of the cell's centre, stored as `round(v · 255)` (0.25 reads 65/256, 0.5
//!   reads 129/256); WriteVoxels stores `floor(v · 255)` (0.5 reads 0.5, 0.333 reads 85/256).
//!   - FillBlock: in the block's own axes, the least of the three overlaps of the cell's span `[p − 2, p + 2]` with the block's
//!     `[−h, h]`, over 4 (rotated blocks included: yaw45, tilted).
//!   - FillBall: `(r − d) / 4 + 0.5`, d the distance from the ball's centre to the cell's.
//!   - FillWedge: the overlap along the wedge's X, measured from its top edge's corner at `+h` (the cell's X over `[−2 · h.x, 0]`:
//!     rounding ties at its X faces fall as Studio's do on a wedge rolled by π), and up its Y a staircase: the cell filled from its bottom up to the slope's
//!     height at the cell's low Z (`((p.z − 2) · h.y / h.z − (p.y − 2)) / 4`), for a cell whose centre lies within 2 studs of
//!     the wedge's Y and Z extents; past that, nothing. The wedge's full face is at +Z, its slope falls toward −Z.
//!   - FillRegion: whole cells.
//! - **A fill meets what a cell holds:** the same material keeps the larger byte; Water never replaces another material; any
//!   other material replaces the cell when its byte is at least the cell's, else leaves it. Air leaves `min(b, 255 − air)`.
//! - **A crater** (an Explosion with ExplosionType Craters and BlastPressure above 0: world/physics/events.rs) is FillBall(Air)
//!   at the explosion with radius BlastRadius, which leaves Water cells as they were (r 1 to 20, off-grid centres, rock beside
//!   water, a crater half in air).
//! - **Materials:** a material that is no terrain material (Plastic) fills Grass.
//! - **Regions** (ReadVoxels, WriteVoxels, FillRegion): the cells from `floor(min / 4)` to `floor(max / 4)`, the last one
//!   excluded, so an unaligned region is read and written (a Region3 from +1 to +9 reads two cells, its first the cell at 0).
//!
//! Not matched: CountCells after studio_terrain_count_cells_edges' writes, where Studio counts 282 and the cells read back hold
//! 261 non-empty ones (r-engine counts those). Studio counts single cells in 8-cell blocks rounded up to even (studio-terrain-count-3), but
//! that rule gives 288 for the scene's own cells, so CountCells' rule is not known.
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use glam::{Affine3A, IVec3, Vec3};
use mlua::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{camera, cframe_arg, vector_arg};
use crate::{
    Engine,
    reflection::EnumItemId,
    lua::{Args, Flow, convert, none, raise, values},
    services::MethodFn,
    value::Value,
};

/// R_ENGINE_TERRAIN_VOXELS=0: Terrain holds no voxels, as before: its Fill*, ReadVoxels and WriteVoxels are not emulated, CountCells
/// returns 0 and an explosion's crater cuts nothing.
pub fn voxels_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    crate::env_track::cached(crate::env_track::Key::R_ENGINE_TERRAIN_VOXELS, &ON, |value| value != Some("0"))
}

/// A cell's side, in studs
pub(super) const CELL: f32 = 4.0;

/// The terrain materials, by the index a cell stores (0, Air, is an empty cell's)
pub(super) const MATERIALS: [&str; 23] = [
    "Air", "Water", "Grass", "Slate", "Concrete", "Brick", "Sand", "WoodPlanks", "Rock", "Glacier", "Snow", "Sandstone", "Mud",
    "Basalt", "Ground", "CrackedLava", "Asphalt", "Cobblestone", "Ice", "LeafyGrass", "Salt", "Limestone", "Pavement",
];
const AIR: u8 = 0;
const WATER: u8 = 1;
const GRASS: u8 = 2;

/// The most cells ReadVoxels and WriteVoxels take (measured: a region of 162³ cells, just past 2²², raises "Region is too large")
const MOST_READ: i64 = 1 << 22;

/// The most cells a fill walks: past it a fill raises "Region is too large" (not measured: a guard against filling the
/// memory; 2²⁶ cells is a 4096 × 256 × 4096-stud block)
const MOST_FILLED: i64 = 1 << 26;

/// One cell: a material (an index of [`MATERIALS`]) and its occupancy byte (0: empty, and Air)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub material: u8,
    pub occupancy: u8,
}

impl Cell {
    const EMPTY: Cell = Cell { material: AIR, occupancy: 0 };

    /// The occupancy ReadVoxels returns: `(b + 1) / 256`, 0 for an empty cell
    pub fn read(self) -> f64 {
        if self.occupancy == 0 { 0.0 } else { (f64::from(self.occupancy) + 1.0) / 256.0 }
    }
}

/// Cells along a chunk's side
pub(super) const CHUNK: i32 = 16;
const CHUNK_CELLS: usize = (CHUNK * CHUNK * CHUNK) as usize;

/// A chunk's cells, shared with the copies a loopback server sent until one side writes ([`Changes`])
type Cells = Arc<[Cell; CHUNK_CELLS]>;

struct Chunk {
    cells: Cells,
    /// Its non-empty cells
    filled: u32,
    /// [`Voxels::version`] at its last change
    version: u64,
}

/// The Terrain's cells, in chunks of 16³ made when a cell in one is first filled
#[derive(Default)]
pub struct Voxels {
    chunks: FxHashMap<IVec3, Chunk>,
    /// Non-empty cells in all chunks
    filled: u64,
    /// Bumped by every change to a cell or a slot: the recorder takes the voxels again when it moves
    version: u64,
    /// The chunks that were emptied, each with the version it was emptied at ([`Voxels::encode_since`]); one filled again leaves
    gone: FxHashMap<IVec3, u64>,
    /// The material slots SetMaterialSlot set and ResetMaterialSlot cleared, by slot index (None: cleared)
    slots: Vec<(u8, Option<Slot>)>,
    /// The cells each TerrainRegion CopyRegion made holds, by the region's instance
    regions: FxHashMap<crate::InstanceId, Copied>,
    /// The blocks of 32³ cells ([`block`]) a cell was filled in since the last Clear, the cells emptied since too: where a server's
    /// Clear empties its clients' ([`Voxels::receive`])
    blocks: FxHashSet<IVec3>,
    /// On a loopback server, what its clients have not heard of ([`Voxels::replicate`])
    pending: Option<Box<Pending>>,
}

/// A loopback server's cells and slots as its clients last heard of them, where they changed since
#[derive(Default)]
struct Pending {
    /// [`Voxels::version`] when the changes were last taken: a chunk at or below it has not changed since
    taken: u64,
    /// Each chunk changed since, with its cells before (None: it had none)
    chunks: FxHashMap<IVec3, Option<Cells>>,
    /// The slot entries before the first slot changed since
    slots: Option<Vec<(u8, Option<Slot>)>>,
    /// The blocks a Clear since emptied
    cleared: FxHashSet<IVec3>,
    /// The frame's log holds the place these go out in
    logged: bool,
}

/// What a loopback server's client hears of the Terrain: the whole of it at the join ([`Voxels::copy`]), then a frame's changes
/// ([`Voxels::take_changes`]). Cells are shared, not copied: which of a chunk's changed is worked out where they are applied.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    slots: Vec<(u8, Option<Slot>)>,
    /// The blocks a Clear emptied, before the chunks below changed
    cleared: Vec<IVec3>,
    chunks: Vec<ChunkChange>,
}

#[derive(Clone, Debug)]
struct ChunkChange {
    key: IVec3,
    was: Option<Cells>,
    /// Its cells now and how many are filled (None: none is)
    now: Option<(Cells, u32)>,
}

const _: fn() = || {
    fn send<T: Send>() {}
    send::<Changes>();
};

/// A TerrainRegion's cells: "a snapshot of Terrain retrieved from the CopyRegion method"
struct Copied {
    /// Its SizeInCells
    size: IVec3,
    /// Its cells, x-major ([`index`])
    cells: Vec<Cell>,
}

/// The material slots a voxel's material index names: "Slot 0 is Air and slot 1 is Water ... Slots 2 to 22 hold the default
/// terrain materials ... Slots 23 to 63 are free" (custom-terrain-materials guide); a cell's material index here is its slot
const SLOTS: i32 = 64;

/// A material slot as SetMaterialSlot sets it
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    /// The base material, an index of [`MATERIALS`]
    pub base: u8,
    /// The base material's Enum.Material value
    pub base_value: u16,
    /// The MaterialVariant's name, empty for none
    pub variant: String,
    /// The tint
    pub color: [f32; 3],
}

/// The block of 32³ cells a chunk is in
fn block(chunk: IVec3) -> IVec3 {
    chunk >> 1
}

fn split(cell: IVec3) -> (IVec3, usize) {
    let chunk = IVec3::new(cell.x.div_euclid(CHUNK), cell.y.div_euclid(CHUNK), cell.z.div_euclid(CHUNK));
    let at = cell - chunk * CHUNK;
    (chunk, ((at.x * CHUNK + at.y) * CHUNK + at.z) as usize)
}

impl Voxels {
    pub fn get(&self, cell: IVec3) -> Cell {
        let (chunk, at) = split(cell);
        self.chunks.get(&chunk).map_or(Cell::EMPTY, |chunk| chunk.cells[at])
    }

    pub fn set(&mut self, cell: IVec3, value: Cell) {
        // (a cell made Air is empty, whatever it held: ReplaceMaterial to Air takes it out of CountCells, Studio 0.752)
        let value = if value.occupancy == 0 || value.material == AIR { Cell::EMPTY } else { value };
        let (key, at) = split(cell);
        let chunk = match self.chunks.get_mut(&key) {
            Some(chunk) if chunk.cells[at] == value => return,
            Some(chunk) => {
                if let Some(pending) = &mut self.pending
                    && chunk.version <= pending.taken
                {
                    pending.chunks.entry(key).or_insert_with(|| Some(chunk.cells.clone()));
                }
                chunk
            }
            None if value == Cell::EMPTY => return,
            None => {
                self.gone.remove(&key);
                self.blocks.insert(block(key));
                if let Some(pending) = &mut self.pending {
                    pending.chunks.entry(key).or_insert(None);
                }
                self.chunks.entry(key).or_insert_with(|| Chunk { cells: Arc::new([Cell::EMPTY; CHUNK_CELLS]), filled: 0, version: 0 })
            }
        };
        let was = chunk.cells[at].occupancy != 0;
        let is = value.occupancy != 0;
        self.version += 1;
        chunk.version = self.version;
        Arc::make_mut(&mut chunk.cells)[at] = value;
        if was != is {
            if is {
                chunk.filled += 1;
                self.filled += 1;
            } else {
                chunk.filled -= 1;
                self.filled -= 1;
            }
        }
        if chunk.filled == 0 {
            self.chunks.remove(&key);
            self.gone.insert(key, self.version);
        }
    }

    /// A number that moves when a cell of the 27 chunks around `chunk` does: what the surface of its cells follows from. None when
    /// the chunk has no cell, so no surface
    pub(super) fn surroundings(&self, chunk: IVec3) -> Option<u64> {
        self.chunks.get(&chunk)?;
        let version = |at: IVec3| self.chunks.get(&at).map(|chunk| chunk.version).or_else(|| self.gone.get(&at).copied()).unwrap_or(0);
        (0..27).map(|i| version(chunk + IVec3::new(i / 9, i / 3 % 3, i % 3) - 1)).max()
    }

    /// The chunks with a cell from `lo` up to and including `hi`, however large that box is
    pub(super) fn chunks_within(&self, lo: IVec3, hi: IVec3, mut visit: impl FnMut(IVec3)) {
        let size = hi.as_dvec3() - lo.as_dvec3() + 1.0;
        if size.element_product() > self.chunks.len() as f64 {
            self.chunks.keys().filter(|at| at.cmpge(lo).all() && at.cmple(hi).all()).for_each(|&at| visit(at));
            return;
        }
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let at = IVec3::new(x, y, z);
                    if self.chunks.contains_key(&at) {
                        visit(at);
                    }
                }
            }
        }
    }

    /// CountCells: the non-empty cells
    pub fn count(&self) -> u64 {
        self.filled
    }

    /// Bumped by every change to a cell or a slot
    pub fn version(&self) -> u64 {
        self.version
    }

    /// A slot's setting: None when it was never set or was cleared last
    pub fn slot(&self, index: u8) -> Option<&Slot> {
        self.slots.iter().find(|(at, _)| *at == index).and_then(|(_, slot)| slot.as_ref())
    }

    /// Whether a voxel may take the slot: Air's 0, a default material's 2 to 22 unless cleared, a free one once set
    pub fn slot_written(&self, index: u8) -> bool {
        let entry = self.slots.iter().find(|(at, _)| *at == index).map(|(_, slot)| slot.is_some());
        match index {
            0 => true,
            2..=22 => entry != Some(false),
            23..=63 => entry == Some(true),
            _ => false,
        }
    }

    /// Sets a slot (`Some`) or clears it (`None`)
    pub fn set_slot(&mut self, index: u8, slot: Option<Slot>) {
        self.version += 1;
        if let Some(pending) = &mut self.pending {
            pending.slots.get_or_insert_with(|| self.slots.clone());
        }
        match self.slots.iter_mut().find(|(at, _)| *at == index) {
            Some((_, held)) => *held = slot,
            None => {
                self.slots.push((index, slot));
                self.slots.sort_unstable_by_key(|(at, _)| *at);
            }
        }
    }

    /// Clear: "removing all material and occupancy data from every voxel"
    pub fn clear(&mut self) {
        if self.filled > 0 {
            self.version += 1;
        }
        let version = self.version;
        self.gone.extend(self.chunks.drain().map(|(key, _)| (key, version)));
        if let Some(pending) = &mut self.pending {
            pending.cleared.extend(self.blocks.iter());
        }
        self.blocks.clear();
        self.filled = 0;
    }

    /// A loopback server's clients hear of every change from now on ([`Voxels::take_changes`])
    pub fn replicate(&mut self) {
        self.pending = Some(Box::new(Pending { taken: self.version, ..Pending::default() }));
    }

    /// Whether this is the first change since the last were taken, which the frame's log takes its place for. Asked once a change.
    fn first_change(&mut self) -> bool {
        self.pending.as_mut().is_some_and(|pending| (!pending.chunks.is_empty() || pending.slots.is_some() || !pending.cleared.is_empty()) && !std::mem::replace(&mut pending.logged, true))
    }

    /// Everything there is, as a joining client takes it: the chunks' cells shared, so a large terrain costs its chunks and not its
    /// cells. None for a Terrain with no cell and no slot set.
    pub fn copy(&self) -> Option<Box<Changes>> {
        if self.chunks.is_empty() && self.slots.is_empty() {
            return None;
        }
        let chunks = self.chunks.iter().map(|(&key, chunk)| ChunkChange { key, was: None, now: Some((chunk.cells.clone(), chunk.filled)) }).collect();
        Some(Box::new(Changes { slots: self.slots.clone(), cleared: Vec::new(), chunks }))
    }

    /// What changed since the changes were last taken (or [`Voxels::replicate`]), each chunk as it was and as it is now; None when
    /// nothing did, or what did is back as it was with no cell
    pub fn take_changes(&mut self) -> Option<Box<Changes>> {
        let pending = self.pending.as_mut()?;
        let Pending { chunks, slots, cleared, .. } = std::mem::replace(&mut **pending, Pending { taken: self.version, ..Pending::default() });
        let chunks: Vec<ChunkChange> = chunks
            .into_iter()
            // (a block cleared since starts from nothing)
            .map(|(key, was)| ChunkChange { key, was: was.filter(|_| !cleared.contains(&block(key))), now: self.chunks.get(&key).map(|chunk| (chunk.cells.clone(), chunk.filled)) })
            .filter(|change| change.was.is_some() || change.now.is_some())
            .collect();
        let slots: Vec<_> = slots.map_or_else(Vec::new, |was| self.slots.iter().filter(|entry| !was.contains(entry)).cloned().collect());
        (!chunks.is_empty() || !slots.is_empty() || !cleared.is_empty()).then(|| Box::new(Changes { slots, cleared: cleared.into_iter().collect(), chunks }))
    }

    /// A server's changes on its client: the cells that changed there, one by one, so a cell the client wrote itself stays until the
    /// server changes that cell. Measured, a 0.751 Studio play test's server and client, three sessions
    /// (tools/parity/probes/loopback/studio_terrain_replicates.luau): a client's own cells 1 to 64 cells from one the server fills
    /// all stay, and cells it erased stay erased. A server's Clear empties the client's own cells too, in every 32³ block the server
    /// has filled a cell in, one it emptied since included, and nowhere else; Air filled over nothing is no such cell (three sessions
    /// alike, studio_terrain_emptied_replicates.luau: which cells go along the axes, and the 2168 counted, which are the cells left
    /// with each 8-cell block's rounded up to even, as in the notes at the top). Own: a Clear forgets the blocks, so a second one
    /// right after it empties nothing. A chunk the client holds as the server did takes the server's whole.
    pub fn receive(&mut self, changes: &Changes) {
        for (index, slot) in &changes.slots {
            self.set_slot(*index, slot.clone());
        }
        for corner in &changes.cleared {
            for at in 0..8 {
                let key = *corner * 2 + IVec3::new(at >> 2, at >> 1 & 1, at & 1);
                if let Some(chunk) = self.chunks.remove(&key) {
                    self.version += 1;
                    self.filled -= u64::from(chunk.filled);
                    self.gone.insert(key, self.version);
                }
            }
        }
        self.chunks.reserve(changes.chunks.len());
        for ChunkChange { key, was, now } in &changes.chunks {
            let same = match (self.chunks.get(key), was) {
                (None, None) => true,
                (Some(held), Some(was)) => Arc::ptr_eq(&held.cells, was),
                _ => false,
            };
            if same && self.pending.is_none() {
                self.version += 1;
                let held = match now {
                    Some((cells, filled)) => {
                        self.gone.remove(key);
                        self.filled += u64::from(*filled);
                        self.chunks.insert(*key, Chunk { cells: cells.clone(), filled: *filled, version: self.version })
                    }
                    None => {
                        self.gone.insert(*key, self.version);
                        self.chunks.remove(key)
                    }
                };
                self.filled -= held.map_or(0, |held| u64::from(held.filled));
                continue;
            }
            let corner = *key * CHUNK;
            for at in 0..CHUNK_CELLS {
                let before = was.as_ref().map_or(Cell::EMPTY, |cells| cells[at]);
                let after = now.as_ref().map_or(Cell::EMPTY, |(cells, _)| cells[at]);
                if before != after {
                    let at = at as i32;
                    self.set(corner + IVec3::new(at / (CHUNK * CHUNK), at / CHUNK % CHUNK, at % CHUNK), after);
                }
            }
        }
    }

    /// ReplaceMaterial: every non-empty cell from `lo` to `hi` holding `from` takes `to`, its occupancy kept
    pub fn replace(&mut self, lo: IVec3, hi: IVec3, from: u8, to: u8) {
        let (first, last) = (split(lo).0, split(hi).0);
        let mut held: Vec<IVec3> = self.chunks.keys().copied().filter(|key| key.cmpge(first).all() && key.cmple(last).all()).collect();
        held.sort_unstable_by_key(|key| (key.x, key.y, key.z));
        for key in held {
            let from_cell = (key * CHUNK).max(lo);
            let to_cell = (key * CHUNK + IVec3::splat(CHUNK - 1)).min(hi);
            for x in from_cell.x..=to_cell.x {
                for y in from_cell.y..=to_cell.y {
                    for z in from_cell.z..=to_cell.z {
                        let at = IVec3::new(x, y, z);
                        let cell = self.get(at);
                        if cell.occupancy != 0 && cell.material == from {
                            self.set(at, Cell { material: to, ..cell });
                        }
                    }
                }
            }
        }
    }

    /// The cells in r-object's `RVoxels` format (r-object scene/terrain.rs `Voxels::encode`), which r-object draws: `RTV1`, a u8
    /// count of slot entries (each the u8 slot, the u16 base Enum.Material value, the tint's three bytes, a u8 1 when cleared,
    /// and the variant's name as a u8 length and its bytes), then each chunk of 16³ cells (sorted) as three i32 chunk
    /// coordinates and runs of a u16 length, the u8 slot (a cell's material index here is its slot: Air 0, Water 1, then the
    /// default materials), the u8 solid occupancy and the u8 liquid occupancy, all little-endian
    pub fn encode(&self) -> Vec<u8> {
        self.encode_chunks(self.chunks.keys().copied().collect())
    }

    /// What changed after [`Voxels::version`] was `version`, in [`Voxels::encode`]'s format: every slot entry, and the chunks with a
    /// cell changed since, each whole (one emptied since is there with no filled cell). From version 0, all of it.
    pub fn encode_since(&self, version: u64) -> Vec<u8> {
        let changed = self.chunks.iter().filter(|(_, chunk)| chunk.version > version).map(|(&key, _)| key);
        let gone = self.gone.iter().filter(|&(_, &at)| version > 0 && at > version).map(|(&key, _)| key);
        self.encode_chunks(changed.chain(gone).collect())
    }

    fn encode_chunks(&self, mut keys: Vec<IVec3>) -> Vec<u8> {
        let mut out = b"RTV1".to_vec();
        out.push(self.slots.len() as u8);
        for (index, slot) in &self.slots {
            out.push(*index);
            let (base, color, variant) = match slot {
                Some(slot) => (slot.base_value, slot.color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8), slot.variant.as_bytes()),
                None => (0, [0; 3], &b""[..]),
            };
            out.extend_from_slice(&base.to_le_bytes());
            out.extend_from_slice(&color);
            out.push(u8::from(slot.is_none()));
            let name = &variant[..variant.len().min(255)];
            out.push(name.len() as u8);
            out.extend_from_slice(name);
        }
        keys.sort_unstable_by_key(|key| (key.x, key.y, key.z));
        out.extend_from_slice(&(keys.len() as u32).to_le_bytes());
        for key in keys {
            for coordinate in [key.x, key.y, key.z] {
                out.extend_from_slice(&coordinate.to_le_bytes());
            }
            let Some(Chunk { cells, .. }) = self.chunks.get(&key) else {
                out.extend_from_slice(&(CHUNK_CELLS as u16).to_le_bytes());
                out.extend_from_slice(&[AIR, 0, 0]);
                continue;
            };
            let mut at = 0;
            while at < CHUNK_CELLS {
                let cell = cells[at];
                let run = cells[at..].iter().take_while(|&&other| other == cell).count();
                out.extend_from_slice(&(run as u16).to_le_bytes());
                out.extend_from_slice(&[cell.material, cell.occupancy, 0]);
                at += run;
            }
        }
        out
    }

    /// Fills every cell from `lo` to `hi` (both included) with `fill` at the occupancy `occupancy` gives the cell's centre.
    /// Air and a crater only empty cells, so they walk the chunks that hold some within the range, and no other cell.
    fn fill(&mut self, lo: IVec3, hi: IVec3, fill: Fill, occupancy: impl Fn(Vec3) -> f32) {
        if matches!(fill, Fill::Air | Fill::Crater) {
            let (first, last) = (split(lo).0, split(hi).0);
            let mut held: Vec<IVec3> =
                self.chunks.keys().copied().filter(|key| key.cmpge(first).all() && key.cmple(last).all()).collect();
            held.sort_unstable_by_key(|key| (key.x, key.y, key.z));
            for key in held {
                let from = (key * CHUNK).max(lo);
                let to = (key * CHUNK + IVec3::splat(CHUNK - 1)).min(hi);
                self.fill_cells_of(from, to, fill, &occupancy);
            }
            return;
        }
        self.fill_cells_of(lo, hi, fill, &occupancy);
    }

    fn fill_cells_of(&mut self, lo: IVec3, hi: IVec3, fill: Fill, occupancy: &impl Fn(Vec3) -> f32) {
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let cell = IVec3::new(x, y, z);
                    let byte = fill_byte(occupancy(centre(cell)));
                    if byte == 0 {
                        continue;
                    }
                    let old = self.get(cell);
                    let new = merge(old, fill, byte);
                    if new != old {
                        self.set(cell, new);
                    }
                }
            }
        }
    }

    pub fn fill_block(&mut self, frame: &Affine3A, size: Vec3, material: u8) {
        let (lo, hi) = oriented_cells(frame, size * 0.5);
        let axes = axes(frame);
        let position = Vec3::from(frame.translation);
        self.fill(lo, hi, Fill::of(material), |c| block_occupancy(local(c, position, &axes), size));
    }

    pub fn fill_ball(&mut self, centre: Vec3, radius: f32, material: u8) {
        self.ball(centre, radius, Fill::of(material));
    }

    fn ball(&mut self, centre: Vec3, radius: f32, fill: Fill) {
        let (lo, hi) = cells_between(centre - Vec3::splat(radius), centre + Vec3::splat(radius));
        self.fill(lo, hi, fill, |c| ball_occupancy(c, centre, radius));
    }

    pub fn fill_wedge(&mut self, frame: &Affine3A, size: Vec3, material: u8) {
        let (lo, hi) = oriented_cells(frame, size * 0.5);
        let axes = axes(frame);
        let position = Vec3::from(frame.translation);
        // Studio measures the wedge's X from its top edge's corner, which breaks rounding ties at its X faces its own way
        // (studio_terrain_voxels_fillwedge upside-down)
        let corner = frame.transform_point3(size * 0.5);
        self.fill(lo, hi, Fill::of(material), |c| wedge_occupancy(local(c, position, &axes), local(c, corner, &axes)[0], size));
    }

    /// FillCylinder: `height` along the frame's Y axis (the reference names no axis: own), its round side falling off as a ball's
    /// surface does and its flat ends as a block's faces do (own)
    pub fn fill_cylinder(&mut self, frame: &Affine3A, height: f32, radius: f32, material: u8) {
        let (lo, hi) = oriented_cells(frame, Vec3::new(radius, height * 0.5, radius));
        let axes = axes(frame);
        let position = Vec3::from(frame.translation);
        self.fill(lo, hi, Fill::of(material), |c| cylinder_occupancy(local(c, position, &axes), height, radius));
    }

    /// An explosion's crater: FillBall(Air) that leaves Water
    pub fn crater(&mut self, centre: Vec3, radius: f32) {
        self.ball(centre, radius, Fill::Crater);
    }

    /// FillRegion: whole cells
    fn fill_cells(&mut self, lo: IVec3, count: IVec3, material: u8) {
        if count.cmple(IVec3::ZERO).any() {
            return;
        }
        self.fill(lo, lo + count - IVec3::ONE, Fill::of(material), |_| 1.0);
    }
}

/// What a fill writes: a material, Air (which cuts), or a crater (Air that leaves Water)
#[derive(Clone, Copy)]
enum Fill {
    Material(u8),
    Air,
    Crater,
}

impl Fill {
    fn of(material: u8) -> Fill {
        if material == AIR { Fill::Air } else { Fill::Material(material) }
    }
}

/// A fill of `byte` meeting the cell `old` (the module's notes)
fn merge(old: Cell, fill: Fill, byte: u8) -> Cell {
    match fill {
        Fill::Crater if old.material == WATER => old,
        Fill::Air | Fill::Crater => Cell { material: old.material, occupancy: old.occupancy.min(255 - byte) },
        Fill::Material(material) => {
            if old.occupancy == 0 {
                Cell { material, occupancy: byte }
            } else if old.material == material {
                Cell { material, occupancy: old.occupancy.max(byte) }
            } else if material == WATER || byte < old.occupancy {
                old
            } else {
                Cell { material, occupancy: byte }
            }
        }
    }
}

/// A fill's occupancy as a cell stores it: `round(v · 255)`, 0 to 255
fn fill_byte(value: f32) -> u8 {
    if value.is_nan() || value <= 0.0 {
        0
    } else if value >= 1.0 {
        255
    } else {
        (value * 255.0 + 0.5).floor() as u8
    }
}

/// WriteVoxels' occupancy as a cell stores it: `floor(v · 255)`, 0 to 255
fn written_byte(value: f32) -> u8 {
    if value.is_nan() || value <= 0.0 {
        0
    } else if value >= 1.0 {
        255
    } else {
        (value * 255.0).floor() as u8
    }
}

fn centre(cell: IVec3) -> Vec3 {
    cell.as_vec3() * CELL + Vec3::splat(CELL / 2.0)
}

/// The frame's axes (its right, up and back vectors)
fn axes(frame: &Affine3A) -> [Vec3; 3] {
    [Vec3::from(frame.matrix3.x_axis), Vec3::from(frame.matrix3.y_axis), Vec3::from(frame.matrix3.z_axis)]
}

/// A point in the frame's own axes, as Studio's float32 arithmetic gives it: each axis's dot product with the offset from the
/// frame's position, summed from x to z (another order breaks the rounding ties of studio_terrain_voxels_fillwedge's rolled wedge
/// otherwise)
fn local(point: Vec3, position: Vec3, axes: &[Vec3; 3]) -> [f32; 3] {
    let d = point - position;
    axes.map(|a| a.x * d.x + a.y * d.y + a.z * d.z)
}

/// The share of a cell's span `[p − 2, p + 2]` inside `[−h, h]`
fn overlap(p: f32, half: f32) -> f32 {
    overlap_between(p, -half, half)
}

/// The share of a cell's span `[p − 2, p + 2]` inside `[low, high]`
fn overlap_between(p: f32, low: f32, high: f32) -> f32 {
    let inside = (p + 2.0).min(high) - (p - 2.0).max(low);
    if inside <= 0.0 {
        0.0
    } else if inside >= CELL {
        1.0
    } else {
        inside / CELL
    }
}

fn block_occupancy(p: [f32; 3], size: Vec3) -> f32 {
    let half = size * 0.5;
    overlap(p[0], half.x).min(overlap(p[1], half.y)).min(overlap(p[2], half.z))
}

fn ball_occupancy(cell: Vec3, centre: Vec3, radius: f32) -> f32 {
    let d = cell - centre;
    let distance = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
    (radius - distance) / CELL + 0.5
}

fn cylinder_occupancy(p: [f32; 3], height: f32, radius: f32) -> f32 {
    let side = (radius - p[0].hypot(p[2])) / CELL + 0.5;
    side.min(overlap(p[1], height * 0.5))
}

/// `p` the cell's centre in the wedge's axes, `x` its X from the corner at `+size / 2`
fn wedge_occupancy(p: [f32; 3], x: f32, size: Vec3) -> f32 {
    let half = size * 0.5;
    // (a NaN coordinate is outside)
    let near = p[1].abs() < half.y + 2.0 && p[2].abs() < half.z + 2.0;
    if !near {
        return 0.0;
    }
    let top = (p[2] - 2.0) * half.y / half.z;
    let slope = (top - (p[1] - 2.0)) / CELL;
    overlap_between(x, -size.x, 0.0).min(slope.clamp(0.0, 1.0))
}

/// The cells a box of half-size `half` in `frame` reaches: its world bounds, out to whole cells
fn oriented_cells(frame: &Affine3A, half: Vec3) -> (IVec3, IVec3) {
    let m = frame.matrix3;
    let reach = Vec3::from(m.x_axis).abs() * half.x + Vec3::from(m.y_axis).abs() * half.y + Vec3::from(m.z_axis).abs() * half.z;
    let position = Vec3::from(frame.translation);
    cells_between(position - reach, position + reach)
}

/// The cells a world box from `low` to `high` meets (indices saturate at i32's ends)
fn cells_between(low: Vec3, high: Vec3) -> (IVec3, IVec3) {
    let past = (high / CELL).ceil().as_ivec3();
    ((low / CELL).floor().as_ivec3(), IVec3::new(past.x.saturating_sub(1), past.y.saturating_sub(1), past.z.saturating_sub(1)))
}

/// A region's first cell and its cell counts (the module's notes), None past `most` cells (a flat region counts each axis
/// as at least one, since its planes are still made)
fn region_cells(min: Vec3, max: Vec3, most: i64) -> Option<(IVec3, IVec3)> {
    let lo = (min / CELL).floor().as_ivec3();
    let hi = (max / CELL).floor().as_ivec3();
    let count = [span(lo.x, hi.x), span(lo.y, hi.y), span(lo.z, hi.z)];
    if count[0].max(1).saturating_mul(count[1].max(1)).saturating_mul(count[2].max(1)) > most {
        return None;
    }
    let count = count.map(|c| c.min(i64::from(i32::MAX)) as i32);
    Some((lo, IVec3::new(count[0], count[1], count[2])))
}

/// Cells from `lo` to `hi`, `hi` excluded, none when `hi` is not past `lo` (cell indices saturate at i32's ends)
fn span(lo: i32, hi: i32) -> i64 {
    (i64::from(hi) - i64::from(lo)).max(0)
}

fn cell_total(count: IVec3) -> i64 {
    i64::from(count.x) * i64::from(count.y) * i64::from(count.z)
}

/// The Terrain materials' enum items, both ways
struct Materials {
    items: Vec<EnumItemId>,
    index: FxHashMap<EnumItemId, u8>,
}

impl Materials {
    fn of(engine: &Engine) -> Option<Materials> {
        let mut items = Vec::with_capacity(MATERIALS.len());
        let mut index = FxHashMap::default();
        for (at, name) in MATERIALS.iter().enumerate() {
            let item = engine.reflection.enum_item("Material", name)?;
            items.push(item);
            index.insert(item, at as u8);
        }
        Some(Materials { items, index })
    }

    /// A material's cell index: a material that is no terrain material fills Grass (measured: Plastic)
    fn cell(&self, item: EnumItemId) -> u8 {
        self.index.get(&item).copied().unwrap_or(GRASS)
    }
}

fn store(engine: &Engine) -> std::cell::RefMut<'_, Voxels> {
    std::cell::RefMut::map(engine.state.borrow_mut(), |state| &mut state.terrain)
}

/// A script's or the engine's change of the cells or slots. On a loopback server the first since the frame's last flush logs its
/// place among the frame's changes, which the flush sends all of them in (loopback/replicate.rs).
fn edit<T>(engine: &Engine, write: impl FnOnce(&mut Voxels) -> T) -> T {
    let mut state = engine.state.borrow_mut();
    let state = &mut *state;
    let done = write(&mut state.terrain);
    if let Some(log) = state.loopback_log.as_mut()
        && state.terrain.first_change()
    {
        log.push(crate::loopback::replicate::Change::Terrain);
    }
    done
}

/// The filled cells of the column at (x, z) between two heights, from the lowest up: where each begins, where what fills it ends (its
/// occupancy's share of the cell) and its material's name, a slot's base material for a slot of the place's own (world/navigation.rs)
pub(super) fn column(engine: &Engine, x: f32, z: f32, low: f32, high: f32) -> Vec<(f32, f32, &'static str)> {
    let voxels = store(engine);
    if voxels.count() == 0 {
        return Vec::new();
    }
    let at = |value: f32| (value / CELL).floor() as i32;
    (at(low)..=at(high))
        .filter_map(|y| {
            let cell = voxels.get(IVec3::new(at(x), y, at(z)));
            if cell.occupancy == 0 {
                return None;
            }
            let base = voxels.slot(cell.material).map_or(cell.material, |slot| slot.base);
            let bottom = y as f32 * CELL;
            Some((bottom, bottom + cell.read() as f32 * CELL, MATERIALS.get(base as usize).copied().unwrap_or("Grass")))
        })
        .collect()
}

/// The voxels' version ([`Voxels::version`])
pub(super) fn version(engine: &Engine) -> u64 {
    store(engine).version()
}

/// An explosion's crater in the Terrain's cells (world/mod.rs excavate_explosion_crater)
pub fn crater(engine: &Engine, centre: Vec3, radius: f32) {
    if !voxels_on() || !centre.is_finite() || !radius.is_finite() {
        return;
    }
    edit(engine, |voxels| voxels.crater(centre, radius));
}

/// A typed argument the way reflection casts it: nil "Argument N missing or nil", else "Unable to cast <value> to <type>"
fn typed<T>(engine: &Engine, args: &Args, at: usize, kind: &str, read: impl Fn(&LuaValue) -> Option<T>) -> Result<T, Flow> {
    let value = args.get(at);
    if value.is_nil() {
        return raise(format!("Argument {at} missing or nil"));
    }
    match read(value) {
        Some(found) => Ok(found),
        None => raise(format!("Unable to cast {} to {kind}", camera::cast_name(engine, value))),
    }
}

fn region_of(value: &LuaValue) -> Option<(Vec3, Vec3)> {
    let LuaValue::UserData(ud) = value else { return None };
    let region = ud.borrow::<lune_roblox::datatypes::types::Region3>().ok()?;
    let region = rbx_dom_weak::types::Region3::from(*region);
    Some((Vec3::new(region.min.x, region.min.y, region.min.z), Vec3::new(region.max.x, region.max.y, region.max.z)))
}

/// ReadVoxels' and WriteVoxels' region and resolution, read from the first to the last: a region that is no Region3 and a
/// resolution that is no number are missing ("Argument 2 missing or nil" for "4", measured), a resolution but 4 raises
/// "Resolution has to be 4" (2, 8, 0 and 4.5 measured)
fn voxel_region(args: &Args) -> Result<(IVec3, IVec3), Flow> {
    let Some((min, max)) = region_of(args.get(1)) else { return raise("Argument 1 missing or nil") };
    let resolution = match args.get(2) {
        LuaValue::Number(number) => *number,
        LuaValue::Integer(number) => *number as f64,
        _ => return raise("Argument 2 missing or nil"),
    };
    if resolution != 4.0 {
        return raise("Resolution has to be 4");
    }
    match region_cells(min, max, MOST_READ) {
        Some(cells) => Ok(cells),
        None => raise("Region is too large"),
    }
}

/// The extents of a fill: none past 0 raises "Extents cannot be empty" (measured: a zero or negative size, radius 0 or −4)
fn extents(size: Vec3) -> Result<(), Flow> {
    if !(size.cmpgt(Vec3::ZERO).all()) {
        return raise("Extents cannot be empty");
    }
    Ok(())
}

/// The cells from `lo` to `hi`, both included, no more than [`MOST_FILLED`]
fn fill_guard(lo: IVec3, hi: IVec3) -> Result<(), Flow> {
    let count = [span(lo.x, hi.x) + 1, span(lo.y, hi.y) + 1, span(lo.z, hi.z) + 1];
    if count[0].saturating_mul(count[1]).saturating_mul(count[2]) > MOST_FILLED {
        return raise("Region is too large");
    }
    Ok(())
}

/// An array argument of WriteVoxels at one level: a table of `length` entries, else "Bad argument <name> to 'WriteVoxels'
/// (<shape> expected)" (measured: a 2×2×2 materials table for a 3×2×2 region, "(3x2x2 array expected)"; an occupancy row one
/// short, "Bad argument occupancy[2][2] to 'WriteVoxels' (2-element array expected)")
fn array_of(value: &LuaValue, length: i32, name: &str, shape: &str, method: &str) -> Result<LuaTable, Flow> {
    match value {
        LuaValue::Table(table) if table.raw_len() == length as usize => Ok(table.clone()),
        _ => raise(format!("Bad argument {name} to '{method}' ({shape} expected)")),
    }
}

/// Each `[x][y][z]` entry of a WriteVoxels (or WriteVoxelChannels: `method`) array, its shape checked level by level
fn entries(value: &LuaValue, name: &str, method: &str, count: IVec3, mut each: impl FnMut(IVec3, LuaValue) -> Result<(), Flow>) -> Result<(), Flow> {
    let top = array_of(value, count.x, name, &format!("{}x{}x{} array", count.x, count.y, count.z), method)?;
    for x in 1..=count.x {
        let plane = array_of(&top.raw_get(x)?, count.y, &format!("{name}[{x}]"), &format!("{}x{} array", count.y, count.z), method)?;
        for y in 1..=count.y {
            let line = array_of(&plane.raw_get(y)?, count.z, &format!("{name}[{x}][{y}]"), &format!("{}-element array", count.z), method)?;
            for z in 1..=count.z {
                each(IVec3::new(x - 1, y - 1, z - 1), line.raw_get(z)?)?;
            }
        }
    }
    Ok(())
}

fn index(at: IVec3, count: IVec3) -> usize {
    ((at.x * count.y + at.y) * count.z + at.z) as usize
}

fn read_voxels(lua: &Lua, engine: &Engine, materials: &Materials, args: &Args) -> Result<LuaMultiValue, Flow> {
    let (lo, count) = voxel_region(args)?;
    let items = materials.items.iter().map(|&item| crate::lua::enum_item_value(lua, engine, item)).collect::<LuaResult<Vec<_>>>()?;
    let size = LuaValue::Vector(mlua::Vector::new(count.x as f32, count.y as f32, count.z as f32));
    let material_table = lua.create_table()?;
    let occupancy_table = lua.create_table()?;
    let voxels = &engine.state.borrow().terrain;
    for x in 0..count.x {
        let material_plane = lua.create_table()?;
        let occupancy_plane = lua.create_table()?;
        for y in 0..count.y {
            let material_line = lua.create_table()?;
            let occupancy_line = lua.create_table()?;
            for z in 0..count.z {
                let cell = voxels.get(lo + IVec3::new(x, y, z));
                // "The SolidMaterial channel and ReadVoxels report every custom material as Grass" (custom-terrain-materials guide)
                material_line.raw_set(z + 1, items.get(usize::from(cell.material)).unwrap_or(&items[usize::from(GRASS)]).clone())?;
                occupancy_line.raw_set(z + 1, cell.read())?;
            }
            material_plane.raw_set(y + 1, material_line)?;
            occupancy_plane.raw_set(y + 1, occupancy_line)?;
        }
        material_table.raw_set(x + 1, material_plane)?;
        occupancy_table.raw_set(x + 1, occupancy_plane)?;
    }
    material_table.raw_set("Size", size.clone())?;
    occupancy_table.raw_set("Size", size)?;
    Ok(values([LuaValue::Table(material_table), LuaValue::Table(occupancy_table)]))
}

/// WriteVoxels: each cell set to its entry, Air or an occupancy that stores 0 leaving it empty; the arrays are checked whole
/// before any cell is written
fn write_voxels(engine: &Engine, materials: &Materials, args: &Args) -> Result<LuaMultiValue, Flow> {
    let (lo, count) = voxel_region(args)?;
    let total = cell_total(count) as usize;
    let mut cells = vec![Cell::EMPTY; total];
    entries(args.get(3), "materials", "WriteVoxels", count, |at, value| {
        let item = match &value {
            LuaValue::UserData(ud) => ud.borrow::<crate::lua::types::LEnumItem>().ok().map(|item| item.0),
            _ => None,
        };
        match item {
            Some(item) if engine.reflection.enum_item_type_name(item) == "Material" => {
                cells[index(at, count)].material = materials.cell(item);
                Ok(())
            }
            // (not measured: an entry that is no Material)
            _ => raise("Bad argument materials to 'WriteVoxels' (Material expected)"),
        }
    })?;
    entries(args.get(4), "occupancy", "WriteVoxels", count, |at, value| {
        let number = match value {
            LuaValue::Number(number) => number,
            LuaValue::Integer(number) => number as f64,
            // (not measured: an entry that is no number)
            _ => return raise("Bad argument occupancy to 'WriteVoxels' (number expected)"),
        };
        cells[index(at, count)].occupancy = written_byte(number as f32);
        Ok(())
    })?;
    edit(engine, |voxels| {
        for x in 0..count.x {
            for y in 0..count.y {
                for z in 0..count.z {
                    let at = IVec3::new(x, y, z);
                    let cell = cells[index(at, count)];
                    voxels.set(lo + at, if cell.material == AIR { Cell::EMPTY } else { cell });
                }
            }
        }
    });
    Ok(none())
}

/// ReadVoxelChannels' and WriteVoxelChannels' region: "The `region` must be aligned to the voxel grid, `resolution` must be
/// `4`, and the region cannot exceed 4,194,304 voxels" (the messages are ReplaceMaterial's)
fn aligned_region(lua: &Lua, engine: &Engine, args: &Args) -> Result<(IVec3, IVec3), Flow> {
    let (min, max) = typed(engine, args, 1, "Region3", region_of)?;
    let resolution = camera::float_argument(lua, engine, args, 2)?;
    if resolution != 4.0 {
        return raise("Resolution has to be 4");
    }
    if (min / CELL).fract().abs().max_element() > 1e-4 || (max / CELL).fract().abs().max_element() > 1e-4 {
        return raise("Region has to be aligned to the grid");
    }
    let lo = (min / CELL).round().as_ivec3();
    let count = ((max / CELL).round().as_ivec3() - lo).max(IVec3::ZERO);
    if cell_total(count) > MOST_READ {
        return raise("Region is too large");
    }
    Ok((lo, count))
}

/// The voxel channels: "`SolidMaterial` or `SolidMaterialIndex`, `SolidOccupancy`, and/or `LiquidOccupancy`"
#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    SolidMaterial,
    SolidMaterialIndex,
    SolidOccupancy,
    LiquidOccupancy,
}

const CHANNELS: [(&str, Channel); 4] = [
    ("SolidMaterial", Channel::SolidMaterial),
    ("SolidMaterialIndex", Channel::SolidMaterialIndex),
    ("SolidOccupancy", Channel::SolidOccupancy),
    ("LiquidOccupancy", Channel::LiquidOccupancy),
];

/// A cell as its channels: its slot, solid occupancy byte and liquid occupancy byte. A cell here holds one material, so water
/// (the Water material) is liquid with no solid, and a cell with both keeps its solid (own: the liquid under solid terrain is
/// not kept)
fn split_cell(cell: Cell) -> (u8, u8, u8) {
    match cell.material {
        _ if cell.occupancy == 0 => (AIR, 0, 0),
        WATER => (AIR, 0, cell.occupancy),
        material => (material, cell.occupancy, 0),
    }
}

fn join_cell(slot: u8, solid: u8, liquid: u8) -> Cell {
    if slot != AIR && slot != WATER && solid > 0 {
        Cell { material: slot, occupancy: solid }
    } else if liquid > 0 {
        Cell { material: WATER, occupancy: liquid }
    } else {
        Cell::EMPTY
    }
}

/// An occupancy byte as ReadVoxels reads it
fn occupancy(byte: u8) -> f64 {
    Cell { material: GRASS, occupancy: byte }.read()
}

/// Terrain:ReadVoxelChannels(region, resolution, channelIds): "returns a dictionary keyed by channel ID", each a 3D array;
/// SolidMaterial reads water as Air ("a voxel that contains water will have a value of LiquidOccupancy") and custom materials
/// as Grass
fn read_voxel_channels(lua: &Lua, engine: &Engine, materials: &Materials, args: &Args) -> Result<LuaMultiValue, Flow> {
    let (lo, count) = aligned_region(lua, engine, args)?;
    let LuaValue::Table(ids) = args.get(3) else { return raise("Argument 3 missing or nil") };
    let mut wanted = Vec::new();
    for at in 1..=ids.raw_len() {
        let id: LuaValue = ids.raw_get(at)?;
        let name = match &id {
            LuaValue::String(text) => text.to_string_lossy().to_string(),
            _ => String::new(),
        };
        match CHANNELS.iter().find(|(known, _)| *known == name) {
            Some(&(known, channel)) => wanted.push((known, channel)),
            None => return raise(format!("Unknown voxel channel {name}")),
        }
    }
    let items = materials.items.iter().map(|&item| crate::lua::enum_item_value(lua, engine, item)).collect::<LuaResult<Vec<_>>>()?;
    let result = lua.create_table()?;
    let voxels = &engine.state.borrow().terrain;
    for (name, channel) in wanted {
        let top = lua.create_table()?;
        for x in 0..count.x {
            let plane = lua.create_table()?;
            for y in 0..count.y {
                let line = lua.create_table()?;
                for z in 0..count.z {
                    let (slot, solid, liquid) = split_cell(voxels.get(lo + IVec3::new(x, y, z)));
                    let value = match channel {
                        Channel::SolidMaterial => items.get(usize::from(slot)).unwrap_or(&items[usize::from(GRASS)]).clone(),
                        Channel::SolidMaterialIndex => LuaValue::Number(f64::from(slot)),
                        Channel::SolidOccupancy => LuaValue::Number(occupancy(solid)),
                        Channel::LiquidOccupancy => LuaValue::Number(occupancy(liquid)),
                    };
                    line.raw_set(z + 1, value)?;
                }
                plane.raw_set(y + 1, line)?;
            }
            top.raw_set(x + 1, plane)?;
        }
        result.raw_set(name, top)?;
    }
    // ("The dictionary also contains a `Size` key with a value representing the 3D array size of each channel data")
    let size = Value::Vector3(rbx_dom_weak::types::Vector3::new(count.x as f32, count.y as f32, count.z as f32));
    result.raw_set("Size", crate::lua::convert::to_lua(lua, engine, &size)?)?;
    Ok(values([LuaValue::Table(result)]))
}

/// Terrain:WriteVoxelChannels(region, resolution, channels): the channels given are written, the others kept. "Specifying both
/// `SolidMaterial` and `SolidMaterialIndex` in the same call throws an error"; a SolidMaterialIndex "must be an integer and
/// reference a slot that is currently set. Writing an out-of-range or unset slot index throws an error" (Air's slot 0 and the
/// default materials' 2 to 22 count as set unless cleared: own); SolidMaterial Water "is not supported anymore" and writes Air
/// (own). The arrays are checked whole before any cell is written; the messages are ours.
fn write_voxel_channels(lua: &Lua, engine: &Engine, materials: &Materials, args: &Args) -> Result<LuaMultiValue, Flow> {
    const METHOD: &str = "WriteVoxelChannels";
    let (lo, count) = aligned_region(lua, engine, args)?;
    let LuaValue::Table(channels) = args.get(3).clone() else { return raise("Argument 3 missing or nil") };
    let given: Vec<LuaValue> = CHANNELS.iter().map(|(name, _)| channels.raw_get::<LuaValue>(*name)).collect::<LuaResult<_>>()?;
    let [material, slot_index, solid, liquid] = [0, 1, 2, 3].map(|at| given[at].clone());
    if !material.is_nil() && !slot_index.is_nil() {
        return raise("SolidMaterial and SolidMaterialIndex cannot be written together");
    }
    let mut cells = vec![(AIR, 0u8, 0u8); cell_total(count) as usize];
    {
        let voxels = &engine.state.borrow().terrain;
        for x in 0..count.x {
            for y in 0..count.y {
                for z in 0..count.z {
                    let at = IVec3::new(x, y, z);
                    cells[index(at, count)] = split_cell(voxels.get(lo + at));
                }
            }
        }
    }
    let number = |value: &LuaValue, name: &str| -> Result<f64, Flow> {
        match value {
            LuaValue::Number(number) => Ok(*number),
            LuaValue::Integer(number) => Ok(*number as f64),
            _ => raise(format!("Bad argument {name} to '{METHOD}' (number expected)")),
        }
    };
    if !material.is_nil() {
        entries(&material, "SolidMaterial", METHOD, count, |at, value| {
            let item = match &value {
                LuaValue::UserData(ud) => ud.borrow::<crate::lua::types::LEnumItem>().ok().map(|item| item.0),
                _ => None,
            };
            match item.and_then(|item| materials.index.get(&item)) {
                Some(&slot) => {
                    cells[index(at, count)].0 = if slot == WATER { AIR } else { slot };
                    Ok(())
                }
                None => raise(format!("Bad argument SolidMaterial to '{METHOD}' (terrain Material expected)")),
            }
        })?;
    }
    if !slot_index.is_nil() {
        let voxels = engine.state.borrow();
        entries(&slot_index, "SolidMaterialIndex", METHOD, count, |at, value| {
            let wanted = number(&value, "SolidMaterialIndex")?;
            if wanted.fract() != 0.0 || !(0.0..f64::from(SLOTS)).contains(&wanted) || !voxels.terrain.slot_written(wanted as u8) {
                return raise(format!("Material slot {wanted} is not set"));
            }
            cells[index(at, count)].0 = wanted as u8;
            Ok(())
        })?;
    }
    if !solid.is_nil() {
        entries(&solid, "SolidOccupancy", METHOD, count, |at, value| {
            cells[index(at, count)].1 = written_byte(number(&value, "SolidOccupancy")? as f32);
            Ok(())
        })?;
    }
    if !liquid.is_nil() {
        entries(&liquid, "LiquidOccupancy", METHOD, count, |at, value| {
            cells[index(at, count)].2 = written_byte(number(&value, "LiquidOccupancy")? as f32);
            Ok(())
        })?;
    }
    edit(engine, |voxels| {
        for x in 0..count.x {
            for y in 0..count.y {
                for z in 0..count.z {
                    let at = IVec3::new(x, y, z);
                    let (slot, solid, liquid) = cells[index(at, count)];
                    voxels.set(lo + at, join_cell(slot, solid, liquid));
                }
            }
        }
    });
    Ok(none())
}

/// Terrain:CopyRegion(region): "Stores a chunk of terrain into a TerrainRegion object so it can be loaded back later", the
/// region "in cell coordinates". Its max corner's cells are copied too (own: the docs don't say whether the max is included); a
/// region past [`MOST_READ`] cells raises "Region is too large" (ReadVoxels' limit and message, ours here)
fn copy_region(lua: &Lua, engine: &Engine, args: &Args) -> Result<LuaMultiValue, Flow> {
    let region = match args.get(1) {
        LuaValue::UserData(ud) => ud.borrow::<lune_roblox::datatypes::types::Region3int16>().ok().map(|region| rbx_dom_weak::types::Region3int16::from(*region)),
        _ => None,
    };
    let Some(region) = region else { return raise("Argument 1 missing or nil") };
    let lo = IVec3::new(i32::from(region.min.x), i32::from(region.min.y), i32::from(region.min.z));
    let hi = IVec3::new(i32::from(region.max.x), i32::from(region.max.y), i32::from(region.max.z));
    let size = (hi - lo + IVec3::ONE).max(IVec3::ZERO);
    if cell_total(size) > MOST_READ {
        return raise("Region is too large");
    }
    let Some(class) = engine.reflection.class_id("TerrainRegion") else { return Ok(values([LuaValue::Nil])) };
    let mut cells = vec![Cell::EMPTY; cell_total(size) as usize];
    {
        let voxels = &engine.state.borrow().terrain;
        for x in 0..size.x {
            for y in 0..size.y {
                for z in 0..size.z {
                    let at = IVec3::new(x, y, z);
                    cells[index(at, size)] = voxels.get(lo + at);
                }
            }
        }
    }
    let id = {
        let mut state = engine.state.borrow_mut();
        let id = crate::instance::create_named(&mut state, &engine.reflection, class, "TerrainRegion");
        if let Some(name) = engine.reflection.name_id("SizeInCells") {
            let vector = rbx_dom_weak::types::Vector3::new(size.x as f32, size.y as f32, size.z as f32);
            crate::instance::raw_set_silent(&mut state, &engine.reflection, id, name, Value::Vector3(vector));
        }
        state.terrain.regions.insert(id, Copied { size, cells });
        id
    };
    Ok(values([crate::lua::instance_value(lua, engine, id)?]))
}

/// Terrain:PasteRegion(region, corner, pasteEmptyCells): "Applies a chunk of terrain", its lower corner at the cell `corner`,
/// empty cells written only with pasteEmptyCells ("Whether to overwrite existing terrain with empty (air) cells from the
/// region"). A TerrainRegion CopyRegion did not make pastes nothing.
fn paste_region(engine: &Engine, args: &Args) -> Result<LuaMultiValue, Flow> {
    let Some(region) = crate::lua::instance_id(args.get(1)) else { return raise("Argument 1 missing or nil") };
    let corner = match args.get(2) {
        LuaValue::UserData(ud) => ud.borrow::<lune_roblox::datatypes::types::Vector3int16>().ok().map(|corner| corner.0),
        _ => None,
    };
    let Some(corner) = corner else { return raise("Argument 2 missing or nil") };
    let paste_empty = args.get(3).as_boolean().unwrap_or(false);
    edit(engine, |voxels| {
        let Some(Copied { size, cells }) = voxels.regions.get(&region).map(|copied| Copied { size: copied.size, cells: copied.cells.clone() }) else { return };
        for x in 0..size.x {
            for y in 0..size.y {
                for z in 0..size.z {
                    let at = IVec3::new(x, y, z);
                    let cell = cells[index(at, size)];
                    if cell.occupancy != 0 || paste_empty {
                        voxels.set(corner + at, if cell.occupancy == 0 { Cell::EMPTY } else { cell });
                    }
                }
            }
        }
    });
    Ok(none())
}

/// SetMaterialSlot's and ResetMaterialSlot's slot index: "throws an error if `slotIndex` is `0` or `1` ... or is outside the
/// valid range of `2` to `63`", in a Studio 0.751 play test's words (client and server: studio_terrain_camera_edges): "Air and
/// water slots cannot be set" (or "reset", `verb`) for 0 and 1, "slotIndex is out of range" outside 0 to 63
fn writable_slot(lua: &Lua, engine: &Engine, args: &Args, verb: &str) -> Result<u8, Flow> {
    let index = super::camera_moves::int_argument(lua, engine, args, 1)?;
    if !(0..SLOTS).contains(&index) {
        return raise("slotIndex is out of range");
    }
    if index < 2 {
        return raise(format!("Air and water slots cannot be {verb}"));
    }
    Ok(index as u8)
}

/// Terrain:SetMaterialSlot(slotIndex, baseMaterial, materialVariant, color): errors when the slot is 0, 1 or outside 2 to 63,
/// when the base material "is not a terrain material, or is Air or Water", and when a named MaterialVariant does not exist
/// "for baseMaterial in MaterialService", in a Studio 0.751 play test's words (client and server: studio_terrain_camera_edges)
fn set_material_slot(lua: &Lua, engine: &Engine, materials: &Materials, terrain: crate::InstanceId, args: &Args) -> Result<LuaMultiValue, Flow> {
    let index = writable_slot(lua, engine, args, "set")?;
    let item = crate::services::tween::enum_arg(lua, engine, args, 2, "Material")?;
    let base = match materials.index.get(&item) {
        Some(&base) if base != AIR && base != WATER => base,
        Some(_) => return raise("Custom air and water slots cannot be set"),
        None => return raise("baseMaterial is not a terrain material"),
    };
    let variant = match args.get(3) {
        LuaValue::String(text) => text.to_string_lossy().to_string(),
        _ => return raise("Argument 3 missing or nil"),
    };
    let Value::Color3(color) = convert::from_lua(args.get(4)) else { return raise("Argument 4 missing or nil") };
    if !variant.is_empty() && !variant_exists(engine, terrain, item, &variant) {
        return raise(format!("MaterialVariant '{variant}' not found for the specified base material"));
    }
    let base_value = engine.reflection.enum_item_info(item).value as u16;
    edit(engine, |voxels| voxels.set_slot(index, Some(Slot { base, base_value, variant, color: [color.r, color.g, color.b] })));
    Ok(none())
}

/// A MaterialVariant named `name` whose BaseMaterial is `base`, anywhere under MaterialService
fn variant_exists(engine: &Engine, terrain: crate::InstanceId, base: EnumItemId, name: &str) -> bool {
    let reflection = &engine.reflection;
    let (Some(service), Some(variant_class), Some(base_material)) = (reflection.class_id("MaterialService"), reflection.class_id("MaterialVariant"), reflection.name_id("BaseMaterial")) else { return false };
    let state = engine.state.borrow();
    let dom = &state.dom;
    let mut game = terrain;
    while let Some(parent) = dom.at(game).parent {
        game = parent;
    }
    let Some(service) = dom.at(game).children.iter().copied().find(|&child| dom.at(child).class == service) else { return false };
    dom.descendants_where(service, |object| object.class == variant_class)
        .into_iter()
        .any(|id| dom.at(id).name.as_bytes() == name.as_bytes() && dom.raw_get(id, base_material).and_then(Value::as_enum) == Some(base))
}

pub fn install(engine: &Rc<Engine>) {
    if !voxels_on() {
        return;
    }
    let (Some(terrain), Some(materials)) = (engine.reflection.class_id("Terrain"), Materials::of(engine)) else { return };
    let materials = Rc::new(materials);
    let material = {
        let materials = materials.clone();
        move |lua: &Lua, engine: &Engine, args: &Args, at: usize| -> Result<u8, Flow> {
            Ok(materials.cell(crate::services::tween::enum_arg(lua, engine, args, at, "Material")?))
        }
    };
    let cframe = |engine: &Engine, args: &Args, at| typed(engine, args, at, "CoordinateFrame", cframe_arg);
    let vector = |engine: &Engine, args: &Args, at| typed(engine, args, at, "Vector3", vector_arg);
    let members: Vec<(&str, MethodFn)> = vec![
        ("CountCells", Rc::new(|_, engine, _, _| Ok(values([LuaValue::Number(engine.state.borrow().terrain.count() as f64)])))),
        ("Clear", Rc::new(|_, engine, _, _| {
            edit(engine, Voxels::clear);
            Ok(none())
        })),
        ("SetMaterialSlot", {
            let materials = materials.clone();
            Rc::new(move |lua, engine, id, args| set_material_slot(lua, engine, &materials, id, args))
        }),
        // GetMaterialSlot: a slot set answers its material, variant and colour; one never set of 0 to 22 its default, the material
        // of that place in MATERIALS with no variant and the terrain's colour for it (Air's and Water's black); any other slot, and
        // one cleared since, answers no value at all (the page: nil). Studio 0.751, a play test's client and its server, two
        // sessions each: tools/parity/probes/studio_terrain_slots.luau, recording parity/studio_terrain_slots/2026-12-18-211529-5e9c5a
        ("GetMaterialSlot", {
            let materials = materials.clone();
            Rc::new(move |lua, engine, terrain, args| {
                let index = super::camera_moves::int_argument(lua, engine, args, 1)?;
                if !(0..SLOTS).contains(&index) {
                    return raise("slotIndex is out of range");
                }
                let index = index as u8;
                let (slot, default) = {
                    let state = engine.state.borrow();
                    (state.terrain.slot(index).cloned(), index < 2 || (usize::from(index) < MATERIALS.len() && state.terrain.slot_written(index)))
                };
                let (base, variant, [r, g, b]) = match slot {
                    Some(slot) => (slot.base, slot.variant, slot.color),
                    None if default => {
                        let color = crate::world::terrain_colors::material_color(engine, terrain, MATERIALS[usize::from(index)]).unwrap_or(rbx_dom_weak::types::Color3::new(0.0, 0.0, 0.0));
                        (index, String::new(), [color.r, color.g, color.b])
                    }
                    None => return Ok(none()),
                };
                Ok(values([
                    crate::lua::enum_item_value(lua, engine, materials.items[usize::from(base)])?,
                    LuaValue::String(lua.create_string(&variant)?),
                    convert::to_lua(lua, engine, &Value::Color3(rbx_dom_weak::types::Color3::new(r, g, b)))?,
                ]))
            })
        }),
        ("CopyRegion", Rc::new(|lua, engine, _, args| copy_region(lua, engine, args))),
        ("PasteRegion", Rc::new(|_, engine, _, args| paste_region(engine, args))),
        ("ReadVoxelChannels", {
            let materials = materials.clone();
            Rc::new(move |lua, engine, _, args| read_voxel_channels(lua, engine, &materials, args))
        }),
        ("WriteVoxelChannels", {
            let materials = materials.clone();
            Rc::new(move |lua, engine, _, args| write_voxel_channels(lua, engine, &materials, args))
        }),
        ("ResetMaterialSlot", Rc::new(|lua, engine, _, args| {
            let index = writable_slot(lua, engine, args, "reset")?;
            edit(engine, |voxels| voxels.set_slot(index, None));
            Ok(none())
        })),
        ("ReplaceMaterial", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let to = material(lua, engine, args, 4)?;
                let from = material(lua, engine, args, 3)?;
                let resolution = camera::float_argument(lua, engine, args, 2)?;
                let (min, max) = typed(engine, args, 1, "Region3", region_of)?;
                if resolution != 4.0 {
                    return raise("Resolution has to be 4");
                }
                // "the components of the region's minimum and maximum points must be divisible by 4"
                if (min / CELL).fract().abs().max_element() > 1e-4 || (max / CELL).fract().abs().max_element() > 1e-4 {
                    return raise("Region has to be aligned to the grid");
                }
                let (lo, hi) = ((min / CELL).round().as_ivec3(), (max / CELL).round().as_ivec3() - IVec3::ONE);
                if hi.cmplt(lo).any() {
                    return Ok(none());
                }
                if cell_total(hi - lo + IVec3::ONE) > MOST_FILLED {
                    return raise("Region is too large");
                }
                edit(engine, |voxels| voxels.replace(lo, hi, from, to));
                Ok(none())
            })
        }),
        ("FillBlock", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let material = material(lua, engine, args, 3)?;
                let size = vector(engine, args, 2)?;
                let frame = cframe(engine, args, 1)?;
                extents(size)?;
                let (lo, hi) = oriented_cells(&frame, size * 0.5);
                fill_guard(lo, hi)?;
                edit(engine, |voxels| voxels.fill_block(&frame, size, material));
                Ok(none())
            })
        }),
        ("FillBall", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let material = material(lua, engine, args, 3)?;
                let radius = camera::float_argument(lua, engine, args, 2)?;
                let centre = vector(engine, args, 1)?;
                extents(Vec3::splat(radius))?;
                let (lo, hi) = cells_between(centre - Vec3::splat(radius), centre + Vec3::splat(radius));
                fill_guard(lo, hi)?;
                edit(engine, |voxels| voxels.fill_ball(centre, radius, material));
                Ok(none())
            })
        }),
        ("FillCylinder", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let material = material(lua, engine, args, 4)?;
                let radius = camera::float_argument(lua, engine, args, 3)?;
                let height = camera::float_argument(lua, engine, args, 2)?;
                let frame = cframe(engine, args, 1)?;
                let half = Vec3::new(radius, height * 0.5, radius);
                extents(half)?;
                let (lo, hi) = oriented_cells(&frame, half);
                fill_guard(lo, hi)?;
                edit(engine, |voxels| voxels.fill_cylinder(&frame, height, radius, material));
                Ok(none())
            })
        }),
        ("FillWedge", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let material = material(lua, engine, args, 3)?;
                let size = vector(engine, args, 2)?;
                let frame = cframe(engine, args, 1)?;
                extents(size)?;
                let (lo, hi) = oriented_cells(&frame, size * 0.5);
                fill_guard(lo, hi)?;
                edit(engine, |voxels| voxels.fill_wedge(&frame, size, material));
                Ok(none())
            })
        }),
        ("FillRegion", {
            let material = material.clone();
            Rc::new(move |lua, engine, _, args| {
                let material = material(lua, engine, args, 3)?;
                let resolution = camera::float_argument(lua, engine, args, 2)?;
                let (min, max) = typed(engine, args, 1, "Region3", region_of)?;
                // (not measured for FillRegion: ReadVoxels' and WriteVoxels' rule)
                if resolution != 4.0 {
                    return raise("Resolution has to be 4");
                }
                let Some((lo, count)) = region_cells(min, max, MOST_FILLED) else { return raise("Region is too large") };
                edit(engine, |voxels| voxels.fill_cells(lo, count, material));
                Ok(none())
            })
        }),
        ("ReadVoxels", {
            let materials = materials.clone();
            Rc::new(move |lua, engine, _, args| read_voxels(lua, engine, &materials, args))
        }),
        ("WriteVoxels", {
            let materials = materials.clone();
            Rc::new(move |_, engine, _, args| write_voxels(engine, &materials, args))
        }),
    ];
    let mut behaviors = engine.behaviors.borrow_mut();
    for (member, function) in members {
        if let Some(name) = engine.reflection.name_id(member) {
            behaviors.add_method(terrain, name, function);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ReplaceMaterial to Air takes the cells out: none of them reads an occupancy, counts as filled or keeps its chunk
    #[test]
    fn a_cell_replaced_with_air_is_empty() {
        let mut voxels = Voxels::default();
        voxels.fill_cells(IVec3::ZERO, IVec3::splat(2), 5);
        voxels.replace(IVec3::ZERO, IVec3::new(0, 1, 1), 5, AIR);
        assert_eq!((voxels.count(), voxels.get(IVec3::ZERO) == Cell::EMPTY), (4, true));
        voxels.replace(IVec3::ZERO, IVec3::splat(1), 5, AIR);
        assert_eq!((voxels.count(), voxels.chunks.len()), (0, 0));
    }

    fn sum(voxels: &Voxels, lo: IVec3, hi: IVec3) -> f64 {
        let mut total = 0.0;
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    total += voxels.get(IVec3::new(x, y, z)).read();
                }
            }
        }
        total
    }

    fn at(x: i32, y: i32, z: i32) -> IVec3 {
        IVec3::new(x, y, z)
    }

    const ROCK: u8 = 8;

    /// studio_terrain_voxels_fillblock: an aligned 24-stud block fills 216 whole cells; one moved by (1, 0.5, 2) fills partial
    /// cells to the least of its three overlaps (0.75 and 0.5 read 0.75 and 129/256), and a 2-stud block on a corner fills 8
    /// cells at 65/256.
    #[test]
    fn fill_block_takes_the_least_overlap() {
        let mut voxels = Voxels::default();
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(128.0, 128.0, 0.0)), Vec3::splat(24.0), ROCK);
        assert_eq!(voxels.count(), 216);
        assert_eq!(sum(&voxels, at(28, 28, -4), at(36, 36, 4)), 216.0);
        let mut voxels = Voxels::default();
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(257.0, 128.5, 2.0)), Vec3::splat(24.0), ROCK);
        // x 244..248 holds 245..248 (0.75), y 116..120 holds 116.5..120 (0.875), z full: 0.75
        assert_eq!(voxels.get(at(61, 29, -2)).read(), 0.75);
        // z -12..-8 holds -10..-8 (0.5): 129/256
        assert_eq!(voxels.get(at(61, 29, -3)).read(), 0.50390625);
        let mut voxels = Voxels::default();
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(640.0, 128.0, 0.0)), Vec3::splat(2.0), ROCK);
        assert_eq!(voxels.count(), 8);
        assert_eq!(voxels.get(at(159, 31, -1)).read(), 0.25390625);
    }

    /// studio_terrain_voxels_fillblock yaw45: a 16-stud cube turned 45° fills the cells 12 studs (L1) from its axis at 98/256,
    /// the cells within 8 whole.
    #[test]
    fn fill_block_turns_with_its_frame() {
        let mut voxels = Voxels::default();
        let frame = Affine3A::from_rotation_translation(glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_4), Vec3::new(1152.0, 128.0, 0.0));
        voxels.fill_block(&frame, Vec3::splat(16.0), ROCK);
        assert_eq!(voxels.get(at(286, 30, -1)).read(), 1.0);
        assert_eq!(voxels.get(at(285, 30, 0)).read(), 98.0 / 256.0);
        assert_eq!(voxels.get(at(285, 30, 1)).read(), 0.0);
    }

    /// events/explosion-terrain's crater: a radius-8 ball of Air at the centre of a 24-stud rock cube leaves 180.15625 of 216.
    #[test]
    fn crater_cuts_a_ball_of_air() {
        let mut voxels = Voxels::default();
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(64.0, 64.0, 64.0)), Vec3::splat(24.0), ROCK);
        voxels.crater(Vec3::new(64.0, 64.0, 64.0), 8.0);
        assert_eq!(sum(&voxels, at(13, 13, 13), at(18, 18, 18)), 180.15625);
        let mut cut = Voxels::default();
        cut.fill_block(&Affine3A::from_translation(Vec3::new(64.0, 64.0, 64.0)), Vec3::splat(24.0), ROCK);
        cut.fill_ball(Vec3::new(64.0, 64.0, 64.0), 8.0, AIR);
        assert_eq!(sum(&cut, at(13, 13, 13), at(18, 18, 18)), 180.15625);
    }

    /// studio_terrain_voxels_crater r8-water and r8-rock-water: a crater leaves Water and cuts the rock beside it.
    #[test]
    fn crater_leaves_water() {
        let mut voxels = Voxels::default();
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(64.0, 64.0, 52.0)), Vec3::new(48.0, 48.0, 24.0), ROCK);
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(64.0, 64.0, 76.0)), Vec3::new(48.0, 48.0, 24.0), WATER);
        voxels.crater(Vec3::new(64.0, 64.0, 64.0), 8.0);
        assert_eq!(voxels.get(at(16, 16, 16)), Cell { material: WATER, occupancy: 255 });
        assert_eq!(voxels.get(at(16, 16, 15)), Cell::EMPTY);
    }

    /// studio_terrain_voxels_fillball fill-r4-corner: a radius-4 ball on a cell corner fills its 8 cells at (4 − √12)/4 + 0.5,
    /// 163/256.
    #[test]
    fn fill_ball_falls_off_with_distance() {
        let mut voxels = Voxels::default();
        voxels.fill_ball(Vec3::new(128.0, 128.0, 0.0), 4.0, ROCK);
        assert_eq!(voxels.count(), 8);
        assert_eq!(voxels.get(at(31, 31, -1)).read(), 0.63671875);
    }

    /// studio_terrain_voxels_fillblock's overlapping fills: Water never replaces rock; rock replaces Water from an equal byte up
    /// and leaves a fuller Water cell; Air leaves min(b, 255 − air).
    #[test]
    fn fills_meet_what_cells_hold() {
        let rock = |b| Cell { material: ROCK, occupancy: b };
        let water = |b| Cell { material: WATER, occupancy: b };
        assert_eq!(merge(rock(64), Fill::Material(WATER), 255), rock(64));
        assert_eq!(merge(water(191), Fill::Material(ROCK), 191), rock(191));
        assert_eq!(merge(water(191), Fill::Material(ROCK), 128), water(191));
        assert_eq!(merge(rock(64), Fill::Material(ROCK), 128), rock(128));
        assert_eq!(merge(rock(255), Fill::Air, 128), rock(127));
        assert_eq!(merge(water(255), Fill::Crater, 255), water(255));
        assert_eq!(merge(rock(255), Fill::Crater, 255).occupancy, 0);
    }

    /// studio_terrain_voxels_fillwedge plain: a 12 × 8 × 16 wedge on a cell corner fills, in a whole-x column, (y −2, z −2) at
    /// 129/256, (y −2, z 2 and 6) whole, (y 2, z 6) at 129/256 and nothing at z −6; plain-offset's cell past its tall face is
    /// whole.
    #[test]
    fn fill_wedge_fills_a_staircase() {
        let mut voxels = Voxels::default();
        voxels.fill_wedge(&Affine3A::from_translation(Vec3::new(128.0, 128.0, 0.0)), Vec3::new(12.0, 8.0, 16.0), ROCK);
        let read = |y, z| voxels.get(at(31, y, z)).read();
        assert_eq!([read(31, -1), read(31, 0), read(31, 1), read(32, 1), read(31, -2), read(32, 0)], [0.50390625, 1.0, 1.0, 0.50390625, 0.0, 0.0]);
        let mut voxels = Voxels::default();
        voxels.fill_wedge(&Affine3A::from_translation(Vec3::new(257.0, 128.5, 2.0)), Vec3::new(12.0, 8.0, 16.0), ROCK);
        assert_eq!(voxels.get(at(63, 31, 2)).read(), 1.0);
        assert_eq!(voxels.get(at(63, 32, 2)).occupancy, 223);
    }

    /// studio_terrain_count_cells_edges write-odd: WriteVoxels stores floor(v · 255): 0.5 reads 0.5, 0.333 reads 85/256.
    #[test]
    fn written_occupancy_floors() {
        assert_eq!(written_byte(0.5), 127);
        assert_eq!(written_byte(0.333), 84);
        assert_eq!(written_byte(1.5), 255);
        assert_eq!(written_byte(-0.5), 0);
        assert_eq!(fill_byte(0.5), 128);
        assert_eq!(Cell { material: ROCK, occupancy: 127 }.read(), 0.5);
    }

    /// studio_terrain_count_cells_edges, through the methods: ReadVoxels' arrays and Size for aligned, unaligned, empty and flat
    /// regions, its errors, WriteVoxels read back cell by cell and its shape errors, the fills' errors, Plastic filling Grass,
    /// FillRegion's whole cells and CountCells (the non-empty cells: Studio's count differs, in the notes at the top).
    #[test]
    fn voxel_methods_answer_as_studio_does() {
        let (lua, engine) = super::super::tests::start();
        super::super::tests::run(
            &lua,
            &engine,
            r##"
            local T = workspace.Terrain
            local function Fails(Message, F)
                local Ok, E = pcall(F)
                if Ok or tostring(E) ~= Message then
                    error(`{Message}: {E}`, 2)
                end
            end
            local V = Vector3.new
            local R, W, G, I, A = Enum.Material.Rock, Enum.Material.Water, Enum.Material.Grass, Enum.Material.Ice, Enum.Material.Air
            local c = V(64, 128, 0)
            local box = Region3.new(c - Vector3.one * 8, c + Vector3.one * 8)
            local M, O = T:ReadVoxels(box, 4)
            assert(#M == 4 and #M[1] == 4 and #M[1][1] == 4 and M.Size == V(4, 4, 4) and O.Size == V(4, 4, 4))
            assert(M[1][1][1] == A and O[1][1][1] == 0)
            assert(T:ReadVoxels(Region3.new(c + Vector3.one, c + Vector3.one * 9), 4).Size == V(2, 2, 2))
            local Z = T:ReadVoxels(Region3.new(c, c), 4)
            assert(#Z == 0 and Z.Size == Vector3.zero)
            local F = T:ReadVoxels(Region3.new(c, c + V(16, 0, 16)), 4)
            assert(#F == 4 and #F[1] == 0 and F.Size == V(4, 0, 4))
            Fails("Resolution has to be 4", function() T:ReadVoxels(box, 2) end)
            Fails("Resolution has to be 4", function() T:ReadVoxels(box, 4.5) end)
            Fails("Argument 2 missing or nil", function() T:ReadVoxels(box, "4") end)
            Fails("Argument 1 missing or nil", function() (T.ReadVoxels :: any)(T, nil, 4) end)
            Fails("Region is too large", function() T:ReadVoxels(Region3.new(Vector3.zero, Vector3.one * 648), 4) end)
            local w = V(128, 128, 0)
            local region = Region3.new(w, w + Vector3.one * 8)
            T:WriteVoxels(region, 4, { { { R, W }, { G, A } }, { { R, R }, { I, R } } }, { { { 1, 0.5 }, { 0.25, 1 } }, { { 0, 1 }, { 1, 0.333 } } })
            local m, o = T:ReadVoxels(region, 4)
            local Out = {}
            for x = 1, 2 do for y = 1, 2 do for z = 1, 2 do
                table.insert(Out, m[x][y][z].Name .. string.format("%.9g", o[x][y][z]))
            end end end
            assert(table.concat(Out, ",") == "Rock1,Water0.5,Grass0.25,Air0,Air0,Rock1,Ice1,Rock0.33203125", table.concat(Out, ","))
            local Rocks = { { { R, R }, { R, R } }, { { R, R }, { R, R } } }
            Fails("Bad argument materials to 'WriteVoxels' (3x2x2 array expected)", function()
                T:WriteVoxels(Region3.new(w, w + V(12, 8, 8)), 4, Rocks, {})
            end)
            Fails("Bad argument occupancy[2][2] to 'WriteVoxels' (2-element array expected)", function()
                T:WriteVoxels(region, 4, Rocks, { { { 1, 1 }, { 1, 1 } }, { { 1, 1 }, { 1 } } })
            end)
            Fails("Resolution has to be 4", function() T:WriteVoxels(region, 2, Rocks, Rocks) end)
            Fails("Extents cannot be empty", function() T:FillBlock(CFrame.new(c), Vector3.zero, R) end)
            Fails("Extents cannot be empty", function() T:FillBlock(CFrame.new(c), V(-8, 8, 8), R) end)
            Fails("Extents cannot be empty", function() T:FillBall(c, 0, R) end)
            Fails("Extents cannot be empty", function() T:FillWedge(CFrame.new(c), V(0, 8, 8), R) end)
            Fails("Argument 3 missing or nil", function() (T.FillBlock :: any)(T, CFrame.new(c), Vector3.one * 8) end)
            T:FillBlock(CFrame.new(256, 128, 0), Vector3.one * 8, Enum.Material.Plastic)
            assert(T:ReadVoxels(Region3.new(V(252, 124, -4), V(256, 128, 0)), 4)[1][1][1] == G)
            T:FillRegion(Region3.new(V(321, 128, 0), V(329, 132, 8)), 4, R)
            local Cells = 0
            local fr = select(2, T:ReadVoxels(Region3.new(V(320, 128, 0), V(328, 132, 8)), 4))
            for x = 1, 2 do for z = 1, 2 do Cells += fr[x][1][z] end end
            assert(Cells == 4, Cells)
            assert(T:CountCells() == 18, T:CountCells())
            "##,
        );
    }

    /// A crater walks only the chunks that hold cells, so a huge one on empty or small terrain is quick; a fill out past i32's
    /// cells neither panics nor fills.
    #[test]
    fn far_and_huge_fills_stay_bounded() {
        let mut voxels = Voxels::default();
        voxels.crater(Vec3::ZERO, 1.0e6);
        voxels.crater(Vec3::new(-1.0e10, 0.0, 0.0), 8.0);
        voxels.fill_ball(Vec3::new(-1.0e10, 0.0, 0.0), 4.0, ROCK);
        assert_eq!(voxels.count(), 0);
        voxels.fill_block(&Affine3A::from_translation(Vec3::new(2.0, 2.0, 2.0)), Vec3::splat(4.0), ROCK);
        assert_eq!(voxels.count(), 1);
        voxels.crater(Vec3::new(2.0, 2.0, 2.0), 1.0e6);
        assert_eq!((voxels.count(), voxels.chunks.len()), (0, 0));
    }

    /// A chunk is made by its first filled cell and dropped with its last; cells in negative chunks keep their places.
    #[test]
    fn chunks_come_and_go() {
        let mut voxels = Voxels::default();
        voxels.set(at(-1, -17, 5), Cell { material: ROCK, occupancy: 9 });
        assert_eq!(voxels.get(at(-1, -17, 5)).occupancy, 9);
        assert_eq!(voxels.get(at(15, -1, 5)), Cell::EMPTY);
        assert_eq!(voxels.chunks.len(), 1);
        voxels.set(at(-1, -17, 5), Cell { material: ROCK, occupancy: 0 });
        assert_eq!((voxels.chunks.len(), voxels.count()), (0, 0));
    }

    /// Terrain:Clear "Clears the entire terrain, removing all material and occupancy data from every voxel"; ReplaceMaterial
    /// "replaces terrain of a certain Enum.Material within a Region3 with another material ... the resolution parameter must be
    /// exactly 4 ... the components of the region's minimum and maximum points must be divisible by 4".
    #[test]
    fn clear_empties_and_replace_material_swaps() {
        let (lua, engine) = super::super::tests::start();
        super::super::tests::run(
            &lua,
            &engine,
            r#"
            local Terrain = workspace.Terrain
            Terrain:FillBlock(CFrame.new(8, 2, 2), Vector3.new(16, 4, 4), Enum.Material.Grass)
            local Before = Terrain:CountCells()
            assert(Before > 0)
            Terrain:ReplaceMaterial(Region3.new(Vector3.new(0, 0, 0), Vector3.new(8, 4, 4)), 4, Enum.Material.Grass, Enum.Material.Rock)
            local Materials = Terrain:ReadVoxels(Region3.new(Vector3.new(0, 0, 0), Vector3.new(16, 4, 4)), 4)
            assert(Materials[1][1][1] == Enum.Material.Rock and Materials[2][1][1] == Enum.Material.Rock, tostring(Materials[1][1][1]))
            assert(Materials[3][1][1] == Enum.Material.Grass and Materials[4][1][1] == Enum.Material.Grass, tostring(Materials[3][1][1]))
            assert(Terrain:CountCells() == Before)
            local Region = Region3.new(Vector3.new(0, 0, 0), Vector3.new(16, 4, 4))
            assert(not pcall(Terrain.ReplaceMaterial, Terrain, Region, 2, Enum.Material.Rock, Enum.Material.Sand))
            assert(not pcall(Terrain.ReplaceMaterial, Terrain, Region3.new(Vector3.new(1, 0, 0), Vector3.new(16, 4, 4)), 4, Enum.Material.Rock, Enum.Material.Sand))
            Terrain:Clear()
            assert(Terrain:CountCells() == 0)
            local After = Terrain:ReadVoxels(Region, 4)
            assert(After[1][1][1] == Enum.Material.Air)
            "#,
        );
    }

    /// The chunks changed after a version: one edited is there whole, one emptied with no cell, one emptied and filled again with
    /// its cells, one untouched not at all; a write that changes nothing changes no chunk.
    #[test]
    fn the_chunks_changed_since_a_version() {
        let rock = Cell { material: 8, occupancy: 255 };
        let chunk = |x: i32| IVec3::new(x * CHUNK, 0, 0);
        // (magic, no slots, the count, then per chunk its coordinates)
        let chunks = |bytes: &[u8]| u32::from_le_bytes(bytes[5..9].try_into().unwrap());
        let mut voxels = Voxels::default();
        for x in 0..4 {
            voxels.set(chunk(x), rock);
        }
        assert_eq!(voxels.encode_since(0), voxels.encode());
        let before = voxels.version();
        voxels.set(chunk(0), rock);
        assert_eq!(chunks(&voxels.encode_since(before)), 0);
        voxels.set(chunk(0) + IVec3::Y, rock);
        voxels.set(chunk(1), Cell::EMPTY);
        voxels.set(chunk(2), Cell::EMPTY);
        voxels.set(chunk(2) + IVec3::Z, rock);
        let mut expected = Voxels::default();
        expected.set(chunk(0), rock);
        expected.set(chunk(0) + IVec3::Y, rock);
        expected.set(chunk(2) + IVec3::Z, rock);
        // (the emptied chunk 1 stands between them: one run of 4096 empty cells)
        let (changed, filled) = (voxels.encode_since(before), expected.encode());
        assert_eq!((chunks(&changed), changed.len()), (3, filled.len() + 12 + 5));
        let after = voxels.version();
        voxels.clear();
        assert_eq!(chunks(&voxels.encode_since(after)), 3);
        assert_eq!(chunks(&voxels.encode()), 0);
    }

    /// Terrain:SetMaterialSlot "Configures material slot `slotIndex` to use `baseMaterial` ... and `color` as a tint", throwing
    /// for slots 0, 1 and past 2 to 63, for a base that "is not a terrain material, or is Air or Water", and for a named
    /// MaterialVariant that does not exist; GetMaterialSlot answers a default for slots 0 to 22 never set and nothing for the others
    /// or a cleared one (Studio 0.751, studio_terrain_slots.luau; the page says nil), throwing outside 0 to 63; ResetMaterialSlot
    /// clears it. The slots reach r-object's voxels.
    #[test]
    fn material_slots_set_read_and_clear() {
        let (lua, engine) = super::super::tests::start();
        super::super::tests::run(
            &lua,
            &engine,
            r##"
            local Terrain = workspace.Terrain
            assert(select("#", Terrain:GetMaterialSlot(23)) == 0 and select("#", Terrain:GetMaterialSlot(63)) == 0)
            -- (slots 0 to 22 read their default: Air's and Water's black, the others the terrain's colour: Studio 0.751,
            -- studio_terrain_slots.luau)
            assert(Terrain:GetMaterialSlot(0) == Enum.Material.Air and Terrain:GetMaterialSlot(1) == Enum.Material.Water)
            local Default, Named, Tint = Terrain:GetMaterialSlot(5)
            assert(Default == Enum.Material.Brick and Named == "" and Tint == Terrain:GetMaterialColor(Enum.Material.Brick), tostring(Tint))
            assert(select(3, Terrain:GetMaterialSlot(1)) == Color3.new(0, 0, 0))
            Terrain:SetMaterialSlot(23, Enum.Material.Rock, "", Color3.new(1, 0, 0))
            local Base, Variant, Color = Terrain:GetMaterialSlot(23)
            assert(Base == Enum.Material.Rock and Variant == "" and Color == Color3.new(1, 0, 0), tostring(Base))
            for _, Index in { 0, 1, 64, -1 } do
                assert(not pcall(Terrain.SetMaterialSlot, Terrain, Index, Enum.Material.Rock, "", Color3.new()), Index)
                assert(not pcall(Terrain.ResetMaterialSlot, Terrain, Index), Index)
            end
            assert(not pcall(Terrain.GetMaterialSlot, Terrain, 64))
            assert(not pcall(Terrain.GetMaterialSlot, Terrain, -1))
            for _, Base in { Enum.Material.Air, Enum.Material.Water, Enum.Material.Plastic } do
                assert(not pcall(Terrain.SetMaterialSlot, Terrain, 24, Base, "", Color3.new()), Base.Name)
            end
            assert(not pcall(Terrain.SetMaterialSlot, Terrain, 24, Enum.Material.Rock, "Mossy", Color3.new()))
            local Mossy = Instance.new("MaterialVariant")
            Mossy.Name = "Mossy"
            Mossy.BaseMaterial = Enum.Material.Rock
            Mossy.Parent = game:GetService("MaterialService")
            assert(not pcall(Terrain.SetMaterialSlot, Terrain, 24, Enum.Material.Slate, "Mossy", Color3.new()))
            Terrain:SetMaterialSlot(24, Enum.Material.Rock, "Mossy", Color3.new(0, 1, 0))
            assert(select(2, Terrain:GetMaterialSlot(24)) == "Mossy")
            Terrain:ResetMaterialSlot(23)
            assert(select("#", Terrain:GetMaterialSlot(23)) == 0)
            "##,
        );
        let bytes = engine.state.borrow().terrain.encode();
        // slot 23 cleared, then slot 24: Rock (Enum.Material 896), green, "Mossy"
        assert_eq!(&bytes[..5], b"RTV1\x02");
        assert_eq!(&bytes[5..13], &[23, 0, 0, 0, 0, 0, 1, 0][..]);
        assert_eq!(&bytes[13..27], &[24, 0x80, 0x03, 0, 255, 0, 0, 5, b'M', b'o', b's', b's', b'y', 0][..]);
    }

    /// Terrain:WriteVoxelChannels "Sets a region of terrain using a dictionary of per-channel voxel data, the inverse of
    /// ReadVoxelChannels"; SolidMaterialIndex values "reference a slot that is currently set. Writing an out-of-range or unset
    /// slot index throws an error"; "Specifying both SolidMaterial and SolidMaterialIndex in the same call throws an error";
    /// water is LiquidOccupancy, not a SolidMaterial; "The SolidMaterial channel and ReadVoxels report every custom material as
    /// Grass" (custom-terrain-materials guide).
    #[test]
    fn voxel_channels_write_slots_and_water() {
        let (lua, engine) = super::super::tests::start();
        super::super::tests::run(
            &lua,
            &engine,
            r#"
            local Terrain = workspace.Terrain
            local Region = Region3.new(Vector3.new(0, 0, 0), Vector3.new(8, 4, 4))
            local function Grid(A, B) return { { { A } }, { { B } } } end
            assert(not pcall(Terrain.WriteVoxelChannels, Terrain, Region, 4, { SolidMaterialIndex = Grid(30, 30), SolidOccupancy = Grid(1, 1) }))
            Terrain:SetMaterialSlot(30, Enum.Material.Rock, "", Color3.new(1, 0, 0))
            assert(not pcall(Terrain.WriteVoxelChannels, Terrain, Region, 4, { SolidMaterialIndex = Grid(64, 30) }))
            assert(not pcall(Terrain.WriteVoxelChannels, Terrain, Region, 4, { SolidMaterialIndex = Grid(30.5, 30) }))
            assert(not pcall(Terrain.WriteVoxelChannels, Terrain, Region, 4, { SolidMaterialIndex = Grid(30, 30), SolidMaterial = Grid(Enum.Material.Rock, Enum.Material.Rock) }))
            assert(not pcall(Terrain.WriteVoxelChannels, Terrain, Region3.new(Vector3.new(1, 0, 0), Vector3.new(8, 4, 4)), 4, { SolidOccupancy = { { { 1 } } } }))
            Terrain:WriteVoxelChannels(Region, 4, { SolidMaterialIndex = Grid(30, 0), SolidOccupancy = Grid(1, 0), LiquidOccupancy = Grid(0, 1) })
            local Read = Terrain:ReadVoxelChannels(Region, 4, { "SolidMaterial", "SolidMaterialIndex", "SolidOccupancy", "LiquidOccupancy" })
            assert(Read.SolidMaterialIndex[1][1][1] == 30 and Read.SolidMaterialIndex[2][1][1] == 0)
            assert(Read.SolidMaterial[1][1][1] == Enum.Material.Grass and Read.SolidMaterial[2][1][1] == Enum.Material.Air)
            assert(Read.SolidOccupancy[1][1][1] == 1 and Read.SolidOccupancy[2][1][1] == 0)
            assert(Read.LiquidOccupancy[1][1][1] == 0 and Read.LiquidOccupancy[2][1][1] == 1)
            local Materials = Terrain:ReadVoxels(Region, 4)
            assert(Materials[1][1][1] == Enum.Material.Grass and Materials[2][1][1] == Enum.Material.Water)
            -- a channel left out keeps its cells
            Terrain:WriteVoxelChannels(Region, 4, { SolidMaterial = Grid(Enum.Material.Sand, Enum.Material.Air) })
            Read = Terrain:ReadVoxelChannels(Region, 4, { "SolidMaterial", "LiquidOccupancy" })
            assert(Read.SolidMaterial[1][1][1] == Enum.Material.Sand and Read.LiquidOccupancy[2][1][1] == 1)
            assert(Read.SolidOccupancy == nil)
            assert(not pcall(Terrain.ReadVoxelChannels, Terrain, Region, 4, { "Color" }))
            "#,
        );
    }

    /// Terrain:CopyRegion "Stores a chunk of terrain into a TerrainRegion object so it can be loaded back later"; TerrainRegion
    /// SizeInCells "the number of terrain cells along each axis of the stored region"; PasteRegion places "the
    /// lower-left-forward corner of the region" at `corner`, and pasteEmptyCells is "Whether to overwrite existing terrain with
    /// empty (air) cells from the region".
    #[test]
    fn copy_region_and_paste_region_move_cells() {
        let (lua, engine) = super::super::tests::start();
        super::super::tests::run(
            &lua,
            &engine,
            r#"
            local Terrain = workspace.Terrain
            Terrain:FillBlock(CFrame.new(2, 2, 2), Vector3.new(4, 4, 4), Enum.Material.Rock)
            local Copied = Terrain:CopyRegion(Region3int16.new(Vector3int16.new(0, 0, 0), Vector3int16.new(1, 0, 0)))
            assert(Copied:IsA("TerrainRegion") and Copied.SizeInCells == Vector3.new(2, 1, 1), tostring(Copied.SizeInCells))
            local function At(X, Y, Z)
                local Materials = Terrain:ReadVoxels(Region3.new(Vector3.new(X, Y, Z) * 4, Vector3.new(X + 1, Y + 1, Z + 1) * 4), 4)
                return Materials[1][1][1]
            end
            -- cell (11, 0, 0) holds Sand: pasting the copy's empty second cell over it keeps it unless pasteEmptyCells
            Terrain:FillBlock(CFrame.new(46, 2, 2), Vector3.new(4, 4, 4), Enum.Material.Sand)
            Terrain:PasteRegion(Copied, Vector3int16.new(10, 0, 0), false)
            assert(At(10, 0, 0) == Enum.Material.Rock and At(11, 0, 0) == Enum.Material.Sand, tostring(At(11, 0, 0)))
            Terrain:PasteRegion(Copied, Vector3int16.new(10, 0, 0), true)
            assert(At(11, 0, 0) == Enum.Material.Air)
            assert(Terrain:CountCells() == 2)
            "#,
        );
    }

    /// The voxels as r-object reads them: `RTV1`, no slot entries, one chunk, and runs that cover its 4096 cells; every change to a
    /// cell moves the version the recorder watches.
    #[test]
    fn voxels_encode_for_r_object() {
        let mut voxels = Voxels::default();
        assert_eq!(voxels.encode(), b"RTV1\0\0\0\0\0".to_vec());
        let version = voxels.version();
        voxels.set(at(1, 2, 3), Cell { material: ROCK, occupancy: 200 });
        assert!(voxels.version() > version);
        let unchanged = voxels.version();
        voxels.set(at(1, 2, 3), Cell { material: ROCK, occupancy: 200 });
        assert_eq!(voxels.version(), unchanged);
        let bytes = voxels.encode();
        assert_eq!(&bytes[..9], b"RTV1\0\x01\0\0\0");
        assert_eq!(&bytes[9..21], &[0u8; 12][..]);
        let mut at_cell = 0usize;
        let mut cursor = 21;
        let mut found = None;
        while cursor < bytes.len() {
            let run = u16::from_le_bytes([bytes[cursor], bytes[cursor + 1]]) as usize;
            if bytes[cursor + 3] != 0 {
                found = Some((at_cell, run, bytes[cursor + 2], bytes[cursor + 3]));
            }
            at_cell += run;
            cursor += 5;
        }
        assert_eq!(at_cell, 4096);
        assert_eq!(found, Some(((16 + 2) * 16 + 3, 1, ROCK, 200)));
        voxels.clear();
        assert_eq!((voxels.count(), voxels.encode().len()), (0, 9));
    }

    /// The cells a client's Voxels holds beside its server's, after it received what the server had for it
    fn hears(server: &mut Voxels, client: &mut Voxels) -> bool {
        let changes = server.take_changes();
        if let Some(changes) = &changes {
            client.receive(changes);
        }
        changes.is_some()
    }

    /// A joining client holds the server's cells and slots as they are then, and hears of each later change once: cells filled,
    /// edited, emptied one by one and cleared leave both sides alike, and a frame without a change sends nothing.
    #[test]
    fn a_client_follows_its_servers_cells() {
        let rock = |occupancy| Cell { material: ROCK, occupancy };
        let (mut server, mut client) = (Voxels::default(), Voxels::default());
        assert!(server.copy().is_none());
        server.fill_block(&Affine3A::IDENTITY, Vec3::splat(160.0), ROCK);
        client.receive(&server.copy().unwrap());
        assert_eq!((client.encode(), client.count()), (server.encode(), server.count()));
        server.replicate();
        assert!(!hears(&mut server, &mut client), "the join's copy is not sent again");
        // (an edited chunk is copied on the side that writes: the other's stays until it hears of it)
        server.set(at(1, 1, 1), rock(7));
        assert_eq!(client.get(at(1, 1, 1)), rock(255));
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.get(at(1, 1, 1)), client.encode()), (rock(7), server.encode()));
        // (a chunk filled, then emptied cell by cell, goes out as empty; one filled and emptied between two frames not at all)
        server.set(at(100, 0, 0), rock(9));
        assert!(hears(&mut server, &mut client));
        assert_eq!(client.get(at(100, 0, 0)), rock(9));
        server.set(at(100, 0, 0), Cell::EMPTY);
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.get(at(100, 0, 0)), client.encode()), (Cell::EMPTY, server.encode()));
        server.set(at(200, 0, 0), rock(9));
        server.set(at(200, 0, 0), Cell::EMPTY);
        assert!(!hears(&mut server, &mut client));
        // (emptied and filled again between two frames)
        server.clear();
        server.set(at(2, 2, 2), rock(3));
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.count(), client.encode()), (1, server.encode()));
        server.clear();
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.count(), client.encode()), (0, server.encode()));
        assert!(!hears(&mut server, &mut client));
    }

    /// What a client wrote itself stays until the server changes that very cell, in a chunk it shares with the server's changes too
    /// (studio_terrain_replicates.luau)
    #[test]
    fn a_clients_own_cells_stay() {
        let cell = |material| Cell { material, occupancy: 255 };
        let (mut server, mut client) = (Voxels::default(), Voxels::default());
        server.replicate();
        client.set(at(1, 0, 0), cell(GRASS));
        server.set(at(0, 0, 0), cell(ROCK));
        server.set(at(5, 0, 0), cell(ROCK));
        assert!(hears(&mut server, &mut client));
        assert_eq!([0, 1, 5].map(|x| client.get(at(x, 0, 0))), [cell(ROCK), cell(GRASS), cell(ROCK)]);
        assert_eq!(server.get(at(1, 0, 0)), Cell::EMPTY);
        // (erased on the client: another cell's change leaves it erased, its own brings it back)
        client.set(at(5, 0, 0), Cell::EMPTY);
        server.set(at(0, 0, 0), cell(GRASS));
        assert!(hears(&mut server, &mut client));
        assert_eq!([0, 1, 5].map(|x| client.get(at(x, 0, 0))), [cell(GRASS), cell(GRASS), Cell::EMPTY]);
        server.set(at(5, 0, 0), cell(GRASS));
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.get(at(5, 0, 0)), client.count()), (cell(GRASS), 3));
    }

    /// A server's Clear empties its client's own cells in the 32³ blocks the server filled a cell in, the one it emptied again included,
    /// and no other (studio_terrain_emptied_replicates.luau); a fill right after it arrives, a cell that is as it was before too.
    #[test]
    fn a_servers_clear_empties_its_clients_blocks() {
        let cell = |material| Cell { material, occupancy: 255 };
        let (mut server, mut client) = (Voxels::default(), Voxels::default());
        server.replicate();
        // (a cell on the blocks' grid, one off it, one emptied before the Clear, and Air where nothing was)
        let spots = [at(0, 0, 0), at(1029, 5, 5), at(2048, 0, 0), at(3072, 0, 0)];
        for spot in &spots[..3] {
            server.set(*spot, cell(ROCK));
        }
        server.set(spots[3], Cell::EMPTY);
        assert!(hears(&mut server, &mut client));
        server.set(spots[2], Cell::EMPTY);
        assert!(hears(&mut server, &mut client));
        for spot in spots {
            for distance in (-70..=70).filter(|distance| *distance != 0) {
                client.set(spot + IVec3::X * distance, cell(GRASS));
            }
        }
        let own = client.count();
        server.clear();
        server.set(spots[0], cell(ROCK));
        assert!(hears(&mut server, &mut client));
        let lost = |spot: IVec3| (-70..=70).filter(|distance| *distance != 0 && client.get(spot + IVec3::X * *distance) == Cell::EMPTY).collect::<Vec<i32>>();
        assert_eq!(lost(spots[0]), (1..=31).collect::<Vec<_>>());
        assert_eq!(lost(spots[1]), (-5..=26).filter(|distance| *distance != 0).collect::<Vec<_>>());
        assert_eq!(lost(spots[2]), (1..=31).collect::<Vec<_>>());
        assert!(lost(spots[3]).is_empty());
        assert_eq!((client.get(spots[0]), client.get(spots[1])), (cell(ROCK), Cell::EMPTY));
        // (31 of its own in each of the three blocks, and the server's cell that was not filled again)
        assert_eq!(client.count(), own - 3 * 31 - 1);
        assert!(!hears(&mut server, &mut client));
    }

    /// A server that sets a slot and never fills a cell sends the slot, at the join and after it; a slot set as it was is not sent.
    #[test]
    fn slots_are_sent_without_a_cell() {
        let slot = |variant: &str| Some(Slot { base: ROCK, base_value: 896, variant: variant.into(), color: [0.5; 3] });
        let (mut server, mut client) = (Voxels::default(), Voxels::default());
        server.set_slot(30, slot("early"));
        client.receive(&server.copy().unwrap());
        assert_eq!(client.slot(30), slot("early").as_ref());
        server.replicate();
        server.set_slot(31, slot("late"));
        assert!(hears(&mut server, &mut client));
        assert_eq!(client.slot(31), slot("late").as_ref());
        server.set_slot(31, slot("late"));
        assert!(!hears(&mut server, &mut client));
        server.set_slot(31, None);
        assert!(hears(&mut server, &mut client));
        assert_eq!((client.slot(31), client.encode()), (None, server.encode()));
    }

    /// What a client's join and one edited block cost each side on a large Terrain: 8192 × 8192 studs, 64 high, 67 million cells in
    /// 16,384 chunks. `cargo test --release --lib -- --ignored --nocapture terrain_join_cost`
    #[test]
    #[ignore = "a timing, for a release build"]
    fn terrain_join_cost() {
        let mut server = Voxels::default();
        for x in -64..64 {
            for z in -64..64 {
                let cells = Arc::new(std::array::from_fn(|at| Cell { material: ROCK, occupancy: 255 - (at % 7) as u8 }));
                server.chunks.insert(IVec3::new(x, 0, z), Chunk { cells, filled: CHUNK_CELLS as u32, version: 1 });
                server.filled += CHUNK_CELLS as u64;
            }
        }
        server.version = 1;
        let took = |name: &str, times: &mut Vec<f64>| {
            times.sort_by(f64::total_cmp);
            println!("{name}: median {:.4} ms, worst {:.4} ms of {}", times[times.len() / 2], times[times.len() - 1], times.len());
        };
        let ms = |from: std::time::Instant| from.elapsed().as_secs_f64() * 1e3;
        let (mut copies, mut receives, mut edits, mut takes, mut applies) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..21 {
            let from = std::time::Instant::now();
            let copy = server.copy().unwrap();
            copies.push(ms(from));
            let mut client = Voxels::default();
            let from = std::time::Instant::now();
            client.receive(&copy);
            receives.push(ms(from));
            assert_eq!(client.count(), server.count());
        }
        let mut client = Voxels::default();
        client.receive(&server.copy().unwrap());
        server.replicate();
        for round in 0..101 {
            let from = std::time::Instant::now();
            server.fill_block(&Affine3A::from_translation(Vec3::new(round as f32 * 64.0 - 3000.0, 32.0, 8.0)), Vec3::splat(16.0), GRASS);
            edits.push(ms(from));
            let from = std::time::Instant::now();
            let changes = server.take_changes().unwrap();
            takes.push(ms(from));
            let from = std::time::Instant::now();
            client.receive(&changes);
            applies.push(ms(from));
        }
        assert!(client.encode() == server.encode());
        println!("{} cells in {} chunks", server.count(), server.chunks.len());
        took("a join, on the server", &mut copies);
        took("a join, on the client", &mut receives);
        took("one 4 x 4 x 4 cell edit itself", &mut edits);
        took("that edit's frame, on the server", &mut takes);
        took("that edit's frame, on the client", &mut applies);
    }
}
