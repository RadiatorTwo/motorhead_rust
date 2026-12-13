//! The race's world as the port keeps it beside the game, in world space: the game hands it
//! over once at a race's start (`set_world`), effects (shadows first) draw from it.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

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
/// Counts the worlds handed over: the GPU's copy follows it (`gpu_sync`).
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The race's world, in place of the last one.
pub fn set_world(meshes: Vec<Mesh>) {
    *WORLD.lock().unwrap() = meshes;
    *FRAME.lock().unwrap() = None;
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// No world (between races).
pub fn clear() {
    WORLD.lock().unwrap().clear();
    *FRAME.lock().unwrap() = None;
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// A mesh on the GPU: its positions (object space, 3 floats each) and triangles, in buffers
/// every context shares (vertex arrays are each thread's own: the pass that draws makes them).
pub struct GpuMesh {
    pub id: u32,
    pub vbo: glow::Buffer,
    pub ibo: glow::Buffer,
    /// indices
    pub count: i32,
    pub placement: Placement,
    pub casts: bool,
}

/// The world on the GPU and the generation it is of.
pub struct Gpu {
    pub generation: u64,
    pub meshes: Vec<GpuMesh>,
}

// GL names only, used with a context current on the calling thread
unsafe impl Send for Gpu {}

pub static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

/// The GPU's copy brought up to the world handed over (on a thread with a GL context: at
/// grBufferSwap): the last one's buffers freed, the new one's uploaded.
pub fn gpu_sync(gl: &glow::Context) {
    use glow::HasContext;
    let generation = GENERATION.load(Ordering::Relaxed);
    let mut gpu = GPU.lock().unwrap();
    if gpu.as_ref().is_some_and(|g| g.generation == generation) {
        return;
    }
    unsafe {
        if let Some(old) = gpu.take() {
            for m in old.meshes {
                gl.delete_buffer(m.vbo);
                gl.delete_buffer(m.ibo);
            }
        }
        let world = WORLD.lock().unwrap();
        let mut meshes = Vec::with_capacity(world.len());
        for m in world.iter().filter(|m| !m.indices.is_empty()) {
            let vbo = gl.create_buffer().expect("GL buffer");
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let p: Vec<u8> = m.positions.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &p, glow::STATIC_DRAW);
            let ibo = gl.create_buffer().expect("GL buffer");
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(ibo));
            let i: Vec<u8> = m.indices.iter().flat_map(|v| v.to_le_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &i, glow::STATIC_DRAW);
            meshes.push(GpuMesh {
                id: m.id,
                vbo,
                ibo,
                count: m.indices.len() as i32,
                placement: m.placement,
                casts: m.casts,
            });
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        if !meshes.is_empty() {
            let n: i64 = meshes.iter().map(|m| m.count as i64 / 3).sum();
            eprintln!("scene: {} meshes, {n} triangles on the GPU", meshes.len());
        }
        *gpu = Some(Gpu { generation, meshes });
    }
}

/// The meshes' ids, in the order kept.
pub fn ids() -> Vec<u32> {
    WORLD.lock().unwrap().iter().map(|m| m.id).collect()
}

/// The race's camera as a picture drew it (0x739f80): `rotation` its axes in world space
/// (rows, +0x1c), `place` (+0x40); focal length (+0), height over width (+0x18), near (+4),
/// far (+8). World to view: `rotation · (p - place)` (0x442094).
#[derive(Clone, Copy, Debug, Default)]
pub struct Camera {
    pub rotation: [f32; 9],
    pub place: [f32; 3],
    pub focal: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
}

/// The projection's screen terms as the picture used them: centre 0x521298/0x52129c, scale
/// 0x4d17c4/0x4d17c8 (`x = view.x scale.x / w + centre.x`, Project_Point 0x414e54).
#[derive(Clone, Copy, Debug, Default)]
pub struct Screen {
    pub center: [f32; 2],
    pub scale: [f32; 2],
}

/// A pixel and its depth w back to camera space.
pub fn view_position(px: f32, py: f32, w: f32, s: &Screen) -> [f32; 3] {
    [(px - s.center[0]) * w / s.scale[0], (py - s.center[1]) * w / s.scale[1], w]
}

/// A camera-space point to world space.
pub fn world_from_view(c: &Camera, v: [f32; 3]) -> [f32; 3] {
    let mut m = [0.0; 12];
    m[..9].copy_from_slice(&c.rotation);
    m[9..].copy_from_slice(&c.place);
    place(&m, v)
}

/// What changes each picture: the camera, the screen, the moving meshes' placements, the sun.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub camera: Camera,
    pub screen: Screen,
    /// (mesh id, placement) for `Placement::Dynamic` meshes.
    pub matrices: Vec<(u32, [f32; 12])>,
    /// Towards the sun, world space, unit length.
    pub sun: [f32; 3],
}

static FRAME: Mutex<Option<Frame>> = Mutex::new(None);

fn frame_mut<R>(f: impl FnOnce(&mut Frame) -> R) -> R {
    f(FRAME.lock().unwrap().get_or_insert_with(Frame::default))
}

pub fn set_camera(c: Camera, s: Screen) {
    frame_mut(|f| (f.camera, f.screen) = (c, s));
}

/// A dynamic mesh's placement for this picture.
pub fn set_matrix(id: u32, m: [f32; 12]) {
    frame_mut(|f| match f.matrices.iter_mut().find(|(i, _)| *i == id) {
        Some(e) => e.1 = m,
        None => f.matrices.push((id, m)),
    });
}

pub fn set_sun(dir: [f32; 3]) {
    frame_mut(|f| f.sun = dir);
}

/// This picture's state (a copy for the GL thread).
pub fn frame() -> Option<Frame> {
    FRAME.lock().unwrap().clone()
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

    /// Project_Point 0x414e54 (src/project.rs) without its rounding: a camera-space point
    /// (x, y, w) to the screen.
    fn project(v: [f32; 3], s: &Screen) -> (f32, f32, f32) {
        let w = v[2];
        (v[0] * s.scale[0] / w + s.center[0], v[1] * s.scale[1] / w + s.center[1], w)
    }

    #[test]
    fn view_position_inverts_project() {
        let s = Screen { center: [960.0, 540.0], scale: [1100.0, -1100.0] };
        let points = [
            [0.0, 0.0, 0.6],
            [3.0, -2.0, 900.0],
            [-40.0, 12.5, 80.0],
            [0.87, 0.49, 1.0],
            [-260.0, -146.0, 300.0],
        ];
        for p in points {
            let (x, y, w) = project(p, &s);
            let back = view_position(x, y, w, &s);
            for k in 0..3 {
                let tol = 1e-4 * p[k].abs().max(1.0);
                assert!((back[k] - p[k]).abs() <= tol, "{p:?} -> {back:?}");
            }
        }
    }

    /// World to view as the game does it (0x442094: the camera's matrix turned over).
    #[test]
    fn world_from_view_round_trip() {
        let (s, c) = (30f32.to_radians().sin(), 30f32.to_radians().cos());
        let cam = Camera {
            rotation: [c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c],
            place: [10.0, -3.0, 25.0],
            focal: 1.0,
            aspect: 0.75,
            near: 0.5,
            far: 1000.0,
        };
        let p = [14.0, -1.0, 40.0];
        let r = cam.rotation;
        let d = [0, 1, 2].map(|k| p[k] - cam.place[k]);
        let view = [0, 1, 2].map(|i| r[3 * i] * d[0] + r[3 * i + 1] * d[1] + r[3 * i + 2] * d[2]);
        let back = world_from_view(&cam, view);
        for k in 0..3 {
            assert!((back[k] - p[k]).abs() < 1e-4, "{back:?}");
        }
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
