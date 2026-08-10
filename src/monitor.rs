//! Monitor enumeration.
//!
//! Driving winit's event loop directly (rather than through a toolkit that hides
//! it) is what makes this possible: `available_monitors` plus
//! `Fullscreen::Borderless(Some(monitor))` is the one placement mechanism that
//! works on Wayland, X11, Windows and macOS alike. Wayland deliberately refuses
//! to let a client position its own windows, so asking the compositor to
//! fullscreen a surface onto a named output is the only portable route.

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;

#[derive(Clone)]
pub struct MonitorInfo {
    /// Stable identifier used as the config key.
    pub key: String,
    /// Human-facing description.
    pub label: String,
    pub handle: MonitorHandle,
    pub size: PhysicalSize<u32>,
    pub position: PhysicalPosition<i32>,
    pub scale: f64,
    pub is_primary: bool,
}

pub fn enumerate(event_loop: &ActiveEventLoop) -> Vec<MonitorInfo> {
    let primary = event_loop.primary_monitor();

    event_loop
        .available_monitors()
        .enumerate()
        .map(|(index, handle)| {
            let size = handle.size();
            let position = handle.position();
            let name = handle.name();

            // A connector name ("eDP-1", "DP-3", "\\.\DISPLAY2") survives
            // resolution changes and reboots; geometry is the fallback when a
            // platform gives us nothing.
            let key = name.clone().unwrap_or_else(|| {
                format!(
                    "display-{index}@{}x{}+{}+{}",
                    size.width, size.height, position.x, position.y
                )
            });

            let label = name.unwrap_or_else(|| format!("Display {}", index + 1));
            let is_primary = primary.as_ref() == Some(&handle);
            let scale = handle.scale_factor();

            MonitorInfo {
                key,
                label,
                handle,
                size,
                position,
                scale,
                is_primary,
            }
        })
        .collect()
}

impl MonitorInfo {
    /// e.g. `2560 × 1440 @ 60 Hz`
    pub fn geometry_summary(&self) -> String {
        let refresh = self
            .handle
            .refresh_rate_millihertz()
            .map(|mhz| format!(" @ {} Hz", (mhz as f32 / 1000.0).round() as u32))
            .unwrap_or_default();

        format!("{} × {}{}", self.size.width, self.size.height, refresh)
    }

    /// e.g. `at 2560, 0 · 150% scale`
    pub fn placement_summary(&self) -> String {
        let scale = if (self.scale - 1.0).abs() > 0.01 {
            format!(" · {:.0}% scale", self.scale * 100.0)
        } else {
            String::new()
        };

        format!("at {}, {}{}", self.position.x, self.position.y, scale)
    }
}
