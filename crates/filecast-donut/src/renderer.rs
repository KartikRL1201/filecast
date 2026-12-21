use crate::app::{DonutFace, DonutState};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use filecast_core::donut_math::{DonutLayout, HitZone, SliceArc, slice_anchor, slice_arcs};
use std::f32::consts::{PI, TAU};
use std::fs;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, Paint, Path, PathBuilder, Pixmap, Point,
    RadialGradient, SpreadMode, Stroke, Transform,
};

const FONT_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
];

pub struct DonutRenderer {
    font: Option<FontArc>,
}

impl DonutRenderer {
    pub fn new() -> Self {
        let font = FONT_CANDIDATES.iter().find_map(|path| {
            let bytes = fs::read(path).ok()?;
            FontArc::try_from_vec(bytes).ok()
        });
        Self { font }
    }

    /// Renders the donut into a premultiplied RGBA `tiny_skia::Pixmap`.
    pub fn render(&self, state: &DonutState, scale_x: f32) -> Pixmap {
        let size = state.canvas_size();
        let mut pixmap = Pixmap::new(size, size).expect("donut canvas size must be valid");
        let center = size as f32 * 0.5;
        let layout = &state.layout;
        let opacity = state.config.donut.opacity.clamp(0.25, 1.0);
        let slices = state.active_slices();

        let base_transform = Transform::from_translate(-center, -center)
            .post_scale(scale_x.max(0.02), 1.0)
            .post_translate(center, center);

        // Smooth radial drop shadow for crisp contrast on light and dark wallpapers.
        let shadow_r = layout.outer_radius + 24.0;
        let stop_inner = (layout.outer_radius - 6.0) / shadow_r;
        if let Some(shadow) = build_circle_path(center, center, shadow_r)
            && let Some(grad) = RadialGradient::new(
                Point::from_xy(center, center),
                Point::from_xy(center, center),
                shadow_r,
                vec![
                    GradientStop::new(0.0, Color::from_rgba(0.0, 0.0, 0.0, 0.0).unwrap()),
                    GradientStop::new(
                        stop_inner.clamp(0.0, 0.95),
                        Color::from_rgba(0.0, 0.0, 0.0, 0.34).unwrap(),
                    ),
                    GradientStop::new(1.0, Color::from_rgba(0.0, 0.0, 0.0, 0.0).unwrap()),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
        {
            let mut paint = Paint::default();
            paint.shader = grad;
            paint.anti_alias = true;
            pixmap.fill_path(&shadow, &paint, FillRule::Winding, base_transform, None);
        }

        // Translucent dark-glass backing ring behind sector gaps.
        if let Some(bg) = build_annulus_path(
            center,
            center,
            layout.inner_radius - 2.0,
            layout.outer_radius + 2.0,
        ) {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba(0.06, 0.065, 0.095, 0.42 * opacity).unwrap());
            paint.anti_alias = true;
            pixmap.fill_path(&bg, &paint, FillRule::EvenOdd, base_transform, None);
        }

        let arcs = slice_arcs(slices.len(), layout);
        for (i, arc) in arcs.iter().enumerate() {
            let hovered = state.hovered == HitZone::Slice(i);
            let outer = if hovered {
                layout.outer_radius + 5.0
            } else {
                layout.outer_radius
            };
            let inner = layout.inner_radius;

            if let Some(sector) = build_sector_path(center, center, inner, outer, arc) {
                let mut fill = Paint::default();
                fill.anti_alias = true;
                if hovered {
                    // Filee-inspired indigo/violet accent on hover.
                    fill.set_color(Color::from_rgba(0.498, 0.467, 0.867, 0.96).unwrap());
                } else if state.face == DonutFace::Back {
                    fill.set_color(Color::from_rgba(0.145, 0.155, 0.215, 0.92 * opacity).unwrap());
                } else {
                    fill.set_color(Color::from_rgba(0.115, 0.120, 0.160, 0.92 * opacity).unwrap());
                }
                pixmap.fill_path(&sector, &fill, FillRule::Winding, base_transform, None);

                let mut border = Paint::default();
                border.anti_alias = true;
                border.set_color(if hovered {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.55).unwrap()
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.10).unwrap()
                });
                let stroke = Stroke {
                    width: if hovered { 1.6 } else { 1.0 },
                    ..Default::default()
                };
                pixmap.stroke_path(&sector, &border, &stroke, base_transform, None);
            }

            // Group chevron near outer rim.
            if slices[i].is_group() {
                self.draw_group_marker(&mut pixmap, center, arc, layout, base_transform);
            }

            // Slice label + clear category sub-label (skip when nearly edge-on during flip).
            if scale_x > 0.25 {
                let (ax, ay) = slice_anchor(arc, layout, 0.52);
                let tx = center + ax * scale_x;
                let ty = center + ay;
                let preset = &slices[i];
                let label = preset.label.to_ascii_uppercase();
                let font_size = if label.len() > 7 { 10.5 } else { 13.0 };
                let color = if hovered {
                    (255, 255, 255, 255)
                } else {
                    (238, 240, 248, 255)
                };
                let sub_color = if hovered {
                    (235, 232, 255, 230)
                } else {
                    (155, 160, 185, 200)
                };
                if let Some(sub) = slice_sublabel(preset) {
                    self.draw_centered_text(&mut pixmap, &label, tx, ty - 6.0, font_size, color);
                    self.draw_centered_text(&mut pixmap, sub, tx, ty + 9.0, 8.0, sub_color);
                } else {
                    self.draw_centered_text(&mut pixmap, &label, tx, ty, font_size, color);
                }
            }
        }

        // Center hub circle.
        if let Some(hub) = build_circle_path(center, center, layout.inner_radius - 3.0) {
            let hub_hovered = state.hovered == HitZone::Hub;
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color(if hub_hovered {
                Color::from_rgba(0.22, 0.16, 0.22, 0.96).unwrap()
            } else {
                Color::from_rgba(0.085, 0.088, 0.118, 0.96 * opacity).unwrap()
            });
            pixmap.fill_path(&hub, &paint, FillRule::Winding, base_transform, None);

            let mut rim = Paint::default();
            rim.anti_alias = true;
            rim.set_color(Color::from_rgba(1.0, 1.0, 1.0, 0.16).unwrap());
            pixmap.stroke_path(
                &hub,
                &rim,
                &Stroke {
                    width: 1.2,
                    ..Default::default()
                },
                base_transform,
                None,
            );
        }

        // Optional progress ring around the hub while a job runs.
        if let Some(p) = state.progress
            && let Some(prog_path) = build_arc_stroke(
                center,
                center,
                layout.inner_radius - 4.0,
                -std::f32::consts::FRAC_PI_2,
                -std::f32::consts::FRAC_PI_2 + TAU * p.clamp(0.0, 1.0),
            )
        {
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color(Color::from_rgba(0.114, 0.620, 0.459, 1.0).unwrap());
            pixmap.stroke_path(
                &prog_path,
                &paint,
                &Stroke {
                    width: 3.5,
                    line_cap: LineCap::Round,
                    ..Default::default()
                },
                base_transform,
                None,
            );
        }

        // Hub label & flip hint.
        if scale_x > 0.3 {
            let title = state.hub_label();
            let title_size = if title.len() > 10 { 10.5 } else { 12.0 };
            if let Some(hint) = state.hub_hint() {
                self.draw_centered_text(
                    &mut pixmap,
                    &title,
                    center,
                    center - 8.0,
                    title_size,
                    (240, 242, 250, 255),
                );
                self.draw_centered_text(
                    &mut pixmap,
                    hint,
                    center,
                    center + 11.0,
                    9.5,
                    (170, 174, 198, 220),
                );
            } else {
                self.draw_centered_text(
                    &mut pixmap,
                    &title,
                    center,
                    center,
                    title_size,
                    (240, 242, 250, 255),
                );
            }
        }

        pixmap
    }

    fn draw_group_marker(
        &self,
        pixmap: &mut Pixmap,
        center: f32,
        arc: &SliceArc,
        layout: &DonutLayout,
        transform: Transform,
    ) {
        let (dx, dy) = slice_anchor(arc, layout, 0.87);
        if let Some(dot) = build_circle_path(center + dx, center + dy, 3.0) {
            let mut paint = Paint::default();
            paint.anti_alias = true;
            paint.set_color(Color::from_rgba(0.95, 0.96, 1.0, 0.72).unwrap());
            pixmap.fill_path(&dot, &paint, FillRule::Winding, transform, None);
        }
    }

    fn draw_centered_text(
        &self,
        pixmap: &mut Pixmap,
        text: &str,
        cx: f32,
        cy: f32,
        px: f32,
        rgba: (u8, u8, u8, u8),
    ) {
        let Some(font) = &self.font else {
            return;
        };

        let scale = PxScale::from(px * 1.15);
        let scaled = font.as_scaled(scale);
        let mut total_w = 0.0f32;
        let mut glyphs = Vec::with_capacity(text.len());
        let mut prev_id = None;

        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(prev) = prev_id {
                total_w += scaled.kern(prev, gid);
            }
            let glyph = gid.with_scale(scale);
            total_w += scaled.h_advance(gid);
            glyphs.push((glyph, scaled.h_advance(gid), prev_id));
            prev_id = Some(gid);
        }

        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let pixels = pixmap.data_mut();

        let baseline_y = cy + (scaled.ascent() + scaled.descent()) * 0.5;
        let mut cursor_x = cx - total_w * 0.5;

        for (mut glyph, advance, prev) in glyphs {
            if let Some(p) = prev {
                cursor_x += scaled.kern(p, glyph.id);
            }
            glyph.position = ab_glyph::point(cursor_x, baseline_y);
            if let Some(outlined) = scaled.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|x, y, cov| {
                    let px_x = bounds.min.x as i32 + x as i32;
                    let py = bounds.min.y as i32 + y as i32;
                    if px_x < 0 || px_x >= pw || py < 0 || py >= ph {
                        return;
                    }
                    let src_a = cov * (rgba.3 as f32 / 255.0);
                    if src_a <= 0.001 {
                        return;
                    }
                    let idx = ((py * pw + px_x) * 4) as usize;
                    let dst_a = pixels[idx + 3] as f32 / 255.0;
                    let out_a = src_a + dst_a * (1.0 - src_a);

                    // tiny-skia Pixmap stores premultiplied RGBA.
                    let blend = |src_c: u8, dst_c: u8| -> u8 {
                        let s = (src_c as f32 / 255.0) * src_a;
                        let d = dst_c as f32 / 255.0;
                        ((s + d * (1.0 - src_a)).clamp(0.0, 1.0) * 255.0).round() as u8
                    };
                    pixels[idx] = blend(rgba.0, pixels[idx]);
                    pixels[idx + 1] = blend(rgba.1, pixels[idx + 1]);
                    pixels[idx + 2] = blend(rgba.2, pixels[idx + 2]);
                    pixels[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
                });
            }
            cursor_x += advance;
        }
    }
}

impl Default for DonutRenderer {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns a concise human-readable hint under a donut slice label so every slice is obvious.
fn slice_sublabel(preset: &filecast_core::presets::Preset) -> Option<&'static str> {
    if preset.is_group() {
        return Some("GROUP");
    }
    if preset.target_format == "folder" {
        return Some(if preset.id.contains("split") {
            "SPLIT"
        } else {
            "UNPACK"
        });
    }
    if preset.combine {
        return Some(if preset.target_format == "pdf" {
            "MERGE"
        } else {
            "ARCHIVE"
        });
    }
    match preset.target_format.as_str() {
        "png" | "jpg" | "webp" | "avif" | "ico" | "bmp" | "tiff" | "qoi" | "gif" => Some("IMAGE"),
        "mp4" | "webm" | "mov" | "mkv" | "avi" => Some("VIDEO"),
        "mp3" | "flac" | "wav" | "opus" | "m4a" | "ogg" => Some("AUDIO"),
        "pdf" | "html" | "docx" | "odt" | "rtf" | "txt" | "md" | "hwp" | "hwpx" => Some("DOC"),
        "xlsx" | "ods" | "tsv" => Some("SHEET"),
        "pptx" | "odp" => Some("SLIDES"),
        "epub" | "mobi" | "azw3" | "fb2" => Some("EBOOK"),
        "srt" | "vtt" | "ass" | "lrc" => Some("SUBTITLE"),
        "geojson" | "gpx" | "kml" => Some("GEO"),
        "obj" | "stl" | "ply" | "glb" | "gltf" => Some("3D"),
        "gpl" | "act" | "pal" => Some("PALETTE"),
        "json" | "yaml" | "toml" | "csv" | "xml" => Some("DATA"),
        "zip" | "tar.gz" | "tar.zst" | "7z" => Some("ARCHIVE"),
        _ => None,
    }
}

/// Converts premultiplied RGBA bytes (`tiny-skia`) into little-endian ARGB8888 (`[B, G, R, A]`)
/// used by Wayland `wl_shm::Format::Argb8888` and X11 32-bit TrueColor visuals.
pub fn rgba_to_argb8888(rgba: &[u8], out: &mut [u8]) {
    debug_assert_eq!(rgba.len(), out.len());
    for (src, dst) in rgba.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        dst[0] = src[2]; // B
        dst[1] = src[1]; // G
        dst[2] = src[0]; // R
        dst[3] = src[3]; // A
    }
}

fn build_circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    pb.finish()
}

fn build_annulus_path(cx: f32, cy: f32, inner_r: f32, outer_r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, outer_r);
    pb.push_circle(cx, cy, inner_r);
    pb.finish()
}

fn build_sector_path(cx: f32, cy: f32, inner_r: f32, outer_r: f32, arc: &SliceArc) -> Option<Path> {
    let span = arc.end_rad - arc.start_rad;
    let steps = ((span.abs() / (PI / 24.0)).ceil() as usize).max(8);
    let mut pb = PathBuilder::new();

    for i in 0..=steps {
        let a = arc.start_rad + span * (i as f32 / steps as f32);
        let x = cx + outer_r * a.cos();
        let y = cy + outer_r * a.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    for i in (0..=steps).rev() {
        let a = arc.start_rad + span * (i as f32 / steps as f32);
        let x = cx + inner_r * a.cos();
        let y = cy + inner_r * a.sin();
        pb.line_to(x, y);
    }
    pb.close();
    pb.finish()
}

fn build_arc_stroke(cx: f32, cy: f32, r: f32, start: f32, end: f32) -> Option<Path> {
    let span = end - start;
    if span.abs() < 0.01 {
        return None;
    }
    let steps = ((span.abs() / (PI / 24.0)).ceil() as usize).max(6);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = start + span * (i as f32 / steps as f32);
        let x = cx + r * a.cos();
        let y = cy + r * a.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}
