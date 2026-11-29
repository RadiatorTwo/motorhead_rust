//! The 1.0 version's sound: it mixes everything itself into DirectSound's primary buffer
//! (DSSCL_WRITEPRIMARY), from a multimedia timer. Each call (0x420cf4) reads the play cursor
//! and writes the next 0x1000 bytes after the last block written, but only while the play
//! cursor is inside that last block (`DUE`, 0x420c30): one block ahead. A timer call late by
//! more than a block (the game thread holds the turn while a race picture is drawn) let the
//! play cursor pass the block: then nothing was written for a whole lap of the buffer, which
//! played old sound (the race's sound broken). Here the blocks are kept two ahead, and a play
//! cursor beyond them starts them again just ahead of it.

use recomp::rt::{Cpu, EAX, ESP};
use win32::platform::dsound::PRIMARY_BYTES;
use win32::platform::mem;

/// The check (eax the play cursor; eax 1: write the next block). 1.0 only (the later version
/// plays each sound in its own buffer).
pub const DUE: u32 = 0x420c30;
/// The last block written: [start, end) and, when it wrapped, its second part [start, end)
/// (end 0: none). The next block goes at the second part's end, else at the first's.
const LAST: u32 = 0x4e7600;
/// A block's size.
const BLOCK: u32 = 0x1000;
/// How far ahead of the play cursor a new start goes (the mixer reads a little ahead).
const LEAD: u32 = 0x400;

pub fn due(c: &mut Cpu) {
    let m = mem();
    let p = c.r[EAX];
    let (a1, b1) = (m.rd32(LAST + 4), m.rd32(LAST + 12));
    // how far the written blocks reach beyond the play cursor (around the buffer)
    let end = if b1 != 0 { b1 } else { a1 };
    let ahead = end.wrapping_sub(p) % PRIMARY_BYTES;
    let mut write = ahead < 2 * BLOCK;
    if ahead > 4 * BLOCK {
        // the play cursor passed the blocks: start again just ahead of it
        m.wr32(LAST + 4, (p + LEAD) % PRIMARY_BYTES & !3);
        m.wr32(LAST + 12, 0);
        write = true;
    }
    c.r[EAX] = write as u32;
    c.r[ESP] += 4;
}
