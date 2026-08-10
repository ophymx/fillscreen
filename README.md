# fillscreen

Display a solid color on any monitor.

Two uses, one tool:

- **Blank the monitors you're not using** during a video call, so a stray
  notification or a bright window doesn't distract you (or leak onto a shared
  screen).
- **Turn a spare monitor into a soft key light**, so you're better lit on
  camera. Pick a color temperature and a brightness, and the display becomes a
  large, diffuse light source pointed right at you.

Single binary, no installer, nothing to configure before first run.

## Building

Needs Rust 1.95 or newer.

```sh
cargo build --release
```

The binary lands at `target/release/fillscreen`. Copy it anywhere.

## Using it

Launch it and you get a control window listing every display it can see. For
each one:

| Control | What it does |
| --- | --- |
| **On** | Opens or closes the fullscreen color panel on that display |
| **Presets** | Blank (black), or 3200 K / 5000 K / 5600 K / 6500 K white |
| **Temperature** | Black-body color temperature, 2000–10000 K |
| **Custom color** | Any color you like, via a color picker |
| **Brightness** | Dims the chosen color, 0–100% |

**Press `Esc` on a panel to switch that display off.** That's the way back if a
panel has covered the display your control window was on.

`All off` closes every panel at once. `Rescan displays` picks up monitors you
plugged in after launch.

Whatever you had switched on is restored the next time you start.

While any panel is on screen, your screensaver and display-sleep timer are held
off, so a key light won't blank itself twenty minutes into a call. The
inhibitor is released as soon as the last panel closes.

### Options

```
--portable    Keep settings in fillscreen.json next to the executable
-h, --help    Print help
-V, --version Print version
```

### Where settings live

In priority order:

1. `$FILLSCREEN_CONFIG`, if set
2. `fillscreen.json` next to the executable — used automatically if that file
   already exists, or created there when you pass `--portable`
3. Otherwise the usual per-user config directory
   (`~/.config/fillscreen/config.json` on Linux, `%APPDATA%` on Windows,
   `~/Library/Application Support` on macOS)

So the binary plus a `fillscreen.json` beside it travels on a USB stick with
your settings intact.

## How it works, and why it's built this way

The hard part of this app is not drawing a rectangle — it's putting that
rectangle on *the monitor you chose*.

Wayland deliberately refuses to let a client position its own windows, so the
obvious approach (enumerate monitors, move a window to those coordinates, go
fullscreen) simply doesn't work there. It fails silently: the window opens
wherever the compositor feels like putting it. The usual Wayland workaround,
the `wlr-layer-shell` protocol, isn't available under GNOME, since Mutter
doesn't implement it.

What *does* work everywhere is asking the compositor to fullscreen a surface
onto a **named output** — `xdg_toplevel.set_fullscreen(output)` on Wayland,
with equivalents on X11, Windows and macOS. In winit that is:

```rust
Fullscreen::Borderless(Some(monitor_handle))
```

So `fillscreen` drives winit's event loop directly rather than going through a
GUI toolkit that hides it. Toolkits generally don't expose monitor handles —
iced 0.14, for example, has no monitor enumeration at all, and its
`Mode::Fullscreen` always targets the window's *current* monitor. Owning the
event loop is what buys correct, automatic placement on every platform with no
per-platform fallbacks.

From there the structure is small:

| File | Role |
| --- | --- |
| `src/main.rs` | The winit `ApplicationHandler`: one event loop owning the control window and every panel |
| `src/monitor.rs` | Monitor enumeration and stable per-display keys |
| `src/gpu.rs` | Shared wgpu context, one surface per window |
| `src/color.rs` | Black-body temperature → sRGB, and sRGB ↔ linear |
| `src/config.rs` | Persisted per-monitor settings |
| `src/ui.rs` | The egui control panel |
| `src/awake.rs` | Holds an idle inhibitor while any panel is on screen |

Panels have no widgets at all — a panel is a fullscreen render pass that clears
to one color, which is why they cost essentially nothing to keep on screen.
egui only renders the control window.

One subtlety worth knowing if you touch the rendering: wgpu treats a render
pass clear value as *linear* light when the target format is sRGB, and writes
it verbatim otherwise. `gpu::clear_color` converts based on the surface format
it actually got, so the color you pick is the color you see.

Idle inhibition goes through `org.freedesktop.ScreenSaver` on Linux — the
interface GNOME, KDE and others honor, on both X11 and Wayland — with
`SetThreadExecutionState` on Windows and an `IOPMAssertion` on macOS. It is
best-effort by design: a desktop that doesn't implement it gets a warning on
stderr and fully working panels.

## Known limitations

- **Monitors are keyed by connector name** (`eDP-1`, `DP-3`, `\\.\DISPLAY2`).
  Two identical monitors swapped between ports will swap their settings.
- **Brightness is capped by the display itself.** A panel can only be as bright
  as the monitor's own backlight; for key-light duty, turn the display's
  hardware brightness up too.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or
  <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this crate by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.
