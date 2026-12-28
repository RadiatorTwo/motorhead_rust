//! The graphics options changed in a race's menu (GFX Options: car shading, perspective, view
//! distance) kept for the next races.
//!
//! After a race the game's menu (0x48d404) loads the config from MotorHead.CFG and takes these
//! three from the race's config; they are saved with it when the menu is left. But then, before
//! the next race, `PRESET` sets all visuals of the DetailMode again, unless it is Custom: with
//! Low..Max the changes were gone (the CFG said `DetailMode High`, `ViewDistance 150`, the
//! race had 80). Here a race that changed them turns the DetailMode to Custom, with the other
//! visuals as the preset has them (as the race had them).

use recomp::rt::{Cpu, EAX, call_original};
use recomp::ver::Us;
use win32::platform::{guest_call, mem};

/// Loads the config (eax) from MotorHead.CFG; only the menu calls it, at its start.
pub const CONFIG_LOAD: Us = Us(0x427740);
/// Sets a config's (eax) visuals from its DetailMode; Custom: nothing.
const PRESET: Us = Us(0x426ee0);
/// The config the last race ran with (a copy; 0: no race yet).
const RACE_CONFIG: Us = Us(0x7d92cc);

const CUSTOM: u32 = 4;

/// A config's fields.
struct Fields {
    detail_mode: u32,
    /// the visuals `PRESET` sets, up to the last one
    visuals: std::ops::RangeInclusive<u32>,
    /// what the race's menu changes: car shading, perspective, view distance
    race: [u32; 3],
}

const FIELDS: Fields =
    Fields { detail_mode: 0xac8, visuals: 0xacc..=0xb14, race: [0xaf4, 0xafc, 0xb08] };
const FIELDS_V10: Fields =
    Fields { detail_mode: 0x9a4, visuals: 0x9a8..=0x9ec, race: [0x9d0, 0x9d8, 0x9e0] };

pub fn config_load(c: &mut Cpu) {
    let config = c.r[EAX];
    call_original(c, CONFIG_LOAD.at());
    let m = mem();
    let f = if crate::hooks::v10() { FIELDS_V10 } else { FIELDS };
    let raced = m.rd32(RACE_CONFIG.at());
    if raced == 0 || m.rd32(config + f.detail_mode) >= CUSTOM {
        return;
    }
    let visuals = || f.visuals.clone().step_by(4).map(|o| config + o);
    let saved: Vec<u32> = visuals().map(|a| m.rd32(a)).collect();
    let regs = c.r;
    c.r[EAX] = config;
    guest_call(c, PRESET.at(), &[]);
    c.r = regs;
    if f.race.iter().any(|&o| m.rd32(raced + o) != m.rd32(config + o)) {
        // the game copies the three itself, right after this
        m.wr32(config + f.detail_mode, CUSTOM);
    } else {
        // the player's own Custom values stay in the CFG
        for (a, v) in visuals().zip(saved) {
            m.wr32(a, v);
        }
    }
}
