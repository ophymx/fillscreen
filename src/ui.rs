//! The egui control window.
//!
//! `draw` mutates the config directly and reports back the side effects that
//! need a window created, destroyed or repainted.

use crate::color;
use crate::config::{Config, LightMode, PanelSettings};
use crate::monitor::MonitorInfo;

pub enum Action {
    Show(String),
    Hide(String),
    Repaint(String),
    RefreshMonitors,
}

/// Named starting points. Kelvin values are the usual photographic references.
const PRESETS: &[(&str, Preset)] = &[
    ("Blank", Preset::Black),
    ("Warm 3200K", Preset::Kelvin(3200.0)),
    ("Neutral 5000K", Preset::Kelvin(5000.0)),
    ("Daylight 5600K", Preset::Kelvin(5600.0)),
    ("Cool 6500K", Preset::Kelvin(6500.0)),
];

#[derive(Clone, Copy)]
enum Preset {
    Black,
    Kelvin(f32),
}

impl Preset {
    fn apply(self, settings: &mut PanelSettings) {
        match self {
            Self::Black => {
                settings.mode = LightMode::Custom;
                settings.custom = [0.0, 0.0, 0.0];
                settings.brightness = 1.0;
            }
            Self::Kelvin(k) => {
                settings.mode = LightMode::Temperature;
                settings.kelvin = k;
                if settings.brightness < 0.05 {
                    settings.brightness = 0.8;
                }
            }
        }
    }
}

pub fn draw(root: &mut egui::Ui, monitors: &[MonitorInfo], cfg: &mut Config) -> Vec<Action> {
    let mut actions = Vec::new();

    egui::Panel::top("toolbar").show(root, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.heading("fillscreen");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Rescan displays")
                    .on_hover_text("Pick up monitors plugged in since launch")
                    .clicked()
                {
                    actions.push(Action::RefreshMonitors);
                }
                if ui.button("All off").clicked() {
                    for monitor in monitors {
                        if cfg.entry(&monitor.key).enabled {
                            cfg.entry(&monitor.key).enabled = false;
                            actions.push(Action::Hide(monitor.key.clone()));
                        }
                    }
                }
            });
        });
        ui.add_space(4.0);
    });

    egui::Panel::bottom("hint").show(root, |ui| {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new("Press Esc on a panel to switch that display off.")
                .small()
                .weak(),
        );
        ui.add_space(2.0);
    });

    egui::CentralPanel::default().show(root, |ui| {
        if monitors.is_empty() {
            ui.label("No displays detected.");
            return;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for monitor in monitors {
                monitor_card(ui, monitor, cfg, &mut actions);
                ui.add_space(6.0);
            }
        });
    });

    actions
}

fn monitor_card(
    ui: &mut egui::Ui,
    monitor: &MonitorInfo,
    cfg: &mut Config,
    actions: &mut Vec<Action>,
) {
    let key = monitor.key.clone();
    let settings = cfg.entry(&key);

    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            swatch(ui, settings.resolved_color());

            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(&monitor.label);
                    if monitor.is_primary {
                        ui.label(egui::RichText::new("primary").small().weak());
                    }
                });
                ui.label(
                    egui::RichText::new(monitor.geometry_summary())
                        .small()
                        .weak(),
                )
                .on_hover_text(monitor.placement_summary());
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut enabled = settings.enabled;
                if ui.toggle_value(&mut enabled, "On").changed() {
                    settings.enabled = enabled;
                    actions.push(if enabled {
                        Action::Show(key.clone())
                    } else {
                        Action::Hide(key.clone())
                    });
                }
            });
        });

        ui.separator();

        let mut changed = false;

        ui.horizontal_wrapped(|ui| {
            for (label, preset) in PRESETS {
                if ui.button(*label).clicked() {
                    preset.apply(settings);
                    changed = true;
                }
            }
        });

        ui.add_space(4.0);

        ui.horizontal(|ui| {
            changed |= ui
                .selectable_value(&mut settings.mode, LightMode::Temperature, "Temperature")
                .changed();
            changed |= ui
                .selectable_value(&mut settings.mode, LightMode::Custom, "Custom color")
                .changed();
        });

        match settings.mode {
            LightMode::Temperature => {
                changed |= ui
                    .add(
                        egui::Slider::new(&mut settings.kelvin, 2000.0..=10000.0)
                            .suffix(" K")
                            .text("Temperature"),
                    )
                    .changed();
            }
            LightMode::Custom => {
                ui.horizontal(|ui| {
                    let mut rgb = color::to_bytes(settings.custom);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        settings.custom = color::from_bytes(rgb);
                        changed = true;
                    }
                    ui.label("Color");
                });
            }
        }

        changed |= ui
            .add(
                egui::Slider::new(&mut settings.brightness, 0.0..=1.0)
                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0))
                    .text("Brightness"),
            )
            .changed();

        if changed && settings.enabled {
            actions.push(Action::Repaint(key.clone()));
        }
    });
}

/// An honest preview of the color this display would show.
///
/// Deliberately not dimmed when the panel is off: the swatch is the one place
/// you can judge a color before committing it to a monitor, so it has to be the
/// color you will actually get. Whether the panel is on is already said twice
/// over — by the On toggle, and by the display itself.
fn swatch(ui: &mut egui::Ui, srgb: [f32; 3]) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(44.0, 44.0), egui::Sense::hover());
    let [r, g, b] = color::to_bytes(srgb);

    ui.painter()
        .rect_filled(rect, 4.0, egui::Color32::from_rgb(r, g, b));
    ui.painter().rect_stroke(
        rect,
        4.0,
        ui.visuals().widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
}
