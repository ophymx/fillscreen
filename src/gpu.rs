//! Shared wgpu context plus a thin per-window surface wrapper.
//!
//! Every window in the app — the control window and each color panel — shares
//! one `Instance`/`Adapter`/`Device`/`Queue` and owns a `WindowSurface`.

use std::sync::Arc;

use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::color;

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Bring up wgpu against a first window, returning that window's surface too.
    pub fn new(
        event_loop: &ActiveEventLoop,
        window: Arc<Window>,
    ) -> Result<(Self, WindowSurface), String> {
        // wgpu wants an owned display handle so the instance outlives any one
        // window — panels come and go while the instance stays.
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(
                Box::new(event_loop.owned_display_handle()),
            ));

        let surface = instance
            .create_surface(window.clone())
            .map_err(|err| format!("could not create a surface for the window: {err}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            // Filling rectangles with a solid color is not work worth waking a
            // discrete GPU for.
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|err| format!("no suitable graphics adapter found: {err}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fillscreen device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|err| format!("could not create a graphics device: {err}"))?;

        let gpu = Self {
            instance,
            adapter,
            device,
            queue,
        };

        let size = window.inner_size();
        let surface = WindowSurface::new(&gpu, surface, size.width, size.height)?;

        Ok((gpu, surface))
    }

    /// Attach a newly created window to the existing context.
    pub fn attach(&self, window: Arc<Window>) -> Result<WindowSurface, String> {
        let surface = self
            .instance
            .create_surface(window.clone())
            .map_err(|err| format!("could not create a surface for the window: {err}"))?;

        let size = window.inner_size();
        WindowSurface::new(self, surface, size.width, size.height)
    }
}

pub struct WindowSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Wayland in particular hands us a zero-sized window until the compositor
    /// has had its say, and configuring a zero-sized surface is an error.
    configured: bool,
}

impl WindowSurface {
    fn new(
        gpu: &Gpu,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let mut config = surface
            .get_default_config(&gpu.adapter, width.max(1), height.max(1))
            .ok_or_else(|| "the graphics adapter cannot render to this window".to_owned())?;

        let caps = surface.get_capabilities(&gpu.adapter);
        config.format = preferred_format(&caps.formats, config.format);
        config.view_formats = vec![config.format];

        let mut this = Self {
            surface,
            config,
            configured: false,
        };
        this.resize(gpu, width, height);
        Ok(this)
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if width == 0 || height == 0 {
            self.configured = false;
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&gpu.device, &self.config);
        self.configured = true;
    }

    /// Acquire the next frame, recovering from the usual transient surface errors.
    pub fn acquire(&mut self, gpu: &Gpu) -> Frame {
        if !self.configured {
            return Frame::Skip;
        }
        use wgpu::CurrentSurfaceTexture as Acquired;

        match self.surface.get_current_texture() {
            Acquired::Success(frame) => Frame::Ready(frame),
            Acquired::Suboptimal(frame) => {
                // Usable now; reconfigure so the next frame is a clean match.
                self.surface.configure(&gpu.device, &self.config);
                Frame::Ready(frame)
            }
            Acquired::Outdated | Acquired::Lost => {
                // The swapchain is stale. Reconfigure and ask to be redrawn: this
                // is a transient refresh, not a reason to stop painting.
                self.surface.configure(&gpu.device, &self.config);
                Frame::Retry
            }
            // No drawable right now: the window is occluded, minimized, or between
            // frames. Don't spin retrying — macOS in particular hands us `Occluded`
            // for a fullscreen panel until it is actually on screen, and a
            // `WindowEvent::Occluded(false)` will drive the redraw once it is.
            Acquired::Timeout | Acquired::Occluded => Frame::Skip,
            Acquired::Validation => {
                eprintln!("fillscreen: dropping a frame after a surface validation error");
                Frame::Skip
            }
        }
    }

    /// Fill the whole window with one sRGB color. This is the entire render path
    /// for a panel window.
    ///
    /// Returns `true` when the frame was dropped in a way that a fresh redraw
    /// request should retry (a transient swapchain refresh). Occlusion returns
    /// `false`: nothing to draw into yet, and a visibility event will bring us
    /// back rather than a busy retry loop.
    pub fn fill(&mut self, gpu: &Gpu, srgb: [f32; 3]) -> bool {
        let frame = match self.acquire(gpu) {
            Frame::Ready(frame) => frame,
            Frame::Retry => return true,
            Frame::Skip => return false,
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fillscreen panel"),
            });

        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fillscreen panel fill"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color(srgb, self.config.format)),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });

        gpu.queue.submit(Some(encoder.finish()));
        gpu.queue.present(frame);
        false
    }
}

/// The outcome of asking the swapchain for the next frame to render into.
pub enum Frame {
    /// A frame is ready to draw into.
    Ready(wgpu::SurfaceTexture),
    /// The swapchain was stale and has been reconfigured; the draw should be
    /// retried with a fresh redraw request.
    Retry,
    /// No drawable is available right now (occluded, minimized, or between
    /// frames). Wait for a visibility event instead of spinning.
    Skip,
}

/// Pick the surface format to render into, falling back to `default`.
///
/// egui renders best into a gamma-space target, and it also lets us clear a
/// panel to an sRGB value without converting, so prefer one if offered.
///
/// "Not sRGB" is not enough to identify one, and assuming it was is what made a
/// panel and its preview swatch disagree. A Wayland compositor advertising HDR
/// offers `Rgba16Float` *ahead of* `Bgra8Unorm`, and a float format is
/// extended-range linear light rather than gamma space: clearing one to 0.5
/// does not put mid-grey on screen, and it lands differently for a fullscreen
/// surface on a hardware plane than for a composited window. So this is an
/// allow-list of the eight-bit gamma formats the render path actually assumes.
/// Anything else — float, 10-bit, or a format wgpu adds later — falls through
/// to `default`, which is sRGB and which `clear_color` converts for correctly.
fn preferred_format(
    available: &[wgpu::TextureFormat],
    default: wgpu::TextureFormat,
) -> wgpu::TextureFormat {
    available
        .iter()
        .copied()
        .find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
            )
        })
        .unwrap_or(default)
}

/// A clear value that lands on screen as the requested sRGB color.
///
/// wgpu treats clear values as linear light when the target is an sRGB format
/// and writes them verbatim otherwise, so the conversion depends on the format.
pub fn clear_color(srgb: [f32; 3], format: wgpu::TextureFormat) -> wgpu::Color {
    let [r, g, b] = if format.is_srgb() {
        [
            color::srgb_to_linear(srgb[0]),
            color::srgb_to_linear(srgb[1]),
            color::srgb_to_linear(srgb[2]),
        ]
    } else {
        srgb
    };

    wgpu::Color {
        r: r as f64,
        g: g as f64,
        b: b as f64,
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::TextureFormat as Fmt;

    /// The list Mutter offers with HDR advertised. Picking the first non-sRGB
    /// entry here lands on `Rgba16Float`, which is what made panels and their
    /// preview swatches disagree.
    #[test]
    fn an_hdr_float_format_is_never_preferred() {
        let wayland = [
            Fmt::Bgra8UnormSrgb,
            Fmt::Rgba8UnormSrgb,
            Fmt::Rgba16Float,
            Fmt::Bgra8Unorm,
            Fmt::Rgba8Unorm,
        ];
        assert_eq!(
            preferred_format(&wayland, Fmt::Bgra8UnormSrgb),
            Fmt::Bgra8Unorm
        );
    }

    #[test]
    fn a_plain_gamma_format_is_preferred_when_offered() {
        let x11 = [Fmt::Bgra8UnormSrgb, Fmt::Bgra8Unorm];
        assert_eq!(preferred_format(&x11, Fmt::Bgra8UnormSrgb), Fmt::Bgra8Unorm);
    }

    /// With no eight-bit gamma format on offer we keep the sRGB default, and
    /// `clear_color` converts into it.
    #[test]
    fn an_srgb_only_adapter_falls_back_and_still_converts() {
        let srgb_only = [Fmt::Bgra8UnormSrgb];
        assert_eq!(
            preferred_format(&srgb_only, Fmt::Bgra8UnormSrgb),
            Fmt::Bgra8UnormSrgb
        );

        // Mid-grey must not be written verbatim into an sRGB target.
        let converted = clear_color([0.5, 0.5, 0.5], Fmt::Bgra8UnormSrgb);
        assert!((converted.r - 0.2140).abs() < 1e-3, "got {}", converted.r);

        // ...but must be, into a gamma one.
        let verbatim = clear_color([0.5, 0.5, 0.5], Fmt::Bgra8Unorm);
        assert!((verbatim.r - 0.5).abs() < 1e-6, "got {}", verbatim.r);
    }
}
