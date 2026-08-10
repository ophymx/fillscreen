//! Persisted per-monitor settings.
//!
//! Portable by preference: if `fillscreen.json` sits next to the executable it
//! wins, so the app plus its config can live on a USB stick. Otherwise settings
//! go to the usual per-user config directory.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightMode {
    /// Color derived from a black-body temperature.
    Temperature,
    /// Freely chosen color.
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanelSettings {
    pub enabled: bool,
    pub mode: LightMode,
    pub kelvin: f32,
    /// 0..1 dimmer.
    pub brightness: f32,
    /// sRGB 0..1, used when `mode` is [`LightMode::Custom`].
    pub custom: [f32; 3],
}

impl Default for PanelSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: LightMode::Temperature,
            // 5000K reads neutral on camera without going clinical.
            kelvin: 5000.0,
            brightness: 0.8,
            custom: [0.0, 0.0, 0.0],
        }
    }
}

impl PanelSettings {
    /// The sRGB color this panel should display right now.
    pub fn resolved_color(&self) -> [f32; 3] {
        let base = match self.mode {
            LightMode::Temperature => color::kelvin_to_srgb(self.kelvin),
            LightMode::Custom => self.custom,
        };
        color::dim(base, self.brightness)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Keyed by monitor key (see `MonitorInfo::key`).
    #[serde(default)]
    pub monitors: BTreeMap<String, PanelSettings>,
}

impl Config {
    pub fn entry(&mut self, key: &str) -> &mut PanelSettings {
        self.monitors.entry(key.to_owned()).or_default()
    }

    pub fn get(&self, key: &str) -> Option<&PanelSettings> {
        self.monitors.get(key)
    }

    pub fn load(path: &PathBuf) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                eprintln!("fillscreen: ignoring unreadable config {path:?}: {err}");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &PathBuf) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_string_pretty(self) {
            Ok(text) => {
                if let Err(err) = std::fs::write(path, text) {
                    eprintln!("fillscreen: could not save config to {path:?}: {err}");
                }
            }
            Err(err) => eprintln!("fillscreen: could not serialize config: {err}"),
        }
    }
}

/// Where settings live, in priority order:
///
/// 1. `$FILLSCREEN_CONFIG`
/// 2. `fillscreen.json` beside the executable — either already there, or
///    requested with `--portable`
/// 3. the per-user config directory
pub fn config_path(portable_requested: bool) -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));

    resolve_config_path(
        std::env::var_os("FILLSCREEN_CONFIG"),
        exe_dir.as_deref(),
        portable_requested,
        &user_config_dir(),
    )
}

/// The decision itself, with every environment lookup already done by the
/// caller — so it is testable without mutating process-wide state.
fn resolve_config_path(
    explicit: Option<OsString>,
    exe_dir: Option<&Path>,
    portable_requested: bool,
    user_dir: &Path,
) -> PathBuf {
    if let Some(explicit) = explicit {
        return PathBuf::from(explicit);
    }

    if let Some(beside_exe) = exe_dir.map(|dir| dir.join("fillscreen.json"))
        && (portable_requested || beside_exe.exists())
    {
        return beside_exe;
    }

    user_dir.join("fillscreen").join("config.json")
}

fn user_config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support");
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg);
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config");
        }
    }

    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fillscreen-test-{name}.json"))
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let path = temp_path("round-trip");
        let _ = std::fs::remove_file(&path);

        let mut original = Config::default();
        let entry = original.entry("DP-3");
        entry.enabled = true;
        entry.mode = LightMode::Custom;
        entry.custom = [0.25, 0.5, 0.75];
        entry.brightness = 0.42;
        original.save(&path);

        let loaded = Config::load(&path);
        let restored = loaded.get("DP-3").expect("monitor entry should persist");
        assert!(restored.enabled);
        assert_eq!(restored.mode, LightMode::Custom);
        assert_eq!(restored.custom, [0.25, 0.5, 0.75]);
        assert!((restored.brightness - 0.42).abs() < 1e-6);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_missing_or_corrupt_file_falls_back_to_defaults() {
        assert!(
            Config::load(&temp_path("does-not-exist"))
                .monitors
                .is_empty()
        );

        let path = temp_path("corrupt");
        std::fs::write(&path, "{ this is not json").unwrap();
        assert!(Config::load(&path).monitors.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn temperature_mode_ignores_the_custom_color() {
        let mut settings = PanelSettings {
            mode: LightMode::Temperature,
            kelvin: 6500.0,
            brightness: 1.0,
            custom: [1.0, 0.0, 0.0],
            enabled: true,
        };
        let warm_white = settings.resolved_color();
        assert!(warm_white[1] > 0.5 && warm_white[2] > 0.5);

        settings.mode = LightMode::Custom;
        assert_eq!(settings.resolved_color(), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn an_explicit_config_path_wins_over_everything() {
        let chosen = resolve_config_path(
            Some(OsString::from("/somewhere/else.json")),
            Some(Path::new("/opt/fillscreen")),
            true,
            Path::new("/home/someone/.config"),
        );
        assert_eq!(chosen, PathBuf::from("/somewhere/else.json"));
    }

    #[test]
    fn portable_puts_the_config_beside_the_executable() {
        let chosen = resolve_config_path(
            None,
            Some(Path::new("/media/usb")),
            true,
            Path::new("/home/someone/.config"),
        );
        assert_eq!(chosen, PathBuf::from("/media/usb/fillscreen.json"));
    }

    /// Without `--portable`, and with no `fillscreen.json` already beside the
    /// executable, settings belong in the per-user config directory.
    #[test]
    fn the_default_is_the_user_config_directory() {
        let chosen = resolve_config_path(
            None,
            Some(Path::new("/usr/bin")),
            false,
            Path::new("/home/someone/.config"),
        );
        assert_eq!(
            chosen,
            PathBuf::from("/home/someone/.config/fillscreen/config.json")
        );
    }
}
