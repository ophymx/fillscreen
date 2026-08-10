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

/// The panels to close and open so that what is on screen matches the displays
/// that are actually attached.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reconciliation {
    pub to_close: Vec<String>,
    pub to_open: Vec<String>,
}

/// Work out what a rescan has to change, given monitor *keys* only.
///
/// Keys rather than [`MonitorInfo`] on purpose: a `MonitorInfo` owns a
/// `MonitorHandle`, which can only come from a live event loop, so a function
/// taking one could never be tested without plugging a real monitor in. Keys
/// are all the decision needs.
///
/// `enabled` reports whether the config wants a panel on that display.
pub fn reconcile(
    open: &[String],
    present: &[String],
    enabled: impl Fn(&str) -> bool,
) -> Reconciliation {
    // Close a panel when its display is gone, and also when the config no
    // longer wants it — the two ways an open panel can be wrong.
    let mut to_close: Vec<String> = open
        .iter()
        .filter(|key| !present.iter().any(|p| p == *key) || !enabled(key))
        .cloned()
        .collect();

    let mut to_open: Vec<String> = present
        .iter()
        .filter(|key| enabled(key) && !open.iter().any(|o| o == *key))
        .cloned()
        .collect();

    // `open` comes from a HashMap, so sort to keep the outcome deterministic.
    to_close.sort();
    to_open.sort();

    Reconciliation { to_close, to_open }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|k| (*k).to_owned()).collect()
    }

    /// Every panel that should be on is on: a rescan must not churn windows.
    #[test]
    fn a_steady_state_needs_no_changes() {
        let plan = reconcile(&keys(&["eDP-1"]), &keys(&["eDP-1", "DP-2"]), |key| {
            key == "eDP-1"
        });
        assert_eq!(plan, Reconciliation::default());
    }

    #[test]
    fn unplugging_a_display_closes_its_panel() {
        let plan = reconcile(&keys(&["eDP-1", "DP-2"]), &keys(&["eDP-1"]), |_| true);
        assert_eq!(plan.to_close, keys(&["DP-2"]));
        assert!(plan.to_open.is_empty());
    }

    /// The config still wants this display; it just wasn't attached until now.
    #[test]
    fn plugging_a_display_in_opens_the_panel_the_config_asked_for() {
        let plan = reconcile(&keys(&["eDP-1"]), &keys(&["eDP-1", "DP-2"]), |_| true);
        assert!(plan.to_close.is_empty());
        assert_eq!(plan.to_open, keys(&["DP-2"]));
    }

    #[test]
    fn an_attached_display_that_is_switched_off_is_left_alone() {
        let plan = reconcile(&[], &keys(&["eDP-1", "DP-2"]), |_| false);
        assert_eq!(plan, Reconciliation::default());
    }

    /// Belt and braces: if a panel is somehow open for a display the config has
    /// switched off, a rescan should settle the disagreement by closing it.
    #[test]
    fn a_panel_the_config_no_longer_wants_is_closed() {
        let plan = reconcile(&keys(&["DP-2"]), &keys(&["eDP-1", "DP-2"]), |_| false);
        assert_eq!(plan.to_close, keys(&["DP-2"]));
        assert!(plan.to_open.is_empty());
    }

    /// Swapping one monitor for another in a single rescan.
    #[test]
    fn a_swapped_display_is_closed_and_the_new_one_opened() {
        let plan = reconcile(&keys(&["DP-2"]), &keys(&["eDP-1", "DP-3"]), |key| {
            key != "eDP-1"
        });
        assert_eq!(plan.to_close, keys(&["DP-2"]));
        assert_eq!(plan.to_open, keys(&["DP-3"]));
    }

    /// A panel is opened once, not once per rescan, no matter how often the
    /// button is pressed.
    #[test]
    fn reopening_is_not_proposed_for_a_panel_already_on_screen() {
        let present = keys(&["eDP-1", "DP-2"]);
        let plan = reconcile(&present, &present, |_| true);
        assert_eq!(plan, Reconciliation::default());
    }

    /// `open` arrives from a `HashMap`, so the plan must not depend on the
    /// order it happens to iterate in.
    #[test]
    fn the_plan_is_ordered_regardless_of_input_order() {
        let forwards = reconcile(&keys(&["DP-3", "DP-2", "eDP-1"]), &[], |_| true);
        let backwards = reconcile(&keys(&["eDP-1", "DP-2", "DP-3"]), &[], |_| true);
        assert_eq!(forwards, backwards);
        assert_eq!(forwards.to_close, keys(&["DP-2", "DP-3", "eDP-1"]));
    }

    /// Losing every display closes everything, and proposes nothing to open.
    #[test]
    fn losing_all_displays_closes_all_panels() {
        let plan = reconcile(&keys(&["eDP-1", "DP-2"]), &[], |_| true);
        assert_eq!(plan.to_close, keys(&["DP-2", "eDP-1"]));
        assert!(plan.to_open.is_empty());
    }
}
