// Shared pure-Rust 2026 Binoculars multi-res icon generator (used by both app/build.rs and installer/build.rs).

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn blend(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3];
    let da = dst[3];
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return [0.0; 4];
    }
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) / out_a,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) / out_a,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) / out_a,
        out_a,
    ]
}

fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let dx = (px - cx).abs() - (hx - r);
    let dy = (py - cy).abs() - (hy - r);
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - r
}

fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
}

fn sample_binoculars(u: f32, v: f32) -> [f32; 4] {
    let mut col = [0.0f32; 4];

    let sh_l = sd_circle(u, v, 0.27, 0.65, 0.21);
    let sh_r = sd_circle(u, v, 0.73, 0.65, 0.21);
    if sh_l.min(sh_r) < 0.03 {
        let a = ((0.03 - sh_l.min(sh_r)) / 0.06).clamp(0.0, 1.0) * 0.25;
        col = blend(col, [0.0, 0.0, 0.0, a]);
    }

    let bridge = sd_rounded_box(u, v, 0.50, 0.45, 0.16, 0.075, 0.03);
    if bridge < 0.0 {
        let shade = lerp(0.32, 0.18, (v - 0.37) / 0.16);
        col = blend(col, [shade, shade + 0.04, shade + 0.10, 1.0]);
    }
    let wheel = sd_rounded_box(u, v, 0.50, 0.37, 0.055, 0.095, 0.025);
    if wheel < 0.0 {
        let knurl = if ((v * 52.0) as i32) % 2 == 0 { 0.48 } else { 0.30 };
        col = blend(col, [knurl, knurl + 0.06, knurl + 0.12, 1.0]);
    }

    for sign in [-1.0f32, 1.0f32] {
        let top_cx = 0.50 + sign * 0.19;
        let bot_cx = 0.50 + sign * 0.23;
        let t = ((v - 0.18) / 0.42).clamp(0.0, 1.0);
        let cx = lerp(top_cx, bot_cx, t);
        let half_w = lerp(0.115, 0.195, t);
        if v >= 0.16 && v <= 0.62 && (u - cx).abs() <= half_w {
            let edge_t = ((u - cx) / half_w).abs();
            let base = lerp(0.28, 0.14, edge_t);
            let rim = if edge_t > 0.84 { 0.20 } else { 0.0 };
            col = blend(col, [base + rim, base + 0.05 + rim, base + 0.13 + rim, 1.0]);
        }
        let cup = sd_rounded_box(u, v, top_cx, 0.185, 0.125, 0.045, 0.025);
        if cup < 0.0 {
            let rim = if cup > -0.015 { 0.46 } else { 0.24 };
            col = blend(col, [rim, rim + 0.05, rim + 0.12, 1.0]);
        }
    }

    for cx in [0.27f32, 0.73f32] {
        let cy = 0.61f32;
        let outer_r = 0.225f32;
        let bezel_r = 0.195f32;
        let glass_r = 0.165f32;

        let d_outer = sd_circle(u, v, cx, cy, outer_r);
        if d_outer < 0.0 {
            let g = ((v - (cy - outer_r)) / (2.0 * outer_r)).clamp(0.0, 1.0);
            let mut r = lerp(0.42, 0.14, g);
            let mut gr = lerp(0.50, 0.19, g);
            let mut b = lerp(0.62, 0.28, g);
            if d_outer > -0.018 {
                r = 0.58;
                gr = 0.70;
                b = 0.84;
            }
            col = blend(col, [r, gr, b, 1.0]);
        }

        let d_bezel = sd_circle(u, v, cx, cy, bezel_r);
        if d_bezel < 0.0 {
            col = blend(col, [0.06, 0.09, 0.15, 1.0]);
        }

        let d_glass = sd_circle(u, v, cx, cy, glass_r);
        if d_glass < 0.0 {
            let gx = ((u - (cx - glass_r)) / (2.0 * glass_r)).clamp(0.0, 1.0);
            let gy = ((v - (cy - glass_r)) / (2.0 * glass_r)).clamp(0.0, 1.0);
            let diag = (gx * 0.55 + gy * 0.45).clamp(0.0, 1.0);
            let r = lerp(0.03, 0.22, diag);
            let g = lerp(0.32, 0.78, diag);
            let b = lerp(0.62, 0.98, diag);
            col = blend(col, [r, g, b, 1.0]);

            if d_glass > -0.022 {
                col = blend(col, [0.35, 0.88, 1.0, 0.55]);
            }

            let glint1 = sd_circle(u, v, cx - 0.055, cy - 0.055, 0.048);
            if glint1 < 0.0 {
                let a = (-glint1 / 0.048).clamp(0.0, 1.0) * 0.88;
                col = blend(col, [0.95, 0.99, 1.0, a]);
            }
            let glint2 = sd_circle(u, v, cx + 0.055, cy + 0.055, 0.022);
            if glint2 < 0.0 {
                col = blend(col, [0.80, 0.96, 1.0, 0.45]);
            }
        }
    }

    col
}

fn render_dib_icon(size: u32) -> Vec<u8> {
    let s = size as usize;
    let mut bgra_rows = vec![0u8; s * s * 4];
    let aa = 4usize;

    for y in 0..s {
        for x in 0..s {
            let mut acc = [0.0f32; 4];
            for sy in 0..aa {
                for sx in 0..aa {
                    let u = (x as f32 + (sx as f32 + 0.5) / aa as f32) / s as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / aa as f32) / s as f32;
                    let c = sample_binoculars(u, v);
                    acc[0] += c[0] * c[3];
                    acc[1] += c[1] * c[3];
                    acc[2] += c[2] * c[3];
                    acc[3] += c[3];
                }
            }
            let n = (aa * aa) as f32;
            let a = (acc[3] / n).clamp(0.0, 1.0);
            let (r, g, b) = if acc[3] > 1e-5 {
                (
                    (acc[0] / acc[3]).clamp(0.0, 1.0),
                    (acc[1] / acc[3]).clamp(0.0, 1.0),
                    (acc[2] / acc[3]).clamp(0.0, 1.0),
                )
            } else {
                (0.0, 0.0, 0.0)
            };
            let dst_y = s - 1 - y;
            let off = (dst_y * s + x) * 4;
            bgra_rows[off] = (b * 255.0).round() as u8;
            bgra_rows[off + 1] = (g * 255.0).round() as u8;
            bgra_rows[off + 2] = (r * 255.0).round() as u8;
            bgra_rows[off + 3] = (a * 255.0).round() as u8;
        }
    }

    let mask_stride = ((s + 31) / 32) * 4;
    let mask_bytes = vec![0u8; mask_stride * s];

    let mut dib = Vec::with_capacity(40 + bgra_rows.len() + mask_bytes.len());
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(size as i32).to_le_bytes());
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&((bgra_rows.len() + mask_bytes.len()) as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&bgra_rows);
    dib.extend_from_slice(&mask_bytes);
    dib
}

fn push_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x1030u16.to_le_bytes());
    out.extend_from_slice(&0x0409u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn build_binoculars_res() -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64];
    let mut out = Vec::new();
    push_res_entry(&mut out, 0, 0, &[]);

    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(sizes.len() as u16).to_le_bytes());

    for (idx, &sz) in sizes.iter().enumerate() {
        let icon_id = (idx + 1) as u16;
        let dib = render_dib_icon(sz);
        push_res_entry(&mut out, 3, icon_id, &dib);

        group.push(if sz >= 256 { 0 } else { sz as u8 });
        group.push(if sz >= 256 { 0 } else { sz as u8 });
        group.push(0);
        group.push(0);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_res_entry(&mut out, 14, 1, &group);
    out
}
