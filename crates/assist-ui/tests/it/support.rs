//! A bare egui context driven frame by frame, and what its accessibility tree shows.

use craft_assist_ui::{Look, Palette};
use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Ui, accesskit, pos2, vec2};

pub fn look() -> Look<'static> {
    Look { tr: &|s| s.to_string(), palette: Palette::from_visuals(&egui::Visuals::light()) }
}

pub struct Screen {
    ctx: Context,
    time: f64,
}

impl Screen {
    pub fn new() -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|style| {
            style.animation_time = 0.0;
            style.visuals.text_cursor.blink = false;
        });
        Self { ctx, time: 0.0 }
    }

    pub fn frame(&mut self, events: Vec<Event>, show: &mut dyn FnMut(&mut Ui)) -> FullOutput {
        self.time += 1.0 / 60.0;
        let raw =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 1400.0))), time: Some(self.time), events, ..Default::default() };
        let mut output = self.ctx.run_ui(raw, |ui| show(ui));
        output.textures_delta.clear();
        output
    }

    /// Clicks the enabled control named `label`.
    pub fn click(&mut self, label: &str, show: &mut dyn FnMut(&mut Ui)) {
        let output = self.frame(Vec::new(), show);
        let Some(at) = seen(&output).into_iter().find(|s| s.control() && !s.disabled && s.label == label).and_then(|s| s.at()) else {
            panic!("nothing to click named {label:?}; controls: {:?}", controls(&output));
        };
        self.frame(vec![Event::PointerMoved(at)], show);
        self.frame(vec![press(at, true)], show);
        self.frame(vec![press(at, false)], show);
    }
}

fn press(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

pub fn key(key: egui::Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

pub struct Seen {
    pub role: accesskit::Role,
    pub label: String,
    pub live: bool,
    bounds: Option<accesskit::Rect>,
    disabled: bool,
}

impl Seen {
    fn control(&self) -> bool {
        matches!(
            self.role,
            accesskit::Role::Button
                | accesskit::Role::RadioButton
                | accesskit::Role::CheckBox
                | accesskit::Role::TextInput
                | accesskit::Role::PasswordInput
        )
    }

    pub fn width(&self) -> f64 {
        self.bounds.map_or(0.0, |b| b.x1 - b.x0)
    }

    fn at(&self) -> Option<Pos2> {
        self.bounds.map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    }
}

pub fn seen(output: &FullOutput) -> Vec<Seen> {
    let Some(tree) = output.platform_output.accesskit_update.as_ref() else { return Vec::new() };
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            let text = node.label().or_else(|| node.value().filter(|v| !v.is_empty())).or_else(|| node.placeholder());
            text.map(|text| Seen {
                role: node.role(),
                label: text.to_owned(),
                live: node.live().is_some(),
                bounds: node.bounds(),
                disabled: node.is_disabled(),
            })
        })
        .collect()
}

pub fn controls(output: &FullOutput) -> Vec<String> {
    seen(output).into_iter().filter(Seen::control).map(|s| s.label).collect()
}

pub fn says(output: &FullOutput, fragment: &str) -> bool {
    seen(output).iter().any(|s| s.label.contains(fragment))
}

/// What the live region reads now.
pub fn live_text(output: &FullOutput) -> Vec<String> {
    seen(output).into_iter().filter(|s| s.live).map(|s| s.label).collect()
}
