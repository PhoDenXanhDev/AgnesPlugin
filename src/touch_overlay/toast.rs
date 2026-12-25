use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) const SHOW_FOR: Duration = Duration::from_secs(6);
const FADE: Duration = Duration::from_millis(500);
const MAX: usize = 3;

pub(crate) struct Toasts {
    items: VecDeque<(String, Instant)>,
}

impl Toasts {
    pub(crate) const fn new() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }

    pub(crate) fn push(&mut self, text: &str, now: Instant) {
        if self.items.len() == MAX {
            self.items.pop_front();
        }
        self.items.push_back((text.to_owned(), now));
    }

    pub(crate) fn active(&mut self, now: Instant) -> bool {
        self.items.retain(|(_, at)| now.duration_since(*at) < SHOW_FOR);
        !self.items.is_empty()
    }

    pub(crate) fn show(&self, ctx: &egui::Context, now: Instant) {
        if self.items.is_empty() {
            return;
        }
        let width = (ctx.content_rect().width() - 32.0).clamp(120.0, 320.0);
        egui::Area::new(egui::Id::new("agnes_toasts"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -24.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_max_width(width);
                for (text, at) in &self.items {
                    let left = SHOW_FOR.saturating_sub(now.duration_since(*at));
                    let alpha = (left.as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0);
                    egui::Frame::new()
                        .fill(egui::Color32::from_black_alpha((220.0 * alpha) as u8))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(width - 24.0);
                            let color = egui::Color32::from_white_alpha((255.0 * alpha) as u8);
                            ui.add(egui::Label::new(egui::RichText::new(text).color(color)).wrap());
                        });
                    ui.add_space(6.0);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_three_and_expires() {
        let t0 = Instant::now();
        let mut toasts = Toasts::new();
        for i in 0..5 {
            toasts.push(&format!("toast {i}"), t0 + Duration::from_secs(i));
        }
        assert_eq!(toasts.items.len(), MAX);
        assert_eq!(toasts.items[0].0, "toast 2");
        assert!(toasts.active(t0 + Duration::from_secs(4)));
        assert!(toasts.active(t0 + Duration::from_secs(2) + SHOW_FOR - Duration::from_millis(1)));
        assert_eq!(toasts.items.len(), MAX);
        assert!(!toasts.active(t0 + Duration::from_secs(4) + SHOW_FOR));
    }
}
