//! DirectInput 5: the game's joysticks on gamepads through gilrs, and the system keyboard and
//! mouse (many games of the time read the keyboard with GetAsyncKeyState instead; see the
//! section at the end).
//!
//! Always two pads are reported (many games look for pads only at their start and have room
//! for two): the real pads behind them are chosen at every read (`connected`), so pads plugged
//! in later work. Errors make games give a pad up, so every call answers DI_OK. Button order:
//! 0 RT, 1 LT, 2 B, 3 A, 4 X, 5 Y, 6 LB, 7 RB, 8 Back, 9 R3, 10 L3, 11...14 D-pad up, down,
//! left, right; the left stick gives lX/lY; Start is the Escape key. A game's own pad bindings
//! (Future Cop: analog movement, right-stick keys) go in its hooks, built on `current_pad`.
//!
//! gilrs lives on the main thread and is polled at every `window::pump`; the game's threads
//! read the last state. `<PREFIX>_PAD_LOG=1` logs pads and the game's use of them. `pad@...`
//! items in `<PREFIX>_INPUT` drive a scripted pad (pad 0, before the real ones).

use super::{Import, alloc, arg, free, guest_call, log, mem, put_cstr};
use gilrs::ev::filter::{Filter, Jitter, axis_dpad_to_button};
use gilrs::{Axis, Button, Gilrs, GilrsBuilder};
use recomp::rt::Cpu;
use std::cell::RefCell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const DI_OK: u32 = 0;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_INVALIDARG: u32 = 0x8007_0057;
const DIERR_DEVICENOTREG: u32 = 0x8004_0154;

const DIDEVTYPE_JOYSTICK: u32 = 4;
const DIDEVTYPEJOYSTICK_GAMEPAD: u32 = 3;
const DIDC_ATTACHED: u32 = 1;
const DIPROP_RANGE: u32 = 4;
const DIPROP_DEADZONE: u32 = 5;
const DIPH_DEVICE: u32 = 0;
const DIPH_BYOFFSET: u32 = 1;

/// A GUID as its 16 bytes in memory.
const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let (a, b, c) = (d1.to_le_bytes(), d2.to_le_bytes(), d3.to_le_bytes());
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5],
        d4[6], d4[7],
    ]
}

const DI_D4: [u8; 8] = [0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00];
const IID_IUNKNOWN: [u8; 16] = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IDIRECTINPUTA: [u8; 16] = guid(0x8952_1360, 0xaa8a, 0x11cf, DI_D4);
const IID_IDIRECTINPUTDEVICEA: [u8; 16] = guid(0x5944_e680, 0xc92e, 0x11cf, DI_D4);
const IID_IDIRECTINPUTDEVICE2A: [u8; 16] = guid(0x5944_e682, 0xc92e, 0x11cf, DI_D4);
/// Pad n's instance GUID has 0xfc0b0000 + n in its first dword; the product GUID is the base.
const PAD_GUID: u32 = 0xfc0b_0000;

fn pad_guid(n: u32) -> [u8; 16] {
    guid(PAD_GUID + n, 0xd5a0, 0x11cf, DI_D4)
}

fn trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        recomp::config::env("PAD_LOG")
            .ok_or(())
            .is_ok_and(|v| v != "0")
    })
}

/// <PREFIX>_PAD_LOG is on (a game's own pad messages go with ours).
pub fn pad_log_on() -> bool {
    trace()
}

macro_rules! pad_log {
    ($($t:tt)*) => { if trace() { log!("pad: {}", format!($($t)*)) } };
}

/// Stick values inside this are 0 (the game's own dead zone is 25%).
const AXIS_DEAD_ZONE: f32 = 0.25;

// ---- pad state --------------------------------------------------------------------------------

/// One pad as the game sees it: left and right sticks (-1...1, y down), our DirectInput
/// buttons (bit n = button n), Start.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Pad {
    pub stick: [f32; 4],
    /// right and left trigger, 0 (at rest) ... 1 (fully pulled)
    pub triggers: [f32; 2],
    /// the left stick's x is a wheel's steering (`WheelAxis`): linear, no dead zone wanted
    pub wheel: bool,
    /// the device controls (`set_device_controls`), each 0 (at rest) ... 1 (fully moved)
    pub device: [f32; DEVICE_CONTROLS],
    buttons: u32,
    start: bool,
}

impl Pad {
    /// The buttons held: bit n is our button n (`CONTROLS[n]`).
    pub fn buttons(&self) -> u32 {
        self.buttons
    }

    /// Start held.
    pub fn start(&self) -> bool {
        self.start
    }
}

/// A connected pad: its state, the buttons pressed since the game last read it (a short press
/// between two reads still counts: the Controller dialog reads every 250 ms), gilrs' id (None:
/// the scripted pad), its name.
struct Entry {
    pad: Pad,
    pressed: u32,
    id: Option<usize>,
    name: String,
}

/// The connected pads (the scripted one first).
static PADS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
/// Start's new state on the first pad, for the next pump (it becomes the Escape key).
static START: Mutex<Option<bool>> = Mutex::new(None);
/// The scripted pad, once <PREFIX>_INPUT has a `pad@` item.
static SCRIPTED: Mutex<Option<Pad>> = Mutex::new(None);

fn scripted_pad() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| super::window::script_text().contains("pad@"))
}

thread_local! {
    /// gilrs on the main thread; None when it could not start (then no pads)
    /// (never dropped: its thread must not end at exit)
    static GILRS: RefCell<Option<Option<&'static mut Gilrs>>> = const { RefCell::new(None) };
}

const BUTTONS: [Button; 13] = [
    Button::East,
    Button::South,
    Button::West,
    Button::North,
    Button::LeftTrigger,
    Button::RightTrigger,
    Button::Select,
    Button::RightThumb,
    Button::LeftThumb,
    Button::DPadUp,
    Button::DPadDown,
    Button::DPadLeft,
    Button::DPadRight,
];
/// our button numbers for `BUTTONS`
const BUTTON_NUMBERS: [u32; 13] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];

/// Each pad's triggers' rest (pad, left): the lowest value seen, the first read at first. Some
/// pads (a "HID-konformer Gamecontroller") rest at ~0.45, which counted as pressed with a fixed
/// threshold: Future Cop's heavy weapon (LT) fired all the time.
static REST: Mutex<Vec<((usize, bool), f32)>> = Mutex::new(Vec::new());

/// A trigger at `v` is pressed: 30% of its travel beyond its rest.
fn trigger_down(pad: usize, left: bool, v: f32) -> bool {
    trigger_value(pad, left, v) > 0.3
}

/// How far a trigger at `v` is pulled, 0 at its rest ... 1.
fn trigger_value(pad: usize, left: bool, v: f32) -> f32 {
    let mut r = REST.lock().unwrap();
    let rest = match r.iter_mut().find(|e| e.0 == (pad, left)) {
        Some(e) => {
            e.1 = e.1.min(v);
            e.1
        }
        None => {
            r.push(((pad, left), v));
            v
        }
    };
    ((v - rest) / (1.0 - rest).max(0.01)).clamp(0.0, 1.0)
}

/// Our button for a gilrs event of `pad` that presses one.
fn pressed_by(pad: usize, e: &gilrs::EventType) -> Option<u32> {
    match *e {
        gilrs::EventType::ButtonChanged(Button::RightTrigger2, v, _)
            if trigger_down(pad, false, v) =>
        {
            Some(0)
        }
        gilrs::EventType::ButtonChanged(Button::LeftTrigger2, v, _)
            if trigger_down(pad, true, v) =>
        {
            Some(1)
        }
        gilrs::EventType::ButtonPressed(b, _) => BUTTONS
            .iter()
            .position(|&x| x == b)
            .map(|k| BUTTON_NUMBERS[k]),
        _ => None,
    }
}

fn read(g: &gilrs::Gamepad) -> Pad {
    let id: usize = g.id().into();
    let trigger = |b, left| {
        g.button_data(b)
            .map_or(0.0, |d| trigger_value(id, left, d.value()))
    };
    let triggers = [
        trigger(Button::RightTrigger2, false),
        trigger(Button::LeftTrigger2, true),
    ];
    let mut buttons = (triggers[0] > 0.3) as u32 | ((triggers[1] > 0.3) as u32) << 1;
    for (b, n) in BUTTONS.into_iter().zip(BUTTON_NUMBERS) {
        buttons |= (g.is_pressed(b) as u32) << n;
    }
    let mut pad = Pad {
        stick: [
            g.value(Axis::LeftStickX),
            -g.value(Axis::LeftStickY),
            g.value(Axis::RightStickX),
            -g.value(Axis::RightStickY),
        ],
        triggers,
        buttons,
        wheel: false,
        device: [0.0; DEVICE_CONTROLS],
        start: g.is_pressed(Button::Start),
    };
    wheel_into(g, &mut pad);
    for (k, a) in BOUND.lock().unwrap().iter().enumerate() {
        if a.device == g.name()
            && let Some(v) = analog(g, a.code)
        {
            pad.device[k] = a.amount(v).clamp(0.0, 1.0);
        }
    }
    pad
}

/// True the first time `key` is asked (what the log tells once).
fn once(key: String) -> bool {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap();
    !seen.contains(&key) && {
        seen.push(key);
        true
    }
}

/// Into the log once per pad (always: for reports of pads that do not work): its name, how
/// gilrs maps it and what its triggers are (analog buttons, which we read, or axes).
fn describe(id: usize, p: &gilrs::Gamepad) {
    let code = |c: Option<gilrs::ev::Code>| c.map_or("none".to_string(), |c| c.to_string());
    let hex = |v: Option<u16>| v.map_or("?".to_string(), |v| format!("{v:04x}"));
    log!(
        "pad {id}: {} (system: {}, vendor {} product {}, mapping {:?}, rumble {}): RT {}, LT {}, axes LeftZ {}, RightZ {}",
        p.name(),
        p.os_name(),
        hex(p.vendor_id()),
        hex(p.product_id()),
        p.mapping_source(),
        if p.is_ff_supported() { "yes" } else { "no" },
        code(p.button_code(Button::RightTrigger2)),
        code(p.button_code(Button::LeftTrigger2)),
        code(p.axis_code(Axis::LeftZ)),
        code(p.axis_code(Axis::RightZ)),
    );
}

/// Into the log the first time a pad's trigger moves and each input gilrs does not know (a
/// trigger that is no analog button shows here).
fn log_event(id: usize, e: &gilrs::EventType) {
    use gilrs::EventType::{AxisChanged, ButtonChanged};
    match *e {
        ButtonChanged(b @ (Button::RightTrigger2 | Button::LeftTrigger2), v, _)
            if v > 0.1 && once(format!("{id} {b:?}")) =>
        {
            log!("pad {id}: {b:?} moves (analog, {v:.2})")
        }
        AxisChanged(a @ (Axis::LeftZ | Axis::RightZ), v, c) if once(format!("{id} {a:?}")) => {
            log!("pad {id}: axis {a:?} ({c}) moves ({v:.2}): not read")
        }
        AxisChanged(Axis::Unknown, v, c) if once(format!("{id} axis {c}")) => {
            log!("pad {id}: unknown axis {c} moves ({v:.2}): not read")
        }
        ButtonChanged(Button::Unknown, v, c) if once(format!("{id} button {c}")) => {
            log!("pad {id}: unknown button {c} ({v:.2}): not read")
        }
        _ => {}
    }
}

/// gilrs without its dead zone filter (10% on Windows, the driver's on Linux): the stick's raw
/// values, each game's own dead zone on them (issue #14 of Motorhead: a dead zone on a dead zone,
/// too much for hall-effect sticks). The other default filters run in `update`.
fn new_gilrs() -> Option<&'static mut Gilrs> {
    let g = GilrsBuilder::new()
        .with_default_filters(false)
        .set_update_state(false)
        .build()
        .map_err(|e| log!("warn: no gamepads: {e}"))
        .ok()?;
    Some(Box::leak(Box::new(g)))
}

/// Start gilrs on the main thread before the game: pads are found some time after (Windows
/// reports them ~75 ms later), and the game looks for them once, at its start.
pub fn start() {
    GILRS.with(|g| {
        g.borrow_mut().get_or_insert_with(new_gilrs);
    });
}

/// Read the pads (main thread, at every pump). Returns Start's new state when it changed on the
/// first pad (it becomes the Escape key).
pub fn poll() -> Option<bool> {
    update(true);
    START.lock().unwrap().take()
}

/// Read the pads outside the game (the launcher's binding rows): no rumble, no wheel forces.
pub fn poll_outside() {
    update(false);
}

/// Every pad's controls held, by our numbers (Start: 15, the sticks' directions pushed past
/// half: `DIRECTIONS`): what a binding row takes.
pub fn held() -> u32 {
    PADS.lock().unwrap().iter().fold(0, |a, e| {
        let pushed = (0..4).fold(0, |d, k| {
            let v = e.pad.stick[k];
            d | ((v < -0.5) as u32) << (2 * k) | ((v > 0.5) as u32) << (2 * k + 1)
        });
        a | e.pad.buttons | (e.pad.start as u32) << 15 | pushed << DIRECTION
    })
}

/// The first stick direction's number among the controls a binding takes (`held`).
pub const DIRECTION: u32 = 16;
/// The sticks' directions from `DIRECTION` on: each axis of `Pad::stick` below 0, then above
/// (y down).
pub const DIRECTIONS: [&str; 8] = [
    "LS left", "LS right", "LS up", "LS down", "RS left", "RS right", "RS up", "RS down",
];

/// A control's name as a binding shows it (`held`'s numbers).
pub fn control_name(c: u32) -> &'static str {
    match c.checked_sub(DIRECTION) {
        Some(d) => DIRECTIONS.get(d as usize).copied().unwrap_or("?"),
        None => CONTROLS.get(c as usize).copied().unwrap_or("?"),
    }
}

/// Read the pads; `in_game`: also the game's effects onto them (rumble, wheel forces).
fn update(in_game: bool) {
    let scripted = {
        let mut s = SCRIPTED.lock().unwrap();
        if scripted_pad() {
            s.get_or_insert_default();
        }
        *s
    };
    let mut pads = PADS.lock().unwrap();
    let pressed_before = |id| pads.iter().find(|e| e.id == id).map_or(0, |e| e.pressed);
    let mut now: Vec<Entry> = scripted
        .map(|pad| Entry {
            pad,
            pressed: pressed_before(None) | pad.buttons,
            id: None,
            name: "Scripted pad".to_string(),
        })
        .into_iter()
        .collect();
    let mut wheel = None;
    GILRS.with(|g| {
        let mut g = g.borrow_mut();
        let Some(g) = g.get_or_insert_with(new_gilrs) else {
            return;
        };
        let mut pressed: Vec<(usize, u32)> = Vec::new();
        let jitter = Jitter::new();
        while let Some(e) = g.next_event() {
            let Some(e) = Some(e)
                .filter_ev(&axis_dpad_to_button, g)
                .filter_ev(&jitter, g)
                .filter(|e| !e.is_dropped())
            else {
                continue;
            };
            g.update(&e);
            match e.event {
                gilrs::EventType::Connected => pad_log!("connected: {}", g.gamepad(e.id).name()),
                gilrs::EventType::Disconnected => {
                    pad_log!("disconnected: {}", g.gamepad(e.id).name())
                }
                ref ev => {
                    log_event(e.id.into(), ev);
                    if let Some(b) = pressed_by(e.id.into(), ev)
                        .filter(|&b| b > 1 || !has_pedals(g.gamepad(e.id).name()))
                    {
                        pressed.push((e.id.into(), 1 << b));
                    }
                }
            }
        }
        now.extend(g.gamepads().map(|(id, p)| {
            let id: usize = id.into();
            if once(format!("pad {id}")) {
                describe(id, &p);
            }
            let pad = read(&p);
            let new = pressed.iter().filter(|e| e.0 == id).fold(0, |a, e| a | e.1);
            Entry {
                pad,
                pressed: pressed_before(Some(id)) | new | pad.buttons,
                id: Some(id),
                name: p.name().to_string(),
            }
        }));
        // the learned steering wheel, when connected (its forces: `wheel_force`)
        let steering = steering().map(|a| a.device);
        wheel = g
            .gamepads()
            .find(|(_, p)| Some(p.name()) == steering.as_deref())
            .and_then(|(id, p)| Some((usize::from(id), p.vendor_id()?, p.product_id()?)));
    });
    if super::record::on() {
        // the first real pad, with `as_one` all of them (with a press between two reads held
        // for one)
        let real = now.iter().filter(|e| e.id.is_some());
        let real: Vec<&Entry> = if as_one() {
            real.collect()
        } else {
            real.take(1).collect()
        };
        let p = together(real.iter().map(|e| &e.pad));
        let buttons = real
            .iter()
            .fold(p.buttons, |a, e| a | e.pressed & !pressed_before(e.id));
        let mut v = [0.0; CONTROLS.len()];
        for (k, x) in v.iter_mut().enumerate().take(15) {
            *x = (buttons >> k & 1) as f32;
        }
        // the triggers as far as they are pulled (a press between reads: fully)
        for k in 0..2 {
            v[k] = v[k].max(p.triggers[k]);
        }
        v[15] = p.start as u8 as f32;
        v[16..20].copy_from_slice(&[p.stick[0], -p.stick[1], p.stick[2], -p.stick[3]]);
        v[20..].copy_from_slice(&p.device);
        super::record::pad(&v);
    }
    if in_game {
        let motors = rumble(&now);
        super::wheel_force::update(wheel.map(|(id, vendor, product)| {
            let m = motors.iter().find(|m| m.0 == id).map_or([0.0; 2], |m| m.1);
            (vendor, product, m)
        }));
        let (was, start) = (game_pad(&pads, 0).start, game_pad(&now, 0).start);
        if was != start {
            *START.lock().unwrap() = Some(start);
        }
    }
    *pads = now;
}

/// All pads together, as menus read them (`menupad`): buttons held on any pad (our numbers),
/// the left stick of the first pad that has it out of its dead zone (y down).
pub fn menu_state() -> (u32, [f32; 2]) {
    let pads = PADS.lock().unwrap();
    let buttons = pads.iter().fold(0, |a, e| a | e.pad.buttons);
    let stick = pads
        .iter()
        .map(|e| [e.pad.stick[0], e.pad.stick[1]])
        .find(|s| s[0].abs() > AXIS_DEAD_ZONE || s[1].abs() > AXIS_DEAD_ZONE)
        .unwrap_or_default();
    (buttons, stick)
}

/// Forget the presses the game has not read yet (a dialog used them).
pub fn forget_presses() {
    for e in PADS.lock().unwrap().iter_mut() {
        e.pressed = 0;
    }
}

/// The game's `pads_as_one`: every pad is each of the game's pads.
fn as_one() -> bool {
    crate::game::game().pads_as_one()
}

/// The connected pads behind the game's pad n (their index in `pads`). The game always sees two
/// pads (`enum_devices`), so pads plugged in later work: with two connected pad i is pad i, one
/// serves both (as the game shares a single pad), none reads as centred and released. With
/// `as_one` every pad is behind each.
fn connected(pads: &[Entry], n: u32) -> Vec<usize> {
    match pads.len() {
        _ if as_one() => (0..pads.len()).collect(),
        0 => vec![],
        1 => vec![0],
        _ => vec![n.min(1) as usize],
    }
}

/// Pads together: buttons and Start held on any, the triggers and each stick from the pad that
/// has them out furthest (the left one with its `wheel`).
fn together<'a>(pads: impl IntoIterator<Item = &'a Pad>) -> Pad {
    pads.into_iter().fold(Pad::default(), |a, p| {
        let len = |q: &Pad, s: usize| q.stick[s].hypot(q.stick[s + 1]);
        let (l, r) = (
            if len(p, 0) > len(&a, 0) { p } else { &a },
            if len(p, 2) > len(&a, 2) { p } else { &a },
        );
        Pad {
            stick: [l.stick[0], l.stick[1], r.stick[2], r.stick[3]],
            triggers: [
                a.triggers[0].max(p.triggers[0]),
                a.triggers[1].max(p.triggers[1]),
            ],
            wheel: l.wheel,
            device: std::array::from_fn(|k| a.device[k].max(p.device[k])),
            buttons: a.buttons | p.buttons,
            start: a.start || p.start,
        }
    })
}

/// The game's pad n now, from the pads behind it.
fn game_pad(pads: &[Entry], n: u32) -> Pad {
    together(connected(pads, n).into_iter().map(|k| &pads[k].pad))
}

/// Pad n as the game reads it: its buttons held or pressed since the last read.
fn pad(n: u32) -> Pad {
    // fresh on the main thread (the Controller dialog reads from there)
    if GILRS.with(|g| g.borrow().is_some()) {
        update(true);
    }
    let mut pads = PADS.lock().unwrap();
    let mut p = game_pad(&pads, n);
    for k in connected(&pads, n) {
        p.buttons |= std::mem::take(&mut pads[k].pressed);
    }
    p
}

/// The scripted pad's controls (<PREFIX>_INPUT `pad@A*500`, `pad@LX=-1*1000`): our buttons in
/// order (the D-pad's too), then Start, both sticks' axes (y up, as gilrs has it) and the device
/// controls (`Pad::device`, 0...1).
pub const CONTROLS: [&str; 20 + DEVICE_CONTROLS] = [
    "RT", "LT", "B", "A", "X", "Y", "LB", "RB", "Back", "R3", "L3", "Up", "Down", "Left", "Right",
    "Start", "LX", "LY", "RX", "RY", "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9",
    "D10", "D11", "D12", "D13", "D14", "D15",
];

/// Set one control of the scripted pad (`CONTROLS[k]`): held when `v` is not 0, or the axis' value.
pub fn script(k: usize, v: f32) {
    let mut s = SCRIPTED.lock().unwrap();
    let p = s.get_or_insert_default();
    let on = v != 0.0;
    match k {
        0..=14 => {
            // a trigger counts as a button pulled 30% (as a real one)
            let on = if k < 2 { v > 0.3 } else { on };
            p.buttons = p.buttons & !(1 << k) | (on as u32) << k;
            if k < 2 {
                // `pad@RT=0.5*n`: pulled halfway
                p.triggers[k] = v.clamp(0.0, 1.0);
            }
        }
        15 => p.start = on,
        16 => p.stick[0] = v,
        17 => p.stick[1] = -v,
        18 => p.stick[2] = v,
        19 => p.stick[3] = -v,
        _ => p.device[k - 20] = v.clamp(0.0, 1.0),
    }
}

/// Make sure the pads were read once (EnumDevices may come before the first pump).
fn ensure_polled() {
    super::window::pump(std::time::Duration::ZERO);
}

// ---- IDirectInputA ----------------------------------------------------------------------------
// object: vtable, references

fn guid_at(p: u32) -> [u8; 16] {
    mem().slice(p, 16).try_into().unwrap()
}

fn direct_input_create(c: &mut Cpu) -> u32 {
    let (version, out) = (arg(c, 1), arg(c, 2));
    let o = super::com_new(DIRECT_INPUT, 4);
    mem().wr32(o + 4, 1);
    mem().wr32(out, o);
    pad_log!("DirectInputCreateA(version {version:#x})");
    DI_OK
}

fn di_query(c: &mut Cpu) -> u32 {
    let (this, iid, out) = (arg(c, 0), guid_at(arg(c, 1)), arg(c, 2));
    if iid != IID_IUNKNOWN && iid != IID_IDIRECTINPUTA {
        mem().wr32(out, 0);
        return E_NOINTERFACE;
    }
    add_ref(c);
    mem().wr32(out, this);
    DI_OK
}

/// AddRef and Release of both interfaces: the count is at +4.
fn add_ref(c: &mut Cpu) -> u32 {
    let o = arg(c, 0);
    let n = mem().rd32(o + 4) + 1;
    mem().wr32(o + 4, n);
    n
}

fn release(c: &mut Cpu) -> u32 {
    let o = arg(c, 0);
    let n = mem().rd32(o + 4).saturating_sub(1);
    mem().wr32(o + 4, n);
    if n == 0 {
        free(o);
    }
    n
}

fn create_device(c: &mut Cpu) -> u32 {
    let (g, out) = (guid_at(arg(c, 1)), arg(c, 2));
    match g {
        GUID_SYSKEYBOARD => return km_create(KEYBOARD, out),
        GUID_SYSMOUSE => return km_create(MOUSE, out),
        _ => {}
    }
    let n = u32::from_le_bytes(g[..4].try_into().unwrap()).wrapping_sub(PAD_GUID);
    if n >= 2 || g != pad_guid(n) {
        mem().wr32(out, 0);
        return DIERR_DEVICENOTREG;
    }
    let d = super::com_new(DEVICE, DEVICE_SIZE);
    let m = mem();
    m.wr32(d + 4, 1);
    m.wr32(d + 8, n);
    for axis in 0..2 {
        m.wr32(d + RANGE + 8 * axis, 0);
        m.wr32(d + RANGE + 8 * axis + 4, 0xffff);
    }
    m.wr32(out, d);
    pad_log!("CreateDevice: pad {n}");
    DI_OK
}

/// EnumDevices(type, callback, ref, flags): always two pads, DIDEVICEINSTANCEA (DX5). The game
/// looks for pads only at its start; `connected` finds the real one behind each when it reads.
fn enum_devices(c: &mut Cpu) -> u32 {
    let (kind, cb, user) = (arg(c, 1) & 0xff, arg(c, 2), arg(c, 3));
    // the keyboard and the mouse first, as DirectInput lists them
    if !km_enum(c, kind, cb, user) {
        return DI_OK;
    }
    if kind != 0 && kind != DIDEVTYPE_JOYSTICK {
        return DI_OK;
    }
    ensure_polled();
    let names: Vec<String> = {
        let pads = PADS.lock().unwrap();
        (0..2)
            .map(|n| {
                pads.get(n)
                    .map_or_else(|| format!("Gamepad {}", n + 1), |e| e.name.clone())
            })
            .collect()
    };
    let ddi = alloc(0x244);
    let m = mem();
    for (n, name) in names.iter().enumerate() {
        pad_log!("EnumDevices: pad {n}: {name}");
        m.slice(ddi, 0x244).fill(0);
        m.wr32(ddi, 0x244);
        m.slice(ddi + 4, 16).copy_from_slice(&pad_guid(n as u32));
        m.slice(ddi + 0x14, 16).copy_from_slice(&pad_guid(0));
        m.wr32(
            ddi + 0x24,
            DIDEVTYPE_JOYSTICK | DIDEVTYPEJOYSTICK_GAMEPAD << 8,
        );
        put_cstr(ddi + 0x28, name, 260);
        put_cstr(ddi + 0x12c, name, 260);
        if guest_call(c, cb, &[ddi, user]) == 0 {
            break;
        }
    }
    free(ddi);
    DI_OK
}

fn ok(_: &mut Cpu) -> u32 {
    DI_OK
}

fn not_impl(_: &mut Cpu) -> u32 {
    E_NOTIMPL
}

static DIRECT_INPUT: &[Import] = &[
    ("IDirectInputA::QueryInterface", 3, di_query),
    ("IDirectInputA::AddRef", 1, add_ref),
    ("IDirectInputA::Release", 1, release),
    ("IDirectInputA::CreateDevice", 4, create_device),
    ("IDirectInputA::EnumDevices", 5, enum_devices),
    ("IDirectInputA::GetDeviceStatus", 2, ok),
    ("IDirectInputA::RunControlPanel", 3, ok),
    ("IDirectInputA::Initialize", 3, ok),
];

// ---- IDirectInputDevice2A ---------------------------------------------------------------------
// object: vtable, references, pad number, X and Y: range (min, max), dead zone (0...10000)

const RANGE: u32 = 0xc;
const DEAD_ZONE: u32 = 0x1c;
const DEVICE_SIZE: u32 = 0x20;

fn dev_query(c: &mut Cpu) -> u32 {
    let (this, iid, out) = (arg(c, 0), guid_at(arg(c, 1)), arg(c, 2));
    if ![
        IID_IUNKNOWN,
        IID_IDIRECTINPUTDEVICEA,
        IID_IDIRECTINPUTDEVICE2A,
    ]
    .contains(&iid)
    {
        mem().wr32(out, 0);
        return E_NOINTERFACE;
    }
    add_ref(c);
    mem().wr32(out, this);
    DI_OK
}

/// GetCapabilities(DIDEVCAPS): attached, force feedback (the rumble motors, see the section
/// below; a pad without them just stays still), 2 axes, 15 buttons, no POV.
fn get_capabilities(c: &mut Cpu) -> u32 {
    let p = arg(c, 1);
    let m = mem();
    let size = m.rd32(p);
    if size < 24 {
        return E_INVALIDARG;
    }
    m.slice(p + 4, size as usize - 4).fill(0);
    for (k, v) in [
        DIDC_ATTACHED | DIDC_FORCEFEEDBACK,
        DIDEVTYPE_JOYSTICK | DIDEVTYPEJOYSTICK_GAMEPAD << 8,
        2,
        15,
        0,
    ]
    .into_iter()
    .enumerate()
    {
        m.wr32(p + 4 + 4 * k as u32, v);
    }
    DI_OK
}

/// The axes (0 X, 1 Y) a property header (dwObj +8, dwHow +0xc) names.
fn axes_of(h: u32) -> std::ops::Range<u32> {
    match (mem().rd32(h + 0xc), mem().rd32(h + 8)) {
        (DIPH_DEVICE, _) => 0..2,
        (DIPH_BYOFFSET, o @ (0 | 4)) => o / 4..o / 4 + 1,
        _ => 0..0,
    }
}

/// SetProperty(property, header): the range and the dead zone of X and Y; others are accepted.
fn set_property(c: &mut Cpu) -> u32 {
    let (d, prop, h) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let m = mem();
    for axis in axes_of(h) {
        match prop {
            DIPROP_RANGE => {
                m.wr32(d + RANGE + 8 * axis, m.rd32(h + 0x10));
                m.wr32(d + RANGE + 8 * axis + 4, m.rd32(h + 0x14));
            }
            DIPROP_DEADZONE => m.wr32(d + DEAD_ZONE + 4 * axis, m.rd32(h + 0x10)),
            _ => {}
        }
    }
    pad_log!("SetProperty({prop}) of pad {}", m.rd32(d + 8));
    DI_OK
}

fn get_property(c: &mut Cpu) -> u32 {
    let (d, prop, h) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let m = mem();
    let axis = axes_of(h).start.min(1);
    match prop {
        DIPROP_RANGE => {
            m.wr32(h + 0x10, m.rd32(d + RANGE + 8 * axis));
            m.wr32(h + 0x14, m.rd32(d + RANGE + 8 * axis + 4));
        }
        DIPROP_DEADZONE => m.wr32(h + 0x10, m.rd32(d + DEAD_ZONE + 4 * axis)),
        _ => return E_NOTIMPL,
    }
    DI_OK
}

fn acquire(c: &mut Cpu) -> u32 {
    pad_log!("Acquire: pad {}", mem().rd32(arg(c, 0) + 8));
    DI_OK
}

/// An axis value in the device's range: the stick outside its dead zone, else exactly the
/// centre (the game tests the sign).
fn axis_value(d: u32, axis: u32, p: &Pad) -> u32 {
    let m = mem();
    let (lo, hi) = (
        m.rd32(d + RANGE + 8 * axis) as i32 as f32,
        m.rd32(d + RANGE + 8 * axis + 4) as i32 as f32,
    );
    let dz = m.rd32(d + DEAD_ZONE + 4 * axis).min(9999) as f32 / 10000.0;
    let s = p.stick[axis as usize].clamp(-1.0, 1.0);
    let v = if s.abs() > dz {
        s.signum() * (s.abs() - dz) / (1.0 - dz)
    } else {
        0.0
    };
    let centre = (lo + hi) / 2.0;
    if v == 0.0 {
        return centre.floor() as i32 as u32;
    }
    let x = centre + v * (hi - lo) / 2.0;
    // away from the centre, so a small push never reads as the centre
    (if v > 0.0 { x.ceil() } else { x.floor() }).clamp(lo, hi) as i32 as u32
}

/// GetDeviceState(size, DIJOYSTATE): lX, lY, the other axes centred, POVs centred, buttons.
fn get_device_state(c: &mut Cpu) -> u32 {
    let (d, size, out) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let m = mem();
    let n = m.rd32(d + 8);
    let p = pad(n);
    let buttons = crate::game::game().pad_buttons(n, p.buttons);
    let mut s = [0u8; 0x50];
    s[0..4].copy_from_slice(&axis_value(d, 0, &p).to_le_bytes());
    s[4..8].copy_from_slice(&axis_value(d, 1, &p).to_le_bytes());
    s[0x20..0x30].fill(0xff);
    for b in 0..32 {
        s[0x30 + b] = if buttons >> b & 1 != 0 { 0x80 } else { 0 };
    }
    let n = (size as usize).min(s.len());
    m.slice(out, n).copy_from_slice(&s[..n]);
    DI_OK
}

static DEVICE: &[Import] = &[
    ("IDirectInputDevice2A::QueryInterface", 3, dev_query),
    ("IDirectInputDevice2A::AddRef", 1, add_ref),
    ("IDirectInputDevice2A::Release", 1, release),
    ("IDirectInputDevice2A::GetCapabilities", 2, get_capabilities),
    ("IDirectInputDevice2A::EnumObjects", 4, ok),
    ("IDirectInputDevice2A::GetProperty", 3, get_property),
    ("IDirectInputDevice2A::SetProperty", 3, set_property),
    ("IDirectInputDevice2A::Acquire", 1, acquire),
    ("IDirectInputDevice2A::Unacquire", 1, ok),
    ("IDirectInputDevice2A::GetDeviceState", 3, get_device_state),
    ("IDirectInputDevice2A::GetDeviceData", 5, not_impl),
    ("IDirectInputDevice2A::SetDataFormat", 2, ok),
    ("IDirectInputDevice2A::SetEventNotification", 2, ok),
    ("IDirectInputDevice2A::SetCooperativeLevel", 3, ok),
    ("IDirectInputDevice2A::GetObjectInfo", 4, not_impl),
    ("IDirectInputDevice2A::GetDeviceInfo", 2, not_impl),
    ("IDirectInputDevice2A::RunControlPanel", 3, ok),
    ("IDirectInputDevice2A::Initialize", 4, ok),
    ("IDirectInputDevice2A::CreateEffect", 5, create_effect),
    ("IDirectInputDevice2A::EnumEffects", 4, enum_effects),
    ("IDirectInputDevice2A::GetEffectInfo", 3, not_impl),
    ("IDirectInputDevice2A::GetForceFeedbackState", 2, ff_state),
    (
        "IDirectInputDevice2A::SendForceFeedbackCommand",
        2,
        ff_command,
    ),
    ("IDirectInputDevice2A::EnumCreatedEffectObjects", 4, ok),
    ("IDirectInputDevice2A::Escape", 2, not_impl),
    ("IDirectInputDevice2A::Poll", 1, ok),
    ("IDirectInputDevice2A::SendDeviceData", 5, not_impl),
];

// ---- force feedback ---------------------------------------------------------------------------
// The game's effects on the pad's rumble motors: constant forces and ramps (a wheel's push: bumps,
// crashes) on the big motor, periodic ones (a wheel's shaking: the engine, the road) beyond their
// rest on the small one, each as strong as its magnitude times its gain. Conditions (a wheel's
// spring) have no motor. A pad has no direction, so the effects' directions are not used.
// object (IDirectInputEffect): vtable, references, `Effect`; what plays in `PLAYING`.

const DIDC_FORCEFEEDBACK: u32 = 0x100;
const DIEFT_CONSTANTFORCE: u32 = 1;
const DIEFT_RAMPFORCE: u32 = 2;
const DIEFT_PERIODIC: u32 = 3;
const DIEFT_CONDITION: u32 = 4;
const DIEP_DURATION: u32 = 1;
const DIEP_GAIN: u32 = 4;
const DIEP_TYPESPECIFICPARAMS: u32 = 0x100;
const DIEP_START: u32 = 0x2000_0000;
const DIEGES_PLAYING: u32 = 1;
const DISFFC_RESET: u32 = 1;
const DISFFC_STOPALL: u32 = 2;
const DISFFC_PAUSE: u32 = 4;
const DISFFC_CONTINUE: u32 = 8;
const DISFFC_SETACTUATORSON: u32 = 0x10;
const DISFFC_SETACTUATORSOFF: u32 = 0x20;
const DIGFFS_STOPPED: u32 = 2;
const DIGFFS_ACTUATORSON: u32 = 0x10;
const DIGFFS_ACTUATORSOFF: u32 = 0x20;
const DIGFFS_POWERON: u32 = 0x40;
const INFINITE: u32 = 0xffff_ffff;

/// The effects DirectInput knows, in the order of their GUIDs (GUID_ConstantForce + k).
const FX_NAMES: [&str; 11] = [
    "Constant force",
    "Ramp force",
    "Square",
    "Sine",
    "Triangle",
    "Sawtooth up",
    "Sawtooth down",
    "Spring",
    "Damper",
    "Inertia",
    "Friction",
];

fn fx_guid(k: u32) -> [u8; 16] {
    guid(
        0x1354_1c20 + k,
        0x8e33,
        0x11d0,
        [0x9a, 0xd0, 0x00, 0xa0, 0xc9, 0xa0, 0x6e, 0x35],
    )
}

fn fx_type(k: u32) -> u32 {
    match k {
        0 => DIEFT_CONSTANTFORCE,
        1 => DIEFT_RAMPFORCE,
        2..=6 => DIEFT_PERIODIC,
        _ => DIEFT_CONDITION,
    }
}

/// An effect the game made, kept in its object (savestates have it then): its pad, type
/// (DIEFT_*), duration (µs), gain and magnitude (0...1).
struct Effect {
    pad: u32,
    kind: u32,
    duration: u32,
    gain: f32,
    magnitude: f32,
}

/// An effect object's size after its vtable: references, then `Effect`.
const FX_SIZE: u32 = 0x18;

impl Effect {
    fn load(o: u32) -> Effect {
        let m = mem();
        Effect {
            pad: m.rd32(o + 8).min(1),
            kind: m.rd32(o + 0xc),
            duration: m.rd32(o + 0x10),
            gain: f32::from_bits(m.rd32(o + 0x14)),
            magnitude: f32::from_bits(m.rd32(o + 0x18)),
        }
    }

    fn store(&self, o: u32) {
        let m = mem();
        m.wr32(o + 8, self.pad);
        m.wr32(o + 0xc, self.kind);
        m.wr32(o + 0x10, self.duration);
        m.wr32(o + 0x14, self.gain.to_bits());
        m.wr32(o + 0x18, self.magnitude.to_bits());
    }

    /// Its place in `PLAYING`: constant forces and ramps, periodic effects, conditions.
    fn slot(&self) -> usize {
        match self.kind {
            DIEFT_CONSTANTFORCE | DIEFT_RAMPFORCE => 0,
            DIEFT_PERIODIC => 1,
            _ => 2,
        }
    }

    /// The parameters `flags` names from a DIEFFECT (the magnitude: a constant force's
    /// lMagnitude, a ramp's lStart, a periodic effect's dwMagnitude).
    fn set(&mut self, eff: u32, flags: u32) {
        let m = mem();
        if flags & DIEP_DURATION != 0 {
            self.duration = m.rd32(eff + 8);
        }
        if flags & DIEP_GAIN != 0 {
            self.gain = m.rd32(eff + 0x10).min(10000) as f32 / 10000.0;
        }
        let p = m.rd32(eff + 0x30);
        if flags & DIEP_TYPESPECIFICPARAMS != 0
            && self.kind != DIEFT_CONDITION
            && p != 0
            && m.rd32(eff + 0x2c) >= 4
        {
            self.magnitude = (m.rd32(p) as i32).unsigned_abs().min(10000) as f32 / 10000.0;
        }
    }
}

/// What plays on a game pad (one effect of each kind: the game makes no more): how strong, and
/// when it ends (None: never).
#[derive(Clone, Copy)]
struct Play {
    level: f32,
    ends: Option<Option<Instant>>,
}

impl Play {
    fn playing(&self, now: Instant) -> bool {
        self.ends.is_some_and(|e| e.is_none_or(|t| now < t))
    }
}

const STOPPED: Play = Play {
    level: 0.0,
    ends: None,
};

/// Each game pad's effects by `Effect::slot`.
static PLAYING: Mutex<[[Play; 3]; 2]> = Mutex::new([[STOPPED; 3]; 2]);
/// Each game pad's motors switched off (DISFFC_SETACTUATORSOFF, DISFFC_PAUSE).
static MOTORS_OFF: Mutex<[bool; 2]> = Mutex::new([false; 2]);

/// The rumble on (a game's setting: off, the game's effects move no motor).
static RUMBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// How much of the periodic effect's steady part rumbles (a game's setting), as f32 bits:
/// 1 all of it, 0 only its rises (`road`).
static ROAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// How much of the periodic effect's steady part rumbles, 0...1 (at once).
pub fn set_road_rumble(share: f32) {
    ROAD.store(share.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// How fast the periodic effect's steady part follows it (seconds).
const ROAD_FOLLOW: f32 = 0.5;
/// A rise over the steady part felt as a bump (beyond it all): less is the speed's slow change
/// (Motorhead sets its road effect every 0.16 s: flat out a step 0.013, now and then a dip to
/// its rest for one step and back, 0.18).
const ROAD_BUMP: f32 = 0.15;

/// Each game pad's periodic effect's steady part and when it was last brought on.
static ROAD_STEADY: Mutex<[(f32, Option<Instant>); 2]> = Mutex::new([(0.0, None); 2]);

/// The periodic effect's rumble at `level` (a wheel's shaking, in a race game the road's, often
/// all the time while driving): `ROAD`'s share of it, and a bump (a rise beyond `ROAD_BUMP`
/// over the steady part, `ROAD_FOLLOW`) beyond that all.
fn road(n: usize, level: f32, now: Instant) -> f32 {
    let share = f32::from_bits(ROAD.load(std::sync::atomic::Ordering::Relaxed));
    let mut steady = ROAD_STEADY.lock().unwrap();
    let (b, t) = &mut steady[n];
    let dt = t.map_or(0.0, |t| (now - t).as_secs_f32());
    *t = Some(now);
    let felt = (share * level).max(level - *b - ROAD_BUMP).max(0.0);
    *b += (level - *b) * (1.0 - (-dt / ROAD_FOLLOW).exp());
    felt
}

/// Switch the rumble on or off (at once, also while effects play).
pub fn set_rumble(on: bool) {
    RUMBLE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// EnumEffects(callback, ref, type): DIEFFECTINFOA for each effect of the type asked for.
fn enum_effects(c: &mut Cpu) -> u32 {
    let (cb, user, kind) = (arg(c, 1), arg(c, 2), arg(c, 3) & 0xff);
    let info = alloc(0x124);
    let m = mem();
    for (k, name) in (0..).zip(FX_NAMES) {
        if kind != 0 && kind != fx_type(k) {
            continue;
        }
        m.slice(info, 0x124).fill(0);
        m.wr32(info, 0x124);
        m.slice(info + 4, 16).copy_from_slice(&fx_guid(k));
        m.wr32(info + 0x14, fx_type(k));
        put_cstr(info + 0x20, name, 260);
        if guest_call(c, cb, &[info, user]) == 0 {
            break;
        }
    }
    free(info);
    DI_OK
}

/// CreateEffect(guid, DIEFFECT, out, outer).
fn create_effect(c: &mut Cpu) -> u32 {
    let (d, g, eff, out) = (arg(c, 0), guid_at(arg(c, 1)), arg(c, 2), arg(c, 3));
    let m = mem();
    let Some(k) = (0..FX_NAMES.len() as u32).find(|&k| fx_guid(k) == g) else {
        m.wr32(out, 0);
        return E_NOTIMPL;
    };
    let o = super::com_new(EFFECT, FX_SIZE);
    m.wr32(o + 4, 1);
    let mut e = Effect {
        pad: m.rd32(d + 8).min(1),
        kind: fx_type(k),
        duration: INFINITE,
        gain: 1.0,
        magnitude: 0.0,
    };
    if eff != 0 {
        e.set(eff, DIEP_DURATION | DIEP_GAIN | DIEP_TYPESPECIFICPARAMS);
    }
    e.store(o);
    pad_log!("CreateEffect: {} on pad {}", FX_NAMES[k as usize], e.pad);
    m.wr32(out, o);
    DI_OK
}

/// GetForceFeedbackState(out): powered, motors on or off, none playing.
fn ff_state(c: &mut Cpu) -> u32 {
    let (d, out) = (arg(c, 0), arg(c, 1));
    let n = mem().rd32(d + 8).min(1) as usize;
    let now = Instant::now();
    let playing = PLAYING.lock().unwrap()[n].iter().any(|p| p.playing(now));
    let off = MOTORS_OFF.lock().unwrap()[n];
    let state = DIGFFS_POWERON
        | if off {
            DIGFFS_ACTUATORSOFF
        } else {
            DIGFFS_ACTUATORSON
        }
        | if playing { 0 } else { DIGFFS_STOPPED };
    mem().wr32(out, state);
    DI_OK
}

/// SendForceFeedbackCommand(command): reset and stop all stop the pad's effects (they stay
/// made: the game makes its own again after a reset), pause and motors off silence them.
fn ff_command(c: &mut Cpu) -> u32 {
    let (d, cmd) = (arg(c, 0), arg(c, 1));
    let n = mem().rd32(d + 8).min(1) as usize;
    if cmd & (DISFFC_RESET | DISFFC_STOPALL) != 0 {
        PLAYING.lock().unwrap()[n] = [STOPPED; 3];
    }
    let mut off = MOTORS_OFF.lock().unwrap();
    if cmd & (DISFFC_PAUSE | DISFFC_SETACTUATORSOFF) != 0 {
        off[n] = true;
    }
    if cmd & (DISFFC_CONTINUE | DISFFC_SETACTUATORSON) != 0 {
        off[n] = false;
    }
    pad_log!("SendForceFeedbackCommand({cmd:#x}) to pad {n}");
    DI_OK
}

/// GetEffectGuid(out).
fn fx_guid_of(c: &mut Cpu) -> u32 {
    let (o, out) = (arg(c, 0), arg(c, 1));
    let kind = Effect::load(o).kind;
    let k = (0..).find(|&k| fx_type(k) == kind).unwrap_or(0);
    mem().slice(out, 16).copy_from_slice(&fx_guid(k));
    DI_OK
}

/// The lowest strength seen of each game pad's periodic effect: its rest. Games shake a wheel a
/// little all the time (Motorhead: 10%, standing too); a pad rumbles for what goes beyond.
static PERIODIC_REST: Mutex<[f32; 2]> = Mutex::new([1.0; 2]);

/// How strong effect `e` rumbles, 0...1.
fn level(e: &Effect) -> f32 {
    let v = e.magnitude * e.gain;
    if e.slot() != 1 {
        return v;
    }
    let mut rest = PERIODIC_REST.lock().unwrap();
    let rest = &mut rest[e.pad as usize];
    *rest = rest.min(v);
    ((v - *rest) / (1.0 - *rest).max(0.01)).max(0.0)
}

/// Start effect `o` for `iterations` times its duration.
fn fx_play(o: u32, iterations: u32) {
    play(&Effect::load(o), iterations);
}

/// Start effect `e` for `iterations` times its duration.
fn play(e: &Effect, iterations: u32) {
    let ends = match (e.duration, iterations) {
        (INFINITE, _) | (_, INFINITE) => None,
        (d, n) => Some(Instant::now() + Duration::from_micros(d as u64 * n.max(1) as u64)),
    };
    PLAYING.lock().unwrap()[e.pad as usize][e.slot()] = Play {
        level: level(e),
        ends: Some(ends),
    };
}

/// An effect the port works out itself, for a version of a game without force feedback: as if
/// the game had made a constant force (`periodic` false) or a periodic effect on its pad `pad`
/// (0 or 1), played on the pad's motors as the game's own effects are.
#[derive(Clone, Copy)]
pub struct PortEffect {
    pub pad: u32,
    pub periodic: bool,
}

impl PortEffect {
    fn effect(&self, magnitude: f32, duration: Option<Duration>) -> Effect {
        Effect {
            pad: self.pad.min(1),
            kind: if self.periodic {
                DIEFT_PERIODIC
            } else {
                DIEFT_CONSTANTFORCE
            },
            duration: duration.map_or(INFINITE, |d| d.as_micros().min(INFINITE as u128 - 1) as u32),
            gain: 1.0,
            magnitude: magnitude.clamp(0.0, 1.0),
        }
    }

    /// Whether it plays (GetEffectStatus).
    pub fn playing(&self) -> bool {
        let e = self.effect(0.0, None);
        PLAYING.lock().unwrap()[e.pad as usize][e.slot()].playing(Instant::now())
    }

    /// Start it at `magnitude` (0...1) for `duration` (None: until stopped).
    pub fn start(&self, magnitude: f32, duration: Option<Duration>) {
        play(&self.effect(magnitude, duration), 1);
    }

    /// Its strength (0...1) from now on, whether it plays or not (SetParameters without
    /// DIEP_START).
    pub fn set(&self, magnitude: f32) {
        let e = self.effect(magnitude, None);
        PLAYING.lock().unwrap()[e.pad as usize][e.slot()].level = level(&e);
    }

    /// Stop it.
    pub fn stop(&self) {
        let e = self.effect(0.0, None);
        PLAYING.lock().unwrap()[e.pad as usize][e.slot()].ends = None;
    }
}

/// SetParameters(DIEFFECT, flags): DIEP_START (re)starts it.
fn fx_set(c: &mut Cpu) -> u32 {
    let (o, eff, flags) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let mut e = Effect::load(o);
    e.set(eff, flags);
    e.store(o);
    if flags & DIEP_START != 0 {
        fx_play(o, 1);
    } else {
        PLAYING.lock().unwrap()[e.pad as usize][e.slot()].level = level(&e);
    }
    DI_OK
}

/// Start(iterations, flags).
fn fx_start(c: &mut Cpu) -> u32 {
    fx_play(arg(c, 0), arg(c, 1));
    DI_OK
}

fn fx_stop(c: &mut Cpu) -> u32 {
    let e = Effect::load(arg(c, 0));
    PLAYING.lock().unwrap()[e.pad as usize][e.slot()].ends = None;
    DI_OK
}

/// GetEffectStatus(out): playing or not.
fn fx_status(c: &mut Cpu) -> u32 {
    let (o, out) = (arg(c, 0), arg(c, 1));
    let e = Effect::load(o);
    let playing = PLAYING.lock().unwrap()[e.pad as usize][e.slot()].playing(Instant::now());
    mem().wr32(out, if playing { DIEGES_PLAYING } else { 0 });
    DI_OK
}

static EFFECT: &[Import] = &[
    ("IDirectInputEffect::QueryInterface", 3, not_impl),
    ("IDirectInputEffect::AddRef", 1, add_ref),
    ("IDirectInputEffect::Release", 1, release),
    ("IDirectInputEffect::Initialize", 4, ok),
    ("IDirectInputEffect::GetEffectGuid", 2, fx_guid_of),
    ("IDirectInputEffect::GetParameters", 3, not_impl),
    ("IDirectInputEffect::SetParameters", 3, fx_set),
    ("IDirectInputEffect::Start", 3, fx_start),
    ("IDirectInputEffect::Stop", 1, fx_stop),
    ("IDirectInputEffect::GetEffectStatus", 2, fx_status),
    ("IDirectInputEffect::Download", 1, ok),
    ("IDirectInputEffect::Unload", 1, ok),
    ("IDirectInputEffect::Escape", 2, not_impl),
];

/// A real pad's two motors: gilrs effects that always play, as strong as their gain.
struct Motors {
    id: usize,
    fx: Option<[gilrs::ff::Effect; 2]>,
    gain: [f32; 2],
}

thread_local! {
    static MOTORS: RefCell<Vec<Motors>> = const { RefCell::new(Vec::new()) };
}

fn new_motors(g: &mut Gilrs, id: gilrs::GamepadId) -> Option<[gilrs::ff::Effect; 2]> {
    use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder};
    let mut motor = |kind| {
        EffectBuilder::new()
            .add_effect(BaseEffect {
                kind,
                ..Default::default()
            })
            .gamepads(&[id])
            .gain(0.0)
            .finish(g)
            .and_then(|e| e.play().map(|_| e))
            .map_err(|e| log!("warn: pad {}: no rumble: {e}", usize::from(id)))
            .ok()
    };
    // the big motor first, then the small one: on an Xbox One pad (Windows) gilrs' "weak" turns
    // the big motor and "strong" the small one (felt)
    Some([
        motor(BaseEffectType::Weak {
            magnitude: u16::MAX,
        })?,
        motor(BaseEffectType::Strong {
            magnitude: u16::MAX,
        })?,
    ])
}

/// The game's effects onto the real pads behind its pads (main thread, at every read); what
/// each real pad's motors do (big, small: 0...1, by gilrs' id; a wheel shakes as much).
fn rumble(pads: &[Entry]) -> Vec<(usize, [f32; 2])> {
    let now = Instant::now();
    let mut want: Vec<(usize, [f32; 2])> = Vec::new();
    {
        let playing = *PLAYING.lock().unwrap();
        let mut off = *MOTORS_OFF.lock().unwrap();
        if !RUMBLE.load(std::sync::atomic::Ordering::Relaxed) {
            off = [true; 2];
        }
        for n in 0..2 {
            let level = |p: &Play| {
                if !off[n] && p.playing(now) {
                    p.level
                } else {
                    0.0
                }
            };
            let m = [level(&playing[n][0]), road(n, level(&playing[n][1]), now)];
            // every real pad behind the game's pad n
            for id in connected(pads, n as u32)
                .into_iter()
                .filter_map(|k| pads[k].id)
            {
                match want.iter_mut().find(|w| w.0 == id) {
                    Some(w) => w.1 = [w.1[0].max(m[0]), w.1[1].max(m[1])],
                    None => want.push((id, m)),
                }
            }
        }
    }
    GILRS.with(|g| {
        let mut g = g.borrow_mut();
        let Some(Some(g)) = g.as_mut() else {
            return;
        };
        MOTORS.with(|motors| {
            let mut motors = motors.borrow_mut();
            // a pad's motors are made the first time it should rumble
            for &(id, gain) in &want {
                if gain == [0.0; 2] || motors.iter().any(|m| m.id == id) {
                    continue;
                }
                let Some(gid) = g.gamepads().map(|(i, _)| i).find(|&i| usize::from(i) == id) else {
                    continue;
                };
                let supported = g.gamepad(gid).is_ff_supported();
                pad_log!(
                    "pad {id}: rumble {}",
                    if supported { "on" } else { "not supported" }
                );
                let fx = supported.then(|| new_motors(g, gid)).flatten();
                motors.push(Motors {
                    id,
                    fx,
                    gain: [0.0; 2],
                });
            }
            for m in motors.iter_mut() {
                let gain = want.iter().find(|w| w.0 == m.id).map_or([0.0; 2], |w| w.1);
                for i in 0..2 {
                    let changed = (gain[i] - m.gain[i]).abs() > 0.01;
                    if changed || (gain[i] == 0.0) != (m.gain[i] == 0.0) {
                        m.gain[i] = gain[i];
                        if let Some(fx) = &m.fx {
                            let _ = fx[i].set_gain(gain[i]);
                        }
                    }
                }
            }
        });
    });
    want
}

/// The game's pad n as it is now.
pub fn current_pad(n: u32) -> Pad {
    let pads = PADS.lock().unwrap();
    game_pad(&pads, n)
}

/// Player p's own pad for the gamepad bindings (`gamepad.rs`): pad p only (with one pad,
/// player 2 has none).
pub fn player_pad(p: u32) -> Option<Pad> {
    PADS.lock().unwrap().get(p as usize).map(|e| e.pad)
}

pub const IMPORTS: &[Import] = &[("DirectInputCreateA", 4, direct_input_create)];

// ---- wheels and other devices' controls ---------------------------------------------------------

/// One control of a device, learned on the settings menu by moving it (`learn_start`,
/// `learned`, `learned_binding`): the device (gilrs' name of it), gilrs' code (an axis, a
/// button, a trigger as an analog button), its value at rest and fully moved, gilrs' name of the
/// code, whether it is analog (an axis or a trigger: a pedal). A wheel's pedals rest at one end
/// of their axis (often the top: +1, going to -1 pressed), which a pad's trigger does not:
/// learned, any way round works.
#[derive(Clone, PartialEq, Debug)]
pub struct WheelAxis {
    pub device: String,
    pub code: u32,
    pub rest: f32,
    pub full: f32,
    pub what: String,
    pub analog: bool,
}

impl WheelAxis {
    /// How far it is moved at `v`: 0 at rest, 1 fully (beyond rest the other way: below 0).
    fn amount(&self, v: f32) -> f32 {
        (v - self.rest) / (self.full - self.rest)
    }

    /// As the settings menu shows it.
    pub fn name(&self) -> String {
        format!("{} {}", self.device, self.what)
    }

    /// The steering's registry value: code, rest, full, then the device's name.
    fn to_bytes(&self) -> Vec<u8> {
        [
            self.code.to_le_bytes(),
            self.rest.to_le_bytes(),
            self.full.to_le_bytes(),
        ]
        .concat()
        .into_iter()
        .chain(self.device.bytes())
        .collect()
    }

    fn from_bytes(d: &[u8]) -> Option<WheelAxis> {
        let word = |k: usize| Some(<[u8; 4]>::try_from(d.get(4 * k..4 * k + 4)?).ok()?);
        let a = WheelAxis {
            code: u32::from_le_bytes(word(0)?),
            rest: f32::from_le_bytes(word(1)?),
            full: f32::from_le_bytes(word(2)?),
            device: String::from_utf8(d.get(12..)?.to_vec()).ok()?,
            what: String::new(),
            analog: true,
        };
        (a.full != a.rest).then_some(a)
    }
}

/// Device controls as one registry value (REG_BINARY), each: code, rest, full (4 bytes each),
/// analog (1), then the device's name and gilrs' name of the code (each a 2-byte length first).
pub fn controls_to_bytes(controls: &[WheelAxis]) -> Vec<u8> {
    let mut d = Vec::new();
    for a in controls {
        d.extend(a.code.to_le_bytes());
        d.extend(a.rest.to_le_bytes());
        d.extend(a.full.to_le_bytes());
        d.push(a.analog as u8);
        for s in [&a.device, &a.what] {
            d.extend((s.len() as u16).to_le_bytes());
            d.extend(s.bytes());
        }
    }
    d
}

/// `controls_to_bytes` read back (what cannot be read is left out).
pub fn controls_from_bytes(mut d: &[u8]) -> Vec<WheelAxis> {
    fn take<'a>(d: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, b) = d.split_at_checked(n)?;
        *d = b;
        Some(a)
    }
    fn word(d: &mut &[u8]) -> Option<[u8; 4]> {
        take(d, 4)?.try_into().ok()
    }
    fn text(d: &mut &[u8]) -> Option<String> {
        let n = u16::from_le_bytes(take(d, 2)?.try_into().ok()?);
        String::from_utf8(take(d, n as usize)?.to_vec()).ok()
    }
    let mut out = Vec::new();
    while !d.is_empty() {
        let one = (|| {
            Some(WheelAxis {
                code: u32::from_le_bytes(word(&mut d)?),
                rest: f32::from_le_bytes(word(&mut d)?),
                full: f32::from_le_bytes(word(&mut d)?),
                analog: take(&mut d, 1)?[0] != 0,
                device: text(&mut d)?,
                what: text(&mut d)?,
            })
        })();
        match one {
            Some(a) if a.full != a.rest => out.push(a),
            Some(_) => {}
            None => break,
        }
    }
    out
}

/// The wheel's steering (`full` turned right): its registry value (`WheelAxis::to_bytes`).
const STEERING_VALUE: &str = "WheelSteering";
/// Where earlier versions kept the gas and brake pedals (now device controls of the game's
/// bindings: `old_pedals`).
const OLD_PEDALS: [&str; 2] = ["WheelGas", "WheelBrake"];

/// The steering (None at first: not read from the registry yet).
static STEERING_AXIS: Mutex<Option<Option<WheelAxis>>> = Mutex::new(None);

/// The wheel's steering.
pub fn steering() -> Option<WheelAxis> {
    STEERING_AXIS
        .lock()
        .unwrap()
        .get_or_insert_with(|| {
            super::advapi32::value("", STEERING_VALUE).and_then(|(_, d)| WheelAxis::from_bytes(&d))
        })
        .clone()
}

/// Set the steering (None: none) and save it.
pub fn set_steering(a: Option<WheelAxis>) {
    let d = a.as_ref().map_or(Vec::new(), WheelAxis::to_bytes);
    super::advapi32::set_value("", STEERING_VALUE, 3, &d);
    *STEERING_AXIS.lock().unwrap() = Some(a);
}

/// The gas and brake pedals earlier versions learned, once (their registry values cleared).
pub fn old_pedals() -> [Option<WheelAxis>; 2] {
    OLD_PEDALS.map(|v| {
        let a = super::advapi32::value("", v).and_then(|(_, d)| WheelAxis::from_bytes(&d))?;
        super::advapi32::set_value("", v, 3, &[]);
        Some(a)
    })
}

/// How many device controls the game's bindings can have (`Pad::device`).
pub const DEVICE_CONTROLS: usize = 16;

/// The device controls the game's bindings have, in `Pad::device`'s order.
static BOUND: Mutex<Vec<WheelAxis>> = Mutex::new(Vec::new());

/// The device controls the game's bindings have (at most `DEVICE_CONTROLS`).
pub fn set_device_controls(controls: Vec<WheelAxis>) {
    *BOUND.lock().unwrap() = controls.into_iter().take(DEVICE_CONTROLS).collect();
}

/// The device has a pedal bound (an analog device control): its triggers as gilrs maps them
/// are not read (a wheel's other pedal, the clutch, is often one of them).
fn has_pedals(device: &str) -> bool {
    BOUND
        .lock()
        .unwrap()
        .iter()
        .any(|a| a.analog && a.device == device)
}

/// The device is a wheel: its steering learned, or a pedal bound. All its controls are taken
/// as device controls when bound (gilrs' mapping of a wheel is no pad's).
fn is_wheel(device: &str) -> bool {
    steering().is_some_and(|a| a.device == device) || has_pedals(device)
}

/// A pad's analog value of `code`: an axis, else a button (an analog trigger, 0...1).
fn analog(g: &gilrs::Gamepad, code: u32) -> Option<f32> {
    let s = g.state();
    s.axes()
        .find(|(c, _)| c.into_u32() == code)
        .map(|(_, d)| d.value())
        .or_else(|| {
            s.buttons()
                .find(|(c, _)| c.into_u32() == code)
                .map(|(_, d)| d.value())
        })
}

/// A wheel's steering into its pad (the left stick's x); a wheel has no sticks else (its pedals
/// often come as one). With a pedal bound its triggers as gilrs maps them are not read.
fn wheel_into(g: &gilrs::Gamepad, pad: &mut Pad) {
    let steer = steering().filter(|a| a.device == g.name());
    let pedals = has_pedals(g.name());
    if steer.is_none() && !pedals {
        return;
    }
    if let Some(a) = steer
        && let Some(v) = analog(g, a.code)
    {
        // an axis grows to the right (HID's way), whichever way it was moved when learned
        // (moved left, a learned `full` turned it round)
        pad.stick[0] = ((v - a.rest) / (a.full - a.rest).abs()).clamp(-1.0, 1.0);
        pad.wheel = true;
    }
    pad.stick[1..].fill(0.0);
    if pedals {
        pad.triggers = [0.0; 2];
        pad.buttons &= !3;
    }
}

/// What a control is, for learning.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Axis,
    /// a trigger as an analog button
    Trigger,
    Button,
}

/// One control as seen when learning: device, code, sort, gilrs knows it (a pad's own), gilrs'
/// name of it, its value.
#[derive(Clone)]
struct Seen {
    device: String,
    code: u32,
    sort: Sort,
    known: bool,
    what: String,
    v: f32,
}

/// Every pad's controls now, for learning.
fn controls_now() -> Vec<Seen> {
    GILRS.with(|g| {
        let g = g.borrow();
        let Some(Some(g)) = g.as_ref() else {
            return Vec::new();
        };
        let mut v = Vec::new();
        for (_, p) in g.gamepads() {
            let s = p.state();
            let triggers = [Button::RightTrigger2, Button::LeftTrigger2].map(|b| p.button_code(b));
            let seen = |c: gilrs::ev::Code, sort, value| Seen {
                device: p.name().to_string(),
                code: c.into_u32(),
                sort,
                known: p.axis_or_btn_name(c).is_some(),
                what: c.to_string(),
                v: value,
            };
            for (c, d) in s.axes() {
                v.push(seen(c, Sort::Axis, d.value()));
            }
            for (c, d) in s.buttons() {
                let sort = if triggers.contains(&Some(c)) {
                    Sort::Trigger
                } else {
                    Sort::Button
                };
                v.push(seen(c, sort, d.value()));
            }
        }
        v
    })
}

/// The controls when learning began (a control seen later: its first value; a button's: 0, its
/// lowest since), None: not learning.
static LEARN: Mutex<Option<Vec<Seen>>> = Mutex::new(None);

/// Begin learning a control (main thread).
pub fn learn_start() {
    *LEARN.lock().unwrap() = Some(controls_now());
}

/// Stop learning.
pub fn learn_stop() {
    *LEARN.lock().unwrap() = None;
}

/// While learning (main thread): the first control `wanted` moved past half its travel since it
/// began, which ends the learning. Its rest is where it was, fully moved the end of its range it
/// moves to (axes -1...1, triggers and buttons 0...1); a button counts when pressed.
fn learn(wanted: impl Fn(&Seen) -> bool) -> Option<WheelAxis> {
    let now = controls_now();
    let mut learn = LEARN.lock().unwrap();
    let start = learn.as_mut()?;
    for c in now {
        let k = start
            .iter()
            .position(|s| s.device == c.device && s.code == c.code)
            .unwrap_or_else(|| {
                // seen for the first time: an axis at its first value, a button at rest
                let first = if c.sort == Sort::Button { 0.0 } else { c.v };
                start.push(Seen {
                    v: first,
                    ..c.clone()
                });
                start.len() - 1
            });
        let s = &mut start[k];
        if c.sort == Sort::Button {
            // held when learning began (the press that began it): counts when pressed again
            s.v = s.v.min(c.v);
        }
        let rest = s.v;
        let moved = c.v - rest;
        let counts = match c.sort {
            Sort::Axis => moved.abs() >= 0.6,
            Sort::Trigger => moved.abs() >= 0.5,
            Sort::Button => moved >= 0.5,
        };
        if !counts || !wanted(&c) {
            continue;
        }
        let full = match (moved > 0.0, c.sort) {
            (true, _) => 1.0,
            (false, Sort::Axis) => -1.0,
            (false, _) => 0.0,
        };
        *learn = None;
        return Some(WheelAxis {
            device: c.device,
            code: c.code,
            rest,
            full,
            what: c.what,
            analog: c.sort != Sort::Button,
        });
    }
    None
}

/// While learning the wheel's steering: an axis or trigger of any pad (a pad's other buttons are
/// no wheel's, and its A starts the learning).
pub fn learned() -> Option<WheelAxis> {
    learn(|c| c.sort != Sort::Button)
}

/// While a binding waits: a wheel's control (`is_wheel`: any of them), or one gilrs does not know
/// on any pad (a wheel's clutch, a button box's buttons). A pad's own controls go to the binding
/// by our numbers instead (`held`).
pub fn learned_binding() -> Option<WheelAxis> {
    learn(|c| !c.known || is_wheel(&c.device))
}

// ---- the system keyboard and mouse ---------------------------------------------------------------
//
// From nuclear_rust_strike. Keys and buttons come from `user32::poll` (`key`, `button`, `wheel`),
// mouse motion from the window system's raw motion (`motion`): DirectInput's mouse is relative.
// Both are read as a state (GetDeviceState: 256 key bytes; DIMOUSESTATE) or as buffered events
// (GetDeviceData: DIDEVICEOBJECTDATA, after SetProperty(DIPROP_BUFFERSIZE)). Their devices have
// their own vtable (`KM_DEVICE`); `<PREFIX>_PAD_LOG=1` logs them too.

const DIPROP_BUFFERSIZE: u32 = 1;
const DIDEVTYPE_MOUSE: u32 = 2;
const DIDEVTYPE_KEYBOARD: u32 = 3;
const GUID_SYSMOUSE: [u8; 16] = guid(0x6f1d_2b60, 0xd5a0, 0x11cf, DI_D4);
const GUID_SYSKEYBOARD: [u8; 16] = guid(0x6f1d_2b61, 0xd5a0, 0x11cf, DI_D4);

/// Device kinds: index into `KM`'s queues.
const KEYBOARD: usize = 0;
const MOUSE: usize = 1;
const KM_NAMES: [&str; 2] = ["keyboard", "mouse"];

struct KmState {
    /// DIK codes: 0x80 while down
    keys: [u8; 256],
    /// mouse motion not yet read by GetDeviceState, wheel, buttons
    dx: i32,
    dy: i32,
    dz: i32,
    buttons: [u8; 4],
    /// buffered events per device object (its kind, then (offset, data, time)): each has its
    /// own buffer, as in DirectInput (Recoil reads the keyboard through two: one waits for a
    /// key to skip a video, one feeds the game; a shared buffer gave the key to either)
    events: std::collections::BTreeMap<u32, (usize, std::collections::VecDeque<(u32, u32, u32)>)>,
    sequence: u32,
}

static KM: Mutex<KmState> = Mutex::new(KmState {
    keys: [0; 256],
    dx: 0,
    dy: 0,
    dz: 0,
    buttons: [0; 4],
    events: std::collections::BTreeMap::new(),
    sequence: 0,
});

/// Room in each device's buffer (more events than that are dropped, oldest first).
const BUFFER: usize = 256;

fn km_push(s: &mut KmState, kind: usize, ofs: u32, data: u32) {
    let time = super::kernel32::ms_since_start();
    for (_, q) in s.events.values_mut().filter(|(k, _)| *k == kind) {
        if q.len() >= BUFFER {
            q.pop_front();
        }
        q.push_back((ofs, data, time));
    }
}

/// The DirectInput key code (DIK) of a Windows virtual key and its scan code: the scan code,
/// with 0x80 for the keys of the extended set (arrows, the block above them, keypad /).
pub fn dik(vk: u8, scan: u8) -> u8 {
    match vk {
        0x21..=0x28 | 0x2d | 0x2e | 0x6f => scan | 0x80,
        _ => scan,
    }
}

/// A DirectInput key code's name, for menus ("Up", "F1", "A", "Numpad 4"...).
pub fn dik_name(dik: u8) -> String {
    const ROW1: &[u8] = b"1234567890";
    const QWERTY: [&[u8]; 3] = [b"QWERTYUIOP", b"ASDFGHJKL", b"ZXCVBNM"];
    let named = match dik {
        0x01 => "Esc",
        0x0c => "Minus",
        0x0d => "Equals",
        0x0e => "Backspace",
        0x0f => "Tab",
        0x1a => "[",
        0x1b => "]",
        0x1c => "Enter",
        0x1d => "Ctrl",
        0x27 => ";",
        0x28 => "'",
        0x29 => "`",
        0x2a => "Shift",
        0x2b => "\\",
        0x33 => "Comma",
        0x34 => "Period",
        0x35 => "/",
        0x36 => "Right Shift",
        0x37 => "Numpad *",
        0x38 => "Alt",
        0x39 => "Space",
        0x3a => "Caps Lock",
        0x45 => "Num Lock",
        0x46 => "Scroll Lock",
        0x4a => "Numpad -",
        0x4e => "Numpad +",
        0x53 => "Numpad .",
        0x9c => "Numpad Enter",
        0x9d => "Right Ctrl",
        0xb5 => "Numpad /",
        0xb8 => "Right Alt",
        0xc7 => "Home",
        0xc8 => "Up",
        0xc9 => "Page Up",
        0xcb => "Left",
        0xcd => "Right",
        0xcf => "End",
        0xd0 => "Down",
        0xd1 => "Page Down",
        0xd2 => "Insert",
        0xd3 => "Delete",
        _ => "",
    };
    if !named.is_empty() {
        return named.into();
    }
    let ch = |s: &[u8], i: u8| (s[i as usize] as char).to_string();
    match dik {
        0x02..=0x0b => ch(ROW1, dik - 0x02),
        0x10..=0x19 => ch(QWERTY[0], dik - 0x10),
        0x1e..=0x26 => ch(QWERTY[1], dik - 0x1e),
        0x2c..=0x32 => ch(QWERTY[2], dik - 0x2c),
        0x3b..=0x44 => format!("F{}", dik - 0x3a),
        0x57 | 0x58 => format!("F{}", dik - 0x4c),
        // the keypad's digits: 7 8 9 / 4 5 6 / 1 2 3 / 0
        0x47..=0x49 => format!("Numpad {}", dik - 0x40),
        0x4b..=0x4d => format!("Numpad {}", dik - 0x47),
        0x4f..=0x51 => format!("Numpad {}", dik - 0x4e),
        0x52 => "Numpad 0".into(),
        _ => format!("Key {dik:#04x}"),
    }
}

/// A key went down or up (from `user32::poll`).
pub fn key(dik: u8, down: bool) {
    let mut s = KM.lock().unwrap();
    let v = if down { 0x80 } else { 0 };
    if s.keys[dik as usize] != v || down {
        s.keys[dik as usize] = v;
        km_push(&mut s, KEYBOARD, dik as u32, v as u32);
    }
}

/// Let every key go (the window lost the focus).
pub fn release_keys() {
    let mut s = KM.lock().unwrap();
    for k in 0..256 {
        if s.keys[k] != 0 {
            s.keys[k] = 0;
            km_push(&mut s, KEYBOARD, k as u32, 0);
        }
    }
}

/// A mouse button (0 left, 1 right, 2 middle, 3 X1) went down or up.
pub fn button(b: u8, down: bool) {
    let mut s = KM.lock().unwrap();
    let Some(k) = s.buttons.get_mut(b as usize) else {
        return;
    };
    *k = if down { 0x80 } else { 0 };
    km_push(&mut s, MOUSE, 12 + b as u32, if down { 0x80 } else { 0 });
}

/// Raw mouse motion in counts (any thread).
pub fn motion(dx: i32, dy: i32) {
    let mut s = KM.lock().unwrap();
    s.dx += dx;
    s.dy += dy;
    if dx != 0 {
        km_push(&mut s, MOUSE, 0, dx as u32);
    }
    if dy != 0 {
        km_push(&mut s, MOUSE, 4, dy as u32);
    }
}

/// The mouse wheel, in lines.
pub fn wheel(lines: i32) {
    let mut s = KM.lock().unwrap();
    s.dz += lines * 120;
    km_push(&mut s, MOUSE, 8, (lines * 120) as u32);
}

// keyboard/mouse device object: vtable, references, kind (KEYBOARD/MOUSE), buffered (0/1)
const KM_KIND: u32 = 8;
const KM_BUFFERED: u32 = 0xc;
const KM_SIZE: u32 = 0x10;

fn km_create(kind: usize, out: u32) -> u32 {
    let d = super::com_new(KM_DEVICE, KM_SIZE);
    let m = mem();
    m.wr32(d + 4, 1);
    m.wr32(d + KM_KIND, kind as u32);
    m.wr32(d + KM_BUFFERED, 0);
    KM.lock()
        .unwrap()
        .events
        .insert(d, (kind, std::collections::VecDeque::new()));
    m.wr32(out, d);
    pad_log!("CreateDevice: {}", KM_NAMES[kind]);
    DI_OK
}

/// EnumDevices for the keyboard and the mouse (DIDEVICEINSTANCEA of DirectX 5); false: the
/// callback stopped.
fn km_enum(c: &mut Cpu, kind: u32, cb: u32, user: u32) -> bool {
    let ddi = alloc(0x244);
    let m = mem();
    let mut go_on = true;
    for (g, t, name) in [
        (GUID_SYSKEYBOARD, DIDEVTYPE_KEYBOARD, "Keyboard"),
        (GUID_SYSMOUSE, DIDEVTYPE_MOUSE, "Mouse"),
    ] {
        if kind != 0 && kind != t {
            continue;
        }
        m.slice(ddi, 0x244).fill(0);
        m.wr32(ddi, 0x244);
        m.slice(ddi + 4, 16).copy_from_slice(&g);
        m.slice(ddi + 0x14, 16).copy_from_slice(&g);
        m.wr32(ddi + 0x24, t);
        put_cstr(ddi + 0x28, name, 260);
        put_cstr(ddi + 0x12c, name, 260);
        if guest_call(c, cb, &[ddi, user]) == 0 {
            go_on = false;
            break;
        }
    }
    free(ddi);
    go_on
}

fn km_kind(d: u32) -> usize {
    mem().rd32(d + KM_KIND) as usize
}

/// GetCapabilities(DIDEVCAPS): attached; the keyboard's 256 keys, the mouse's 3 axes and 4
/// buttons.
fn km_capabilities(c: &mut Cpu) -> u32 {
    let (d, p) = (arg(c, 0), arg(c, 1));
    let m = mem();
    let size = m.rd32(p).max(24);
    m.slice(p + 4, size as usize - 4).fill(0);
    let caps = if km_kind(d) == KEYBOARD {
        [DIDC_ATTACHED, DIDEVTYPE_KEYBOARD, 0, 256, 0]
    } else {
        [DIDC_ATTACHED, DIDEVTYPE_MOUSE, 3, 4, 0]
    };
    for (k, v) in caps.into_iter().enumerate() {
        m.wr32(p + 4 + 4 * k as u32, v);
    }
    DI_OK
}

/// SetProperty: DIPROP_BUFFERSIZE turns buffered data on; others are accepted.
fn km_set_property(c: &mut Cpu) -> u32 {
    let (d, prop, h) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let v = mem().rd32(h + 0x10);
    pad_log!("SetProperty({prop}, {v}) of the {}", KM_NAMES[km_kind(d)]);
    if prop == DIPROP_BUFFERSIZE {
        mem().wr32(d + KM_BUFFERED, (v != 0) as u32);
    }
    DI_OK
}

fn km_get_property(c: &mut Cpu) -> u32 {
    let (prop, h) = (arg(c, 1), arg(c, 2));
    match prop {
        DIPROP_BUFFERSIZE => mem().wr32(h + 0x10, BUFFER as u32),
        _ => return E_NOTIMPL,
    }
    DI_OK
}

fn km_acquire(c: &mut Cpu) -> u32 {
    let d = arg(c, 0);
    let kind = km_kind(d);
    let mut s = KM.lock().unwrap();
    // what happened before belongs to no one (this device's buffer only)
    if let Some((_, q)) = s.events.get_mut(&d) {
        q.clear();
    }
    if kind == MOUSE {
        (s.dx, s.dy, s.dz) = (0, 0, 0);
    }
    DI_OK
}

/// GetDeviceState: the keyboard's 256 key bytes, or DIMOUSESTATE (motion since the last read,
/// 4 buttons).
fn km_device_state(c: &mut Cpu) -> u32 {
    // a game may wait for a key without reading messages (Recoil's briefing: Sleep and
    // GetDeviceData)
    super::user32::poll_input();
    let (d, size, out) = (arg(c, 0), arg(c, 1) as usize, arg(c, 2));
    let m = mem();
    let mut s = KM.lock().unwrap();
    if km_kind(d) == KEYBOARD {
        let n = size.min(256);
        m.slice(out, n).copy_from_slice(&s.keys[..n]);
    } else {
        let mut st = [0u8; 16];
        st[0..4].copy_from_slice(&s.dx.to_le_bytes());
        st[4..8].copy_from_slice(&s.dy.to_le_bytes());
        st[8..12].copy_from_slice(&s.dz.to_le_bytes());
        st[12..16].copy_from_slice(&s.buttons);
        (s.dx, s.dy, s.dz) = (0, 0, 0);
        let n = size.min(16);
        m.slice(out, n).copy_from_slice(&st[..n]);
    }
    DI_OK
}

/// GetDeviceData(object size, DIDEVICEOBJECTDATA[], in/out count, flags): buffered events
/// (offset, data, time, sequence); no array: only removes them (DIGDD_PEEK = 1 keeps them).
fn km_device_data(c: &mut Cpu) -> u32 {
    // a game may wait for a key without reading messages (Recoil's briefing: Sleep and
    // GetDeviceData)
    super::user32::poll_input();
    let (d, size, out, count_p, flags) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let m = mem();
    let want = m.rd32(count_p) as usize;
    let mut s = KM.lock().unwrap();
    let KmState {
        events, sequence, ..
    } = &mut *s;
    let Some((_, q)) = events.get_mut(&d) else {
        m.wr32(count_p, 0);
        return DI_OK;
    };
    let n = want.min(q.len());
    for k in 0..n {
        let (ofs, data, time) = q[k];
        *sequence += 1;
        if out != 0 {
            let p = out + k as u32 * size.max(16);
            for (j, v) in [ofs, data, time, *sequence].into_iter().enumerate() {
                m.wr32(p + 4 * j as u32, v);
            }
        }
    }
    if flags & 1 == 0 {
        q.drain(..n);
    }
    m.wr32(count_p, n as u32);
    DI_OK
}

static KM_DEVICE: &[Import] = &[
    ("IDirectInputDevice2A::QueryInterface", 3, dev_query),
    ("IDirectInputDevice2A::AddRef", 1, add_ref),
    ("IDirectInputDevice2A::Release", 1, release),
    ("IDirectInputDevice2A::GetCapabilities", 2, km_capabilities),
    ("IDirectInputDevice2A::EnumObjects", 4, ok),
    ("IDirectInputDevice2A::GetProperty", 3, km_get_property),
    ("IDirectInputDevice2A::SetProperty", 3, km_set_property),
    ("IDirectInputDevice2A::Acquire", 1, km_acquire),
    ("IDirectInputDevice2A::Unacquire", 1, ok),
    ("IDirectInputDevice2A::GetDeviceState", 3, km_device_state),
    ("IDirectInputDevice2A::GetDeviceData", 5, km_device_data),
    ("IDirectInputDevice2A::SetDataFormat", 2, ok),
    ("IDirectInputDevice2A::SetEventNotification", 2, ok),
    ("IDirectInputDevice2A::SetCooperativeLevel", 3, ok),
    ("IDirectInputDevice2A::GetObjectInfo", 4, not_impl),
    ("IDirectInputDevice2A::GetDeviceInfo", 2, not_impl),
    ("IDirectInputDevice2A::RunControlPanel", 3, ok),
    ("IDirectInputDevice2A::Initialize", 4, ok),
    ("IDirectInputDevice2A::CreateEffect", 5, not_impl),
    ("IDirectInputDevice2A::EnumEffects", 4, ok),
    ("IDirectInputDevice2A::GetEffectInfo", 3, not_impl),
    ("IDirectInputDevice2A::GetForceFeedbackState", 2, not_impl),
    (
        "IDirectInputDevice2A::SendForceFeedbackCommand",
        2,
        not_impl,
    ),
    ("IDirectInputDevice2A::EnumCreatedEffectObjects", 4, ok),
    ("IDirectInputDevice2A::Escape", 2, not_impl),
    ("IDirectInputDevice2A::Poll", 1, ok),
    ("IDirectInputDevice2A::SendDeviceData", 5, not_impl),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A wheel's pedal resting at the top of its axis (+1, pressed -1), saved and read back.
    #[test]
    fn wheel_pedal_any_way_round() {
        let a = WheelAxis {
            device: "G29 Driving Force Racing Wheel".into(),
            code: 0x1_0002,
            rest: 1.0,
            full: -1.0,
            what: String::new(),
            analog: true,
        };
        assert_eq!(a.amount(1.0), 0.0);
        assert_eq!(a.amount(0.0), 0.5);
        assert_eq!(a.amount(-1.0), 1.0);
        assert_eq!(WheelAxis::from_bytes(&a.to_bytes()), Some(a));
        assert_eq!(WheelAxis::from_bytes(&[]), None);
    }

    /// A binding's device controls (a pedal, a button) saved as one value and read back; what is
    /// cut off is left out.
    #[test]
    fn device_controls_saved() {
        let pedal = WheelAxis {
            device: "Logitech G29".into(),
            code: 0x1_0003,
            rest: 1.0,
            full: -1.0,
            what: "Axis(3)".into(),
            analog: true,
        };
        let button = WheelAxis {
            device: "Logitech G29".into(),
            code: 0x2_0017,
            rest: 0.0,
            full: 1.0,
            what: "Button(23)".into(),
            analog: false,
        };
        let both = vec![pedal.clone(), button];
        let d = controls_to_bytes(&both);
        assert_eq!(controls_from_bytes(&d), both);
        assert_eq!(controls_from_bytes(&d[..d.len() - 1]), vec![pedal]);
        assert!(controls_from_bytes(&[]).is_empty());
    }

    /// The road's rumble: the share of it, its slow changes and short dips no more, a bump all.
    #[test]
    fn road_steady_and_rises() {
        set_road_rumble(0.25);
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // pad 1 (pad 0 for nothing else in the tests)
        road(1, 0.0, at(0));
        // speeding up: a step every 0.16 s, felt as the share
        for k in 1..=14 {
            let level = 0.013 * k as f32;
            for f in 0..10 {
                let v = road(1, level, at(160 * k + 16 * f));
                assert!(v <= 0.25 * level + 0.001, "{k} {v}");
            }
        }
        // a dip to the rest for one step and back: no burst
        for f in 0..10 {
            road(1, 0.0, at(3000 + 16 * f));
        }
        assert!(road(1, 0.18, at(3160)) <= 0.046);
        // a bump: felt
        for f in 0..100 {
            road(1, 0.18, at(3200 + 16 * f));
        }
        assert!(road(1, 0.7, at(5000)) > 0.35);
        set_road_rumble(1.0);
    }
}
