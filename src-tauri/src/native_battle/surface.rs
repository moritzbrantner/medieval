//! The wgpu surface of the battle window.

use medieval_renderer::{BattleRenderSnapshot, GpuBattleRenderer};
use tauri::Window;

pub(super) const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.055,
    g: 0.047,
    b: 0.035,
    a: 1.0,
};

pub(super) struct NativeSurfaceRenderer {
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: GpuBattleRenderer,
    snapshot: BattleRenderSnapshot,
}

impl NativeSurfaceRenderer {
    pub(super) async fn new(
        window: Window,
        snapshot: BattleRenderSnapshot,
    ) -> Result<Self, String> {
        let size = window
            .inner_size()
            .map_err(|error| format!("could not read tactical battle window size: {error}"))?;
        let width = size.width.max(1);
        let height = size.height.max(1);
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(window)
            .map_err(|error| format!("could not create tactical wgpu surface: {error}"))?;
        let adapter = wgpu::util::initialize_adapter_from_env_or_default(&instance, Some(&surface))
            .await
            .map_err(|error| format!("could not select a tactical wgpu adapter: {error}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Medieval tactical device"),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("could not create tactical wgpu device: {error}"))?;
        let config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| {
                "selected adapter cannot present to the tactical battle window".to_owned()
            })?;
        surface.configure(&device, &config);

        let mut renderer = GpuBattleRenderer::new(&device, config.format);
        renderer.upload_snapshot(&device, &queue, &snapshot);

        Ok(Self {
            instance,
            surface,
            adapter,
            device,
            queue,
            config,
            renderer,
            snapshot,
        })
    }

    pub(super) fn render_frame(
        &mut self,
        window: &Window,
        snapshot: &BattleRenderSnapshot,
    ) -> Result<(), String> {
        let size = window
            .inner_size()
            .map_err(|error| format!("could not read tactical battle window size: {error}"))?;
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        self.resize(size.width, size.height);

        if self.snapshot != *snapshot {
            self.renderer
                .upload_snapshot(&self.device, &self.queue, snapshot);
            self.snapshot = snapshot.clone();
        }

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
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                Ok(())
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.recreate_surface(window.clone(), size.width, size.height)
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                Err("wgpu rejected the tactical surface frame as invalid".to_owned())
            }
        }
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if self.config.width == width && self.config.height == height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    pub(super) fn recreate_surface(
        &mut self,
        window: Window,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let surface = self
            .instance
            .create_surface(window)
            .map_err(|error| format!("could not recreate lost tactical wgpu surface: {error}"))?;
        let config = surface
            .get_default_config(&self.adapter, width.max(1), height.max(1))
            .ok_or_else(|| {
                "selected adapter no longer supports the tactical battle window".to_owned()
            })?;

        if config.format != self.config.format {
            self.renderer = GpuBattleRenderer::new(&self.device, config.format);
            self.renderer
                .upload_snapshot(&self.device, &self.queue, &self.snapshot);
        }
        surface.configure(&self.device, &config);
        self.surface = surface;
        self.config = config;
        Ok(())
    }

    pub(super) fn present(&self, frame: wgpu::SurfaceTexture) {
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Medieval tactical frame encoder"),
            });
        self.renderer.render(&mut encoder, &view, CLEAR_COLOR);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
    }
}
