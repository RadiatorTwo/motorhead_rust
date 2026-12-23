//! Sun shadows from the world scene (`scene`): cascaded shadow maps rendered before the race's
//! 3D, looked up by Glide's fragment shader.

use super::gl::{compile, uniform};
use super::scene::{self, Camera, Placement, Screen, view_position, world_from_view};
use glow::HasContext;
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// A quality step: the maps' size, cascades, PCF taps per side.
#[derive(Clone, Copy, Debug)]
pub struct Quality {
    pub size: u32,
    pub cascades: u32,
    pub pcf: u32,
}

/// Low, Medium, High.
pub const QUALITY: [Quality; 3] = [
    Quality { size: 1024, cascades: 2, pcf: 2 },
    Quality { size: 2048, cascades: 3, pcf: 3 },
    Quality { size: 4096, cascades: 4, pcf: 5 },
];

/// How far from the camera shadows reach: world units (a car is about 5 long; the camera's
/// own far plane, 10 000, would spread the cascades' texels too thin).
const DISTANCE: f32 = 300.0;

/// How far behind a cascade's view (towards the sun) casters are still drawn: world units.
const CASTERS_BEHIND: f32 = 400.0;

/// The view depths where the cascades meet: n + 1 values from near to far, a mix of
/// logarithmic (lambda 1) and even (0) steps.
pub fn cascade_splits(near: f32, far: f32, n: u32, lambda: f32) -> Vec<f32> {
    (0..=n)
        .map(|i| {
            if i == 0 {
                return near;
            }
            let t = i as f32 / n as f32;
            lambda * near * (far / near).powf(t) + (1.0 - lambda) * (near + (far - near) * t)
        })
        .collect()
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    a.map(|v| v / l)
}

/// The sphere around `corners`: centre and radius.
fn sphere(corners: &[[f32; 3]; 8]) -> ([f32; 3], f32) {
    let mut c = [0.0f32; 3];
    for p in corners {
        for k in 0..3 {
            c[k] += p[k] / 8.0;
        }
    }
    let r = corners
        .iter()
        .map(|p| {
            let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
            dot(d, d)
        })
        .fold(0.0f32, f32::max)
        .sqrt();
    (c, r)
}

/// A cascade's window as the sun sees it: the light's axes (z along the sunlight), the
/// window's centre on them (x and y on whole texels) and its half width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    sun: [f32; 3],
    axes: [[f32; 3]; 3],
    center: [f32; 3],
    h: f32,
}

impl Window {
    /// The window around the sphere (`c`, `r`) on a map of `size` texels.
    fn new(sun: [f32; 3], c: [f32; 3], r: f32, size: u32) -> Window {
        let z = normalize(sun.map(|v| -v));
        let up = if z[1].abs() < 0.99 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        let x = normalize(cross(up, z));
        let y = cross(z, x);
        // a little larger, so that the snapped window still holds the sphere
        let h = (r * 16.0).ceil() / 16.0 * size as f32 / (size as f32 - 2.0);
        let texel = 2.0 * h / size as f32;
        let snap = |v: f32| (v / texel).round() * texel;
        Window { sun, axes: [x, y, z], center: [snap(dot(c, x)), snap(dot(c, y)), dot(c, z)], h }
    }

    /// The sphere (`c`, `r`) lies inside, under the same sun.
    fn holds(&self, sun: [f32; 3], c: [f32; 3], r: f32) -> bool {
        sun == self.sun && (0..3).all(|k| (dot(c, self.axes[k]) - self.center[k]).abs() + r <= self.h)
    }

    /// World to the light's clip space (rows; x, y, z in -1..1), reaching `CASTERS_BEHIND`
    /// towards the sun.
    fn matrix(&self) -> [[f32; 4]; 4] {
        let ([x, y, z], [cx, cy, cz], h) = (self.axes, self.center, self.h);
        let (zn, zf) = (cz - h - CASTERS_BEHIND, cz + h);
        let zs = 2.0 / (zf - zn);
        [
            [x[0] / h, x[1] / h, x[2] / h, -cx / h],
            [y[0] / h, y[1] / h, y[2] / h, -cy / h],
            [z[0] * zs, z[1] * zs, z[2] * zs, -(zf + zn) / (zf - zn)],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }
}

/// World to the light's clip space for one cascade (rows; x, y, z in -1..1): an orthographic
/// view along the sunlight around the sphere holding `corners`, its window moved by whole
/// texels only (no swimming), reaching `CASTERS_BEHIND` towards the sun.
pub fn light_matrix(sun: [f32; 3], corners: &[[f32; 3]; 8], size: u32) -> [[f32; 4]; 4] {
    let (c, r) = sphere(corners);
    Window::new(sun, c, r, size).matrix()
}

/// The static map's window is this much larger than the cascade's sphere: it is drawn again
/// only when the camera has moved out of it.
const MARGIN: f32 = 1.25;

/// The cascades' corners in world space: for each split pair, the camera's view between the
/// two depths (the screen's corners, the projection's centre in the middle).
fn cascade_corners(c: &Camera, s: &Screen, splits: &[f32]) -> Vec<[[f32; 3]; 8]> {
    let (w, h) = (2.0 * s.center[0], 2.0 * s.center[1]);
    splits
        .windows(2)
        .map(|d| {
            std::array::from_fn(|i| {
                let px = if i & 1 == 0 { 0.0 } else { w };
                let py = if i & 2 == 0 { 0.0 } else { h };
                let depth = d[i >> 2];
                world_from_view(c, view_position(px, py, depth, s))
            })
        })
        .collect()
}

/// The Shadows setting: 0 off, 1..3 Low, Medium, High (an index into `QUALITY` plus one).
static SHADOWS: AtomicU32 = AtomicU32::new(3);

/// A saved or given value as a setting: anything but 0..3 is the default, High.
fn shadows_from(v: Option<u32>) -> u32 {
    v.filter(|&n| n <= QUALITY.len() as u32).unwrap_or(3)
}

/// The saved choice (REG_DWORD `Shadows`, default 3, High); `<PREFIX>_SHADOWS=<n>` overrides
/// it.
pub fn shadows() -> u32 {
    if let Some(n) = recomp::config::env("SHADOWS").and_then(|v| v.parse().ok()) {
        return shadows_from(Some(n));
    }
    shadows_from(
        super::advapi32::value("", "Shadows")
            .and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?))),
    )
}

/// Preferences' OK: saved, and used from the next picture on.
pub fn set_shadows(n: u32) {
    super::advapi32::set_value("", "Shadows", 4, &n.to_le_bytes());
    SHADOWS.store(shadows_from(Some(n)), Ordering::Relaxed);
}

/// At start, after the EXE is loaded.
pub fn init() {
    SHADOWS.store(shadows(), Ordering::Relaxed);
}

/// The quality chosen, None: no shadows (Off).
pub fn quality() -> Option<Quality> {
    let n = SHADOWS.load(Ordering::Relaxed) as usize;
    QUALITY.get(n.checked_sub(1)?).copied()
}

/// What the shader needs of this picture's maps.
#[derive(Clone, Debug)]
pub struct ShadowMaps {
    /// depth, one layer per cascade, compared on lookup (sampler2DArrayShadow)
    pub texture: glow::Texture,
    /// world to each cascade's map (rows; x, y, z in -1..1)
    pub matrices: Vec<[[f32; 4]; 4]>,
    /// the view depths where the cascades meet (cascades + 1)
    pub splits: Vec<f32>,
    /// per cascade, the receiver's bias in map depth (`BIAS_TEXELS` of its texels)
    pub bias: Vec<f32>,
    pub size: u32,
    pub pcf: u32,
}

/// The maps of one quality: the static casters' (kept while each cascade's window holds) and
/// the working ones (the static copied, the cars drawn over).
struct Maps {
    size: u32,
    cascades: u32,
    cache: glow::Texture,
    working: glow::Texture,
    /// per cascade, the window its static map was drawn for
    kept: Vec<Option<Window>>,
    /// the scene's world they were drawn of
    generation: u64,
}

struct Shadow {
    program: glow::Program,
    maps: Option<Maps>,
    pictures: u64,
}

// GL names only, used with a context current on the calling thread
unsafe impl Send for Shadow {}

static SHADOW: Mutex<Option<Shadow>> = Mutex::new(None);

thread_local! {
    /// What contexts do not share: a vertex array and two framebuffers (draw, copy).
    static LOCAL: Cell<Option<(glow::VertexArray, [glow::Framebuffer; 2])>> = const { Cell::new(None) };
}

const VS: &str = "
layout(location = 0) in vec3 pos;
uniform mat4 light;
uniform vec3 axes[4];
void main() {
    vec3 w = pos.x * axes[0] + pos.y * axes[1] + pos.z * axes[2] + axes[3];
    gl_Position = light * vec4(w, 1.0);
}
";
const FS: &str = "void main() {}\n";

unsafe fn depth_array(gl: &glow::Context, size: u32, n: u32, compare: bool) -> glow::Texture {
    unsafe {
        let t = gl.create_texture().expect("GL texture");
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(t));
        gl.tex_storage_3d(
            glow::TEXTURE_2D_ARRAY,
            1,
            glow::DEPTH_COMPONENT32F,
            size as i32,
            size as i32,
            n as i32,
        );
        let f = if compare { glow::LINEAR } else { glow::NEAREST } as i32;
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, f),
            (glow::TEXTURE_MAG_FILTER, f),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, p, v);
        }
        if compare {
            gl.tex_parameter_i32(
                glow::TEXTURE_2D_ARRAY,
                glow::TEXTURE_COMPARE_MODE,
                glow::COMPARE_REF_TO_TEXTURE as i32,
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D_ARRAY, glow::TEXTURE_COMPARE_FUNC, glow::LEQUAL as i32);
        }
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
        t
    }
}

/// A 1x1 map of one cascade, bound for the shader's shadow sampler while no maps are drawn
/// (Off, menus): with none bound (an AMD driver) rec1 ran at 268 instead of 397 fps, slower than
/// with shadows on.
pub fn idle_map(gl: &glow::Context) -> glow::Texture {
    thread_local! { static IDLE: Cell<Option<glow::Texture>> = const { Cell::new(None) }; }
    IDLE.with(|c| {
        *c.get().get_or_insert_with(|| {
            let t = unsafe { depth_array(gl, 1, 1, true) };
            c.set(Some(t));
            t
        })
    })
}

/// The calling thread's vertex array and framebuffers.
fn local(gl: &glow::Context) -> (glow::VertexArray, [glow::Framebuffer; 2]) {
    LOCAL.with(|l| {
        if let Some(v) = l.get() {
            return v;
        }
        unsafe {
            let vao = gl.create_vertex_array().expect("GL vertex array");
            let fbo = || {
                let f = gl.create_framebuffer().expect("GL framebuffer");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.draw_buffer(glow::NONE);
                gl.read_buffer(glow::NONE);
                f
            };
            let v = (vao, [fbo(), fbo()]);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            l.set(Some(v));
            v
        }
    })
}

/// Draw `meshes` (each with its placement) into the bound framebuffer.
unsafe fn draw(
    gl: &glow::Context,
    program: glow::Program,
    light: &[[f32; 4]; 4],
    meshes: impl Iterator<Item = (glow::Buffer, glow::Buffer, i32, [f32; 12])>,
) {
    unsafe {
        let flat: Vec<f32> = light.iter().flatten().copied().collect();
        gl.uniform_matrix_4_f32_slice(uniform(gl, program, "light").as_ref(), true, &flat);
        let axes = uniform(gl, program, "axes");
        for (vbo, ibo, count, m) in meshes {
            gl.uniform_3_f32_slice(axes.as_ref(), &m);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 12, 0);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo));
            gl.draw_elements(glow::TRIANGLES, count, glow::UNSIGNED_INT, 0);
        }
    }
}

/// This picture's shadow maps (on the thread drawing the race, before its 3D): the cascades
/// around the camera's view, the static casters from the kept maps (drawn again where a
/// cascade's window no longer holds its view), the moving ones over them. None without a
/// world or a camera. GL state left: no framebuffer, program or vertex array bound, depth test
/// off, depth writes on; the viewport as it was.
pub fn render(gl: &glow::Context, q: &Quality) -> Option<ShadowMaps> {
    let frame = scene::frame()?;
    let cam = frame.camera;
    if cam.far <= cam.near || cam.near <= 0.0 || frame.screen.scale[0] == 0.0 {
        return None;
    }
    let gpu = scene::GPU.lock().unwrap();
    let gpu = gpu.as_ref().filter(|g| !g.meshes.is_empty())?;
    let mut shadow = SHADOW.lock().unwrap();
    let shadow = shadow.get_or_insert_with(|| Shadow {
        program: compile(gl, VS, FS),
        maps: None,
        pictures: 0,
    });
    let (vao, [fbo, copy]) = local(gl);
    unsafe {
        if shadow.maps.as_ref().is_some_and(|m| m.size != q.size || m.cascades != q.cascades) {
            let m = shadow.maps.take().unwrap();
            gl.delete_texture(m.cache);
            gl.delete_texture(m.working);
        }
        let maps = shadow.maps.get_or_insert_with(|| Maps {
            size: q.size,
            cascades: q.cascades,
            cache: depth_array(gl, q.size, q.cascades, false),
            working: depth_array(gl, q.size, q.cascades, true),
            kept: vec![None; q.cascades as usize],
            generation: u64::MAX,
        });
        if maps.generation != gpu.generation {
            maps.kept.iter_mut().for_each(|k| *k = None);
            maps.generation = gpu.generation;
        }
        let splits = cascade_splits(cam.near, cam.far.min(DISTANCE), q.cascades, 0.75);
        let corners = cascade_corners(&cam, &frame.screen, &splits);
        let mut viewport = [0i32; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        gl.use_program(Some(shadow.program));
        gl.bind_vertex_array(Some(vao));
        gl.enable_vertex_attrib_array(0);
        gl.viewport(0, 0, q.size as i32, q.size as i32);
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
        gl.disable(glow::CULL_FACE);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LESS);
        gl.depth_mask(true);
        // casters nearer the sun than the window's near plane: flattened onto it, not cut
        gl.enable(glow::DEPTH_CLAMP);
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(2.0, 4.0);
        let s = q.size as i32;
        let mut matrices = Vec::with_capacity(corners.len());
        for (i, cs) in corners.iter().enumerate() {
            let (c, r) = sphere(cs);
            let kept = &mut maps.kept[i];
            if !kept.is_some_and(|w| w.holds(frame.sun, c, r) && w.h <= 2.0 * MARGIN * r) {
                let w = Window::new(frame.sun, c, MARGIN * r, q.size);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_layer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_ATTACHMENT,
                    Some(maps.cache),
                    0,
                    i as i32,
                );
                gl.clear_depth_f32(1.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
                let statics = gpu.meshes.iter().filter(|m| m.casts).filter_map(|m| match m.placement {
                    Placement::Static(t) => Some((m.vbo, m.ibo, m.count, t)),
                    Placement::Dynamic => None,
                });
                draw(gl, shadow.program, &w.matrix(), statics);
                *kept = Some(w);
            }
            let light = kept.unwrap().matrix();
            // the static map copied, the moving casters drawn over it
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_layer(
                glow::READ_FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                Some(maps.cache),
                0,
                i as i32,
            );
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(copy));
            gl.framebuffer_texture_layer(
                glow::DRAW_FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                Some(maps.working),
                0,
                i as i32,
            );
            gl.blit_framebuffer(0, 0, s, s, 0, 0, s, s, glow::DEPTH_BUFFER_BIT, glow::NEAREST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(copy));
            let moving = gpu.meshes.iter().filter(|m| m.casts).filter_map(|m| {
                let t = frame.matrices.iter().find(|(id, _)| *id == m.id)?.1;
                matches!(m.placement, Placement::Dynamic).then_some((m.vbo, m.ibo, m.count, t))
            });
            draw(gl, shadow.program, &light, moving);
            matrices.push(light);
        }
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.disable(glow::DEPTH_CLAMP);
        gl.disable(glow::DEPTH_TEST);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.bind_vertex_array(None);
        gl.use_program(None);
        gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
        shadow.pictures += 1;
        if shadow.pictures == SHOT_AT {
            if let Some(path) = recomp::config::env("SHADOW_SHOT") {
                shot(gl, copy, maps, &path);
            }
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        let bias = matrices.iter().map(|m| receiver_bias(m, q.size)).collect();
        Some(ShadowMaps {
            texture: maps.working,
            matrices,
            splits,
            bias,
            size: q.size,
            pcf: q.pcf,
        })
    }
}

/// How much a shadow darkens: the colour times 1 - STRENGTH in full shadow.
pub const STRENGTH: f32 = 0.45;

/// The receiver's bias: this many of a cascade's texels (in world units) towards the sun.
const BIAS_TEXELS: f32 = 1.5;

/// `BIAS_TEXELS` of the map whose light matrix is `m` in its depth (0..1).
fn receiver_bias(m: &[[f32; 4]; 4], size: u32) -> f32 {
    let len = |r: &[f32; 4]| (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
    // x: 1 / h a world unit; z: 2 / (far - near), half of it in depth 0..1
    let texel = 2.0 / (len(&m[0]) * size as f32);
    BIAS_TEXELS * texel * len(&m[2]) / 2.0
}

/// Whether a batch of the race's 3D takes shadows: drawn with depth, and not a face lost in the
/// fog. From 0.7 of the view's distance on the game paints faces in the bare fog colour, with
/// Glide's fog off, faded into the sky by alpha (Render_Polygons' `far`, lists 0x520f24 and
/// 0x520f28): darkened, they stood before the fog as dark shapes (issue #28). Light added on
/// (one + one: the cars' gloss), also drawn without fog, keeps its shadow. `fog` is grFogMode,
/// `blend` grAlphaBlendFunction's colour factors.
pub fn takes_shadow(depth: bool, fog: u32, blend: (u32, u32)) -> bool {
    depth && (fog & 0xff != 0 || blend == (4, 4))
}

/// The shader's lookup for one tap (the same lines as in Glide's fragment shader): 1 lit, 0 in
/// shadow. A pixel without depth (`depth_mode` 0) or without a w is lit; `receiver` is the
/// pixel's depth in the map, `map` the depth stored there.
pub fn shade(depth_mode: i32, w: f32, receiver: f32, map: f32, bias: f32) -> f32 {
    if depth_mode == 0 || w <= 0.0 {
        return 1.0;
    }
    if receiver - bias <= map { 1.0 } else { 0.0 }
}

/// The picture of a race `MOTORHEAD_SHADOW_SHOT` (test switch) takes cascade 0 at: the cars
/// off the grid by then.
const SHOT_AT: u64 = 600;

/// Cascade 0's working map as a grey PNG (near the sun dark; nothing drawn white).
unsafe fn shot(gl: &glow::Context, fbo: glow::Framebuffer, maps: &Maps, path: &str) {
    let n = maps.size as usize;
    let mut d = vec![0f32; n * n];
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_layer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, Some(maps.working), 0, 0);
        let bytes = std::slice::from_raw_parts_mut(d.as_mut_ptr() as *mut u8, n * n * 4);
        gl.read_pixels(
            0,
            0,
            n as i32,
            n as i32,
            glow::DEPTH_COMPONENT,
            glow::FLOAT,
            glow::PixelPackData::Slice(Some(bytes)),
        );
    }
    let (lo, hi) = d
        .iter()
        .filter(|&&v| v < 1.0)
        .fold((1f32, 0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let grey: Vec<u8> = d
        .chunks(n)
        .rev()
        .flatten()
        .map(|&v| if v >= 1.0 { 255 } else { ((v - lo) / (hi - lo).max(1e-6) * 230.0) as u8 })
        .collect();
    let r = std::fs::File::create(path).map_err(|e| e.to_string()).and_then(|f| {
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), n as u32, n as u32);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()
            .and_then(|mut w| w.write_image_data(&grey))
            .map_err(|e| e.to_string())
    });
    match r {
        Ok(()) => eprintln!("shadow: cascade 0 ({n}x{n}, depth {lo}..{hi}) into {path}"),
        Err(e) => eprintln!("shadow: {path}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadows_default_high() {
        assert_eq!(shadows_from(None), 3);
        assert_eq!(shadows_from(Some(7)), 3);
        assert_eq!(shadows_from(Some(1)), 1);
        assert_eq!(shadows_from(Some(0)), 0);
    }

    #[test]
    fn cascade_splits_monotonic() {
        for n in 1..=4 {
            let s = cascade_splits(0.5, 1000.0, n, 0.75);
            assert_eq!(s.len(), n as usize + 1);
            assert_eq!(s[0], 0.5);
            assert!((s[n as usize] - 1000.0).abs() < 1e-3);
            assert!(s.windows(2).all(|w| w[0] < w[1]), "{s:?}");
        }
    }

    fn cube(c: [f32; 3], h: f32) -> [[f32; 3]; 8] {
        std::array::from_fn(|i| {
            let s = |b: usize| if i >> b & 1 == 1 { h } else { -h };
            [c[0] + s(0), c[1] + s(1), c[2] + s(2)]
        })
    }

    fn apply(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    const SUN: [f32; 3] = [0.5416752, 0.64278764, -0.5416752];

    #[test]
    fn light_matrix_contains_corners() {
        let corners = cube([12.0, -30.0, 240.0], 40.0);
        let m = light_matrix(SUN, &corners, 2048);
        for c in corners {
            let p = apply(&m, c);
            assert!(p.iter().all(|v| (-1.0..=1.0).contains(v)), "{c:?} -> {p:?}");
        }
    }

    /// The static map's window (MARGIN times the sphere) holds the cascade while the camera
    /// moves less than a quarter of its radius, then it is drawn again.
    #[test]
    fn kept_window_holds_until_margin() {
        let (c, r) = ([12.0, -30.0, 240.0], 40.0);
        let w = Window::new(SUN, c, MARGIN * r, 2048);
        let x = w.axes[0];
        let moved = |d: f32| [c[0] + d * x[0], c[1] + d * x[1], c[2] + d * x[2]];
        assert!(w.holds(SUN, c, r));
        assert!(w.holds(SUN, moved(0.2 * r), r));
        assert!(!w.holds(SUN, moved(0.3 * r), r));
        assert!(!w.holds([0.0, 1.0, 0.0], c, r));
    }

    /// Pixels drawn without depth (sky, halos, the HUD) are never shadowed.
    #[test]
    fn depth_off_unshadowed() {
        assert_eq!(shade(0, 10.0, 0.9, 0.1, 0.0), 1.0);
        assert_eq!(shade(2, 10.0, 0.9, 0.1, 0.0), 0.0);
    }

    /// Faces painted in the fog's colour (no Glide fog, blended by alpha) stay as they are;
    /// fogged faces and light added on take shadows, nothing without depth does.
    #[test]
    fn fog_coloured_faces_unshadowed() {
        assert!(takes_shadow(true, 1, (4, 0)));
        assert!(takes_shadow(true, 1, (1, 5)));
        assert!(takes_shadow(true, 0, (4, 4)));
        assert!(!takes_shadow(true, 0, (5, 1)));
        assert!(!takes_shadow(true, 0, (1, 5)));
        assert!(!takes_shadow(false, 1, (4, 0)));
    }

    /// A surface sampled against its own depth (stored a little off by the map's rounding and
    /// the caster's offset) is lit: within the bias.
    #[test]
    fn shadow_bias_no_self_shadow() {
        let m = light_matrix(SUN, &cube([0.0; 3], 40.0), 2048);
        let bias = receiver_bias(&m, 2048);
        assert!(bias > 0.0 && bias < 0.01, "{bias}");
        let d = 0.5;
        assert_eq!(shade(2, 10.0, d + 0.5 * bias, d, bias), 1.0);
        assert_eq!(shade(2, 10.0, d + 2.0 * bias, d, bias), 0.0);
    }

    /// The cascades' corners lie at their split depths in front of the camera.
    #[test]
    fn cascade_corners_at_split_depths() {
        let cam = Camera {
            rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            place: [5.0, 0.0, 0.0],
            focal: 1.0,
            aspect: 0.75,
            near: 1.0,
            far: 100.0,
        };
        let s = Screen { center: [320.0, 240.0], scale: [320.0, -320.0] };
        let c = cascade_corners(&cam, &s, &[1.0, 10.0, 100.0]);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0][0], [4.0, 0.75, 1.0]);
        assert_eq!(c[1][7], [105.0, -75.0, 100.0]);
    }

    /// The window moves by whole texels only: a quarter texel's move keeps the matrix.
    #[test]
    fn light_matrix_snaps() {
        let size = 2048;
        let a = light_matrix(SUN, &cube([0.0; 3], 40.0), size);
        let texel = 2.0 / (a[0][0].hypot(a[0][1]).hypot(a[0][2]) * size as f32);
        let d = 0.25 * texel / 3f32.sqrt();
        let b = light_matrix(SUN, &cube([d, d, d], 40.0), size);
        for r in 0..2 {
            for k in 0..4 {
                assert!((a[r][k] - b[r][k]).abs() < 1e-6, "row {r}: {:?} {:?}", a[r], b[r]);
            }
        }
    }
}
