//! Embeds the application icon into the Windows executable.
//!
//! Linux gets its icon from the installed `.desktop` entry and macOS from the
//! `.app` bundle, but on Windows the icon has to live inside the binary — it is
//! what Explorer, the taskbar and any shortcut the user makes all read.

fn main() {
    println!("cargo:rerun-if-changed=assets/fillscreen.ico");

    // Keyed on the target rather than `cfg!(windows)`, which in a build script
    // describes the machine doing the building.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/fillscreen.ico");

    // Worth a working binary with a blank icon, not a failed build: this needs
    // a resource compiler, and a cross-build host may not have one.
    if let Err(err) = resource.compile() {
        println!("cargo:warning=could not embed the Windows icon: {err}");
    }
}
