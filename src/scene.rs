//! The race's world for the port's own effects (shadows first): the track and every object
//! and car, read from the game's loaded memory once at a race's start
//! (`docs/superpowers/specs/2026-12-13-world-scene-layout.md`).
//!
//! `MOTORHEAD_SCENE_PROBE=1` (test switch): every object Render_Polygons draws is noted; every
//! 600 logic frames the log says how many of them the scene's walk does not reach.

use recomp::ver::Us;
use std::collections::BTreeSet;
use std::io::Write;
use std::sync::{LazyLock, Mutex};
use win32::platform::mem;
use win32::platform::scene::{Mesh, Placement, set_world, write_obj};

/// The track's record; its world (the grid of cells) at +0x1e84.
const TRACK: Us = Us(0x73aed0);
const WORLD: u32 = 0x1e84;
/// The players' records: their car's object at +0 of each.
const CARS: Us = Us(0x7499a9);
const PLAYERS: u32 = 8;
/// The track's moving objects: pointers, their count at `MOVERS_COUNT`.
const MOVERS: Us = Us(0x77faf4);
const MOVERS_COUNT: Us = Us(0x4e3c28);
/// The objects the frame draws besides the track (cars, movers, ...), 0 at the end.
const LIST: Us = Us(0x77d984);
/// The race's camera (data/symbols.txt).
const CAMERA: Us = Us(0x739f80);

fn probe_on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| recomp::config::env_on("SCENE_PROBE"));
    *ON
}

static DRAWN: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Render_Polygons' object (edx), for the probe.
pub fn drawn(obj: u32) {
    if probe_on() {
        DRAWN.lock().unwrap().insert(obj);
    }
}

fn world() -> u32 {
    let m = mem();
    let track = m.rd32(TRACK.at());
    if track == 0 { 0 } else { m.rd32(track + WORLD) }
}

/// An object, its LODs (+0xd4) and the children (+0xd8, then +0xdc) of each.
fn object_tree(obj: u32, out: &mut BTreeSet<u32>) {
    let m = mem();
    let mut lod = obj;
    while lod != 0 && out.insert(lod) {
        let mut child = m.rd32(lod + 0xd8);
        while child != 0 && out.insert(child) {
            child = m.rd32(child + 0xdc);
        }
        lod = m.rd32(lod + 0xd4);
    }
}

/// The track's objects (one per cell of the world's grid) and the moving ones (cars, movers).
fn reachable() -> (BTreeSet<u32>, BTreeSet<u32>) {
    let m = mem();
    let mut track = BTreeSet::new();
    let w = world();
    if w != 0 {
        let (nx, nz, cells) = (m.rd32(w), m.rd32(w + 4), m.rd32(w + 0x44));
        for i in 0..nx * nz {
            let obj = m.rd32(cells + 0x18 * i);
            if obj != 0 {
                track.insert(obj);
            }
        }
    }
    let mut moving = BTreeSet::new();
    let size = if crate::hooks::v10() { 0x2ab4 } else { 0x2c00 };
    for i in 0..PLAYERS {
        let car = m.rd32(CARS.at() + i * size);
        if car != 0 {
            object_tree(car, &mut moving);
        }
    }
    for i in 0..m.rd32(MOVERS_COUNT.at()).min(256) {
        let obj = m.rd32(MOVERS.at() + 4 * i);
        if obj != 0 {
            object_tree(obj, &mut moving);
        }
    }
    (track, moving)
}

fn f32_at(a: u32) -> f32 {
    f32::from_bits(mem().rd32(a))
}

/// A face kind's size in bytes, corners and where its points' indices are (0x458bec's jump
/// table 0x458bc4: bit 0 a quad, 1 textured, 2 a colour per corner, 8 reflecting); kinds
/// above 9 end the object's faces.
fn face_kind(kind: u8) -> Option<(u32, u32, u32)> {
    Some(match kind {
        0 => (0x10, 3, 0x08),
        1 => (0x14, 4, 0x08),
        2 => (0x18, 3, 0x08),
        3 => (0x18, 4, 0x08),
        4 => (0x18, 3, 0x10),
        5 => (0x20, 4, 0x14),
        6 => (0x20, 3, 0x10),
        7 => (0x24, 4, 0x14),
        8 => (0x14, 3, 0x08),
        9 => (0x18, 4, 0x08),
        _ => return None,
    })
}

/// An object's points and triangles (quads split 0-1-2, 0-2-3). The normals are the faces'
/// own (from their points), averaged per point: the game's normals are per face corner.
fn mesh(obj: u32, placement: Placement) -> Mesh {
    let m = mem();
    let n = m.rd16(obj + 0x80) as u32;
    let points = m.rd32(obj + 0x8c);
    let positions: Vec<[f32; 3]> =
        (0..n).map(|i| [0, 1, 2].map(|k| f32_at(points + 12 * i + 4 * k))).collect();
    let mut indices = Vec::new();
    let mut face = m.rd32(obj + 0x9c);
    for _ in 0..m.rd16(obj + 0x86) {
        let Some((size, corners, at)) = face_kind(m.rd8(face)) else { break };
        let c: Vec<u32> = (0..corners).map(|k| m.rd16(face + at + 2 * k) as u32).collect();
        if c.iter().all(|&i| i < n) {
            indices.extend([c[0], c[1], c[2]]);
            if corners == 4 {
                indices.extend([c[0], c[2], c[3]]);
            }
        }
        face += size;
    }
    let mut normals = vec![[0.0f32; 3]; positions.len()];
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| positions[t[k] as usize]);
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        for &i in t {
            for k in 0..3 {
                normals[i as usize][k] += f[k];
            }
        }
    }
    for v in &mut normals {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 {
            v.iter_mut().for_each(|x| *x /= l);
        }
    }
    Mesh { id: obj, positions, normals, indices, placement, casts: true }
}

/// An object's own placement (+4: rotation rows, place).
fn matrix(obj: u32) -> [f32; 12] {
    std::array::from_fn(|k| f32_at(obj + 4 + 4 * k as u32))
}

/// A child's placement on its parent's (0x442244: child rows through the parent's).
fn compose(child: &[f32; 12], parent: &[f32; 12]) -> [f32; 12] {
    let mut out = [0.0; 12];
    for r in 0..4 {
        let row = [child[3 * r], child[3 * r + 1], child[3 * r + 2]];
        for c in 0..3 {
            out[3 * r + c] = row[0] * parent[c] + row[1] * parent[3 + c] + row[2] * parent[6 + c]
                + if r == 3 { parent[9 + c] } else { 0.0 };
        }
    }
    out
}

/// The moving objects: the cars and the track's movers, each its most detailed LOD and the
/// children of that (wheels and parts).
fn moving_roots() -> Vec<u32> {
    let m = mem();
    let size = if crate::hooks::v10() { 0x2ab4 } else { 0x2c00 };
    let cars = (0..PLAYERS).map(|i| m.rd32(CARS.at() + i * size));
    let movers = (0..m.rd32(MOVERS_COUNT.at()).min(256)).map(|i| m.rd32(MOVERS.at() + 4 * i));
    cars.chain(movers).filter(|&o| o != 0).collect()
}

/// The race's world from the game's memory (layout: the module's head).
pub fn read_world() -> Vec<Mesh> {
    let m = mem();
    let mut out = Vec::new();
    let w = world();
    if w == 0 {
        return out;
    }
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    let (nx, nz, cells) = (m.rd32(w), m.rd32(w + 4), m.rd32(w + 0x44));
    for i in 0..nx * nz {
        let obj = m.rd32(cells + 0x18 * i);
        if obj != 0 {
            out.push(mesh(obj, Placement::Static(identity)));
        }
    }
    for root in moving_roots() {
        out.push(mesh(root, Placement::Dynamic));
        let mut child = m.rd32(root + 0xd8);
        while child != 0 {
            out.push(mesh(child, Placement::Dynamic));
            child = m.rd32(child + 0xdc);
        }
    }
    out
}

/// Each dynamic mesh's world placement now (a car's, a child's on its car's).
pub fn dynamic_matrices() -> Vec<(u32, [f32; 12])> {
    let m = mem();
    let mut out = Vec::new();
    for root in moving_roots() {
        let r = matrix(root);
        out.push((root, r));
        let mut child = m.rd32(root + 0xd8);
        while child != 0 {
            out.push((child, compose(&matrix(child), &r)));
            child = m.rd32(child + 0xdc);
        }
    }
    out
}

/// The race's end: the track, cars and the rest freed (FF_Stop 0x434a34 at 0x47425d).
pub const RACE_FREE: Us = Us(0x474250);

/// The race's end (hook): the world forgotten before the game frees what it points at.
pub fn race_free(c: &mut recomp::rt::Cpu) {
    win32::platform::scene::clear();
    recomp::rt::call_original(c, RACE_FREE.at());
}

/// After the race's first logic frame (the track loaded, nothing drawn yet): the world
/// handed over; `MOTORHEAD_SCENE_DUMP=<file.obj>` (test switch) writes it, the moving
/// objects where they are.
pub fn on_race_start() {
    let meshes = read_world();
    if let Some(path) = recomp::config::env("SCENE_DUMP") {
        let placed = dynamic_matrices();
        let dump: Vec<Mesh> = meshes
            .iter()
            .cloned()
            .map(|mut x| {
                if let Some((_, t)) = placed.iter().find(|(id, _)| *id == x.id) {
                    x.placement = Placement::Static(*t);
                }
                x
            })
            .collect();
        let points: usize = dump.iter().map(|x| x.positions.len()).sum();
        let tris: usize = dump.iter().map(|x| x.indices.len() / 3).sum();
        // the camera (0x739f80: focal length, height over width, rotation, place) and the
        // moving meshes, as comments for a viewer
        let cam = CAMERA.at();
        let mut head = format!("# camera {} {}", f32_at(cam), f32_at(cam + 0x18));
        for k in 0..12 {
            head += &format!(" {}", f32_at(cam + 0x1c + 4 * k));
        }
        for (id, _) in &placed {
            head += &format!("\n# dynamic {id:08x}");
        }
        match std::fs::File::create(&path).map(std::io::BufWriter::new) {
            Ok(mut f) => match writeln!(f, "{head}").and_then(|()| write_obj(&dump, &mut f)) {
                Ok(()) => eprintln!(
                    "scene: {} meshes, {points} points, {tris} triangles into {path}",
                    dump.len()
                ),
                Err(e) => eprintln!("scene: {path}: {e}"),
            },
            Err(e) => eprintln!("scene: {path}: {e}"),
        }
    }
    set_world(meshes);
}

fn log_object(what: &str, obj: u32) {
    let m = mem();
    let words: Vec<String> = (0..0x3c).map(|k| format!("{:08x}", m.rd32(obj + 4 * k))).collect();
    eprintln!(
        "scene probe {what} {obj:08x}: points {} normals {} faces {}; {}",
        m.rd16(obj + 0x80),
        m.rd16(obj + 0x82),
        m.rd16(obj + 0x86),
        words.join(" ")
    );
}

/// After logic frame `frame` (1: the race's first).
pub fn frame(frame: u64) {
    if !probe_on() {
        return;
    }
    let m = mem();
    if frame == 1 {
        DRAWN.lock().unwrap().clear();
        let w = world();
        if w == 0 {
            eprintln!("scene probe: no world");
            return;
        }
        let head: Vec<String> = (0..0x12).map(|k| format!("{:08x}", m.rd32(w + 4 * k))).collect();
        eprintln!("scene probe world {w:08x}: {}", head.join(" "));
        eprintln!(
            "scene probe sun? ({}, {}, {}) colour {:?} x {} ambient {:?} x {}",
            f32_at(w + 0x38),
            f32_at(w + 0x3c),
            f32_at(w + 0x40),
            [m.rd8(w + 0x30), m.rd8(w + 0x31), m.rd8(w + 0x32)],
            f32_at(w + 0x34),
            [m.rd8(w + 0x28), m.rd8(w + 0x29), m.rd8(w + 0x2a)],
            f32_at(w + 0x2c)
        );
        let (track, moving) = reachable();
        let (mut points, mut faces) = (0u64, 0u64);
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &o in &track {
            let n = m.rd16(o + 0x80) as u32;
            points += n as u64;
            faces += m.rd16(o + 0x86) as u64;
            let p = m.rd32(o + 0x8c);
            for i in 0..n {
                for k in 0..3 {
                    let v = f32_at(p + 12 * i + 4 * k as u32);
                    lo[k] = lo[k].min(v);
                    hi[k] = hi[k].max(v);
                }
            }
        }
        eprintln!(
            "scene probe: track objects {} (points {points}, faces {faces}, box {lo:?}..{hi:?}), moving {}",
            track.len(),
            moving.len()
        );
        if let Some(&o) = track.iter().next() {
            log_object("track", o);
        }
        for &o in moving.iter().take(3) {
            log_object("moving", o);
        }
    }
    // the cars' wheels change each frame (a set by speed): every frame's moving objects kept
    static MOVING: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());
    if frame == 1 {
        MOVING.lock().unwrap().clear();
    }
    MOVING.lock().unwrap().extend(reachable().1);
    if frame % 600 == 0 {
        let track = reachable().0;
        let moving = MOVING.lock().unwrap().clone();
        // the frame's own list of moving objects, each with its LODs and children
        let mut listed = BTreeSet::new();
        let mut at = LIST.at();
        loop {
            let o = m.rd32(at);
            if o == 0 {
                break;
            }
            if !moving.contains(&o) {
                log_object("listed, not reached", o);
            }
            object_tree(o, &mut listed);
            at += 4;
        }
        let drawn = DRAWN.lock().unwrap();
        let missed: Vec<u32> = drawn
            .iter()
            .copied()
            .filter(|o| !track.contains(o) && !moving.contains(o) && !listed.contains(o))
            .collect();
        eprintln!(
            "scene probe frame {frame}: drawn {}, of them track {}, moving {}, not reached {}",
            drawn.len(),
            drawn.iter().filter(|o| track.contains(o)).count(),
            drawn.iter().filter(|o| moving.contains(o)).count(),
            missed.len()
        );
        for &o in missed.iter().take(4) {
            log_object("missed", o);
        }
    }
}
