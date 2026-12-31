use slint::wgpu_30::wgpu;

use super::playback;
use crate::error::Result;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Small is enough for a blur, and makes it cheap.
const HEIGHT: u32 = 64;

/// Draws a small, blurred, darker copy of a vertical video, for the space beside it.
pub struct Backdrop {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Shrink, blur across, and blur down.
    steps: [wgpu::RenderPipeline; 3],
    textures: Option<Textures>,
}

struct Textures {
    between: [wgpu::Texture; 2],
    /// Drawn into in turn. Slint only shows a drawing again when it is given another image.
    done: [wgpu::Texture; 2],
    latest: usize,
}

impl Backdrop {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("backdrop.wgsl"));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("backdrop"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let steps = ["shrink", "across", "down"].map(|step| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(step),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(step),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        Self {
            device: device.clone(),
            queue: queue.clone(),
            layout,
            sampler,
            steps,
            textures: None,
        }
    }

    /// Nothing for a picture that is not vertical, or not in graphics memory.
    pub fn draw(&mut self, frame: &slint::Image) -> Result<Option<slint::Image>> {
        let Some(frame) = frame.to_wgpu_30_texture() else {
            return Ok(None);
        };
        if frame.height() <= frame.width() {
            return Ok(None);
        }
        let width = (HEIGHT * frame.width() / frame.height()).max(1);
        if self
            .textures
            .as_ref()
            .is_none_or(|t| t.done[0].width() != width)
        {
            self.textures = Some(Textures {
                between: [self.texture(width), self.texture(width)],
                done: [self.texture(width), self.texture(width)],
                latest: 0,
            });
        }
        let textures = self.textures.as_mut().expect("made above");
        textures.latest = 1 - textures.latest;
        let [small, half] = &textures.between;
        let done = &textures.done[textures.latest];

        let mut encoder = self.device.create_command_encoder(&Default::default());
        for (step, from, to) in [
            (&self.steps[0], &frame, small),
            (&self.steps[1], small, half),
            (&self.steps[2], half, done),
        ] {
            let from = from.create_view(&Default::default());
            let to = to.create_view(&Default::default());
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&from),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("backdrop"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &to,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(step);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        slint::Image::try_from(done.clone())
            .map(Some)
            .map_err(playback)
    }

    fn texture(&self, width: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("backdrop"),
            size: wgpu::Extent3d {
                width,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    }
}
