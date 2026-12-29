//! The WebGPU surface of the battle canvas.

use medieval_renderer::{
    ArtPack, BattleRenderSnapshot, GpuBattleRenderer, RenderQuality, wanted_features,
};
use web_sys::HtmlCanvasElement;

pub(crate) struct BattleSurface {
    canvas: HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuBattleRenderer,
}

impl BattleSurface {
    pub(crate) async fn open(canvas: HtmlCanvasElement) -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let surface = canvas_surface(&instance, &canvas)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("could not select a WebGPU adapter: {error}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Medieval browser tactical device"),
                required_features: wanted_features(adapter.features()),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("could not create the WebGPU device: {error}"))?;
        let width = canvas.width().max(1);
        let height = canvas.height().max(1);
        let config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| {
                "selected WebGPU adapter cannot present to the battle canvas".to_owned()
            })?;
        surface.configure(&device, &config);

        let quality = RenderQuality::for_adapter(&adapter.get_info());
        let renderer = GpuBattleRenderer::new(&device, &queue, config.format, quality);
        Ok(Self {
            canvas,
            surface,
            device,
            queue,
            config,
            renderer,
        })
    }

    /// The renderer, for what it reports about the last drawn snapshot.
    pub(crate) const fn renderer(&self) -> &GpuBattleRenderer {
        &self.renderer
    }

    /// Takes a pack of battle art the page has fetched.
    pub(crate) fn load(&mut self, pack: ArtPack, bytes: &[u8]) -> Result<(), String> {
        self.renderer.load(pack, bytes)
    }

    /// Draws `snapshot` at the canvas's current size, `seconds` after some fixed moment.
    pub(crate) fn draw(
        &mut self,
        snapshot: &BattleRenderSnapshot,
        seconds: f32,
    ) -> Result<(), String> {
        let width = self.canvas.width().max(1);
        let height = self.canvas.height().max(1);
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
        self.renderer.upload_snapshot(snapshot, seconds);
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => {
                self.present(frame);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.present(frame);
                self.surface.configure(&self.device, &self.config);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Ok(()),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                Err("WebGPU rejected the tactical canvas frame as invalid".to_owned())
            }
        }
    }

    fn present(&self, frame: wgpu::SurfaceTexture) {
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Medieval browser tactical frame encoder"),
            });
        self.renderer
            .render(&mut encoder, &view, GpuBattleRenderer::CLEAR_COLOR);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
    }
}

#[cfg(target_arch = "wasm32")]
fn canvas_surface(
    instance: &wgpu::Instance,
    canvas: &HtmlCanvasElement,
) -> Result<wgpu::Surface<'static>, String> {
    instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(|error| format!("could not create WebGPU canvas surface: {error}"))
}

/// Lets the crate's tests compile natively, where wgpu knows no canvas.
#[cfg(not(target_arch = "wasm32"))]
fn canvas_surface(
    _instance: &wgpu::Instance,
    _canvas: &HtmlCanvasElement,
) -> Result<wgpu::Surface<'static>, String> {
    Err("the battle canvas exists only in a browser".to_owned())
}
