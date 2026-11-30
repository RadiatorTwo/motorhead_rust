//! The race's menu (Continue race, Restart race...) drawn larger: in Glide's 1024x768 its
//! letters were small and hard to read.
//!
//! The race's drawing writes each row twice (a shadow one pixel off, then the row) through the
//! renderer's text entry (Glide's 0x4be1ec: edx x, ebx y, ecx the text; x is the row's middle,
//! the font set to centred), the rows `height` apart around the screen's middle. The letters'
//! size is the text's scale (`SCALE_X`, `SCALE_Y`: 1 always). Here those two calls (known by
//! their return addresses) get the scale `SIZE`, and their place is moved away from the
//! screen's middle by the same factor: the whole menu is `SIZE` times larger around the middle.

use recomp::rt::{Cpu, EBX, EDX, ESP, call_original};
use recomp::ver::Us;
use win32::platform::mem;

/// Glide's text entry (the renderer's +0x7c, 1.0: +0x78).
pub const TEXT: Us = Us(0x4be1ec);
/// The text's scale across and down (floats; 1.0: 0x4dfcd0, 0x4dfcd4).
const SCALE_X: Us = Us(0x514cfc);
const SCALE_Y: Us = Us(0x514d00);
/// Where the race's menu rows come back to (the shadow, then the row), in the race's drawing
/// 0x4775d8 (1.0's at 0x45c7c4 has its own).
const ROWS: [u32; 2] = [0x478fad, 0x479066];
const ROWS_V10: [u32; 2] = [0x45d0c1, 0x45d16e];
const SCALE_X_V10: u32 = 0x4dfcd0;
const SCALE_Y_V10: u32 = 0x4dfcd4;

/// How much larger the menu is drawn.
const SIZE: f32 = 1.5;
/// The screen's middle in Glide's coordinates (`graphics::GAME_MODE` over two).
const MIDDLE: (f32, f32) = (512.0, 384.0);

pub fn text(c: &mut Cpu) {
    let m = mem();
    let v10 = crate::hooks::v10();
    let (rows, sx, sy) = if v10 {
        (ROWS_V10, SCALE_X_V10, SCALE_Y_V10)
    } else {
        (ROWS, SCALE_X.at(), SCALE_Y.at())
    };
    if !rows.contains(&m.rd32(c.r[ESP])) {
        call_original(c, TEXT.at());
        return;
    }
    let away = |v: u32, mid: f32| (mid + (v as i32 as f32 - mid) * SIZE).round() as i32 as u32;
    c.r[EDX] = away(c.r[EDX], MIDDLE.0);
    c.r[EBX] = away(c.r[EBX], MIDDLE.1);
    let was = (m.rd32(sx), m.rd32(sy));
    m.wr32(sx, SIZE.to_bits());
    m.wr32(sy, SIZE.to_bits());
    call_original(c, TEXT.at());
    m.wr32(sx, was.0);
    m.wr32(sy, was.1);
}
