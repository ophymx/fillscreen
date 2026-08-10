//! Keeping the screen awake while a panel is showing.
//!
//! A key-light panel is useless if the screen blanks ten minutes into a call,
//! and a blanked monitor defeats the point of deliberately blanking it. So
//! while any panel is on screen we hold an idle inhibitor, and release it as
//! soon as the last one closes.
//!
//! Underneath this is `org.freedesktop.ScreenSaver` on Linux (the interface
//! GNOME, KDE and friends honor), `SetThreadExecutionState` on Windows, and an
//! `IOPMAssertion` on macOS.

/// Holds an idle inhibitor for as long as it is asked to.
///
/// Inhibition is best-effort: a machine with no session bus, or a desktop that
/// doesn't implement the interface, should still get working color panels.
#[derive(Default)]
pub struct IdleInhibitor {
    /// Releases the inhibitor when dropped.
    handle: Option<keepawake::KeepAwake>,
    /// So a desktop that can't inhibit doesn't reprint the warning on every toggle.
    warned: bool,
}

impl IdleInhibitor {
    /// Acquire or release the inhibitor so it matches `wanted`.
    ///
    /// Cheap to call on every panel change — repeat calls in the same state do
    /// nothing.
    pub fn set(&mut self, wanted: bool) {
        match (wanted, self.handle.is_some()) {
            (true, false) => self.acquire(),
            (false, true) => self.handle = None,
            _ => {}
        }
    }

    fn acquire(&mut self) {
        // Blocking idle-triggered suspend as well as display blanking is the
        // better outcome, but it needs the system bus. Fall back to inhibiting
        // just the display rather than giving up entirely.
        let attempt = |also_block_idle: bool| {
            keepawake::Builder::default()
                .display(true)
                .idle(also_block_idle)
                .app_name("fillscreen")
                .app_reverse_domain("io.github.ophymx.fillscreen")
                .reason("A color panel is on screen")
                .create()
        };

        match attempt(true).or_else(|_| attempt(false)) {
            Ok(handle) => self.handle = Some(handle),
            Err(err) => {
                if !self.warned {
                    eprintln!(
                        "fillscreen: could not inhibit the screensaver ({err}); \
                         panels may be blanked by your screen timeout"
                    );
                    self.warned = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The state machine must not depend on inhibition actually succeeding —
    /// headless machines and desktops without the interface still run panels.
    #[test]
    fn toggling_is_idempotent_and_never_panics() {
        let mut inhibitor = IdleInhibitor::default();

        inhibitor.set(false);
        assert!(
            inhibitor.handle.is_none(),
            "released state should hold nothing"
        );

        inhibitor.set(true);
        let acquired = inhibitor.handle.is_some();
        inhibitor.set(true);
        assert_eq!(
            inhibitor.handle.is_some(),
            acquired,
            "a repeat request must not replace a live inhibitor"
        );

        inhibitor.set(false);
        assert!(inhibitor.handle.is_none(), "release must drop the handle");
    }
}
