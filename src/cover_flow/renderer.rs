use std::collections::HashMap;
use std::time::{Duration, Instant};

use wgpu::util::DeviceExt;

use crate::error::{AppError, Result};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Covers drawn on each side of the middle one, 15 in all.
const SIDE: i64 = 7;
/// Images kept ready past the visible ones, on each side.
const SPARE: i64 = 10;
/// Uploading more than this in one frame could make it late.
pub const UPLOADS_PER_FRAME: usize = 1;

// The scene uses a cover's 16:9 space, 1 high, as its unit.
const SPACE_WIDTH: f32 = 16.0 / 9.0;
const SPACING: f32 = 0.17 * SPACE_WIDTH;
/// Extra room on each side of the middle cover.
const GAP: f32 = 0.47 * SPACE_WIDTH;
/// How far the side covers stand behind the middle one.
const BEHIND: f32 = 0.9;
const TURN: f32 = 68.0;
const VIEW_ANGLE: f32 = 35.0;
/// Share of the height the middle cover fills.
const COVER_SHARE: f32 = 0.48;
/// Where the floor is, as a share of the height from the bottom.
const FLOOR: f32 = 0.30;

/// A picture with its smaller versions, which keep turned covers from shimmering. Making one
/// takes a few milliseconds, so do it outside the interface thread.
pub struct CoverImage {
    width: u32,
    height: u32,
    levels: u32,
    /// Every level, largest first.
    data: Vec<u8>,
}

impl CoverImage {
    /// `rgba` holds four bytes per pixel.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        assert_eq!(rgba.len(), (width * height * 4) as usize);
        let mut data = rgba;
        data.reserve_exact(data.len() / 2);
        let (mut levels, mut start) = (1, 0);
        let (mut w, mut h) = (width as usize, height as usize);
        while w > 1 || h > 1 {
            let from = &data[start..];
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut to = Vec::with_capacity(nw * nh * 4);
            for y in 0..nh {
                let (top, bottom) = (y * 2 * w * 4, (y * 2 + 1).min(h - 1) * w * 4);
                for x in 0..nw {
                    let (left, right) = (x * 8, (x * 2 + 1).min(w - 1) * 4);
                    for c in 0..4 {
                        let sum = from[top + left + c] as u16
                            + from[top + right + c] as u16
                            + from[bottom + left + c] as u16
                            + from[bottom + right + c] as u16;
                        to.push((sum / 4) as u8);
                    }
                }
            }
            start = data.len();
            data.append(&mut to);
            levels += 1;
            (w, h) = (nw, nh);
        }
        Self {
            width,
            height,
            levels,
            data,
        }
    }
}

struct Cover {
    bind_group: wgpu::BindGroup,
    half_width: f32,
    height: f32,
}

struct Target {
    /// Drawn into in turn. Slint only shows a drawing again when it is given another image.
    textures: [wgpu::Texture; 2],
    latest: usize,
    drawn_at: f64,
}

/// Draws the covers into a texture that Slint shows as an image.
pub struct CoverRenderer {
    pipeline: wgpu::RenderPipeline,
    view: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    cover_layout: wgpu::BindGroupLayout,
    empty: Cover,
    covers: HashMap<usize, Cover>,
    background: [f32; 3],
    target: Option<Target>,
    changed: bool,
}

const INSTANCE: u64 = 32;

impl CoverRenderer {
    /// `background` is the color around the covers, 0 to 255.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, background: [u8; 3]) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("cover.wgsl"));
        let view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cover view"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("covers"),
            size: INSTANCE * 2 * (2 * SIDE as u64 + 2),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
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
        let cover_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &view_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: view.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&view_layout), Some(&cover_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cover flow"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // Stands in for a cover whose picture is not ready.
        let blank = background.map(|c| c.saturating_add(20));
        let blank = CoverImage::new(1, 1, vec![blank[0], blank[1], blank[2], 255]);
        let mut empty = make_cover(device, queue, &cover_layout, &blank);
        (empty.half_width, empty.height) = (SPACE_WIDTH / 2.0, 1.0);
        Self {
            pipeline,
            view,
            view_group,
            instances,
            cover_layout,
            empty,
            covers: HashMap::new(),
            background: background.map(|c| c as f32 / 255.0),
            target: None,
            changed: true,
        }
    }

    /// The covers whose pictures should be loaded for this position, most important first.
    pub fn wanted(position: f64, count: usize) -> Vec<usize> {
        let middle = position.round() as i64;
        let mut all: Vec<i64> = (middle - SIDE - SPARE..=middle + SIDE + SPARE)
            .filter(|i| (0..count as i64).contains(i))
            .collect();
        all.sort_by_key(|i| (i - middle).abs());
        all.into_iter().map(|i| i as usize).collect()
    }

    pub fn has(&self, index: usize) -> bool {
        self.covers.contains_key(&index)
    }

    pub fn add(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        index: usize,
        image: &CoverImage,
    ) {
        let cover = make_cover(device, queue, &self.cover_layout, image);
        self.covers.insert(index, cover);
        self.changed = true;
    }

    /// Forgets one picture, so its new version can be added.
    pub fn remove(&mut self, index: usize) {
        self.covers.remove(&index);
        self.changed = true;
    }

    /// Forgets every picture, for when the list changes.
    pub fn clear(&mut self) {
        self.covers.clear();
        self.changed = true;
    }

    /// Draws if anything changed, and gives the image to show then.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        position: f64,
        count: usize,
    ) -> Result<Option<slint::Image>> {
        let size = (size.0.max(1), size.1.max(1));
        let resized = self
            .target
            .as_ref()
            .is_none_or(|t| (t.textures[0].width(), t.textures[0].height()) != size);
        if resized {
            let texture = || {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("cover flow"),
                    size: extent(size.0, size.1),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
            };
            self.target = Some(Target {
                textures: [texture(), texture()],
                latest: 0,
                drawn_at: f64::NAN,
            });
        }
        let target = self.target.as_mut().expect("made above");
        if !self.changed && target.drawn_at == position {
            return Ok(None);
        }
        target.drawn_at = position;
        target.latest = 1 - target.latest;
        let texture = target.textures[target.latest].clone();
        self.changed = false;
        let wanted = Self::wanted(position, count);
        self.covers.retain(|i, _| wanted.contains(i));
        self.draw(device, queue, &texture, position, count);
        slint::Image::try_from(texture)
            .map(Some)
            .map_err(|e| AppError::Window(e.to_string()))
    }

    fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        position: f64,
        count: usize,
    ) {
        let half_view = (VIEW_ANGLE.to_radians() / 2.0).tan();
        let distance = 1.0 / COVER_SHARE / (2.0 * half_view);
        let camera_height = (0.5 - FLOOR) / COVER_SHARE;
        let aspect = texture.width() as f32 / texture.height() as f32;
        let [r, g, b] = self.background;
        let view = [
            1.0 / (half_view * aspect),
            1.0 / half_view,
            camera_height,
            distance,
            r,
            g,
            b,
            1.0,
        ];
        queue.write_buffer(&self.view, 0, &floats(&view));

        let middle = position.round() as i64;
        let mut order: Vec<i64> = (middle - SIDE..=middle + SIDE)
            .filter(|i| (0..count as i64).contains(i))
            .collect();
        // Far covers first, so nearer ones are drawn over them.
        order.sort_by(|a, b| {
            let far = |i: &i64| (*i as f64 - position).abs();
            far(b).total_cmp(&far(a))
        });
        let mut data = Vec::new();
        for i in &order {
            let cover = self.covers.get(&(*i as usize)).unwrap_or(&self.empty);
            let away = (*i as f64 - position) as f32;
            let side = away.clamp(-1.0, 1.0);
            let turn = (side * TURN).to_radians();
            // The last cover on each side fades in, so none pops into view.
            let edge = (SIDE as f32 + 0.5 - away.abs()).clamp(0.0, 1.0);
            let brightness = (1.0 - 0.25 * side.abs()) * edge;
            for reflection in [1.0, 0.0] {
                data.extend([
                    away * SPACING + side * GAP,
                    -side.abs() * BEHIND,
                    turn.cos(),
                    turn.sin(),
                    cover.half_width,
                    cover.height,
                    brightness,
                    reflection,
                ]);
            }
        }
        queue.write_buffer(&self.instances, 0, &floats(&data));

        let attachment = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cover flow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &attachment,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: r as f64,
                            g: g as f64,
                            b: b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.view_group, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            for (n, i) in order.iter().enumerate() {
                let cover = self.covers.get(&(*i as usize)).unwrap_or(&self.empty);
                pass.set_bind_group(1, &cover.bind_group, &[]);
                let first = n as u32 * 2;
                pass.draw(0..4, first..first + 2);
            }
        }
        queue.submit([encoder.finish()]);
    }
}

/// How far to drag for one cover, in the same unit as `height`, so side covers follow the pointer.
pub fn drag_distance(height: f32) -> f32 {
    height * COVER_SHARE * SPACING
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn make_cover(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    image: &CoverImage,
) -> Cover {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("cover"),
            size: extent(image.width, image.height),
            mip_level_count: image.levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &image.data,
    );
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
        }],
    });
    // Fits inside the 16:9 space without stretching.
    let shape = image.width as f32 / image.height as f32;
    let height = (SPACE_WIDTH / shape).min(1.0);
    Cover {
        bind_group,
        half_width: height * shape / 2.0,
        height,
    }
}

/// Time between frames while covers move.
#[derive(Default)]
pub struct FrameTimes {
    last: Option<Instant>,
    times: Vec<Duration>,
}

impl FrameTimes {
    pub fn frame(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            self.times.push(now - last);
        }
    }

    /// Call when movement ends, so the pause is not counted.
    pub fn pause(&mut self) {
        self.last = None;
    }

    pub fn count(&self) -> usize {
        self.times.len()
    }

    /// Average frames per second, and the rate of the slowest 1% of frames.
    pub fn rates(&self) -> Option<(f64, f64)> {
        let mut sorted = self.times.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        let slowest = &sorted[..sorted.len().div_ceil(100)];
        let rate =
            |t: &[Duration]| t.len() as f64 / t.iter().sum::<Duration>().as_secs_f64().max(1e-9);
        (!sorted.is_empty()).then(|| (rate(&sorted), rate(slowest)))
    }
}
