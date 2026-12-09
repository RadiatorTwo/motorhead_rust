//! The Glenz car shading (MotorHead.CFG `CarShading Glenz`) in Glide, as Direct3D draws it.
//!
//! With Glenz ([0x73add8] = 3, so [0x739f2c] = 1) the game draws each reflecting face of a car
//! twice (0x458092, 0x45896b): its reflection with the Glenz reflection map ([0x520f10], list
//! 0x520f14), then a highlight with the Phong map ([0x520f18], list 0x520f1c) over it. The
//! Direct3D renderer's frame (0x459b08) draws the highlight list added onto the picture (blend
//! one + one, no fog, z bias 16: 0x45a37a). Glide's frame (`GLIDE_FRAME`) draws the reflection
//! list but only empties the highlight list (0x4bce84): the cars lacked their gloss. Here the
//! highlights are drawn after Glide's frame, the same way.

use recomp::rt::{Cpu, EAX, EDX, ESP, call_original};
use recomp::ver::Us;
use win32::platform::{guest_call, mem};

/// Glide's renderer: a frame's polygon lists drawn (eax: the renderer, its +0x298 the
/// renderer's functions; the lists from [`LISTS`]). Hooked by `wide::scene`, which calls
/// [`scene`] for it.
const GLIDE_FRAME: Us = crate::wide::SCENE;
/// The polygon lists of a frame (0x520efc): +0x1c the highlight texture, +0x20 its list.
const LISTS: Us = Us(0x80b990);

/// The game's Glide functions (GetProcAddress'd, stdcall).
const GR_ALPHA_BLEND_FUNCTION: Us = Us(0x80bb8c);
const GR_COLOR_COMBINE: Us = Us(0x80bba4);
const GR_DEPTH_BIAS_LEVEL: Us = Us(0x80bbac);
const GR_DEPTH_BUFFER_MODE: Us = Us(0x80bbb4);
const GR_FOG_MODE: Us = Us(0x80bbc4);
const GU_DRAW_TRIANGLE_WITH_CLIP: Us = Us(0x80bc10);

/// Glide's GrVertex as the game fills it (two texture units).
const VERTEX: u32 = 0x3c;
/// Glide's frame snaps x and y by adding this and taking it away again (0x4f1dd0).
const SNAP: f64 = 422_212_465_065_984.0;

/// The game allows Glenz only with Direct3D (renderer type 1, [[0x77d964]]); these checks go:
/// the race's start puts it back to Reflection (0x4724b8, `jbe` over that: always), the
/// graphics menu does so when it opens (0x48431f, `jne` over that: always) and offers three
/// shadings (0x485f26, `mov edx, 3`: four). The race's menu (GFX Options, Car shading) goes
/// to Glenz only when the race started with it ([0x520cdc], 0x43ed87: else back to
/// Reflection), as only then are its two maps loaded (GeometryEngineInit, 0x451136): the maps
/// are always loaded, the race's menu always goes to Glenz (to compare it with Reflection in
/// the same race). The reference version's (1.0 not yet).
pub fn code_patches() -> Vec<(u32, &'static [u8], &'static [u8])> {
    if crate::hooks::v10() {
        return Vec::new();
    }
    vec![
        (0x4724b8, &[0x76, 0x0a], &[0xeb, 0x0a]),
        (0x48431f, &[0x75, 0x0a], &[0xeb, 0x0a]),
        (0x485f26, &[0xba, 0x03, 0, 0, 0], &[0xba, 0x04, 0, 0, 0]),
        (0x451136, &[0x0f, 0x84, 0x9e, 0x01, 0, 0], &[0x90; 6]),
        (0x43ed87, &[0x74, 0x16], &[0x90, 0x90]),
    ]
}

/// Glide's frame, then the highlights it leaves out.
pub fn scene(c: &mut Cpu) {
    let m = mem();
    let renderer = c.r[EAX];
    let lists = m.rd32(LISTS.at());
    let (texture, list) = if lists != 0 {
        (m.rd32(lists + 0x1c), m.rd32(lists + 0x20))
    } else {
        (0, 0)
    };
    call_original(c, GLIDE_FRAME.at());
    if list != 0 {
        let regs = c.r;
        highlights(c, renderer, texture, list);
        c.r = regs;
    }
}

/// The highlight list drawn as Direct3D does (0x45a37a): the texture times the points' colours
/// added onto the picture, no fog, z bias 16, depth tested, not written. Each face's points as
/// Glide's frame makes them for the reflection list (0x4bcd4a). The state Glide's frame ends
/// with is put back after.
fn highlights(c: &mut Cpu, renderer: u32, texture: u32, mut face: u32) {
    let m = mem();
    let gr = |c: &mut Cpu, f: Us, args: &[u32]| {
        let p = m.rd32(f.at());
        guest_call(c, p, args);
    };
    // the vertices below the caller's stack
    let v = (c.r[ESP] - 0x200) & !0xf;
    c.r[ESP] = v - 0x40;

    // the texture by the renderer's own function (it keeps the current one)
    c.r[EAX] = renderer;
    c.r[EDX] = texture;
    let set_texture = m.rd32(m.rd32(renderer + 0x298) + 0x58);
    guest_call(c, set_texture, &[]);
    gr(c, GR_FOG_MODE, &[0]);
    gr(c, GR_DEPTH_BUFFER_MODE, &[1]);
    gr(c, GR_DEPTH_BIAS_LEVEL, &[16]);
    // other x local: texture x iterated colour
    gr(c, GR_COLOR_COMBINE, &[3, 1, 0, 1, 0]);
    // one + one
    gr(c, GR_ALPHA_BLEND_FUNCTION, &[4, 4, 4, 0]);

    let draw = m.rd32(GU_DRAW_TRIANGLE_WITH_CLIP.at());
    let mut faces = 0;
    while face != 0 && faces < 100_000 {
        let n = if m.rd8(face) & 1 != 0 { 4 } else { 3 };
        for i in 0..n {
            let p = face + 0x20 * i;
            let colour = face + 0x84 + 0xc * i;
            let out = v + VERTEX * i;
            let f = |a: u32| f32::from_bits(m.rd32(a)) as f64;
            let w = |o: u32, x: f64| m.wr32(out + o, (x as f32).to_bits());
            w(0x00, (f(p + 4) + SNAP) - SNAP);
            w(0x04, (f(p + 8) + SNAP) - SNAP);
            w(0x08, 0.0);
            for k in 0..3 {
                m.wr32(out + 0x0c + 4 * k, m.rd32(colour + 4 * k));
            }
            w(0x18, f(p + 0xc) * 65536.0);
            w(0x1c, (255 - (m.rd32(p + 0x18) >> 24)) as f64);
            let oow = m.rd32(p + 0x10);
            m.wr32(out + 0x20, oow);
            m.wr32(out + 0x2c, oow);
            let oow = f32::from_bits(oow) as f64;
            w(0x24, f(p + 0x1c) * 256.0 * oow);
            w(0x28, f(p + 0x20) * 256.0 * oow);
            for o in (0x30..VERTEX).step_by(4) {
                m.wr32(out + o, 0);
            }
        }
        guest_call(c, draw, &[v, v + VERTEX, v + 2 * VERTEX]);
        if n == 4 {
            guest_call(c, draw, &[v, v + 2 * VERTEX, v + 3 * VERTEX]);
        }
        face = m.rd32(face + 0xbc);
        faces += 1;
    }

    // as Glide's frame left it (0x4bd5b0..0x4bd5f4)
    gr(c, GR_DEPTH_BUFFER_MODE, &[0]);
    gr(c, GR_DEPTH_BIAS_LEVEL, &[0]);
    gr(c, GR_COLOR_COMBINE, &[3, 1, 1, 1, 0]);
}
