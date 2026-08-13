//! fillscreen — turn spare monitors into blank screens or soft key lights.
//!
//! One winit event loop owns every window: a small egui control window plus one
//! borderless fullscreen panel per display you switch on.

// Don't pop a console window alongside the GUI on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod awake;
mod color;
mod config;
mod gpu;
mod monitor;
mod ui;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId};

use config::Config;
use gpu::{Gpu, WindowSurface};
use monitor::MonitorInfo;

/// Matches the installed desktop entry, `io.github.ophymx.fillscreen.desktop`.
const APP_ID: &str = "io.github.ophymx.fillscreen";

const HELP: &str = "\
fillscreen — display a solid color on any monitor

Blank the monitors you're not using during a video call, or turn one into a
soft key light so you're better lit on camera.

USAGE:
    fillscreen [OPTIONS]

OPTIONS:
    --portable    Keep settings in fillscreen.json next to the executable
    -h, --help    Print this help
    -V, --version Print version

Settings are read from $FILLSCREEN_CONFIG, then fillscreen.json beside the
executable, then the per-user config directory.
";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut portable = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--portable" => portable = true,
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("fillscreen {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => {
                eprintln!("fillscreen: unrecognized argument {other:?}\n");
                print!("{HELP}");
                std::process::exit(2);
            }
        }
    }

    let config_path = config::config_path(portable);
    let app_config = Config::load(&config_path);

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App {
        gpu: None,
        control: None,
        panels: HashMap::new(),
        panel_ids: HashMap::new(),
        monitors: Vec::new(),
        config: app_config,
        config_path,
        dirty: false,
        inhibitor: awake::IdleInhibitor::default(),
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}

/// Tag a window with the identity the desktop shell looks for.
///
/// A packaged install ships `io.github.ophymx.fillscreen.desktop`, and the
/// shell binds that entry's name and icon to a window by matching the Wayland
/// `app_id` — or the class half of X11's `WM_CLASS` — against `StartupWMClass`.
/// Without this the taskbar shows an unnamed generic entry beside the launcher
/// icon instead of on it.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn with_app_id(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    use winit::platform::x11::WindowAttributesExtX11;

    // Both extension traits spell this `with_name`, so call them by path.
    let attributes = WindowAttributesExtWayland::with_name(attributes, APP_ID, "fillscreen");
    WindowAttributesExtX11::with_name(attributes, APP_ID, "fillscreen")
}

/// Windows and macOS identify an app by its bundle or executable, not a class
/// string set at window creation.
#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
)))]
fn with_app_id(attributes: WindowAttributes) -> WindowAttributes {
    attributes
}

struct ControlWindow {
    window: Arc<Window>,
    surface: WindowSurface,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
}

struct Panel {
    key: String,
    window: Arc<Window>,
    surface: WindowSurface,
    color: [f32; 3],
}

struct App {
    gpu: Option<Gpu>,
    control: Option<ControlWindow>,
    panels: HashMap<WindowId, Panel>,
    panel_ids: HashMap<String, WindowId>,
    monitors: Vec<MonitorInfo>,
    config: Config,
    config_path: PathBuf,
    /// Settings changed since the last write. See `App::apply`.
    dirty: bool,
    /// Held while at least one panel is on screen.
    inhibitor: awake::IdleInhibitor,
}

impl ApplicationHandler for App {
    /// A deadline set from egui's `repaint_delay` has come due — draw the frame
    /// it asked for.
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. })
            && let Some(control) = self.control.as_ref()
        {
            control.window.request_redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.control.is_some() {
            return;
        }

        self.monitors = monitor::enumerate(event_loop);

        let attributes = with_app_id(
            Window::default_attributes()
                .with_title("fillscreen")
                .with_inner_size(winit::dpi::LogicalSize::new(430.0, 660.0))
                .with_min_inner_size(winit::dpi::LogicalSize::new(360.0, 320.0)),
        );

        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("fillscreen: could not open the control window: {err}");
                event_loop.exit();
                return;
            }
        };

        let (gpu, surface) = match Gpu::new(event_loop, window.clone()) {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("fillscreen: {err}");
                event_loop.exit();
                return;
            }
        };

        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            surface.format(),
            egui_wgpu::RendererOptions::default(),
        );

        self.gpu = Some(gpu);
        self.control = Some(ControlWindow {
            window,
            surface,
            egui_ctx,
            egui_state,
            renderer,
        });
        // Restoring what was switched on last time is the same decision a
        // rescan makes, with nothing open yet.
        let present: Vec<String> = self.monitors.iter().map(|m| m.key.clone()).collect();
        let config = &self.config;
        let plan = monitor::reconcile(&[], &present, |key| {
            config.get(key).is_some_and(|s| s.enabled)
        });
        for key in plan.to_open {
            self.show_panel(event_loop, &key);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.is_control(window_id) {
            self.control_event(event_loop, event);
        } else if self.panels.contains_key(&window_id) {
            self.panel_event(window_id, event);
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.flush_config();
        // Don't rely on drop order to hand the screen back to the screensaver.
        self.inhibitor.set(false);
    }
}

impl App {
    fn is_control(&self, window_id: WindowId) -> bool {
        self.control
            .as_ref()
            .is_some_and(|c| c.window.id() == window_id)
    }

    fn control_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        {
            let Some(control) = self.control.as_mut() else {
                return;
            };
            // egui never consumes the events we act on below, so its `consumed`
            // flag is not interesting here.
            let response = control.egui_state.on_window_event(&control.window, &event);
            if response.repaint {
                control.window.request_redraw();
            }
        }

        match event {
            WindowEvent::CloseRequested => {
                self.flush_config();
                event_loop.exit();
            }
            // Switching away to the call app is a good moment to bank any
            // slider tweaks that haven't been written yet.
            WindowEvent::Focused(false) => self.flush_config(),
            WindowEvent::Resized(size) => {
                if let (Some(gpu), Some(control)) = (self.gpu.as_ref(), self.control.as_mut()) {
                    control.surface.resize(gpu, size.width, size.height);
                    control.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                let (actions, repaint_after) = self.redraw_control();
                // egui asks for a *later* frame to finish an animation or pop a
                // tooltip. Under `ControlFlow::Wait` nothing else would wake us
                // to draw it, so schedule the wake-up. A delay of `MAX` is
                // egui's "nothing pending", and adding it to an `Instant` would
                // overflow — hence `checked_add`.
                let deadline = repaint_after
                    .filter(|delay| !delay.is_zero())
                    .and_then(|delay| std::time::Instant::now().checked_add(delay));
                event_loop.set_control_flow(match deadline {
                    Some(deadline) => ControlFlow::WaitUntil(deadline),
                    None => ControlFlow::Wait,
                });
                self.apply(event_loop, actions);
            }
            _ => {}
        }
    }

    fn panel_event(&mut self, window_id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                if let (Some(gpu), Some(panel)) =
                    (self.gpu.as_ref(), self.panels.get_mut(&window_id))
                {
                    panel.surface.fill(gpu, panel.color);
                }
            }
            WindowEvent::Resized(size) => {
                if let (Some(gpu), Some(panel)) =
                    (self.gpu.as_ref(), self.panels.get_mut(&window_id))
                {
                    panel.surface.resize(gpu, size.width, size.height);
                    panel.window.request_redraw();
                }
            }
            // Esc is the escape hatch when a panel has swallowed the display the
            // control window was on.
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            }
            | WindowEvent::CloseRequested => {
                if let Some(panel) = self.panels.get(&window_id) {
                    let key = panel.key.clone();
                    self.config.entry(&key).enabled = false;
                    self.hide_panel(&key);
                    self.dirty = true;
                    self.flush_config();
                    if let Some(control) = self.control.as_ref() {
                        control.window.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

    /// Draw one frame of the control window, returning the side effects the UI
    /// asked for and how long egui wants before the next frame.
    fn redraw_control(&mut self) -> (Vec<ui::Action>, Option<std::time::Duration>) {
        let App {
            gpu,
            control,
            monitors,
            config,
            ..
        } = self;

        let (Some(gpu), Some(control)) = (gpu.as_ref(), control.as_mut()) else {
            return (Vec::new(), None);
        };

        let raw_input = control.egui_state.take_egui_input(&control.window);
        let mut actions = Vec::new();
        let mut background = egui::Color32::BLACK;
        let egui::FullOutput {
            platform_output,
            mut textures_delta,
            shapes,
            pixels_per_point,
            viewport_output,
        } = control.egui_ctx.run_ui(raw_input, |ui| {
            background = ui.visuals().window_fill();
            actions = ui::draw(ui, monitors, config);
        });

        control
            .egui_state
            .handle_platform_output(&control.window, platform_output);

        // Texture uploads and frees are independent of the swapchain, and egui
        // insists every delta is consumed — so handle them before anything that
        // can bail out early.
        for (id, deltas) in &textures_delta.set {
            for delta in deltas {
                control
                    .renderer
                    .update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        for id in &textures_delta.free {
            control.renderer.free_texture(id);
        }
        textures_delta.clear();

        let repaint_after = viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|viewport| viewport.repaint_delay);

        let Some(frame) = control.surface.acquire(gpu) else {
            control.window.request_redraw();
            return (actions, None);
        };

        let (width, height) = control.surface.size();
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point,
        };

        let jobs = control.egui_ctx.tessellate(shapes, pixels_per_point);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fillscreen control"),
            });
        let user_buffers =
            control
                .renderer
                .update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("fillscreen control ui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(gpu::clear_color(
                                color::from_bytes([background.r(), background.g(), background.b()]),
                                control.surface.format(),
                            )),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            control.renderer.render(&mut pass, &jobs, &screen);
        }

        gpu.queue
            .submit(user_buffers.into_iter().chain(Some(encoder.finish())));
        gpu.queue.present(frame);

        if repaint_after.is_some_and(|delay| delay.is_zero()) {
            control.window.request_redraw();
        }

        (actions, repaint_after)
    }

    fn apply(&mut self, event_loop: &ActiveEventLoop, actions: Vec<ui::Action>) {
        // Switching a panel on or off is a deliberate, occasional act, so it is
        // worth writing out immediately. Color and brightness changes arrive
        // every frame of a slider drag, so those only mark the config dirty and
        // get flushed later — otherwise a single drag means hundreds of writes.
        let mut flush_now = false;

        for action in actions {
            match action {
                ui::Action::Show(key) => {
                    self.show_panel(event_loop, &key);
                    self.dirty = true;
                    flush_now = true;
                }
                ui::Action::Hide(key) => {
                    self.hide_panel(&key);
                    self.dirty = true;
                    flush_now = true;
                }
                ui::Action::Repaint(key) => {
                    self.repaint_panel(&key);
                    self.dirty = true;
                }
                ui::Action::RefreshMonitors => {
                    self.rescan(event_loop);
                }
            }
        }

        if flush_now {
            self.flush_config();
        }
    }

    fn flush_config(&mut self) {
        if self.dirty {
            self.config.save(&self.config_path);
            self.dirty = false;
        }
    }

    fn show_panel(&mut self, event_loop: &ActiveEventLoop, key: &str) {
        if self.panel_ids.contains_key(key) {
            self.repaint_panel(key);
            return;
        }

        let Some(monitor) = self.monitors.iter().find(|m| m.key == key).cloned() else {
            return;
        };
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };

        // Fullscreening onto an explicit monitor handle is the portable
        // placement primitive — Wayland won't honor an absolute position, but it
        // will fullscreen a surface onto the output we name.
        let attributes = with_app_id(
            Window::default_attributes()
                .with_title(format!("fillscreen — {}", monitor.label))
                .with_decorations(false)
                .with_resizable(false)
                .with_fullscreen(Some(Fullscreen::Borderless(Some(monitor.handle.clone())))),
        );

        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!(
                    "fillscreen: could not open a panel on {}: {err}",
                    monitor.label
                );
                return;
            }
        };
        window.set_cursor_visible(false);

        let surface = match gpu.attach(window.clone()) {
            Ok(surface) => surface,
            Err(err) => {
                eprintln!("fillscreen: {err}");
                return;
            }
        };

        let color = self
            .config
            .get(key)
            .map(|s| s.resolved_color())
            .unwrap_or([0.0, 0.0, 0.0]);
        let id = window.id();
        window.request_redraw();

        self.panel_ids.insert(key.to_owned(), id);
        self.panels.insert(
            id,
            Panel {
                key: key.to_owned(),
                window,
                surface,
                color,
            },
        );
        self.sync_inhibitor();
    }

    fn hide_panel(&mut self, key: &str) {
        if let Some(id) = self.panel_ids.remove(key) {
            // Dropping the panel drops its surface and its last window handle,
            // which closes the window.
            self.panels.remove(&id);
        }
        self.sync_inhibitor();
    }

    /// Keep the screen awake exactly while something is on screen to keep awake
    /// for. Called from the only two places `panels` changes.
    fn sync_inhibitor(&mut self) {
        self.inhibitor.set(!self.panels.is_empty());
    }

    fn repaint_panel(&mut self, key: &str) {
        let Some(id) = self.panel_ids.get(key).copied() else {
            return;
        };
        let Some(settings) = self.config.get(key) else {
            return;
        };
        let color = settings.resolved_color();

        if let Some(panel) = self.panels.get_mut(&id) {
            panel.color = color;
            panel.window.request_redraw();
        }
    }

    /// Re-enumerate displays and make the panels on screen match what is
    /// actually attached. See [`monitor::reconcile`] for the decision itself.
    fn rescan(&mut self, event_loop: &ActiveEventLoop) {
        self.monitors = monitor::enumerate(event_loop);

        let open: Vec<String> = self.panel_ids.keys().cloned().collect();
        let present: Vec<String> = self.monitors.iter().map(|m| m.key.clone()).collect();
        let config = &self.config;
        let plan = monitor::reconcile(&open, &present, |key| {
            config.get(key).is_some_and(|s| s.enabled)
        });

        for key in plan.to_close {
            self.hide_panel(&key);
        }
        for key in plan.to_open {
            self.show_panel(event_loop, &key);
        }

        if let Some(control) = self.control.as_ref() {
            control.window.request_redraw();
        }
    }
}
