pub(crate) const POINTS_ACROSS: f32 = 360.0;

pub(crate) fn pixels_per_point(width: u32, height: u32) -> f32 {
    let short = width.min(height).max(1) as f32;
    (short / POINTS_ACROSS).clamp(0.5, 8.0)
}

pub(crate) fn touch_to_points(x: f32, y: f32, view: (u32, u32), surface: (u32, u32), ppp: f32) -> egui::Pos2 {
    let ratio = |s: u32, v: u32| if s > 0 && v > 0 { s as f32 / v as f32 } else { 1.0 };
    egui::pos2(
        x * ratio(surface.0, view.0) / ppp,
        y * ratio(surface.1, view.1) / ppp,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_side_is_always_360_points() {
        assert_eq!(pixels_per_point(1080, 2340), 3.0);
        assert_eq!(pixels_per_point(2340, 1080), 3.0);
        assert!((492.0 / pixels_per_point(492, 602) - POINTS_ACROSS).abs() < 0.01);
        assert_eq!(pixels_per_point(0, 0), 0.5);
    }

    #[test]
    fn touches_follow_the_render_scale() {
        let p = touch_to_points(1440.0, 3120.0, (1440, 3120), (1080, 2340), 3.0);
        assert_eq!(p, egui::pos2(360.0, 780.0));
        let p = touch_to_points(300.0, 600.0, (0, 0), (1080, 2340), 3.0);
        assert_eq!(p, egui::pos2(100.0, 200.0));
    }
}
