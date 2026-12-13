//! The race's world as the port keeps it beside the game, in world space: the game hands it
//! over once at a race's start (`set_world`), effects (shadows first) draw from it.

use std::io::Write;
use std::sync::Mutex;

/// One of the game's objects: its points and triangles in object space and where it is.
#[derive(Clone, Debug)]
pub struct Mesh {
    /// The game object's guest address.
    pub id: u32,
    pub positions: Vec<[f32; 3]>,
    /// Per position, object space.
    pub normals: Vec<[f32; 3]>,
    /// Triangles (the game's quads split).
    pub indices: Vec<u32>,
    pub placement: Placement,
    /// False: casts no shadow.
    pub casts: bool,
}

/// Object to world as the game keeps it (an object's +4): rows 0..2 the object's axes in
/// world space, then its place: `world = p.x row0 + p.y row1 + p.z row2 + m[9..12]`.
#[derive(Clone, Copy, Debug)]
pub enum Placement {
    Static([f32; 12]),
    /// Set each picture (`set_matrix`, the cars).
    Dynamic,
}

/// A point through a placement's matrix.
pub fn place(m: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i] * p[0] + m[3 + i] * p[1] + m[6 + i] * p[2] + m[9 + i])
}

static WORLD: Mutex<Vec<Mesh>> = Mutex::new(Vec::new());

/// The race's world, in place of the last one.
pub fn set_world(meshes: Vec<Mesh>) {
    *WORLD.lock().unwrap() = meshes;
}

/// No world (between races).
pub fn clear() {
    WORLD.lock().unwrap().clear();
}

/// The meshes' ids, in the order kept.
pub fn ids() -> Vec<u32> {
    WORLD.lock().unwrap().iter().map(|m| m.id).collect()
}

/// The meshes as a Wavefront .obj (a check by eye): one group per mesh, static placements
/// applied, dynamic ones as they are.
pub fn write_obj(meshes: &[Mesh], out: &mut impl Write) -> std::io::Result<()> {
    let mut base = 1;
    for m in meshes {
        writeln!(out, "o {:08x}", m.id)?;
        for &p in &m.positions {
            let [x, y, z] = match &m.placement {
                Placement::Static(t) => place(t, p),
                Placement::Dynamic => p,
            };
            writeln!(out, "v {x} {y} {z}")?;
        }
        for t in m.indices.chunks_exact(3) {
            writeln!(out, "f {} {} {}", t[0] + base, t[1] + base, t[2] + base)?;
        }
        base += m.positions.len() as u32;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's rows are the object's axes in world space (0x441ee4 turns a world point
    /// into object space by them): the object's x axis along row 0.
    #[test]
    fn place_uses_game_rows() {
        let m = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0];
        assert_eq!(place(&m, [1.0, 0.0, 0.0]), [5.0, 1.0, 0.0]);
        assert_eq!(place(&m, [0.0, 2.0, 0.0]), [3.0, 0.0, 0.0]);
    }

    fn one(id: u32) -> Mesh {
        Mesh {
            id,
            positions: vec![],
            normals: vec![],
            indices: vec![],
            placement: Placement::Dynamic,
            casts: true,
        }
    }

    /// A new race's world takes the last one's place, and `clear` leaves none.
    #[test]
    fn scene_replaced_on_new_race() {
        set_world(vec![one(1)]);
        set_world(vec![one(2)]);
        assert_eq!(ids(), [2]);
        clear();
        assert!(ids().is_empty());
    }

    #[test]
    fn write_obj_applies_static_placement() {
        let mesh = Mesh {
            id: 1,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            placement: Placement::Static([
                1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0,
            ]),
            casts: true,
        };
        let mut out = Vec::new();
        write_obj(&[mesh], &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let v: Vec<&str> = text.lines().filter(|l| l.starts_with("v ")).collect();
        assert_eq!(v, ["v 10 0 0", "v 11 0 0", "v 10 1 0"]);
        let f: Vec<&str> = text.lines().filter(|l| l.starts_with("f ")).collect();
        assert_eq!(f, ["f 1 2 3"]);
    }
}
