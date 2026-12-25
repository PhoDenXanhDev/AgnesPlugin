use egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use serde_json::{json, Value};

const RADIUS: f32 = 22.5;
const TOUCH_MARGIN: f32 = 6.0;
const SIDE_MARGIN: f32 = 6.0;
const END_MARGIN: f32 = 24.0;
const DRAG_FROM: f32 = 8.0;

const DEFAULT_HEIGHT: f32 = 0.05;

struct Press {
    start: Pos2,
    grip: Vec2,
    dragged: Option<Pos2>,
}

pub(super) struct Bubble {
    pub(super) enabled: bool,
    right: bool,
    height: f32,
    press: Option<Press>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Release {
    Tap,
    Moved,
}

fn centers(screen: Vec2) -> Rect {
    let x = (SIDE_MARGIN + RADIUS).min(screen.x / 2.0);
    let y = (END_MARGIN + RADIUS).min(screen.y / 2.0);
    Rect::from_min_max(pos2(x, y), pos2(screen.x - x, screen.y - y))
}

impl Bubble {
    pub(super) const fn new() -> Self {
        Self { enabled: true, right: false, height: DEFAULT_HEIGHT, press: None }
    }

    pub(super) fn center(&self, screen: Vec2) -> Pos2 {
        if let Some(center) = self.press.as_ref().and_then(|p| p.dragged) {
            return center;
        }
        let range = centers(screen);
        pos2(
            if self.right { range.right() } else { range.left() },
            egui::lerp(range.top()..=range.bottom(), self.height),
        )
    }

    pub(super) fn hit(&self, at: Pos2, screen: Vec2) -> bool {
        self.center(screen).distance(at) <= RADIUS + TOUCH_MARGIN
    }

    pub(super) fn pressed(&self) -> bool {
        self.press.is_some()
    }

    pub(super) fn down(&mut self, at: Pos2, screen: Vec2) {
        self.press = Some(Press { start: at, grip: self.center(screen) - at, dragged: None });
    }

    pub(super) fn moved(&mut self, at: Pos2, screen: Vec2) {
        let Some(press) = &mut self.press else { return };
        if press.dragged.is_some() || press.start.distance(at) > DRAG_FROM {
            press.dragged = Some(centers(screen).clamp(at + press.grip));
        }
    }

    pub(super) fn up(&mut self, at: Pos2, screen: Vec2) -> Option<Release> {
        self.moved(at, screen);
        let Some(center) = self.press.take()?.dragged else {
            return Some(Release::Tap);
        };
        let range = centers(screen);
        self.right = center.x > screen.x / 2.0;
        self.height = if range.height() > 0.0 { (center.y - range.top()) / range.height() } else { DEFAULT_HEIGHT };
        Some(Release::Moved)
    }

    pub(super) fn cancel(&mut self) {
        self.press = None;
    }

    pub(super) fn to_json(&self) -> Value {
        let height = (f64::from(self.height) * 1000.0).round() / 1000.0;
        json!({ "enabled": self.enabled, "side": if self.right { "right" } else { "left" }, "height": height })
    }

    pub(super) fn load(&mut self, json: &Value) {
        self.enabled = json["enabled"].as_bool().unwrap_or(true);
        self.right = json["side"] == "right";
        self.height = json["height"].as_f64().map_or(DEFAULT_HEIGHT, |h| h.clamp(0.0, 1.0) as f32);
    }

    pub(super) fn paint(&self, ctx: &egui::Context, screen: Vec2) {
        let center = self.center(screen);
        let (fill, ink) = if self.pressed() { (230, 255) } else { (130, 190) };
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("agnes_bubble"));
        let painter = ctx.layer_painter(layer);
        painter.circle(
            center,
            RADIUS,
            Color32::from_rgba_unmultiplied(35, 40, 55, fill),
            egui::Stroke::new(1.5, Color32::from_white_alpha(ink)),
        );
        painter.text(
            center + vec2(0.0, 0.5),
            egui::Align2::CENTER_CENTER,
            "A",
            egui::FontId::proportional(22.0),
            Color32::from_white_alpha(ink),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORTRAIT: Vec2 = vec2(360.0, 780.0);
    const LANDSCAPE: Vec2 = vec2(780.0, 360.0);

    fn inside(bubble: &Bubble, screen: Vec2) -> bool {
        Rect::from_min_size(Pos2::ZERO, screen).contains_rect(Rect::from_center_size(
            bubble.center(screen),
            Vec2::splat(2.0 * RADIUS),
        ))
    }

    #[test]
    fn a_small_move_is_a_tap_and_a_larger_one_drags_to_the_nearest_edge() {
        let mut bubble = Bubble::new();
        let start = bubble.center(PORTRAIT);
        assert!(start.x < 40.0 && start.y < 100.0, "{start:?} is not in the top left corner");
        assert!(bubble.hit(start, PORTRAIT) && !bubble.hit(start + vec2(40.0, 0.0), PORTRAIT));

        bubble.down(start + vec2(5.0, 5.0), PORTRAIT);
        bubble.moved(start + vec2(9.0, 8.0), PORTRAIT);
        assert_eq!(bubble.center(PORTRAIT), start);
        assert_eq!(bubble.up(start + vec2(9.0, 8.0), PORTRAIT), Some(Release::Tap));

        bubble.down(start + vec2(5.0, 5.0), PORTRAIT);
        bubble.moved(pos2(205.0, 405.0), PORTRAIT);
        assert_eq!(bubble.center(PORTRAIT), pos2(200.0, 400.0));
        assert_eq!(bubble.up(pos2(205.0, 405.0), PORTRAIT), Some(Release::Moved));
        let rest = bubble.center(PORTRAIT);
        assert!(rest.x > 320.0 && (rest.y - 400.0).abs() < 0.01, "{rest:?}");
        assert_eq!(bubble.up(rest, PORTRAIT), None);
    }

    #[test]
    fn it_stays_on_every_screen() {
        let mut bubble = Bubble::new();
        for to in [pos2(-50.0, -50.0), pos2(900.0, 2000.0)] {
            bubble.down(bubble.center(PORTRAIT), PORTRAIT);
            bubble.moved(to, PORTRAIT);
            assert!(inside(&bubble, PORTRAIT));
            bubble.up(to, PORTRAIT);
            assert!(inside(&bubble, PORTRAIT) && inside(&bubble, LANDSCAPE) && inside(&bubble, vec2(360.0, 440.0)));
        }
        let rest = bubble.center(PORTRAIT);
        bubble.down(rest, PORTRAIT);
        bubble.moved(pos2(100.0, 300.0), PORTRAIT);
        bubble.cancel();
        assert_eq!(bubble.center(PORTRAIT), rest);
    }

    #[test]
    fn the_place_is_saved_and_bad_values_are_ignored() {
        let mut bubble = Bubble::new();
        let saved = json!({ "enabled": false, "side": "right", "height": 0.42 });
        bubble.load(&saved);
        assert_eq!(bubble.to_json(), saved);
        bubble.load(&json!({ "side": "right", "height": 0.42 }));
        assert!(bubble.enabled);
        bubble.load(&json!({ "side": "right", "height": 7 }));
        assert!(inside(&bubble, PORTRAIT));
        for bad in [json!({}), json!(null), json!({ "enabled": "no", "side": 3, "height": "x" })] {
            bubble.load(&bad);
            assert_eq!(bubble.to_json(), Bubble::new().to_json(), "{bad}");
        }
    }
}
