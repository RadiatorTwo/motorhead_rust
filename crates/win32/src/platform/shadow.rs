//! Sun shadows from the world scene (`scene`): cascaded shadow maps rendered before the race's
//! 3D, looked up by Glide's fragment shader.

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

/// World to the light's clip space for one cascade (rows; x, y, z in -1..1): an orthographic
/// view along the sunlight around the sphere holding `corners`, its window moved by whole
/// texels only (no swimming), reaching `CASTERS_BEHIND` towards the sun.
pub fn light_matrix(sun: [f32; 3], corners: &[[f32; 3]; 8], size: u32) -> [[f32; 4]; 4] {
    let z = normalize(sun.map(|v| -v));
    let up = if z[1].abs() < 0.99 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let x = normalize(cross(up, z));
    let y = cross(z, x);
    let mut c = [0.0f32; 3];
    for p in corners {
        for k in 0..3 {
            c[k] += p[k] / 8.0;
        }
    }
    let r = corners
        .iter()
        .map(|p| dot([p[0] - c[0], p[1] - c[1], p[2] - c[2]], [p[0] - c[0], p[1] - c[1], p[2] - c[2]]))
        .fold(0.0f32, f32::max)
        .sqrt();
    // a little larger, so that the snapped window still holds the sphere
    let h = (r * 16.0).ceil() / 16.0 * size as f32 / (size as f32 - 2.0);
    let texel = 2.0 * h / size as f32;
    let snap = |v: f32| (v / texel).round() * texel;
    let (cx, cy, cz) = (snap(dot(c, x)), snap(dot(c, y)), dot(c, z));
    let (zn, zf) = (cz - h - CASTERS_BEHIND, cz + h);
    let zs = 2.0 / (zf - zn);
    [
        [x[0] / h, x[1] / h, x[2] / h, -cx / h],
        [y[0] / h, y[1] / h, y[2] / h, -cy / h],
        [z[0] * zs, z[1] * zs, z[2] * zs, -(zf + zn) / (zf - zn)],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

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
