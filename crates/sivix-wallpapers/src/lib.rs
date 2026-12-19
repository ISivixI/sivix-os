//! Procedural wallpapers, rendered at any resolution (4K by default) on the CPU.
//!
//! No image files ship with Sivix OS: each wallpaper is a small function of the pixel
//! position, so the exe stays tiny and every wallpaper is sharp at 4K and beyond.
//! Output is dithered (triangular noise of ±1 LSB) so smooth gradients never band.
//! Rows are split across all CPU cores; a 3840×2160 render takes a fraction of a
//! second. The same code makes the picker's thumbnails, so previews are exact.

use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Design {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
}

pub const DESIGNS: [Design; 8] = [
    Design {
        id: "aurora",
        name: "Aurora",
        dark: true,
    },
    Design {
        id: "ember",
        name: "Ember",
        dark: true,
    },
    Design {
        id: "tide",
        name: "Tide",
        dark: true,
    },
    Design {
        id: "dune",
        name: "Dune",
        dark: false,
    },
    Design {
        id: "nebula",
        name: "Nebula",
        dark: true,
    },
    Design {
        id: "glass",
        name: "Glass",
        dark: false,
    },
    Design {
        id: "midnight",
        name: "Midnight",
        dark: true,
    },
    Design {
        id: "sivix",
        name: "Sivix Red",
        dark: true,
    },
];

pub const UHD: (u32, u32) = (3840, 2160);

// --- Small math kit --------------------------------------------------------------------

type C = [f32; 3];

const fn hex(rgb: u32) -> C {
    [
        ((rgb >> 16) & 255) as f32 / 255.0,
        ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0,
    ]
}

fn mix(a: C, b: C, t: f32) -> C {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn add(a: C, b: C, k: f32) -> C {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

fn scale(a: C, k: f32) -> C {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn gauss(dx: f32, dy: f32, r: f32) -> f32 {
    (-(dx * dx + dy * dy) / (r * r)).exp()
}

fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343)
        ^ (y as u32).wrapping_mul(0xd8163841)
        ^ seed.wrapping_mul(0xcb1ab31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

/// Smooth value noise in [0, 1].
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (xf, yf) = (x - x.floor(), y - y.floor());
    let (u, v) = (xf * xf * (3.0 - 2.0 * xf), yf * yf * (3.0 - 2.0 * yf));
    let a = hash2(xi, yi, seed);
    let b = hash2(xi + 1, yi, seed);
    let c = hash2(xi, yi + 1, seed);
    let d = hash2(xi + 1, yi + 1, seed);
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut f, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp * noise(x * f, y * f, seed + o * 17);
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / norm
}

/// Inverse-distance blend of coloured points: a soft "mesh gradient".
fn mesh(x: f32, y: f32, pts: &[(f32, f32, C)], power: f32) -> C {
    let (mut acc, mut wsum) = ([0.0; 3], 0.0);
    for &(px, py, c) in pts {
        let d2 = (x - px).powi(2) + (y - py).powi(2) + 1e-4;
        let w = 1.0 / d2.powf(power);
        acc = add(acc, c, w);
        wsum += w;
    }
    scale(acc, 1.0 / wsum)
}

/// Layered hills: returns (colour, true) for the front-most layer above the pixel.
fn hills(x: f32, y: f32, px: f32, layers: &[(f32, f32, f32, f32, C)], sky: C) -> C {
    // Each layer: (base height, amplitude, frequency, phase, colour); back to front.
    let mut col = sky;
    for &(base, amp, freq, phase, c) in layers {
        let h = base
            + amp * (x * freq + phase).sin()
            + amp * 0.45 * (x * freq * 2.3 + phase * 1.7).sin()
            + amp * 0.2 * (x * freq * 5.1 + phase * 0.4).sin();
        let d = y - h; // > 0 below the ridge line
        let cover = smoothstep(-px, px, d);
        // Soft shadow the ridge casts on the layer behind it.
        let shade = (-(-d).max(0.0) / 0.035).exp() * 0.28 * (1.0 - cover);
        col = scale(col, 1.0 - shade);
        // Light catching the ridge.
        let lit = mix(
            c,
            add(c, [1.0, 1.0, 1.0], 0.12),
            (-(d.max(0.0)) / 0.05).exp(),
        );
        col = mix(col, lit, cover);
    }
    col
}

// --- The designs ---------------------------------------------------------------------

/// Colour of design `id` at (x, y), where y ∈ [0, 1] top→bottom and x ∈ [0, aspect].
/// `px` is the size of one output pixel in these units (for anti-aliasing).
fn shade(id: &str, x: f32, y: f32, aspect: f32, px: f32) -> C {
    let cx = x / aspect; // 0..1 across
    match id {
        "aurora" => {
            let mut c = mix(hex(0x05081a), hex(0x0b1838), y);
            let warp = fbm(cx * 3.0, y * 3.0, 4, 3) - 0.5;
            let bands: [(f32, C, f32); 3] = [
                (0.42, hex(0x2ec27e), 0.0),
                (0.52, hex(0x33c7de), 1.7),
                (0.60, hex(0x9a57e0), 3.1),
            ];
            for (k, (base, col, ph)) in bands.iter().enumerate() {
                let curve = base
                    + 0.09 * (cx * 4.1 + ph).sin()
                    + 0.04 * (cx * 9.3 + ph * 2.0).sin()
                    + warp * 0.08;
                let d = y - curve;
                // Curtains: sharp lower edge, long glow rising upwards.
                let fall = if d < 0.0 {
                    (d / 0.20).powi(2)
                } else {
                    (d / 0.025).powi(2)
                };
                let rays = 0.55 + 0.45 * fbm(cx * 38.0 + k as f32 * 7.0, y * 1.5, 3, 11 + k as u32);
                let i = (-fall).exp() * rays * (0.65 + 0.35 * (cx * 2.0 + ph).sin());
                c = add(c, *col, i * 0.85);
            }
            // Stars above, haze at the horizon, and dark mountains to ground it.
            let (gx, gy) = ((x / px) as i32, (y / px) as i32);
            let st = hash2(gx, gy, 77);
            if st > 0.9994 && y < 0.6 {
                c = add(c, [1.0, 1.0, 1.0], 0.35 + 0.5 * (st - 0.9994) / 0.0006);
            }
            c = add(c, hex(0x1a3a6a), smoothstep(0.55, 0.85, y) * 0.3);
            let ridges = [
                (0.80, 0.045, 5.2, 0.8, hex(0x0a1430)),
                (0.88, 0.040, 3.7, 2.9, hex(0x060c1e)),
                (0.95, 0.030, 2.6, 4.6, hex(0x03060f)),
            ];
            hills(x, y, px, &ridges, c)
        }
        "ember" => {
            let w = fbm(cx * 2.2, y * 2.2, 4, 7) - 0.5;
            let (wx, wy) = (cx + w * 0.25, y + w * 0.2);
            let base = mesh(
                wx,
                wy,
                &[
                    (0.08, 0.10, hex(0x16050a)),
                    (0.85, 0.12, hex(0x2a0710)),
                    (0.72, 0.72, hex(0xe01b24)),
                    (1.05, 1.02, hex(0xff7a1a)),
                    (0.15, 0.95, hex(0x3a0a12)),
                    (0.45, 0.45, hex(0x1c060b)),
                ],
                1.6,
            );
            let glow = gauss((wx - 0.82) * aspect, wy - 0.85, 0.45);
            add(base, hex(0xff9a4a), glow * 0.18)
        }
        "tide" => {
            let sky = mix(hex(0x0b1230), hex(0x1d4f9a), smoothstep(0.0, 0.75, y));
            let sky = add(
                sky,
                hex(0x7fb0ff),
                gauss(x - aspect * 0.72, y - 0.26, 0.16) * 0.35,
            );
            let sky = add(
                sky,
                hex(0xdce9ff),
                gauss(x - aspect * 0.72, y - 0.26, 0.045) * 0.9,
            );
            let layers = [
                (0.50, 0.040, 7.0, 0.3, hex(0x1f5fb8)),
                (0.60, 0.045, 5.5, 2.1, hex(0x194e9c)),
                (0.70, 0.050, 4.3, 4.0, hex(0x123d7d)),
                (0.80, 0.050, 3.6, 1.2, hex(0x0d2d61)),
                (0.90, 0.050, 2.9, 5.3, hex(0x081d42)),
            ];
            hills(x, y, px, &layers, sky)
        }
        "dune" => {
            let sky = mix(hex(0xfdebd0), hex(0xf6b98a), smoothstep(0.0, 0.7, y));
            let sky = add(
                sky,
                hex(0xffe2b8),
                gauss(x - aspect * 0.3, y - 0.34, 0.22) * 0.35,
            );
            let sky = add(
                sky,
                hex(0xfffaf0),
                gauss(x - aspect * 0.3, y - 0.34, 0.055) * 0.75,
            );
            let layers = [
                (0.52, 0.035, 6.0, 1.0, hex(0xf0b07a)),
                (0.62, 0.045, 4.8, 3.3, hex(0xe39a62)),
                (0.73, 0.050, 3.9, 0.5, hex(0xd4834d)),
                (0.84, 0.050, 3.1, 2.6, hex(0xc06d3c)),
                (0.94, 0.045, 2.4, 4.4, hex(0xa65a30)),
            ];
            hills(x, y, px, &layers, sky)
        }
        "nebula" => {
            let q = fbm(cx * 2.5, y * 2.5, 5, 21);
            let r = fbm(cx * 2.5 + q * 1.8, y * 2.5 + q * 1.4, 5, 33);
            let t = smoothstep(0.30, 0.72, r);
            let mut c = mix(hex(0x06040f), hex(0x3b1670), t);
            c = mix(c, hex(0xe0559f), smoothstep(0.55, 0.80, r) * 0.85);
            c = mix(c, hex(0xffc2d9), smoothstep(0.74, 0.90, r) * 0.6);
            c = add(
                c,
                hex(0x3d7bff),
                smoothstep(0.55, 0.85, q) * smoothstep(0.35, 0.6, r) * 0.35,
            );
            // Stars: rare bright points sized to the output resolution.
            let (gx, gy) = ((x / px) as i32, (y / px) as i32);
            let s = hash2(gx, gy, 99);
            if s > 0.9992 {
                let b = (s - 0.9992) / 0.0008;
                c = add(c, [1.0, 1.0, 1.0], 0.5 + 0.5 * b);
            }
            c
        }
        "glass" => {
            let w = fbm(cx * 1.8, y * 1.8, 3, 5) - 0.5;
            mesh(
                cx + w * 0.3,
                y + w * 0.3,
                &[
                    (0.10, 0.15, hex(0xffd6e6)),
                    (0.55, 0.05, hex(0xcfe4ff)),
                    (0.95, 0.25, hex(0xd9ccff)),
                    (0.25, 0.85, hex(0xfff0c4)),
                    (0.80, 0.90, hex(0xc4f1e2)),
                    (0.50, 0.50, hex(0xf7f4ff)),
                ],
                1.4,
            )
        }
        "midnight" => {
            let mut c = mix(hex(0x0c0d14), hex(0x07070b), y);
            c = add(
                c,
                hex(0x1c71d8),
                gauss(x - aspect * 0.12, y - 0.95, 0.75) * 0.42,
            );
            c = add(
                c,
                hex(0x8a3fd0),
                gauss(x - aspect * 0.95, y - 0.05, 0.6) * 0.25,
            );
            let vign = smoothstep(
                0.4,
                1.2,
                ((cx - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt() * 1.4,
            );
            scale(c, 1.0 - vign * 0.35)
        }
        _ => {
            // "sivix": brand red, diagonal, with soft flowing ribbons.
            let d = (cx * 0.6 + y * 0.8) / 1.4;
            let mut c = mix(hex(0xf0353c), hex(0x5a0610), smoothstep(0.0, 1.0, d));
            for k in 0..3 {
                let kf = k as f32;
                let curve =
                    0.35 + 0.22 * kf + 0.12 * (cx * TAU * 0.6 + kf * 1.3).sin() - (cx - 0.5) * 0.35;
                let dist = y - curve;
                let band = (-(dist / (0.05 + 0.02 * kf)).powi(2)).exp();
                c = add(c, hex(0xffffff), band * (0.07 - kf * 0.015));
                c = scale(
                    c,
                    1.0 - smoothstep(0.0, 0.09, dist) * (1.0 - smoothstep(0.09, 0.3, dist)) * 0.08,
                );
            }
            c
        }
    }
}

/// Renders `id` at `w`×`h` into opaque BGRA bytes (what Windows/WIC and Direct2D want).
pub fn render_bgra(id: &str, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let aspect = w as f32 / h as f32;
    let px = 1.0 / h as f32;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 32);
    let rows_per = (h as usize).div_ceil(threads);
    std::thread::scope(|s| {
        for (chunk_i, chunk) in out.chunks_mut(rows_per * w as usize * 4).enumerate() {
            s.spawn(move || {
                let y0 = chunk_i * rows_per;
                for (r, row) in chunk.chunks_mut(w as usize * 4).enumerate() {
                    let yi = (y0 + r) as u32;
                    let y = (yi as f32 + 0.5) * px;
                    for xi in 0..w {
                        let x = (xi as f32 + 0.5) * px;
                        let c = shade(id, x, y, aspect, px);
                        // Triangular dither, different per channel: no banding, no pattern.
                        let o = (xi * 4) as usize;
                        for (ch, &v) in [c[2], c[1], c[0]].iter().enumerate() {
                            let n = hash2(xi as i32, yi as i32, 1 + ch as u32)
                                - hash2(xi as i32, yi as i32, 7 + ch as u32);
                            row[o + ch] =
                                (v.clamp(0.0, 1.0) * 255.0 + n * 0.9 + 0.5).clamp(0.0, 255.0) as u8;
                        }
                        row[o + 3] = 255;
                    }
                }
            });
        }
    });
    out
}

/// A soft round glow of `rgb` (0xRRGGBB) with peak alpha `alpha`, premultiplied BGRA,
/// dithered — used for the setup's backdrop light.
pub fn glow_bgra(size: u32, rgb: u32, alpha: f32) -> Vec<u8> {
    let c = hex(rgb);
    let mut out = vec![0u8; (size * size * 4) as usize];
    let r = size as f32 / 2.0;
    for yi in 0..size {
        for xi in 0..size {
            let (dx, dy) = ((xi as f32 + 0.5 - r) / r, (yi as f32 + 0.5 - r) / r);
            // Gaussian that reaches ~0 exactly at the edge (no visible rim).
            let d2 = dx * dx + dy * dy;
            let a = alpha * (-d2 * 3.2).exp() * smoothstep(1.0, 0.82, d2.sqrt());
            let n = hash2(xi as i32, yi as i32, 5) - hash2(xi as i32, yi as i32, 9);
            let o = ((yi * size + xi) * 4) as usize;
            let q = |v: f32| (v * a * 255.0 + n * 0.9 + 0.5).clamp(0.0, 255.0) as u8;
            out[o] = q(c[2]);
            out[o + 1] = q(c[1]);
            out[o + 2] = q(c[0]);
            out[o + 3] = (a * 255.0 + n * 0.9 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// A vertical backdrop gradient (opaque, dithered BGRA).
pub fn gradient_bgra(w: u32, h: u32, top: u32, bottom: u32) -> Vec<u8> {
    let (t, b) = (hex(top), hex(bottom));
    let mut out = vec![0u8; (w * h * 4) as usize];
    for yi in 0..h {
        let c = mix(t, b, smoothstep(0.0, 1.0, yi as f32 / h.max(1) as f32));
        for xi in 0..w {
            let o = ((yi * w + xi) * 4) as usize;
            for (ch, &v) in [c[2], c[1], c[0]].iter().enumerate() {
                let n = hash2(xi as i32, yi as i32, 3 + ch as u32)
                    - hash2(xi as i32, yi as i32, 13 + ch as u32);
                out[o + ch] = (v * 255.0 + n * 0.9 + 0.5).clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_design_renders_opaque_and_varied() {
        for d in DESIGNS {
            let px = render_bgra(d.id, 64, 36);
            assert_eq!(px.len(), 64 * 36 * 4);
            assert!(px.chunks(4).all(|p| p[3] == 255), "{}", d.id);
            let first = &px[0..3];
            assert!(px.chunks(4).any(|p| &p[0..3] != first), "{} is flat", d.id);
        }
    }

    #[test]
    fn dither_breaks_up_bands() {
        // A very slow gradient must not produce long runs of identical rows.
        let px = gradient_bgra(32, 512, 0x101014, 0x16161c);
        let row = |y: usize| px[y * 32 * 4..(y + 1) * 32 * 4].to_vec();
        let identical = (1..512).filter(|&y| row(y) == row(y - 1)).count();
        assert!(identical < 16, "{identical} identical neighbouring rows");
    }

    #[test]
    fn glow_has_no_rim() {
        let g = glow_bgra(200, 0x3584e4, 0.3);
        let edge_alpha = g[((100 * 200 + 199) * 4 + 3) as usize];
        assert!(edge_alpha <= 2, "edge alpha {edge_alpha}");
    }
}
