//! Game functions replaced by Rust functions. A hook gets the guest's registers (`Cpu`); its
//! arguments are on the guest stack above the return address (`win32::platform::arg(c, k)`).
//! `call_original(c, address)` runs the game's own function (it pops the return address
//! itself); a hook that does not call it must pop the return address (and, for stdcall, the
//! arguments) and set eax itself.
//!
//! Addresses are the reference version's (`Us(0x...)`), `.at()` gives their place in the
//! version that runs. Write what you learn about each function into data/symbols.txt.

#[allow(unused_imports)]
use recomp::rt::call_original;
use recomp::rt::{Cpu, Hook};
#[allow(unused_imports)]
use recomp::ver::Us;

/// Every hook: (address in the version that runs, function).
pub fn all() -> Vec<(u32, Hook)> {
    let table: &[(Us, Hook)] = &[
        (POW10_TABLE, pow10_table),
        (PATH_NEAREST, path_nearest),
        (LIGHTS_VISIBLE, lights_visible),
        (crate::project::PROJECT_POINT, crate::project::project_point),
        (crate::polygons::RENDER_POLYGONS, crate::polygons::render_polygons),
        (crate::frames::RACE_FRAME, crate::frames::race_frame),
        (crate::frames::CLOCK_ADVANCE, crate::frames::clock_advance),
        (crate::frames::RACE_DRAW, crate::frames::race_draw),
        (crate::wide::SCENE, crate::wide::scene),
        (crate::wide::DASHBOARD, crate::wide::dashboard),
        (crate::wide::MESSAGES[0], crate::wide::countdown),
        (crate::wide::MESSAGES[1], crate::wide::lap_message),
        (crate::wide::MESSAGES[2], crate::wide::record_message),
        (crate::pad::CONTROL_VALUE, crate::pad::control_value),
        (crate::pad::FF_START, crate::pad::ff_start),
        (crate::font::FONT_DRAW, crate::font::draw),
        (crate::sprites::DRAW_CLIPPED, crate::sprites::draw_clipped),
        (crate::sprites::DRAW_STEP, crate::sprites::draw_step),
        (crate::sprites::DRAW_LIST, crate::sprites::draw_list),
        (MOUSE_POLL, mouse_poll),
        (crate::graphics::RENDERERS, crate::graphics::renderers),
        (crate::graphics::GLIDE_MODES, crate::graphics::glide_modes),
        (crate::graphics::GLIDE_OPEN, crate::graphics::glide_open),
        (crate::graphics::RENDERER_CHANGED, crate::graphics::renderer_changed),
        (crate::graphics::SPRINTF, crate::graphics::label),
        (crate::detail::CONFIG_LOAD, crate::detail::config_load),
        (crate::controls::JOY_POLL, crate::controls::joy_poll),
        (crate::controls::KEY_NAME, crate::controls::key_name),
        (crate::controls::MENU_STEP, crate::controls::menu_step),
        (crate::controls::FIND_FILES, crate::controls::find_files),
        (crate::race_menu::TEXT, crate::race_menu::text),
        (crate::scene::RACE_FREE, crate::scene::race_free),
        (CAR_SHADOW, car_shadow),
        (CD_ICON, cd_file_found),
        (CD_PICTURE, cd_file_found),
        (CD_ICON_CAR, cd_file_found),
        (CD_PICTURE_SOUND, cd_file_found),
        (NOISE_LOAD, noise_load),
    ];
    let v10 = v10();
    let mut all: Vec<(u32, Hook)> = table
        .iter()
        .filter(|(a, _)| !v10 || V10.contains(a))
        .map(|&(a, h)| (a.at(), h))
        .collect();
    if v10 {
        // the 1.0 version's own (its addresses)
        all.push((crate::sound::DUE, crate::sound::due));
        all.push((crate::force_v10::ADD, crate::force_v10::push_add));
    }
    all
}

/// The version 1.0 (April 1998) and the hooks checked there: its code is earlier, most
/// hooked functions differ (the others wait until they are ported to it).
const V10_NAME: &str = "1.0";
const V10: &[Us] = &[
    crate::font::FONT_DRAW,
    crate::sprites::DRAW_CLIPPED,
    crate::sprites::DRAW_STEP,
    crate::sprites::DRAW_LIST,
    crate::graphics::RENDERERS,
    crate::graphics::GLIDE_MODES,
    crate::graphics::GLIDE_OPEN,
    crate::graphics::RENDERER_CHANGED,
    crate::graphics::SPRINTF,
    crate::detail::CONFIG_LOAD,
    crate::project::PROJECT_POINT,
    crate::polygons::RENDER_POLYGONS,
    crate::frames::RACE_FRAME,
    crate::frames::CLOCK_ADVANCE,
    crate::frames::RACE_DRAW,
    crate::wide::SCENE,
    crate::wide::DASHBOARD,
    crate::wide::MESSAGES[0],
    crate::wide::MESSAGES[1],
    crate::wide::MESSAGES[2],
    LIGHTS_VISIBLE,
    PATH_NEAREST,
    MOUSE_POLL,
    crate::pad::CONTROL_VALUE,
    crate::controls::JOY_POLL,
    crate::controls::KEY_NAME,
    crate::controls::MENU_STEP,
    crate::controls::FIND_FILES,
    crate::race_menu::TEXT,
    crate::scene::RACE_FREE,
    CAR_SHADOW,
    CD_ICON,
    CD_PICTURE,
    CD_ICON_CAR,
    CD_PICTURE_SOUND,
    NOISE_LOAD,
];

/// Is the version that runs the 1.0 one?
pub fn v10() -> bool {
    recomp::ver::name() == V10_NAME
}

/// The mouse's DirectInput poll (movement into [0x51c56c], [0x51c570]), from the cursor's
/// update 0x4c1738: once a frame in the menus.
const MOUSE_POLL: Us = Us(0x434170);

/// The menu's music played again at its end (the game has no such check outside the race);
/// the mouse turned off in the menus (`controls`); the resolution kept the port's (`graphics`).
fn mouse_poll(c: &mut Cpu) {
    recomp::rt::call_original(c, MOUSE_POLL.at());
    crate::controls::mouse_polled();
    crate::graphics::sync(c);
    crate::frames::music_again(c);
}

/// Watcom's runtime (number formatting): `call +x; <table>`, where x is `pop edi; ret`: edi =
/// the table of powers of ten right after the call. The bytes after the call are data, so the
/// function is not lifted; this is what it does. (1.0's runtime has no such call: nothing there.)
const POW10_TABLE: Us = Us(0x4cde6f);

fn pow10_table(c: &mut Cpu) {
    c.r[recomp::rt::EDI] = POW10_TABLE.at() + 5;
    c.r[recomp::rt::ESP] += 4;
}

/// The node of a path (a track's line) nearest a point: eax the path ([+4] its nodes, [+0x18]
/// their number), edx the point, ebx where the last found node is kept. Crashed twice in
/// races with a path whose nodes were 0 or garbage: logged here (diagnosis).
const PATH_NEAREST: Us = Us(0x46fc88);

fn path_nearest(c: &mut Cpu) {
    use recomp::rt::{EAX, EBX};
    let m = win32::platform::mem();
    let p = c.r[EAX];
    let (nodes, count) = (m.rd32(p + 4), m.rd32(p + 0x18));
    if nodes == 0 || count == 0 || count > 100_000 {
        eprintln!(
            "path_nearest: path {p:#x} nodes {nodes:#x} count {count} stride {} last {:#x}              from {:#x}",
            m.rd32(p + 0x1c),
            if c.r[EBX] != 0 { m.rd32(c.r[EBX]) } else { 0 },
            m.rd32(c.r[recomp::rt::ESP]),
        );
    }
    if crate::frames::race_log() {
        let f = crate::frames::FRAME.load(std::sync::atomic::Ordering::Relaxed);
        if f % crate::frames::race_log_every() == 0 {
            let pt = c.r[recomp::rt::EDX];
            let v = |k: u32| f32::from_bits(m.rd32(pt + 4 * k));
            eprintln!("race {f}: path {p:#x} at {:.3} {:.3} {:.3}", v(0), v(1), v(2));
        }
    }
    call_original(c, PATH_NEAREST.at());
}

/// Glide_LightsVisible: for each light of the list (first at `[LIGHTS]`, next at [+0x50]) at
/// screen point ([+0x44], [+0x48], floats, truncated), visible ([+0x40] = 1) if the depth
/// buffer's z-buffer value there is below its z [+0x4c] times `[DEPTH_SCALE]`. The game
/// locks the whole depth buffer for this (grLfbLock AUXBUFFER, read) and reads one value a
/// light: converting the whole screen to Glide's format each picture was ~10% of a race.
/// Here the values are read at the lights' points only, from the same picture-late depth
/// (`glide::depth_at`). A light beside the screen is hidden (the game read memory beside
/// the buffer). Keeps ebx, ecx, edx, esi as the game's; eax 1 (grLfbUnlock's), 0 without
/// lights.
const LIGHTS_VISIBLE: Us = Us(0x4be458);
const LIGHTS: Us = Us(0x52107c);
const DEPTH_SCALE: Us = Us(0x504dd0);

fn lights_visible(c: &mut Cpu) {
    use recomp::rt::{EAX, ESP};
    let m = win32::platform::mem();
    let f = |a: u32| f32::from_bits(m.rd32(a));
    let mut lights = Vec::new();
    let mut l = m.rd32(LIGHTS.at());
    // (a list gone round in a circle stops)
    while l != 0 && lights.len() < 4096 {
        lights.push(l);
        l = m.rd32(l + 0x50);
    }
    let points: Vec<(i64, i64)> = lights
        .iter()
        .map(|&l| (f(l + 0x44).trunc() as i64, f(l + 0x48).trunc() as i64))
        .collect();
    let depth = win32::platform::glide::depth_at(&points);
    let scale = f(DEPTH_SCALE.at()) as f64;
    for (&l, d) in lights.iter().zip(depth) {
        let z = f(l + 0x4c) as f64 * scale;
        let visible = d.is_some_and(|d| (d as f64) < z);
        m.wr32(l + 0x40, visible as u32);
    }
    c.r[EAX] = !lights.is_empty() as u32;
    c.r[ESP] += 4;
}

/// Car_Shadow: the game's own shape under a car (eax the object), put into the polygon lists
/// by Objects_Draw (0x44fa7a) with the option Shadow on. With the port's sun shadows on, each
/// car already casts its shadow: the game's shape is left out, else a car had two. The
/// function saves every register but eax and takes no stack arguments; its caller loads eax
/// again right after the call.
const CAR_SHADOW: Us = Us(0x452784);

fn car_shadow(c: &mut Cpu) {
    if win32::platform::shadow::quality().is_some() {
        c.r[recomp::rt::ESP] += 4;
    } else {
        call_original(c, CAR_SHADOW.at());
    }
}

/// The hidden CD checks. When the league is loaded: is Motor.ico (0x8be bytes), is
/// Menu\Motor.BMP (0xb93a8 bytes) on a CD drive? (names stored inverted; eax: 1 found, all
/// other registers saved). Setup does not copy these files, and without them the game cheats
/// the player and says nothing: 11 points off after a league race in divisions 1 and 2 once
/// the score is over 20 (0x46d444, issue #27), only the first tracks to choose from
/// (0x48a834). Two more copies of the same checks: Motor.ico again when a race loads its world
/// (without it 0x41bf50 takes 3 off a car's value in network races), Menu\Motor.BMP again when
/// a race loads its sounds (without it 0x4b3e2c reads address 0 on purpose at a race's end, by
/// chance from the fifth race of a session on, before the league is saved: issue #29). Always
/// found here, on 1.0 too (0x44feb0, 0x4500c0, 0x47ac40, 0x4833a0: the same checks). The last
/// two copies (0x436060, 0x43a944) are called by nothing.
const CD_ICON: Us = Us(0x469a5c);
const CD_PICTURE: Us = Us(0x469c80);
const CD_ICON_CAR: Us = Us(0x49d3b8);
const CD_PICTURE_SOUND: Us = Us(0x4b34d0);

fn cd_file_found(c: &mut Cpu) {
    c.r[recomp::rt::EAX] = 1;
    c.r[recomp::rt::ESP] += 4;
}

/// Loads Data\noise.tga, and hides the drive's serial number in it at the first start. With
/// another number in it later (a game folder already played in Windows, copied to the port,
/// whose number is always the same) the game clears [0x4f1504] by chance (rand & 7 over 3; the
/// seed is the clock in ms when the window opens), and a race's loading then frees the list
/// +0x98 of one object in eight: a crash (guest memory read at 0x0 in 0x41f151). The flag stays
/// set here; on 1.0 too (0x4821d4, 0x4c44e0).
const NOISE_LOAD: Us = Us(0x4a6e6c);
const SAME_DRIVE: Us = Us(0x4f1504);

fn noise_load(c: &mut Cpu) {
    call_original(c, NOISE_LOAD.at());
    win32::platform::mem().wr32(SAME_DRIVE.at(), 1);
}

// Example: the game's frame wait, where debug commands and savestates can run.
//
// const FRAME_WAIT: Us = Us(0x406a30);
//
// fn frame_wait(c: &mut Cpu) {
//     win32::platform::savestate::frame();
//     win32::platform::cheats::run_pending(c);
//     call_original(c, FRAME_WAIT.at());
// }

#[allow(dead_code)]
fn _example(_c: &mut Cpu) {}

