//! The surface of the Terrain's solid cells, which parts and characters stand on (world/physics/terrain.rs).
//!
//! It is a surface net (Gibson, "Constrained elastic surface nets", 1998) over the cells' centres, as measured in Studio 0.751 with
//! rays from above and from six sides (tools/parity/probes/studio_terrain_surface.luau, two sessions alike):
//! - Every cell with an occupancy above 0 is solid, but Water. The surface crosses the line from a solid cell's centre to an empty
//!   neighbour's at the solid cell's occupancy: over a full cell it lies half a cell above the cell's top, over a half full one at its top.
//! - Each cube of 8 centres the surface passes through has one vertex, the mean of the crossings on its edges (a lone full cell
//!   reaches 4/3 stud from its centre on each side), and the material of its fullest cell, the lower index of equals.
//! - A Brick or WoodPlanks vertex lies in the middle of its cube, so those two keep the cells' own faces.
//! - Each pair of a solid cell and an empty neighbour has a quad between the 4 vertices around it, split where the two vertices
//!   beside its first have one material, else from its first to its third.
//!
//! Not matched: Studio roughens some materials (Rock, Slate, Basalt, CrackedLava, Ice and Cobblestone read up to a stud lower than this),
//! and where three materials meet a vertex now and then has another of them (7 of the 266 vertices the probe's blob shows).
use glam::{IVec3, Vec3};

use super::terrain::{CELL, Cell, Voxels};

const WATER: u8 = 1;
/// The materials whose vertices keep to the cells' corners: Brick and WoodPlanks, by their index in [`super::terrain::MATERIALS`]
const BLOCKY: [u8; 2] = [5, 7];

/// A piece of the surface between a solid cell and an empty neighbour: 3 or 4 corners, counter-clockwise from outside
pub(super) struct Face {
    pub corners: [Vec3; 4],
    pub len: usize,
}

impl Face {
    pub fn corners(&self) -> &[Vec3] {
        &self.corners[..self.len]
    }
}

pub(super) fn solid(cell: Cell) -> bool {
    cell.occupancy != 0 && cell.material != WATER
}

/// The centre of a cell
pub(super) fn centre(cell: IVec3) -> Vec3 {
    (cell.as_vec3() + 0.5) * CELL
}

/// The vertex of the cube of 8 cells from `cube` up, from the centre of `cube`, and its material
fn vertex(voxels: &Voxels, cube: IVec3) -> (Vec3, u8) {
    let offset = |i: usize| IVec3::new(i as i32 >> 2, i as i32 >> 1 & 1, i as i32 & 1);
    let cells: [Cell; 8] = std::array::from_fn(|i| voxels.get(cube + offset(i)));
    let (mut sum, mut crossings) = (Vec3::ZERO, 0);
    let mut fullest = Cell::default();
    for (i, &cell) in cells.iter().enumerate() {
        if !solid(cell) {
            continue;
        }
        if cell.occupancy > fullest.occupancy || cell.occupancy == fullest.occupancy && cell.material < fullest.material {
            fullest = cell;
        }
        for bit in [4, 2, 1] {
            if !solid(cells[i ^ bit]) {
                let from = offset(i).as_vec3();
                sum += from.lerp(offset(i ^ bit).as_vec3(), cell.read() as f32);
                crossings += 1;
            }
        }
    }
    let base = voxels.slot(fullest.material).map_or(fullest.material, |slot| slot.base);
    let at = if BLOCKY.contains(&base) || crossings == 0 { Vec3::splat(0.5) } else { sum / crossings as f32 };
    (at * CELL, fullest.material)
}

/// The faces of one solid cell, each with the direction of the empty cell it lies towards, about the cell's [`centre`]. A quad that is
/// flat is one face, any other is two.
pub(super) fn faces(voxels: &Voxels, cell: IVec3, mut found: impl FnMut(IVec3, Face)) {
    if !solid(voxels.get(cell)) {
        return;
    }
    for axis in 0..3 {
        for sign in [1, -1] {
            let mut towards = IVec3::ZERO;
            towards[axis] = sign;
            if solid(voxels.get(cell + towards)) {
                continue;
            }
            let low = if sign > 0 { cell } else { cell + towards };
            let (b, c) = (IVec3::AXES[(axis + 1) % 3], IVec3::AXES[(axis + 2) % 3]);
            let mut quad = [low - b - c, low - c, low, low - b].map(|cube| {
                let (at, material) = vertex(voxels, cube);
                (at + (cube - cell).as_vec3() * CELL, material)
            });
            if quad[1].1 == quad[3].1 {
                quad.rotate_left(1);
            }
            if sign < 0 {
                quad.swap(1, 3);
            }
            let [p, q, r, s] = quad.map(|(at, _)| at);
            let (first, second) = ((q - p).cross(r - p), (r - p).cross(s - p));
            if first.dot(second) > 0.0 && first.cross(second).length_squared() <= 1e-10 * first.length_squared() * second.length_squared() {
                found(towards, Face { corners: [p, q, r, s], len: 4 });
            } else {
                found(towards, Face { corners: [p, q, r, r], len: 3 });
                found(towards, Face { corners: [p, r, s, s], len: 3 });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::terrain::MATERIALS;

    fn index(name: &str) -> u8 {
        MATERIALS.iter().position(|&material| material == name).unwrap() as u8
    }

    fn top(voxels: &Voxels, cell: IVec3) -> f32 {
        let mut top = f32::NEG_INFINITY;
        faces(voxels, cell, |towards, face| {
            if towards == IVec3::Y {
                top = face.corners().iter().fold(top, |top, corner| top.max(corner.y));
            }
        });
        top
    }

    /// studio_terrain_surface.luau "flat": over a slab 4 studs high, a top cell of occupancy 0.1 to 1 puts the ground at 6.41 to 10
    #[test]
    fn a_flat_top_lies_at_its_occupancy_above_the_cells_centre() {
        for (byte, height) in [(0, 6.0), (25, 6.40625), (127, 8.0), (255, 10.0)] {
            let mut voxels = Voxels::default();
            for x in 0..5 {
                for z in 0..5 {
                    voxels.set(IVec3::new(x, 0, z), Cell { material: index("Grass"), occupancy: 255 });
                    voxels.set(IVec3::new(x, 1, z), Cell { material: index("Grass"), occupancy: byte });
                }
            }
            let cell = IVec3::new(2, i32::from(byte > 0), 2);
            assert_eq!(centre(cell).y + top(&voxels, cell), height, "{byte}");
        }
    }

    /// "lone": a full cell reaches 4/3 stud from its centre, a half full one 2/3, a Brick one its own faces, and Water nothing
    #[test]
    fn a_lone_cell_keeps_its_measured_size() {
        for (material, byte, reach) in [("Grass", 255, 4.0 / 3.0), ("Grass", 127, 2.0 / 3.0), ("Brick", 255, 2.0), ("Brick", 127, 2.0)] {
            let mut voxels = Voxels::default();
            voxels.set(IVec3::ZERO, Cell { material: index(material), occupancy: byte });
            let mut found = 0;
            faces(&voxels, IVec3::ZERO, |towards, face| {
                found += 1;
                assert_eq!(face.len, 4);
                let [a, b, c, _] = face.corners;
                assert_eq!((b - a).cross(c - a).normalize(), towards.as_vec3(), "a face looks outwards");
                for corner in face.corners() {
                    assert!((corner.abs() - reach).abs().max_element() < 1e-5, "{material} {byte}: {corner}");
                }
            });
            assert_eq!(found, 6);
        }
        let mut voxels = Voxels::default();
        voxels.set(IVec3::ZERO, Cell { material: WATER, occupancy: 255 });
        faces(&voxels, IVec3::ZERO, |_, _| panic!("Water has a surface"));
    }
}
