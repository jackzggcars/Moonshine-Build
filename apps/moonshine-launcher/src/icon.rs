//! The launcher's icon, drawn rather than shipped as a picture: the F10
//! menu's jug (`moonshine-hle` `settings/look.rs` `jug`) in white on a
//! rounded square in the logo's gradient. Used for the window (`app.rs`)
//! and, through `build.rs`, for the program file's own icon. No
//! dependencies, so `build.rs` can include it as it is.

/// Night blue at the top left to pink at the bottom right (the F10 menu's corners).
const TOP_LEFT: [f32; 3] = [0x1E as f32, 0x34 as f32, 0xB8 as f32];
const BOTTOM_RIGHT: [f32; 3] = [0xD2 as f32, 0x3A as f32, 0x90 as f32];
const MIDDLE: [f32; 3] = [0x6A as f32, 0x34 as f32, 0xB8 as f32];

/// A `size` x `size` RGBA picture, rows top first.
pub fn rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    // 4 x 4 samples a pixel smooth the edges.
    const SS: u32 = 4;
    for py in 0..size {
        for px in 0..size {
            let (mut bg, mut jug) = (0.0f32, 0.0f32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = (px as f32 + (sx as f32 + 0.5) / SS as f32) / n;
                    let y = (py as f32 + (sy as f32 + 0.5) / SS as f32) / n;
                    if square(x, y) <= 0.0 {
                        bg += 1.0;
                        if jug_sdf(x, y) <= 0.0 {
                            jug += 1.0;
                        }
                    }
                }
            }
            let total = (SS * SS) as f32;
            let (bg, jug) = (bg / total, jug / total);
            let t = ((px + py) as f32 / (2.0 * n - 2.0).max(1.0)).clamp(0.0, 1.0);
            let base = if t < 0.5 {
                mix(TOP_LEFT, MIDDLE, t * 2.0)
            } else {
                mix(MIDDLE, BOTTOM_RIGHT, t * 2.0 - 1.0)
            };
            // White over the gradient by the jug's share of the pixel's covered part.
            let w = if bg > 0.0 { jug / bg } else { 0.0 };
            for c in base.iter().map(|&c| c + (255.0 - c) * w) {
                out.push(c.round().clamp(0.0, 255.0) as u8);
            }
            out.push((bg * 255.0).round() as u8);
        }
    }
    out
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// The rounded square, in units of the icon (0..1); negative inside.
fn square(x: f32, y: f32) -> f32 {
    rounded(x, y, (0.03, 0.03), (0.97, 0.97), 0.2)
}

fn rounded(px: f32, py: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32), r: f32) -> f32 {
    let (cx, cy) = ((ax + bx) / 2.0, (ay + by) / 2.0);
    let (hx, hy) = ((bx - ax) / 2.0 - r, (by - ay) / 2.0 - r);
    let (qx, qy) = ((px - cx).abs() - hx, (py - cy).abs() - hy);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// The jug, in units of the icon; negative inside. Its shapes are the F10
/// menu's, in the logo's units (x 345..680, y 210..810), scaled to 70% of the icon's height.
fn jug_sdf(x: f32, y: f32) -> f32 {
    let s = 0.70 / 600.0;
    // The logo's units of (x, y), the jug centred.
    let lx = (x - 0.5) / s + 512.0;
    let ly = (y - 0.5) / s + 510.0;
    let r = |a: (f32, f32), b: (f32, f32), rad: f32| rounded(lx, ly, a, b, rad);
    let cork = r((470.0, 212.0), (555.0, 268.0), 6.0);
    let collar = r((452.0, 255.0), (572.0, 302.0), 10.0);
    let neck = r((468.0, 292.0), (556.0, 372.0), 4.0);
    let (ex, ey, erx, ery) = (512.0, 470.0, 168.0, 150.0);
    let k = ((lx - ex) / erx).powi(2) + ((ly - ey) / ery).powi(2);
    let shoulders = ((k.sqrt() - 1.0) * erx.min(ery)).max(ly - 466.0);
    let (hx, hy) = (617.0, 352.0);
    let handle = (((lx - hx).powi(2) + (ly - hy).powi(2)).sqrt() - 32.0).abs() - 11.0;
    let body = r((345.0, 478.0), (680.0, 810.0), 30.0);
    // Back to the icon's units.
    cork.min(collar)
        .min(neck)
        .min(shoulders)
        .min(handle)
        .min(body)
        * s
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_is_clear_in_the_corners_and_white_in_the_jug() {
        let n = 64usize;
        let px = super::rgba(n as u32);
        assert_eq!(px.len(), n * n * 4);
        let at = |x: usize, y: usize| &px[(y * n + x) * 4..(y * n + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "corner is see-through");
        assert_eq!(at(32, 50), [255, 255, 255, 255], "body is white");
        assert_eq!(at(4, 32)[3], 255, "edge is solid");
        assert_ne!(at(4, 32), [255, 255, 255, 255], "edge is the gradient");
    }
}
