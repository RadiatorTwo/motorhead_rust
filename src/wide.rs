//! Widescreen (Hor+, recomp_kit GUIDE 8c): a race takes the window's aspect and shows more at
//! the left and right; menus, videos and the loading screens stay 4:3.
//!
//! The camera (0x739f80) keeps its projection in a few values: +0 the focal length
//! 1 / tan(half the horizontal field of view) (0x41a3a4 from the angle), +0x18 the height of
//! the picture over its width (0x41a5f0); 0x41a608 makes the rest from them (+0xc the tan,
//! the view's corners and planes from +0x4c on, which cut away what is outside). In a wide
//! race picture the focal length and the height over width are made smaller by
//! k = (4/3) / aspect and the camera made again. The game projects both x and y with the focal
//! length, so the picture comes out lower by k too: the 3D is drawn stretched over the whole
//! frame's width and 1 / k times its height around the middle, cut to the frame
//! (`View::Tall`). The proportions are right, the sides show more of the track, the height
//! shows what it did at 4:3.
//!
//! The race's drawing (0x4775d8) copies the camera into the view (0x73a118, Camera_View) and
//! hands that to the renderer (Glide's +0x30 copies it to 0x80b9c8). The 3D is Glide's +0x34
//! (`SCENE`); everything after it (+0x68 switches to 2D) is the HUD, drawn unstretched in the
//! frame's 4:3 middle (`View::Hud(0.5)`) with the camera's own values back (the names over the
//! cars are projected with them and land where the stretched 3D shows the cars). 1.0's table
//! entries are 4 earlier (+0x2c, +0x30, +0x64).
//!
//! The dashboard (speed and gear at the top left, times, lap and place at the top right, the
//! map at the bottom right) is one call, Glide's +0x94 (`DASHBOARD`, issue #10): in it each
//! triangle wholly in the screen's left or right third goes to the frame's edge
//! (`glide::hud_part`, `HudPart::Corners`; its middle parts, Wrong way, centred), drawn larger around its corner (top or bottom by its half) by the HUD
//! size (registry `HudSize`, percent, 150 by default; also in a 4:3 frame). The countdown and
//! the lap messages (`MESSAGES`) grow by it too, centred across, around the screen's top,
//! middle or bottom by their third (`HudPart::Middle`). The race menu has its own size
//! (`race_menu.rs`); the names over the cars stay as they are (they follow the cars).
//!
//! On by default; the settings menu (F10, page Display) switches them.

use recomp::rt::{Cpu, EAX, call_original};
use recomp::ver::Us;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use win32::platform::glide::{self, HudPart, View};
use win32::platform::setting::Setting;
use win32::platform::{guest_call, mem};

static WIDE: Setting = Setting::new("Widescreen", "WIDE", true);
static HUD_EDGES: Setting = Setting::new("HudEdges", "HUD_EDGES", true);

/// The settings menu's rows.
pub fn options() -> [win32::platform::options::Row; 3] {
    use win32::platform::options::Row;
    [
        Row::on_off(
            "Widescreen",
            "Races as wide as the window",
            || WIDE.get(),
            |on| WIDE.set(on),
        ),
        Row::on_off(
            "HUD at the edges",
            "Widescreen: speed, times and map at the window's edges (off: in the 4:3 middle)",
            || HUD_EDGES.get(),
            |on| HUD_EDGES.set(on),
        ),
        Row::choice(
            "HUD size",
            "Speed, times and map larger, each from its corner",
            || {
                let cur = HUD_SIZES.iter().position(|&v| v == hud_size()).unwrap_or(0);
                (HUD_SIZES.iter().map(|v| format!("{v}%")).collect(), cur)
            },
            |k| set_hud_size(HUD_SIZES[k]),
        ),
    ]
}

/// The camera, the view the race's drawing copies it to and Glide's copy of that.
const CAMERA: Us = Us(0x739f80);
const VIEW: Us = Us(0x73a118);
const GLIDE_VIEW: Us = Us(0x80b9c8);
/// The camera's (and view's) size.
const CAMERA_SIZE: u32 = 0x198;
/// The focal length and the picture's height over its width.
const FOCAL: u32 = 0;
const HEIGHT_OVER_WIDTH: u32 = 0x18;
/// Makes the camera's derived values (eax the camera).
const CAMERA_MAKE: Us = Us(0x41a608);
/// The parts of the camera made from the projection (all but its rotation at +0x1c and its
/// place at +0x40), put back after the 3D.
const MADE: [(u32, u32); 2] = [(0, 0x1c), (0x4c, CAMERA_SIZE)];

/// The renderer: `[[RENDERER] + 0x298]` its function table (1.0: +0x288, each entry 4 earlier
/// than here), Glide's at `GLIDE_TABLE`.
const RENDERER: Us = Us(0x77d95c);
const GLIDE_TABLE: Us = Us(0x505eb0);
/// Glide's 3D scene (the renderer's +0x34, 1.0: +0x30).
pub const SCENE: Us = Us(0x4bc2f8);

/// How long after the last race picture the frame stays wide.
const LINGER: Duration = Duration::from_millis(250);

/// When the last race picture was drawn.
static LAST_RACE: Mutex<Option<Instant>> = Mutex::new(None);

/// The camera's parts as the game made them, while the 3D is drawn with wider ones.
static SAVED: Mutex<Option<Vec<u32>>> = Mutex::new(None);

/// The aspect the next frame is drawn with, for a window of aspect `window`.
pub fn aspect(window: Option<f32>) -> f32 {
    let race = LAST_RACE
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < LINGER);
    match window {
        Some(a) if WIDE.get() && race => a.max(4.0 / 3.0),
        _ => 4.0 / 3.0,
    }
}

/// The frame being drawn is wide.
fn wide_now() -> bool {
    glide::frame_aspect() > 4.0 / 3.0 + 0.01
}

/// The renderer is Glide (the others are not ported).
fn glide_renderer() -> bool {
    let m = mem();
    let r = m.rd32(RENDERER.at());
    let table = if crate::hooks::v10() { 0x288 } else { 0x298 };
    r != 0 && m.rd32(r + table) == GLIDE_TABLE.at()
}

/// The race's drawing (`draw` runs the game's): the camera widened for it, put back after.
pub fn race_draw(c: &mut Cpu, draw: impl FnOnce(&mut Cpu)) {
    if !glide_renderer() {
        return draw(c);
    }
    *LAST_RACE.lock().unwrap() = Some(Instant::now());
    let wide = wide_now();
    if wide {
        widen(c, (4.0 / 3.0) / glide::frame_aspect());
        // the clear covers the whole frame
        glide::set_view(tall());
    }
    draw(c);
    // (the 3D's end put it back already; this is for a drawing that left out the 3D)
    put_back();
    if wide {
        glide::set_view(View::Hud(0.5));
    }
}

/// Glide's 3D scene: over the whole frame; the HUD after it in the 4:3 middle, with the
/// camera's own values.
pub fn scene(c: &mut Cpu) {
    let wide = wide_now() && SAVED.lock().unwrap().is_some();
    if wide {
        glide::set_view(tall());
    }
    crate::scene::picture();
    glide::shadow_pass();
    crate::glenz::scene(c);
    glide::shadow_end();
    if wide {
        put_back();
        glide::set_view(View::Hud(0.5));
    }
}

/// The view the widened 3D is drawn in: the game projects x and y with the focal length, so
/// the smaller one draws everything lower by k as well; the view puts the height back (1 / k
/// = the frame's aspect over 4:3), the frame's width stretches the 512 columns.
fn tall() -> View {
    View::Tall(glide::frame_aspect() / (4.0 / 3.0))
}

/// The camera's field of view wider by 1 / k (its vertical one too, `tall` crops that back).
fn widen(c: &mut Cpu, k: f32) {
    let m = mem();
    let cam = CAMERA.at();
    let mut saved = SAVED.lock().unwrap();
    if saved.is_some() {
        return;
    }
    *saved = Some(
        MADE.iter()
            .flat_map(|&(a, b)| (a..b).step_by(4))
            .map(|o| m.rd32(cam + o))
            .collect(),
    );
    for o in [FOCAL, HEIGHT_OVER_WIDTH] {
        let v = f32::from_bits(m.rd32(cam + o));
        m.wr32(cam + o, (v * k).to_bits());
    }
    let regs = c.r;
    c.r[EAX] = cam;
    guest_call(c, CAMERA_MAKE.at(), &[]);
    c.r = regs;
}

/// The camera's own values back, in the camera and both copies of it.
fn put_back() {
    let Some(old) = SAVED.lock().unwrap().take() else {
        return;
    };
    let m = mem();
    let cam = CAMERA.at();
    for (o, v) in MADE.iter().flat_map(|&(a, b)| (a..b).step_by(4)).zip(old) {
        m.wr32(cam + o, v);
    }
    for copy in [VIEW.at(), GLIDE_VIEW.at()] {
        for o in (0..CAMERA_SIZE).step_by(4) {
            m.wr32(copy + o, m.rd32(cam + o));
        }
    }
}


/// Glide's dashboard entry (the renderer's +0x94, 1.0: +0x90): draws speed, gear, times, lap,
/// place and map (0x422af8).
pub const DASHBOARD: Us = Us(0x4be268);

/// The dashboard: its parts at the frame's edges when it is wide, larger by the HUD size.
pub fn dashboard(c: &mut Cpu) {
    let edges = HUD_EDGES.get() && wide_now();
    hud_part(c, DASHBOARD, HudPart::Corners { edges }, edges);
}

/// Glide's countdown (+0x98, 1.0: +0x94: its picture n at the top middle, 0x422a84) and the
/// lap messages (+0x9c, +0xa0: Lap, Lap Ever, Race Ever and their times; 0x423b80, 0x423930).
pub const MESSAGES: [Us; 3] = [Us(0x4be310), Us(0x4be318), Us(0x4be338)];

pub fn countdown(c: &mut Cpu) {
    hud_part(c, MESSAGES[0], HudPart::Middle, false);
}

pub fn lap_message(c: &mut Cpu) {
    hud_part(c, MESSAGES[1], HudPart::Middle, false);
}

pub fn record_message(c: &mut Cpu) {
    hud_part(c, MESSAGES[2], HudPart::Middle, false);
}

/// Runs the game's `f` as `part` of the HUD, larger by the HUD size (and placed anyway when
/// `placed`).
fn hud_part(c: &mut Cpu, f: Us, part: HudPart, placed: bool) {
    let scale = hud_size() as f32 / 100.0;
    let on = (placed || scale != 1.0) && glide_renderer();
    if on {
        glide::hud_part(Some((part, scale)));
    }
    call_original(c, f.at());
    if on {
        glide::hud_part(None);
    }
}

/// The HUD sizes offered, in percent.
const HUD_SIZES: [u32; 5] = [100, 125, 150, 175, 200];

/// The dashboard's size in percent (registry `HudSize`; 0: not read yet).
static HUD_SIZE: AtomicU32 = AtomicU32::new(0);

fn hud_size() -> u32 {
    let v = HUD_SIZE.load(Ordering::Relaxed);
    if v != 0 {
        return v;
    }
    let v = win32::platform::advapi32::value("", "HudSize")
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
        .filter(|v| HUD_SIZES.contains(v))
        .unwrap_or(150);
    HUD_SIZE.store(v, Ordering::Relaxed);
    v
}

fn set_hud_size(v: u32) {
    HUD_SIZE.store(v, Ordering::Relaxed);
    win32::platform::advapi32::set_value("", "HudSize", 4, &v.to_le_bytes());
}
