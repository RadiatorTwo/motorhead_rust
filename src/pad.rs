//! The gamepad as a modern racing game has it, whatever control layout is chosen in the game.
//!
//! The game asks for each of its tasks (steer, accelerate...) through `CONTROL_VALUE`
//! (0x43bd60: eax the task's control code from the layout, edx where its strength goes, 0..1,
//! or 0; ebx 1: only a new press counts; returns whether it is active). The layout's codes for
//! the race's tasks are in `TASKS` (0x73ad18, one dword each, in the order of the .clo files).
//! A joystick axis gives a strength between 0 and 1 (steering and gas are analog), a key 1.
//!
//! - In a race the pad's controls answer for the tasks besides the layout's own, as bound on
//!   the settings menu's Gamepad page (`BINDS`, saved in the registry): buttons and the
//!   sticks' directions (squared: the user found them twitchy linear). By default the left
//!   stick and the D-pad steer, RT accelerates, LT brakes (both analog), RB/LB change gear,
//!   A handbrake, B horn, Y rear view, X the next camera, Start the game's menu. The next camera: in-car, out-car, the
//!   cinematic one, again in-car (the layout's three camera tasks, `next_camera`).
//! - Any binding also takes devices' controls (`DEVICES`, learned by moving them: a wheel's
//!   pedals and buttons, controls gilrs does not know), analog as they are moved (issue #21: the
//!   clutch pedal as hand brake). Only the wheel's steering is its own row.
//! - In a race the layout's pad codes (joystick, the pad's extra buttons) get no answer: the
//!   pad does only what its bindings say.
//! - In the menus the game takes the pad's first button (ours: RT) to confirm: there A is
//!   reported as the first button and B as the second, the triggers as nothing; not in the
//!   control options' assignment (the game's `MENU_PAD` 0 there), which sees the buttons as
//!   the race does. The rest of the menus' pad: `controls.rs`.

use recomp::rt::{Cpu, EAX, EBX, EDX, call_original};
use recomp::ver::Us;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use win32::platform::options::{Bound, Row};
use win32::platform::setting::Setting;
use win32::platform::{advapi32, dinput, mem, wheel_force};

/// The game's question for one task (see the module's head).
pub const CONTROL_VALUE: Us = Us(0x43bd60);
/// 1: the joystick works the menus (its first button Enter); 0 in the control options'
/// assignment.
const MENU_PAD: Us = Us(0x737e74);
/// The control codes of the tasks, in the layout's order.
const TASKS: Us = Us(0x73ad18);

/// The race's force feedback starts (eax 1: the effects are made); from the race's start with
/// `FORCE_FEEDBACK`, which the race's frames check too.
pub const FF_START: Us = Us(0x435164);
/// The layout's "ForceFeedback On" (only Joystick.clo has it).
const FORCE_FEEDBACK: Us = Us(0x73ad14);

/// Force feedback whatever the layout (the pad's rumble, `dinput`; off by the Gamepad page's
/// `FORCE_FEEDBACK_ON`).
pub fn ff_start(c: &mut Cpu) {
    rumble_settings();
    mem().wr32(FORCE_FEEDBACK.at(), 1);
    c.r[EAX] = 1;
    call_original(c, FF_START.at());
}

/// The Gamepad page's force feedback switch (REG_DWORD `ForceFeedback`).
static FORCE_FEEDBACK_ON: Setting = Setting::new("ForceFeedback", "FORCE_FEEDBACK", true);

/// The Gamepad page's road rumble (REG_DWORD `RoadRumble`, an index in `ROAD_RUMBLE`; the
/// game shakes the small motor with the speed all the time): how much of it is felt beyond
/// its rises (kerbs, grass, a spinning start: always all).
const ROAD_RUMBLE: [(&str, f32); 4] = [
    ("Off", 0.0),
    ("Light", 0.25),
    ("Medium", 0.5),
    ("Full", 1.0),
];
const ROAD_RUMBLE_DEFAULT: usize = 1;

fn road_rumble() -> usize {
    advapi32::value("", "RoadRumble")
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?) as usize))
        .filter(|&k| k < ROAD_RUMBLE.len())
        .unwrap_or(ROAD_RUMBLE_DEFAULT)
}

/// The rumble's settings into the pad (`dinput`).
pub fn rumble_settings() {
    dinput::set_rumble(FORCE_FEEDBACK_ON.get());
    dinput::set_road_rumble(ROAD_RUMBLE[road_rumble()].1);
}

/// Our pad controls (`dinput::CONTROLS`; Start after the buttons, as the settings menu binds it).
const RT: u32 = 0;
const LT: u32 = 1;
const B: u32 = 2;
const A: u32 = 3;
const X: u32 = 4;
const Y: u32 = 5;
const LB: u32 = 6;
const RB: u32 = 7;
const DPAD_LEFT: u32 = 13;
const DPAD_RIGHT: u32 = 14;
const START: u32 = 15;
/// The left stick pushed left and right (`dinput::DIRECTIONS`).
const LS_LEFT: u32 = dinput::DIRECTION;
const LS_RIGHT: u32 = dinput::DIRECTION + 1;
/// Every control a binding can have: the buttons, Start, the sticks' directions.
const CONTROLS: u32 = dinput::DIRECTION + dinput::DIRECTIONS.len() as u32;

/// The tasks (their index in `TASKS`).
const TURN_LEFT: u32 = 0;
const TURN_RIGHT: u32 = 1;
const ACCELERATE: u32 = 2;
const BRAKE: u32 = 3;
const GEAR_UP: u32 = 4;
const GEAR_DOWN: u32 = 5;
const HORN: u32 = 6;
const HAND_BRAKE: u32 = 7;
const REAR_VIEW: u32 = 8;
const GAME_MENU: u32 = 9;
const IN_CAR: u32 = 12;
const OUT_CAR: u32 = 13;
const CINEMATIC: u32 = 14;
/// The tasks looked at.
const COUNT: u32 = 24;

/// The Gamepad page's dead zones of the sticks' directions, in percent, one of `DEAD_ZONES`:
/// inside it nothing, beyond it 0..1. Zero for hall-effect sticks (issue #14). Steering has its
/// own (issue #23: a wheel's steering through gilrs wants ~1%, its pedals as a stick ~3%).
const DEAD_ZONES: [u32; 9] = [0, 1, 2, 3, 5, 8, 12, 16, 20];
const DEAD_ZONE_DEFAULT: u32 = 12;
/// The dead zone of every binding but steering (REG_DWORD `PadDeadZone`; `u32::MAX`: not read
/// from the registry yet).
static DEAD_ZONE: AtomicU32 = AtomicU32::new(u32::MAX);
/// The dead zone of Steer left and Steer right (REG_DWORD `PadSteerDeadZone`; none: the other's,
/// as before both were one).
static STEER_DEAD_ZONE: AtomicU32 = AtomicU32::new(u32::MAX);

/// A dead zone from the registry value `name`, read once (none there: `default()`).
fn dead_zone(zone: &AtomicU32, name: &str, default: impl FnOnce() -> u32) -> u32 {
    let v = zone.load(Ordering::Relaxed);
    if v != u32::MAX {
        return v;
    }
    let v = advapi32::value("", name)
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
        .filter(|v| DEAD_ZONES.contains(v))
        .unwrap_or_else(default);
    zone.store(v, Ordering::Relaxed);
    v
}

fn other_dead_zone() -> u32 {
    dead_zone(&DEAD_ZONE, "PadDeadZone", || DEAD_ZONE_DEFAULT)
}

fn steer_dead_zone() -> u32 {
    dead_zone(&STEER_DEAD_ZONE, "PadSteerDeadZone", other_dead_zone)
}

/// The Gamepad page's wheel turn (REG_DWORD `WheelTurn`, in percent, one of `WHEEL_TURNS`): how
/// much of the wheel's lock steers fully (a G29 turns 900 degrees: 40% is 360).
const WHEEL_TURNS: [u32; 6] = [100, 60, 50, 40, 30, 20];
const WHEEL_TURN_DEFAULT: u32 = 40;
static WHEEL_TURN: AtomicU32 = AtomicU32::new(u32::MAX);

fn wheel_turn() -> u32 {
    let v = WHEEL_TURN.load(Ordering::Relaxed);
    if v != u32::MAX {
        return v;
    }
    let v = advapi32::value("", "WheelTurn")
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
        .filter(|v| WHEEL_TURNS.contains(v))
        .unwrap_or(WHEEL_TURN_DEFAULT);
    WHEEL_TURN.store(v, Ordering::Relaxed);
    v
}

/// The camera views the race keeps (1: the view is on; in-car: none of them).
const OUT_CAR_ON: Us = Us(0x739f30);
const CINEMATIC_ON: Us = Us(0x739f34);

/// What a pad binding does: a task of the game's, or the next camera (`next_camera`).
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Task(u32),
    NextCamera,
}

/// One binding of the settings menu's Gamepad page: its row's name, the registry value, what
/// it does and its controls by default (bit n: our control n).
struct Bind {
    name: &'static str,
    value: &'static str,
    does: Does,
    default: u32,
}

const fn bind(name: &'static str, value: &'static str, does: Does, default: u32) -> Bind {
    Bind {
        name,
        value,
        does,
        default,
    }
}

const BINDS: [Bind; 11] = [
    bind(
        "Steer left",
        "PadSteerLeft",
        Does::Task(TURN_LEFT),
        1 << DPAD_LEFT | 1 << LS_LEFT,
    ),
    bind(
        "Steer right",
        "PadSteerRight",
        Does::Task(TURN_RIGHT),
        1 << DPAD_RIGHT | 1 << LS_RIGHT,
    ),
    bind(
        "Accelerate",
        "PadAccelerate",
        Does::Task(ACCELERATE),
        1 << RT,
    ),
    bind("Brake", "PadBrake", Does::Task(BRAKE), 1 << LT),
    bind("Gear up", "PadGearUp", Does::Task(GEAR_UP), 1 << RB),
    bind("Gear down", "PadGearDown", Does::Task(GEAR_DOWN), 1 << LB),
    bind("Hand brake", "PadHandBrake", Does::Task(HAND_BRAKE), 1 << A),
    bind("Horn", "PadHorn", Does::Task(HORN), 1 << B),
    bind("Rear view", "PadRearView", Does::Task(REAR_VIEW), 1 << Y),
    bind("Next camera", "PadNextCamera", Does::NextCamera, 1 << X),
    bind(
        "Game menu",
        "PadGameMenu",
        Does::Task(GAME_MENU),
        1 << START,
    ),
];

/// Each binding's controls (`u32::MAX`: not read from the registry yet).
static BOUND: [AtomicU32; BINDS.len()] = [const { AtomicU32::new(u32::MAX) }; BINDS.len()];

/// Binding k's controls.
fn bound(k: usize) -> u32 {
    let v = BOUND[k].load(Ordering::Relaxed);
    if v != u32::MAX {
        return v;
    }
    let v = advapi32::value("", BINDS[k].value)
        .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?)))
        .unwrap_or(BINDS[k].default);
    BOUND[k].store(v, Ordering::Relaxed);
    v
}

fn set_bound(k: usize, v: u32) {
    BOUND[k].store(v, Ordering::Relaxed);
    advapi32::set_value("", BINDS[k].value, 4, &v.to_le_bytes());
}

/// Each binding's device controls (a wheel's pedals and buttons, controls gilrs does not know;
/// REG_BINARY `<value>Devices`, `dinput::controls_to_bytes`). None: not read yet.
static DEVICES: Mutex<Option<Vec<Vec<dinput::WheelAxis>>>> = Mutex::new(None);

/// The bindings' device controls, read once: the pedals earlier versions learned (Wheel gas,
/// Wheel brake) become Accelerate's and Brake's.
fn with_devices<T>(f: impl FnOnce(&mut Vec<Vec<dinput::WheelAxis>>) -> T) -> T {
    let mut d = DEVICES.lock().unwrap();
    let d = d.get_or_insert_with(|| {
        let mut d: Vec<_> = BINDS
            .iter()
            .map(|b| {
                advapi32::value("", &format!("{}Devices", b.value))
                    .map_or(Vec::new(), |(_, d)| dinput::controls_from_bytes(&d))
            })
            .collect();
        for (task, old) in [ACCELERATE, BRAKE].into_iter().zip(dinput::old_pedals()) {
            if let (Some(a), Some(k)) = (old, BINDS.iter().position(|b| b.does == Does::Task(task)))
            {
                d[k].push(a);
                save_devices(k, &d[k]);
            }
        }
        dinput::set_device_controls(d.concat());
        d
    });
    f(d)
}

fn save_devices(k: usize, v: &[dinput::WheelAxis]) {
    let name = format!("{}Devices", BINDS[k].value);
    advapi32::set_value("", &name, 3, &dinput::controls_to_bytes(v));
}

/// Binding k's device controls become `v` (none beyond `dinput::DEVICE_CONTROLS` in all).
fn set_devices(k: usize, v: Vec<dinput::WheelAxis>) {
    with_devices(|d| {
        let others: usize = d.iter().map(Vec::len).sum::<usize>() - d[k].len();
        if others + v.len() > dinput::DEVICE_CONTROLS {
            return;
        }
        save_devices(k, &v);
        d[k] = v;
        dinput::set_device_controls(d.concat());
    });
}

/// The bindings read (the pads need their device controls before the race: `dinput`).
pub fn load() {
    with_devices(|_| ());
}

/// The settings menu's Gamepad page: a row per binding (Enter, then the pad's control: added;
/// X or Delete: none), then the sticks' dead zones (steering's, the others'), force feedback,
/// road rumble and the wheel's rows.
pub fn options() -> Vec<Row> {
    let ff = Row::on_off(
        "Force feedback",
        "The pad's rumble on crashes and the road",
        || FORCE_FEEDBACK_ON.get(),
        |on| {
            FORCE_FEEDBACK_ON.set(on);
            dinput::set_rumble(on);
        },
    );
    let road = Row::choice(
        "Road rumble",
        "The small motor with the speed while driving (bumps always)",
        || {
            (
                ROAD_RUMBLE.iter().map(|r| r.0.into()).collect(),
                road_rumble(),
            )
        },
        |k| {
            advapi32::set_value("", "RoadRumble", 4, &(k as u32).to_le_bytes());
            rumble_settings();
        },
    );
    let dead = |name, note, zone: &'static AtomicU32, value: &'static str, get: fn() -> u32| {
        Row::choice(
            name,
            note,
            move || {
                let cur = DEAD_ZONES.iter().position(|&v| v == get());
                (
                    DEAD_ZONES.iter().map(|v| format!("{v}%")).collect(),
                    cur.unwrap_or(0),
                )
            },
            move |k| {
                zone.store(DEAD_ZONES[k], Ordering::Relaxed);
                advapi32::set_value("", value, 4, &DEAD_ZONES[k].to_le_bytes());
            },
        )
    };
    let steer_dead = dead(
        "Steering dead zone",
        "Stick travel ignored around the middle when steering. 0 for hall-effect sticks",
        &STEER_DEAD_ZONE,
        "PadSteerDeadZone",
        steer_dead_zone,
    );
    let other_dead = dead(
        "Dead zone",
        "The same for the other bindings (pedals as a stick: gas, brake)",
        &DEAD_ZONE,
        "PadDeadZone",
        other_dead_zone,
    );
    let turn = Row::choice(
        "Wheel turn",
        "How much of the wheel's turn steers fully",
        || {
            let cur = WHEEL_TURNS.iter().position(|&v| v == wheel_turn());
            (
                WHEEL_TURNS.iter().map(|v| format!("{v}%")).collect(),
                cur.unwrap_or(0),
            )
        },
        |k| {
            WHEEL_TURN.store(WHEEL_TURNS[k], Ordering::Relaxed);
            advapi32::set_value("", "WheelTurn", 4, &WHEEL_TURNS[k].to_le_bytes());
        },
    );
    let strength = |name, note, s: &'static wheel_force::Strength| {
        Row::choice(
            name,
            note,
            move || {
                let choices = wheel_force::Strength::CHOICES;
                (
                    choices
                        .iter()
                        .map(|&v| {
                            if v == 0 {
                                "Off".into()
                            } else {
                                format!("{v}%")
                            }
                        })
                        .collect(),
                    choices.iter().position(|&v| v == s.get()).unwrap_or(0),
                )
            },
            move |k| s.set(wheel_force::Strength::CHOICES[k]),
        )
    };
    let centring = strength(
        "Wheel centring",
        "How strongly the wheel is pulled back to its middle",
        &wheel_force::CENTRING,
    );
    let effects = strength(
        "Wheel effects",
        "How strongly crashes and the road shake the wheel",
        &wheel_force::EFFECTS,
    );
    let steering = Row::learn(
        "Wheel steering",
        "Enter, then turn the wheel to the right. X or Delete clears",
        || dinput::steering().map_or("-".into(), |a| a.device),
        |mut a| {
            // a wheel's middle, wherever it was turned when learning began
            a.rest = 0.0;
            dinput::set_steering(Some(a));
        },
        || dinput::set_steering(None),
    );
    (0..BINDS.len())
        .map(|k| {
            Row::bind(
                BINDS[k].name,
                "Enter, then a button, stick direction, pedal or a wheel's control to add it. \
                 X or Delete clears",
                move || {
                    let v = bound(k);
                    let names: Vec<_> = (0..CONTROLS)
                        .filter(|&c| v >> c & 1 != 0)
                        .map(|c| dinput::control_name(c).to_string())
                        .chain(with_devices(|d| {
                            d[k].iter().map(|a| a.name()).collect::<Vec<_>>()
                        }))
                        .collect();
                    if names.is_empty() {
                        "-".into()
                    } else {
                        names.join(", ")
                    }
                },
                move |b| match b {
                    // the pad's buttons, Start, the sticks' directions and devices' controls
                    // (keys stay the game's layout's)
                    Bound::Pad(c) if c < CONTROLS => set_bound(k, bound(k) | 1 << c),
                    Bound::Device(a) => {
                        let mut v = with_devices(|d| d[k].clone());
                        // an axis may go both ways (each its own binding)
                        let same = |b: &dinput::WheelAxis| {
                            (&b.device, b.code, b.full) == (&a.device, a.code, a.full)
                        };
                        if !v.iter().any(same) {
                            v.push(a);
                            set_devices(k, v);
                        }
                    }
                    _ => {}
                },
                move || {
                    set_bound(k, 0);
                    set_devices(k, Vec::new());
                },
            )
        })
        .chain([
            steer_dead, other_dead, ff, road, steering, turn, centring, effects,
        ])
        .collect()
}

/// How strongly binding k's controls are held (the triggers and pedals analog).
fn held(k: usize, p: &dinput::Pad) -> f32 {
    let v = bound(k);
    // binding k's device controls in `Pad::device` (all bindings' in order)
    let devices = with_devices(|d| {
        let first: usize = d[..k].iter().map(Vec::len).sum();
        first..first + d[k].len()
    });
    let steer = matches!(BINDS[k].does, Does::Task(TURN_LEFT | TURN_RIGHT));
    let dead = if steer {
        steer_dead_zone()
    } else {
        other_dead_zone()
    } as f32
        / 100.0;
    (0..CONTROLS)
        .filter(|&c| v >> c & 1 != 0)
        .map(|c| match c {
            RT => p.triggers[0],
            LT => p.triggers[1],
            START => p.start() as u32 as f32,
            c if c >= dinput::DIRECTION => pushed(c - dinput::DIRECTION, dead, p),
            _ => (p.buttons() >> c & 1) as f32,
        })
        .chain(p.device.get(devices).into_iter().flatten().copied())
        .fold(0.0, f32::max)
}

/// How far a stick is pushed in direction d (`dinput::DIRECTIONS`), 0...1: squared beyond the
/// dead zone `dead` (fine near the middle, full at the edge); a wheel's learned steering as far
/// as it is turned.
fn pushed(d: u32, dead: f32, p: &dinput::Pad) -> f32 {
    let axis = (d / 2) as usize;
    let s = if d % 2 == 0 {
        -p.stick[axis]
    } else {
        p.stick[axis]
    };
    if p.wheel && axis == 0 {
        return (s * 100.0 / wheel_turn() as f32).clamp(0.0, 1.0);
    }
    ((s - dead) / (1.0 - dead)).clamp(0.0, 1.0).powi(2)
}

/// The next camera's state: its controls held at the last question, the view asked for.
static CAMERA: Mutex<(bool, Option<u32>)> = Mutex::new((false, None));

/// The next camera: asked each frame for the in-car, out-car and cinematic views in that
/// order; at the in-car's question a new press picks the view after the one on, which then
/// answers once.
fn next_camera(t: u32, p: &dinput::Pad) -> f32 {
    let mut s = CAMERA.lock().unwrap();
    if t == IN_CAR {
        let k = BINDS
            .iter()
            .position(|b| b.does == Does::NextCamera)
            .unwrap();
        let now = held(k, p) > 0.0;
        if std::mem::replace(&mut s.0, now) || !now {
            // no new press
        } else {
            let m = mem();
            s.1 = Some(if m.rd32(CINEMATIC_ON.at()) != 0 {
                IN_CAR
            } else if m.rd32(OUT_CAR_ON.at()) != 0 {
                CINEMATIC
            } else {
                OUT_CAR
            });
        }
    }
    if s.1 == Some(t) {
        s.1 = None;
        return 1.0;
    }
    0.0
}

/// How strongly the pad asks for task `t` now (0: not at all).
fn strength(t: u32, p: &dinput::Pad) -> f32 {
    match t {
        IN_CAR | OUT_CAR | CINEMATIC => next_camera(t, p),
        _ => (0..BINDS.len())
            .filter(|&k| BINDS[k].does == Does::Task(t))
            .map(|k| held(k, p))
            .fold(0.0, f32::max),
    }
}

/// Each task's pad state at its last question (for "only a new press").
static HELD: Mutex<[bool; COUNT as usize]> = Mutex::new([false; COUNT as usize]);

/// The game's `CONTROL_VALUE`, with the pad's answer in a race.
pub fn control_value(c: &mut Cpu) {
    let (code, out, new_only) = (c.r[EAX], c.r[EDX], c.r[EBX] != 0);
    call_original(c, CONTROL_VALUE.at());
    if !crate::frames::in_race() {
        return;
    }
    let m = mem();
    let Some(t) = (0..COUNT).find(|&t| m.rd32(TASKS.at() + 4 * t) == code) else {
        return;
    };
    // a pad's code in the layout (a joystick code 0x400, or the pad's extra buttons as keys):
    // only the Gamepad page's bindings count for the pad
    let pad_code = code & 0x400 != 0
        || (code & 0x200 != 0 && crate::controls::PAD_KEYS.contains(&(code as u8)));
    if pad_code && c.r[EAX] != 0 {
        if out != 0 {
            m.wr32(out, 0f32.to_bits());
        }
        c.r[EAX] = 0;
    }
    let p = dinput::current_pad(0);
    let v = strength(t, &p);
    let mut held = HELD.lock().unwrap();
    let was = std::mem::replace(&mut held[t as usize], v > 0.0);
    // the race's menu open: the pad works it (`controls::race_menu`), Start closes it there
    let menu_open = t == GAME_MENU && m.rd32(crate::controls::RACE_MENU.at()) != 0;
    if v <= 0.0 || (new_only && was) || menu_open {
        return;
    }
    if out != 0 {
        // the stronger of the layout's own and the pad's
        let game = if c.r[EAX] != 0 {
            f32::from_bits(m.rd32(out))
        } else {
            0.0
        };
        m.wr32(out, v.max(game).to_bits());
    }
    c.r[EAX] = 1;
    c.r[EDX] = 1;
}

/// The buttons the game sees: in the menus A first and B second.
pub fn buttons(buttons: u32) -> u32 {
    if crate::frames::in_race() || mem().rd32(MENU_PAD.at()) != 1 {
        return buttons;
    }
    let bit = |k: u32| buttons >> k & 1;
    buttons & !(1 | 2 | 1 << B | 1 << A) | bit(A) | bit(B) << 1
}
