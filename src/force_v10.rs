//! Force feedback for the 1.0 version, which has none: the reference version's effects
//! (0x434ad4, run each race frame from 0x474b19) worked out here from the same data of the 1.0
//! version and played on the pad's motors (`dinput::PortEffect`) as the reference version's own
//! DirectInput effects are.
//!
//! The reference version makes three effects at a race's start (0x4344e4): a constant force
//! (150 ms, crashes), a triangle (endless, the road) and a spring (a wheel's centring: no motor
//! on a pad, the wheel's centring is `wheel_force`'s). Each race frame 0x434ad4 adds the time
//! step to its clocks and, every 0.16 s:
//! - a crash: the player's car hit a wall (body +4) or a car (body +8); its strength from the
//!   speed and where it was hit (wall) or from the push the car got (car); the constant force
//!   started at it (unless it still plays);
//! - the road: from the surfaces under the wheels (their `spinwheellimit`), the speed and the
//!   wheels on the ground; the triangle's magnitude set.
//!
//! Every field it reads is at the same place in the 1.0 version's car (checked by hand, see
//! data/symbols.txt): only the player records (0x2ab4 apart, the car at +0x1e1), the track
//! (`[TRACK] + 0x1d8c`, its surfaces 0x37c apart) and the time step lie elsewhere. The push of a
//! car crash the reference version keeps in 0x7e4148 (0x4a3313); the 1.0 version works it out
//! the same (0x480a54) but keeps it nowhere: `push_add` takes it where it is added to the car.

use recomp::rt::{Cpu, EAX, EBX, ESP, call_original};
use std::sync::Mutex;
use std::time::Duration;
use win32::platform::dinput::{self, PortEffect};
use win32::platform::mem;

/// The player's record's number (reference 0x747e24).
const PLAYER: u32 = 0x712be4;
/// The player records (reference 0x747e2c), `RECORD` bytes apart; the car at +`CAR`.
const RECORDS: u32 = 0x712bec;
const RECORD: u32 = 0x2ab4;
const CAR: u32 = 0x1e1;
/// The car's body (the collisions' object) in the car.
const BODY: u32 = 0x2b8;
/// The track (reference 0x73aed0); its surfaces at +0x1d8c (reference +0x1e8c), `SURFACE`
/// bytes apart (reference 0x4c0), each one's `spinwheellimit` at +0x48.
const TRACK: u32 = 0x705c68;
const SURFACES: u32 = 0x1d8c;
const SURFACE: u32 = 0x37c;
/// The race's time step, seconds (reference 0x739f7c).
const STEP: u32 = 0x704e48;

/// Adds the vector at ebx to the one at edx into eax (reference 0x441c60).
pub const ADD: u32 = 0x42b6d8;
/// Where the car crash (0x480400) adds the push to the body's speed (+0x48): the return address.
const PUSH_ADDED: u32 = 0x480aa2;

/// The game's pad the effects are made on.
const PAD: u32 = 0;
const CRASH: PortEffect = PortEffect {
    pad: PAD,
    periodic: false,
};
const ROAD: PortEffect = PortEffect {
    pad: PAD,
    periodic: true,
};
/// The constant force's duration (0x4344e4: 150000 µs).
const CRASH_TIME: Duration = Duration::from_millis(150);
/// The triangle plays until the race stops: renewed for this long at each race frame (the
/// reference version stops it at the race's end, 0x434a34; here no race frame, no road).
const ROAD_TIME: Duration = Duration::from_millis(250);

struct State {
    /// The clocks (reference 0x51c3cc: crashes, 0x51c3c8: the road).
    crash_clock: f32,
    road_clock: f32,
    /// The push of the player's last car crash (reference 0x7e4148..0x7e4150).
    push: [f32; 3],
    /// The triangle's magnitude and period as last set (0...10000, µs).
    road: (u32, u32),
    /// The triangle was started.
    road_on: bool,
}

/// The triangle as made (0x4344e4): magnitude 2500, period 50000 µs.
const ROAD_MADE: (u32, u32) = (2500, 50000);

static STATE: Mutex<State> = Mutex::new(State {
    crash_clock: 0.0,
    road_clock: 0.0,
    push: [0.0; 3],
    road: ROAD_MADE,
    road_on: false,
});

fn f(a: u32) -> f32 {
    f32::from_bits(mem().rd32(a))
}

/// The player's car.
fn car() -> u32 {
    RECORDS + mem().rd32(PLAYER) * RECORD + CAR
}

/// The hook on `ADD`: the push of the player's car crash, kept as the reference version keeps it.
pub fn push_add(c: &mut Cpu) {
    let m = mem();
    if m.rd32(c.r[ESP]) == PUSH_ADDED && c.r[EAX] == car() + BODY + 0x48 {
        let v = c.r[EBX];
        STATE.lock().unwrap().push = [f(v), f(v + 4), f(v + 8)];
    }
    call_original(c, ADD);
}

/// A race's start (its first frame): the effects as made (the reference version makes them
/// anew for each race), the rumble's settings into the pad.
pub fn race_start() {
    crate::pad::rumble_settings();
    CRASH.stop();
    ROAD.stop();
    let mut s = STATE.lock().unwrap();
    s.road = ROAD_MADE;
    s.road_on = false;
}

/// x87 rounding (frndint, to nearest even) of a value going into an integer.
fn round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// After each race frame (0x434ad4 of the reference version).
pub fn frame() {
    let m = mem();
    let car = car();
    let body = car + BODY;
    let mut s = STATE.lock().unwrap();
    let step = f(STEP);
    s.road_clock += step;
    s.crash_clock += step;
    // the clocks run out after 0.16 s (or below 0)
    let due = |t: f32| (t as f64) > 0.16 || 0.0 > t as f64;

    // a crash: the player's car hit a wall or a car
    if due(s.crash_clock) && (m.rd32(body + 4) != 0 || m.rd32(body + 8) != 0) {
        let speed = (f(body + 0x50) as f64).abs();
        let mut level;
        if m.rd32(body + 4) != 0 {
            // a wall: the hit point (the body's points, 0x44 apart, the one hit at +0x75c)
            // turned into the car's frame (0x441e10 with the body's matrix)
            let mut a = (f(car + 0xd0) as f64).abs() as f32;
            if !(a >= 500.0) {
                a = 500.0;
            }
            let a = (speed * 7e-5 * a as f64) as f32;
            let point = body + 0x2e8 + m.rd32(body + 0x75c) * 0x44 + 0x1c;
            let rot = m.rd32(body + 0x6c);
            let p = [f(point), f(point + 4), f(point + 8)];
            let v: [f32; 3] = std::array::from_fn(|r| {
                let row = rot + 12 * r as u32;
                (f(row + 4) as f64 * p[1] as f64
                    + f(row) as f64 * p[0] as f64
                    + f(row + 8) as f64 * p[2] as f64) as f32
            });
            level = (((1.5 - (v[0] as f64).abs() * 0.2) - (v[1] as f64).abs() * 0.4
                + (v[2] as f64).abs() * 3.0)
                * a as f64) as f32;
        } else {
            // a car: the push it got (kept until the next one, scaled as the reference does)
            let [x, y, z] = s.push.map(|v| v as f64);
            let len = (y * y + x * x + z * z).sqrt();
            let k = 1000.0 / len;
            s.push[0] = (x * k) as f32;
            s.push[2] = (z * k) as f32;
            level = ((speed * 0.03 + 3.0 + len) * 0.15) as f32;
        }
        if !(1.0 >= level) {
            level = 1.0;
        }
        let magnitude = round(level as f64 * 10000.0) as i32;
        s.crash_clock = 0.0;
        s.road_clock = 0.0;
        let level = magnitude.unsigned_abs().min(10000) as f32 / 10000.0;
        if dinput::pad_log_on() {
            eprintln!("pad: crash {level:.3} (wall {})", m.rd32(body + 4));
        }
        if CRASH.playing() {
            CRASH.set(level);
        } else {
            CRASH.start(level, Some(CRASH_TIME));
        }
    }

    // the road
    if due(s.road_clock) {
        s.road_clock = 0.0;
        let surfaces = m.rd32(m.rd32(TRACK) + SURFACES);
        let limit = |k: u32| f(surfaces + k * SURFACE + 0x48) as f64;
        // the surfaces under the front and back wheels (+0x144, +0x148) where they touch the
        // ground (+0x134, +0x138)
        let mut road: f32 = 0.0;
        let front = m.rd32(car + 0x144);
        if front < 12 && m.rd32(car + 0x134) != 0 {
            road = (limit(front) + 0.15) as f32;
        }
        let back = m.rd32(car + 0x148);
        if back < 12 && m.rd32(car + 0x138) != 0 {
            let t = limit(back);
            if !(road as f64 - 0.15 >= t) {
                road = (t + 0.15) as f32;
            }
        }
        let mut speed = (f(body + 0x50) as f64).abs() as f32;
        if !(speed as f64 <= 25.0) {
            speed = 25.0;
        }
        let r = road as f64;
        road = if m.rd32(car + 0x90) != 0 && !(r >= 0.2) {
            if m.rd32(car + 0x94) != 0 {
                ((f(car + 0xcc) as f64 * 20.0 + (speed as f64 * 0.5 + 10.0)) * r) as f32
            } else {
                ((f(car + 0xcc) as f64 * 6.0 + speed as f64) * r) as f32
            }
        } else {
            (speed as f64 * 1.5 * road as f64) as f32
        };
        if !(road as f64 >= 0.15) {
            road = 0.3;
        }
        let period = round((0.06 - speed as f64 * 0.0001) * 1e6) as u32;
        let magnitude = (round((road as f64 * 0.03 + 0.1) * 10000.0) as u32).min(10000);
        // set (and started) only when it changes, as the reference version does
        if (magnitude, period) != s.road {
            if dinput::pad_log_on() {
                eprintln!("pad: road {magnitude} period {period}");
            }
            s.road = (magnitude, period);
            s.road_on = true;
        }
    }
    if s.road_on {
        ROAD.start(s.road.0 as f32 / 10000.0, Some(ROAD_TIME));
    }
}
