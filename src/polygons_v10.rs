//! Render_Polygons of the 1.0 version (0x43faac) in Rust, as `polygons.rs` does the
//! reference's. 1.0's function is its own (no detail level, the far way's alpha another sum,
//! modes 2 and 4 with [+1] flag 0x10 the colour bytes only, a list by alpha, the reflection
//! with points cut at the near plane), so its own Rust here. The ways not written (an object
//! with [+0xa8]) run the game's function from its start. Addresses are 1.0's own where the
//! reference has no such thing (its constants).
//!
//! The registers eax, ebx, ecx, edx are left as they come: the function keeps only esi, edi
//! and ebp, and its callers (0x441177 and the others) set what they pass again before each
//! call and read none of these after it (`polygons::checked` compares only the kept ones).

use crate::fpu::{Fpu, from_f32};
use crate::polygons::{CLIP, LIST, POLYGON, PROJECTED, RENDER_POLYGONS};
use crate::polygons::{Way, fistp64, q64};
use recomp::rt::{Cpu, EAX, EBX, ECX, EDX, ESP, call_original};
use recomp::ver::Us;

/// A point is close when its z is not above this (double).
const CLOSE: u32 = 0x4d3755;
/// The far way's alpha: (z + `FAR_ADD`) times `FAR_MUL`, kept in 0..1, times `TO_BYTE`.
const FAR_ADD: u32 = 0x4d375d;
const FAR_MUL: u32 = 0x4d372d;
const TO_BYTE: u32 = 0x4d3725;
/// The far way's lists: plain and textured.
const FAR_LIST: u32 = 0x4ebe10;
const FAR_LIST_TEXTURED: u32 = 0x4ebe14;
/// The fog (doubles): from `FOG_FROM` on, (`FOG_MINUS` - (z + `FOG_ADD`)) times `FOG_SCALE`.
const FOG_FROM: u32 = 0x4d3765;
const FOG_ADD: u32 = 0x4d376d;
const FOG_MINUS: u32 = 0x4d3775;
const FOG_SCALE: u32 = 0x4d373d;
/// A textured face's constant colour times these (doubles): mode 4's, mode 2's.
const TEXTURED_MODE4: u32 = 0x4d370d;
const TEXTURED_MODE2: u32 = 0x4d3715;
/// The reflection: its scale (double, times [0x4ec188]), its offset and the normal's weight
/// (floats).
const REFLECT_SCALE: u32 = 0x4d3735;
const REFLECT_OFFSET: u32 = 0x4d3751;
const REFLECT_NORMAL: u32 = 0x4d374d;
/// The lists: a reflection's, a plain face's.
const REFLECT_LIST: u32 = 0x4ebe08;
const PLAIN_LIST: u32 = 0x4ebe0c;
/// A textured face's list by alpha: `ALPHA_LISTS` (the first), `ALPHA_COUNT` of them, the
/// index's offset (double).
const ALPHA_LISTS: u32 = 0x4ebe44;
const ALPHA_COUNT: u32 = 0x4ebe40;
const ALPHA_ADD: u32 = 0x4d3745;
/// A textured face's lists by texture: [0x4ebe00] the first.
const TEXTURE_LISTS: u32 = 0x4ebe00;

const COLOUR_SCALE: Us = Us(0x4dc1e8);
const BASE_SCALE: Us = Us(0x4dc208);
const LIGHT: Us = Us(0x5212b4);
const LIGHT_NORMAL: Us = Us(0x455e40);
const LIGHT_SHADE: Us = Us(0x455fb8);
const CLIP_NEAR: Us = Us(0x4566b8);
const CUT_COUNT: Us = Us(0x520fcc);
const DEPTH_SCALE: Us = Us(0x521274);
const FAR_COLOUR: Us = Us(0x521228);
const TEXTURES: Us = Us(0x520d48);
const REFLECT_TEXTURE: Us = Us(0x520f08);

/// The function's end: the return address popped (eax..edx as they are).
fn done(c: &mut Cpu, entry: [u32; 8]) {
    c.r = entry;
    c.r[ESP] += 4;
}

pub fn run(c: &mut Cpu) -> Way {
    let m = win32::platform::mem();
    let entry = c.r;
    let (face, obj) = (c.r[EAX], c.r[EDX]);
    let fpu = Fpu::new(c.fcw);
    let rec = m.rd32(POLYGON.at());
    let (projected, clip) = (PROJECTED.at(), CLIP.at());

    // 0x43faac: what the face's flags say
    m.wr32(rec, 0);
    let (f0, f1) = (m.rd8(face), m.rd8(face + 1));
    // [esp+90], [esp+b8]: 1 / n
    let (n, inv_n): (u32, u32) = if f0 & 1 != 0 {
        m.wr8(rec, m.rd8(rec) | 1);
        (4, 0x3e80_0000)
    } else {
        (3, 0x3eaa_aaab)
    };
    // [esp+78]: the normals worked out
    let normals_lit = if f0 & 8 != 0 || f1 & 1 != 0 {
        m.wr8(rec, m.rd8(rec) | 8);
        n
    } else {
        1
    };
    if f0 & 4 != 0 {
        m.wr8(rec, m.rd8(rec) | 8);
    }

    // 0x43fb4d: the points, projected if not yet (0x405e14), into the polygon
    let points = m.rd32(face + 8);
    let (mut all, mut near_count, mut close) = (0x3fu32, 0u32, 0u32);
    let mut flags = [0u8; 4];
    for k in 0..n {
        let v = m.rd16(points + 2 * k) as u32;
        let p = projected + 16 * v;
        if m.rd32(p) == 0xffff_ffff {
            c.r[EAX] = p;
            c.r[EDX] = m.rd32(obj + 0x8c) + 12 * v;
            c.r[EBX] = obj + 0x34;
            c.r[ECX] = clip + 4 * v;
            // (the return address: the game's caller's, as good as any)
            c.r[ESP] -= 4;
            m.wr32(c.r[ESP], m.rd32(entry[ESP]));
            crate::project::project_point(c);
            c.r = entry;
        }
        let at = rec + 0x20 * k;
        for j in 0..4 {
            m.wr32(at + 4 + 4 * j, m.rd32(p + 4 * j));
        }
        let fl = m.rd32(clip + 4 * v);
        flags[k as usize] = fl as u8;
        if fl & 0x20 != 0 {
            done(c, entry);
            return Way::Behind;
        }
        if fl & 0x10 != 0 {
            near_count += 1;
        }
        all &= fl;
        // (fcomp; ja: not above, or unordered)
        if !(from_f32(m.rd32(at + 0xc)) > q64(CLOSE)) {
            close += 1;
        }
    }
    if all != 0 {
        done(c, entry);
        return Way::Outside;
    }
    if m.rd32(obj + 0xa8) != 0 {
        // 0x43fca4: not written (an object lit its own way)
        if crate::polygons::check_every().is_some() {
            *crate::polygons::KEYS.lock().unwrap().entry(1).or_default() += 1;
        }
        c.r = entry;
        call_original(c, RENDER_POLYGONS.at());
        return Way::Game;
    }

    // 0x440bbb: no point close: no colours, alpha by depth
    if close == 0 {
        far(&fpu, face, rec, n);
        done(c, entry);
        return Way::Far;
    }

    // 0x44013a: a point close: the colours by the mode (ecx)
    let lit = Lit { face, obj, rec, ebx: entry[EBX], count: normals_lit };
    let mode = entry[ECX];
    let way = match mode {
        1 => {
            colours_mode1(&fpu, face, rec, n);
            Way::Mode1
        }
        2 | 4 if f1 & 0x10 != 0 => {
            // 0x44073d
            bytes_only(&fpu, face, rec);
            Way::Mode2
        }
        2 => {
            colours_mode2(c, &fpu, &lit);
            Way::Mode2
        }
        4 => {
            colours_mode4(c, &fpu, &lit);
            Way::Mode4
        }
        _ => Way::Mode1,
    };
    c.r = entry;

    // 0x4402b0: fog, then the texture and the list
    fog(&fpu, rec, n);
    let (list, way) = if f1 & 1 != 0 {
        reflection(&fpu, face, obj, rec, n, flags);
        (REFLECT_LIST, Way::Reflect)
    } else if f0 & 2 != 0 {
        texture(rec, face, n);
        if f1 & 4 != 0 {
            (by_alpha(&fpu, face, rec, n, inv_n, flags), way)
        } else {
            (m.rd32(TEXTURE_LISTS) + 4 * m.rd32(face + 0x14), way)
        }
    } else {
        (PLAIN_LIST, way)
    };
    m.wr32(LIST.at(), list);

    // 0x440488
    if near_count != 0 {
        cut(c, &fpu, face, rec, n, list, flags);
        done(c, entry);
        return Way::Cut;
    }
    finish(&fpu, rec, n, list);
    done(c, entry);
    way
}

/// A float copied through the FPU (fld, fstp): a signalling NaN comes out quiet.
fn through_fpu(bits: u32) -> u32 {
    if bits & 0x7f80_0000 == 0x7f80_0000 && bits & 0x007f_ffff != 0 {
        bits | 0x0040_0000
    } else {
        bits
    }
}

/// 0x42b780: the three floats at `a` kept between `lo` and `hi` (a NaN becomes `lo`).
fn clamp(a: u32, lo: u32, hi: u32) {
    let m = win32::platform::mem();
    for k in 0..3 {
        let v = from_f32(m.rd32(a + 4 * k));
        if v > from_f32(hi) {
            m.wr32(a + 4 * k, hi);
        } else if !(v >= from_f32(lo)) {
            m.wr32(a + 4 * k, lo);
        }
    }
}

/// 0x440bbb: no point close: a textured face's texture and uvs ([+1] flag 4), each point's
/// colour [+0x14] = `FAR_COLOUR` with an alpha by its depth, its [+0xc] = `DEPTH_SCALE` times
/// its [+0x10]; the polygon put first in its list.
fn far(fpu: &Fpu, face: u32, rec: u32, n: u32) {
    let m = win32::platform::mem();
    let textured = m.rd8(face + 1) & 4 != 0;
    if textured {
        texture(rec, face, n);
    }
    let (add, mul, to_byte) = (q64(FAR_ADD), q64(FAR_MUL), q64(TO_BYTE));
    let k0 = from_f32(m.rd32(DEPTH_SCALE.at()));
    let colour = m.rd32(FAR_COLOUR.at());
    for k in 0..n {
        let at = rec + 0x20 * k;
        m.wr32(at + 0x14, colour);
        let t = fpu.add(from_f32(m.rd32(at + 0xc)), add);
        let s = if 0.0 > t { 0 } else { fpu.f32_bits(t) };
        let x = fpu.mul(from_f32(s), mul);
        let s = if 1.0 >= x {
            if 0.0 > x { 0 } else { fpu.f32_bits(x) }
        } else {
            0x3f80_0000
        };
        let v = fpu.mul(from_f32(s), to_byte);
        let alpha = (fistp64(v.trunc()) as u32) << 24;
        let w = fpu.mul(k0, from_f32(m.rd32(at + 0x10)));
        m.wr32(at + 0xc, fpu.f32_bits(w));
        m.wr32(at + 0x14, m.rd32(at + 0x14) | alpha);
    }
    let list = if textured { FAR_LIST_TEXTURED } else { FAR_LIST };
    m.wr32(LIST.at(), list);
    m.wr32(rec + 0xbc, m.rd32(list));
    m.wr32(list, rec);
    m.wr32(POLYGON.at(), rec + 0xc0);
}

/// A textured face: its texture (`TEXTURES` by [face+0x14]) and its points' uvs.
fn texture(rec: u32, face: u32, n: u32) {
    let m = win32::platform::mem();
    m.wr8(rec, m.rd8(rec) | 2);
    m.wr32(rec + 0xb4, m.rd32(TEXTURES.at() + 4 * m.rd32(face + 0x14)));
    let uv = m.rd32(face + 0x18);
    for k in 0..n {
        m.wr32(rec + 0x1c + 0x20 * k, through_fpu(m.rd32(uv + 8 * k)));
        m.wr32(rec + 0x20 + 0x20 * k, through_fpu(m.rd32(uv + 8 * k + 4)));
    }
}

/// 0x440161: colour mode 1: the face's colour bytes times `COLOUR_SCALE`, kept in 0..255: the
/// first point's, every point's for a face with flag 4.
fn colours_mode1(fpu: &Fpu, face: u32, rec: u32, n: u32) {
    let m = win32::platform::mem();
    let scale = COLOUR_SCALE.at();
    let points = if m.rd8(face) & 4 != 0 { n } else { 1 };
    for k in 0..points {
        let bytes = m.rd32(face + 0x10) + 4 * k;
        let at = rec + 0x84 + 12 * k;
        for j in 0..3 {
            let v = fpu.mul(m.rd8(bytes + j) as f64, from_f32(m.rd32(scale + 4 * j)));
            m.wr32(at + 4 * j, fpu.f32_bits(v));
        }
        clamp(at, 0, 0x437f_0000);
    }
}

/// 0x44073d: modes 2 and 4 with [+1] flag 0x10: the first point's colour the face's colour
/// bytes times `BASE_SCALE` (no light, not kept in 0..255).
fn bytes_only(fpu: &Fpu, face: u32, rec: u32) {
    let m = win32::platform::mem();
    let (bytes, k) = (m.rd32(face + 0x10), BASE_SCALE.at());
    for j in 0..3 {
        let v = fpu.mul(m.rd8(bytes + j) as f64, from_f32(m.rd32(k + 4 * j)));
        m.wr32(rec + 0x84 + 4 * j, fpu.f32_bits(v));
    }
}

struct Lit {
    face: u32,
    obj: u32,
    rec: u32,
    /// the function's ebx (the light functions')
    ebx: u32,
    /// the normals worked out: every point's, or the first's only
    count: u32,
}

/// The base colour of modes 2 and 4: for a textured face without [+1] flag 1 the constant
/// one times `q` (a double), else the face's colour bytes, times `BASE_SCALE`.
fn base(fpu: &Fpu, l: &Lit, q: u32) -> [u32; 3] {
    let m = win32::platform::mem();
    let (f0, f1) = (m.rd8(l.face), m.rd8(l.face + 1));
    let k = BASE_SCALE.at();
    if f1 & 1 == 0 && f0 & 2 != 0 {
        let q = q64(q);
        [0, 1, 2].map(|j| fpu.f32_bits(fpu.mul(from_f32(m.rd32(k + 4 * j)), q)))
    } else {
        let bytes = m.rd32(l.face + 0x10);
        [0, 1, 2]
            .map(|j| fpu.f32_bits(fpu.mul(m.rd8(bytes + j) as f64, from_f32(m.rd32(k + 4 * j)))))
    }
}

/// A normal's light (12 bytes at `LIGHT`), worked out by `f` if not yet.
fn light(c: &mut Cpu, l: &Lit, j: u32, f: Us) -> u32 {
    let m = win32::platform::mem();
    let v = m.rd16(m.rd32(l.face + 0xc) + 2 * j) as u32;
    let a = LIGHT.at() + 12 * v;
    if m.rd32(a) == 0xffff_ffff {
        c.r[EAX] = a;
        c.r[EDX] = m.rd32(l.obj + 0x94) + 12 * v;
        c.r[EBX] = l.ebx;
        win32::platform::guest_call(c, f.at(), &[]);
    }
    a
}

/// 0x44052c: colour mode 2: the base colour times the normals' light (0x43ecfc).
fn colours_mode2(c: &mut Cpu, fpu: &Fpu, l: &Lit) {
    let m = win32::platform::mem();
    let base = base(fpu, l, TEXTURED_MODE2);
    for j in 0..l.count {
        let a = light(c, l, j, LIGHT_SHADE);
        let at = l.rec + 0x84 + 12 * j;
        for i in 0..3 {
            let v = fpu.mul(from_f32(base[i as usize]), from_f32(m.rd32(a + 4 * i)));
            m.wr32(at + 4 * i, fpu.f32_bits(v));
        }
        clamp(at, 0, 0x437f_0000);
    }
}

/// 0x440823: colour mode 4: (the normals' light (0x43eb98) times 50 or 1, plus the base
/// colour) times the light again.
fn colours_mode4(c: &mut Cpu, fpu: &Fpu, l: &Lit) {
    let m = win32::platform::mem();
    let (f0, f1) = (m.rd8(l.face), m.rd8(l.face + 1));
    let base = base(fpu, l, TEXTURED_MODE4);
    let times = if f1 & 1 != 0 || f0 & 2 != 0 { 0x4248_0000u32 } else { 0x3f80_0000 };
    let t = from_f32(times);
    for j in 0..l.count {
        let a = light(c, l, j, LIGHT_NORMAL);
        let at = l.rec + 0x84 + 12 * j;
        for i in 0..3 {
            let lv = from_f32(m.rd32(a + 4 * i));
            let s = fpu.f32_bits(fpu.add(fpu.mul(lv, t), from_f32(base[i as usize])));
            m.wr32(at + 4 * i, fpu.f32_bits(fpu.mul(from_f32(s), lv)));
        }
        clamp(at, 0, 0x437f_0000);
    }
}

/// 0x4402b0: each point's alpha ([+0x18], top byte) by its depth: opaque near, fading out
/// from `FOG_FROM` on.
fn fog(fpu: &Fpu, rec: u32, n: u32) {
    let m = win32::platform::mem();
    let (from, add, minus, scale, to_byte) =
        (q64(FOG_FROM), q64(FOG_ADD), q64(FOG_MINUS), q64(FOG_SCALE), q64(TO_BYTE));
    for k in 0..n {
        let at = rec + 0x20 * k;
        let z = from_f32(m.rd32(at + 0xc));
        if !(z >= from) {
            m.wr32(at + 0x18, 0xff00_0000);
            continue;
        }
        let t = fpu.sub(minus, fpu.add(z, add));
        let s = if 0.0 > t {
            0
        } else {
            let u = fpu.mul(t, scale);
            if 1.0 >= u { fpu.f32_bits(u) } else { 0x3f80_0000 }
        };
        let v = fpu.mul(from_f32(s), to_byte).trunc();
        m.wr32(at + 0x18, (fistp64(v) as u32) << 24);
    }
}

/// 0x4402fd: a reflecting face: the reflection's texture and each point's uv from its place
/// on the screen (a point cut at the near plane another way) plus its normal turned by the
/// object's matrix (0x42b844), kept in 0..1.
fn reflection(fpu: &Fpu, face: u32, obj: u32, rec: u32, n: u32, flags: [u8; 4]) {
    let m = win32::platform::mem();
    let e = |a: u32| from_f32(m.rd32(a));
    let s = from_f32(fpu.f32_bits(fpu.mul(e(Us(0x52128c).at()), q64(REFLECT_SCALE))));
    m.wr8(rec, m.rd8(rec) | 2);
    m.wr32(rec + 0xb4, m.rd32(REFLECT_TEXTURE.at()));
    let (cx, cy, k1) = (e(Us(0x521298).at()), e(Us(0x52129c).at()), e(Us(0x521278).at()));
    let (h, g) = (e(REFLECT_OFFSET), e(REFLECT_NORMAL));
    let matrix = obj + 0x34;
    let (points, normals) = (m.rd32(face + 8), m.rd32(face + 0xc));
    for k in 0..n {
        let p = PROJECTED.at() + 16 * m.rd16(points + 2 * k) as u32;
        let at = rec + 0x20 * k;
        for j in 0..4 {
            m.wr32(at + 4 + 4 * j, m.rd32(p + 4 * j));
        }
        let (x, y) = (e(at + 4), e(at + 8));
        let (u0, v0) = if flags[k as usize] & 0x10 != 0 {
            // 0x44038f
            let u0 = fpu.mul(fpu.mul(fpu.mul(x, k1), cx), s);
            let v0 = fpu.mul(s, fpu.mul(cx, fpu.mul(k1, y)));
            (u0, v0)
        } else {
            // 0x440d39
            (fpu.mul(fpu.sub(x, cx), s), fpu.mul(s, fpu.sub(cy, y)))
        };
        let (u0, v0) = (from_f32(fpu.f32_bits(u0)), from_f32(fpu.f32_bits(v0)));
        // 0x42b844: the normal times the matrix's first two columns
        let nv = m.rd32(obj + 0x94) + 12 * m.rd16(normals + 2 * k) as u32;
        let r = [0, 1].map(|i| {
            let x = fpu.mul(e(nv + 4), e(matrix + 0xc + 4 * i));
            let y = fpu.mul(e(nv), e(matrix + 4 * i));
            let z = fpu.mul(e(nv + 8), e(matrix + 0x18 + 4 * i));
            from_f32(fpu.f32_bits(fpu.add(fpu.add(x, y), z)))
        });
        let u = fpu.add(fpu.add(u0, h), fpu.mul(r[0], g));
        let v = fpu.add(fpu.add(h, v0), fpu.mul(g, r[1]));
        for (off, t) in [(0x1c, u), (0x20, v)] {
            let bits = fpu.f32_bits(t);
            let t = from_f32(bits);
            let bits = if 0.0 > t {
                0
            } else if 1.0 >= t {
                bits
            } else {
                0x3f80_0000
            };
            m.wr32(at + off, bits);
        }
    }
}

/// 0x440e0a: a textured face with [+1] flag 4: its list by its alpha, the mean depth of its
/// points not cut at the near plane (kept in 0..1) turned into one of `ALPHA_COUNT` lists.
fn by_alpha(fpu: &Fpu, face: u32, rec: u32, n: u32, inv_n: u32, flags: [u8; 4]) -> u32 {
    let m = win32::platform::mem();
    m.wr8(rec + 1, m.rd8(rec + 1) | 4);
    let points = m.rd32(face + 8);
    let mut sum = 0u32;
    for k in 0..n {
        if flags[k as usize] & 0x10 == 0 {
            let p = PROJECTED.at() + 16 * m.rd16(points + 2 * k) as u32;
            sum = fpu.f32_bits(fpu.add(from_f32(sum), from_f32(m.rd32(p + 8))));
        }
    }
    let x = fpu.mul(from_f32(sum), from_f32(inv_n));
    let a = if 1.0 >= x {
        if 0.0 > x { 0 } else { fpu.f32_bits(x) }
    } else {
        0x3f80_0000
    };
    let a = fpu.f32_bits(fpu.sub(1.0, from_f32(a)));
    let count = m.rd32(ALPHA_COUNT) as f64;
    let i = fistp64(fpu.mul(fpu.add(count, q64(ALPHA_ADD)), from_f32(a)).trunc());
    m.rd32(ALPHA_LISTS).wrapping_add((i as u32).wrapping_mul(4))
}

/// 0x440496: a polygon with points beyond the near plane (clip flag 0x10): those points as
/// projected with 1/w 0, the others back from the screen (about the screen's centre; z times
/// [0x521278]); then 0x43f390 cuts it at the near plane and puts the pieces in `list`.
fn cut(c: &mut Cpu, fpu: &Fpu, face: u32, rec: u32, n: u32, list: u32, flags: [u8; 4]) {
    let m = win32::platform::mem();
    let count = CUT_COUNT.at();
    m.wr32(count, m.rd32(count).wrapping_add(1));
    let e = |a: u32| from_f32(m.rd32(Us(a).at()));
    let (kz, k2, kx, ky) = (e(0x52127c), e(0x521284), e(0x5212a4), e(0x5212ac));
    let (cx, cy) = (e(0x521298), e(0x52129c));
    let points = m.rd32(face + 8);
    let mut ecx = c.r[ECX];
    for k in 0..n {
        let v = m.rd16(points + 2 * k) as u32;
        let p = PROJECTED.at() + 16 * v;
        let at = rec + 0x20 * k;
        if m.rd32(CLIP.at() + 4 * v) & 0x10 != 0 {
            ecx = rec;
            m.wr32(at + 4, m.rd32(p));
            m.wr32(at + 8, m.rd32(p + 4));
            m.wr32(at + 0xc, through_fpu(m.rd32(p + 8)));
            m.wr32(at + 0x10, 0);
            continue;
        }
        // 0x440f2f
        let z = fpu.mul(from_f32(m.rd32(p + 8)), kz);
        let g = fpu.mul(fpu.mul(z, k2), kx);
        let a = from_f32(fpu.f32_bits(fpu.sub(from_f32(m.rd32(p)), cx)));
        let b = from_f32(fpu.f32_bits(fpu.sub(cy, from_f32(m.rd32(p + 4)))));
        let x = fpu.mul(a, g);
        let y = fpu.mul(fpu.mul(g, ky), b);
        m.wr32(at + 4, fpu.f32_bits(x));
        m.wr32(at + 8, fpu.f32_bits(y));
        m.wr32(at + 0xc, fpu.f32_bits(z));
        ecx = m.rd32(p + 12);
        m.wr32(at + 0x10, ecx);
    }
    // the clip flags' low bytes, as the game's [esp+84] (a triangle's fourth is not read)
    let at = c.r[ESP] - 0x100;
    for (k, &f) in flags.iter().enumerate() {
        m.wr8(at + k as u32, if (k as u32) < n { f } else { 0 });
    }
    m.wr32(LIST.at(), list);
    c.r[EAX] = POLYGON.at();
    c.r[ECX] = ecx;
    c.r[EDX] = list;
    c.r[EBX] = at;
    win32::platform::guest_call(c, CLIP_NEAR.at(), &[0]);
}

/// 0x441014: each point's [+0xc] = `DEPTH_SCALE` times its [+0x10]; the polygon put first in
/// `list` and the next one's record begun.
fn finish(fpu: &Fpu, rec: u32, n: u32, list: u32) {
    let m = win32::platform::mem();
    let k0 = from_f32(m.rd32(DEPTH_SCALE.at()));
    for k in 0..n {
        let at = rec + 0x20 * k;
        let v = fpu.mul(k0, from_f32(m.rd32(at + 0x10)));
        m.wr32(at + 0xc, fpu.f32_bits(v));
    }
    let head = m.rd32(list);
    m.wr32(rec + 0xbc, head);
    m.wr32(list, rec);
    m.wr32(POLYGON.at(), rec + 0xc0);
}
