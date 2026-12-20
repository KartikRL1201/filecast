use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DonutLayout {
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub slice_gap_deg: f32,
    pub start_angle_rad: f32,
}

impl Default for DonutLayout {
    fn default() -> Self {
        Self {
            inner_radius: 56.0,
            outer_radius: 152.0,
            slice_gap_deg: 2.0,
            // Start at 12 o'clock (-90 deg).
            start_angle_rad: -std::f32::consts::FRAC_PI_2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceArc {
    pub index: usize,
    pub start_rad: f32,
    pub end_rad: f32,
    pub mid_rad: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitZone {
    Hub,
    Slice(usize),
    Outside,
}

/// Computes angular arcs for `count` evenly spaced donut slices.
pub fn slice_arcs(count: usize, layout: &DonutLayout) -> Vec<SliceArc> {
    if count == 0 {
        return Vec::new();
    }
    let full_step = TAU / count as f32;
    let half_gap = (layout.slice_gap_deg.to_radians() * 0.5).min(full_step * 0.2);

    (0..count)
        .map(|i| {
            let base = layout.start_angle_rad + i as f32 * full_step;
            let start_rad = base + half_gap;
            let end_rad = base + full_step - half_gap;
            SliceArc {
                index: i,
                start_rad,
                end_rad,
                mid_rad: base + full_step * 0.5,
            }
        })
        .collect()
}

/// Returns which region of the donut lies at offset `(dx, dy)` relative to its center.
pub fn hit_test(dx: f32, dy: f32, count: usize, layout: &DonutLayout) -> HitZone {
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < layout.inner_radius {
        return HitZone::Hub;
    }
    if dist > layout.outer_radius || count == 0 {
        return HitZone::Outside;
    }

    let angle = dy.atan2(dx);
    let rel = (angle - layout.start_angle_rad).rem_euclid(TAU);
    let step = TAU / count as f32;
    let idx = (rel / step).floor() as usize;
    HitZone::Slice(idx.min(count - 1))
}

/// Center point `(x, y)` for a slice label/icon at `radius_ratio` between inner and outer radius.
pub fn slice_anchor(arc: &SliceArc, layout: &DonutLayout, radius_ratio: f32) -> (f32, f32) {
    let r = layout.inner_radius + (layout.outer_radius - layout.inner_radius) * radius_ratio;
    (r * arc.mid_rad.cos(), r * arc.mid_rad.sin())
}

/// Computes horizontal scale factor `[0.0, 1.0]` for a 2-face flip animation at progress `t ∈ [0, 1]`.
pub fn flip_scale_x(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    (clamped * std::f32::consts::PI).cos().abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_tests_hub_slices_and_outside() {
        let layout = DonutLayout::default();
        assert_eq!(hit_test(0.0, 0.0, 4, &layout), HitZone::Hub);
        assert_eq!(hit_test(200.0, 0.0, 4, &layout), HitZone::Outside);
        // 12 o'clock is slice 0, 3 o'clock is slice 1, 6 o'clock is slice 2, 9 o'clock is slice 3.
        assert_eq!(hit_test(10.0, -100.0, 4, &layout), HitZone::Slice(0));
        assert_eq!(hit_test(100.0, 10.0, 4, &layout), HitZone::Slice(1));
        assert_eq!(hit_test(-10.0, 100.0, 4, &layout), HitZone::Slice(2));
        assert_eq!(hit_test(-100.0, -10.0, 4, &layout), HitZone::Slice(3));
    }

    #[test]
    fn arcs_cover_full_circle_in_order() {
        let layout = DonutLayout::default();
        let arcs = slice_arcs(6, &layout);
        assert_eq!(arcs.len(), 6);
        for w in arcs.windows(2) {
            assert!(w[0].end_rad < w[1].start_rad);
        }
    }

    #[test]
    fn flip_animation_collapses_at_midpoint() {
        assert!((flip_scale_x(0.0) - 1.0).abs() < 1e-4);
        assert!(flip_scale_x(0.5) < 1e-4);
        assert!((flip_scale_x(1.0) - 1.0).abs() < 1e-4);
    }
}
