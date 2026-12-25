use super::{Control, Knob, Row, Status, Value};

pub(crate) fn control(ui: &mut egui::Ui, knob: &Knob, shown: Option<Value>) -> Option<Value> {
    let Some(value) = shown else {
        ui.label(egui::RichText::new("-").weak());
        return None;
    };
    match (knob.control, value) {
        (Control::Toggle, Value::Bool(mut b)) => {
            let before = b;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut b, true, "On");
                ui.selectable_value(&mut b, false, "Off");
            });
            (b != before).then_some(Value::Bool(b))
        }
        (Control::Slider { min, max, step }, Value::Float(mut f)) => {
            let response = ui.add(
                egui::Slider::new(&mut f, min..=max)
                    .step_by(step as f64)
                    .fixed_decimals(if step >= 1.0 { 0 } else { 2 }),
            );
            response.changed().then_some(Value::Float(f))
        }
        (Control::IntSlider { min, max }, Value::Int(mut i)) => {
            let response = ui.add(egui::Slider::new(&mut i, min..=max));
            response.changed().then_some(Value::Int(i))
        }
        (Control::Choice(options), Value::Int(mut i)) => {
            let before = i;
            egui::ComboBox::from_id_salt(("agnes_graphics_choice", knob.id))
                .selected_text(knob.display(value))
                .show_ui(ui, |ui| {
                    for (v, label) in options {
                        ui.selectable_value(&mut i, *v, *label);
                    }
                });
            (i != before).then_some(Value::Int(i))
        }

        _ => {
            ui.label(knob.display(value));
            None
        }
    }
}

pub(crate) fn status_text(row: &Row) -> String {
    match row.status {
        Status::Unknown => "Reading".to_owned(),
        Status::Missing => "Not available in this game build".to_owned(),
        Status::NoInstance => "Waiting for the game".to_owned(),
        Status::Game => "Game value".to_owned(),
        Status::Applied => "Applied".to_owned(),
        Status::Pending => "Applying".to_owned(),
        Status::Failed => {
            let kept = row
                .current
                .map_or_else(|| "its own value".to_owned(), |v| row.knob.display(v));
            format!("Game keeps {kept}")
        }
        Status::Locked => row
            .lock
            .clone()
            .unwrap_or_else(|| "Controlled by Hachimi".to_owned()),
    }
}
