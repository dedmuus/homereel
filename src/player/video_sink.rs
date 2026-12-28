use std::sync::{Arc, Mutex};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use wgpu::hal::api::Dx12;
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Fence, ID3D12Resource};
use windows::core::Interface;

use super::playback;
use crate::error::{AppError, Result};

/// Frames stay referenced this long after being shown, so GStreamer does not draw a new frame
/// into one the graphics card is still reading.
const HELD_FRAMES: usize = 4;

#[derive(Clone)]
pub struct Frame {
    sample: gst::Sample,
    /// When the frame should be on screen, on the pipeline's clock.
    pub running_time: gst::ClockTime,
    pub pts: gst::ClockTime,
    /// The first frame, shown while the video is still getting ready.
    pub preroll: bool,
    pub width: u32,
    pub height: u32,
    pub rate: f64,
}

/// Receives decoded frames in graphics memory and keeps only the newest one for the interface.
#[derive(Clone)]
pub struct VideoSink {
    pub element: gst::Element,
    latest: Arc<Mutex<Option<Frame>>>,
}

impl VideoSink {
    /// `on_frame` is called on a GStreamer thread each time a frame is due.
    pub fn new(on_frame: impl Fn() + Clone + Send + Sync + 'static) -> Result<Self> {
        let latest = Arc::new(Mutex::new(None));
        let sink = gst_app::AppSink::builder()
            .caps(
                &gst_video::VideoCapsBuilder::new()
                    .features(["memory:D3D12Memory"])
                    .format(gst_video::VideoFormat::Rgba)
                    .build(),
            )
            .max_buffers(2)
            .drop(true)
            .build();
        let deliver = {
            let latest = latest.clone();
            move |sample: gst::Sample, preroll| {
                let frame = Frame::read(sample, preroll).ok_or(gst::FlowError::Error)?;
                *latest.lock().unwrap() = Some(frame);
                on_frame();
                Ok(gst::FlowSuccess::Ok)
            }
        };
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_preroll({
                    let deliver = deliver.clone();
                    move |s| deliver(s.pull_preroll().map_err(|_| gst::FlowError::Eos)?, true)
                })
                .new_sample(move |s| {
                    deliver(s.pull_sample().map_err(|_| gst::FlowError::Eos)?, false)
                })
                .build(),
        );

        // Hardware decoders pass straight through the upload step. Software ones need it.
        let bin = gst::Bin::new();
        let upload = gst::ElementFactory::make("d3d12upload")
            .build()
            .map_err(playback)?;
        // Draws subtitles onto the frame.
        let overlay = gst::ElementFactory::make("d3d12overlaycompositor")
            .build()
            .map_err(playback)?;
        let convert = gst::ElementFactory::make("d3d12convert")
            .build()
            .map_err(playback)?;
        let elements = [&upload, &overlay, &convert, sink.upcast_ref()];
        bin.add_many(elements).map_err(playback)?;
        gst::Element::link_many(elements).map_err(playback)?;
        let input = upload
            .static_pad("sink")
            .expect("d3d12upload always has a sink pad");
        let ghost = gst::GhostPad::with_target(&input).map_err(playback)?;
        bin.add_pad(&ghost).map_err(playback)?;
        Ok(Self {
            element: bin.upcast(),
            latest,
        })
    }

    pub fn take_latest(&self) -> Option<Frame> {
        self.latest.lock().unwrap().take()
    }
}

impl Frame {
    fn read(sample: gst::Sample, preroll: bool) -> Option<Self> {
        let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
        let pts = sample.buffer()?.pts()?;
        let running_time = sample
            .segment()?
            .downcast_ref::<gst::ClockTime>()?
            .to_running_time(pts)?;
        Some(Self {
            running_time,
            pts,
            preroll,
            width: info.width(),
            height: info.height(),
            rate: info.fps().numer() as f64 / info.fps().denom() as f64,
            sample,
        })
    }
}

/// Turns GStreamer's frames into Slint images without copying them out of graphics memory.
#[derive(Default)]
pub struct FrameImporter {
    held: std::collections::VecDeque<Frame>,
}

impl FrameImporter {
    pub fn import(
        &mut self,
        frame: Frame,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<slint::Image> {
        let (resource, fence) = gpu_frame(&frame).ok_or_else(|| playback("no graphics memory"))?;
        // SAFETY: the handles are only borrowed here, and nothing is destroyed through them.
        let (hal_device, hal_queue) = unsafe { (device.as_hal::<Dx12>(), queue.as_hal::<Dx12>()) };
        let (Some(hal_device), Some(hal_queue)) = (hal_device, hal_queue) else {
            return Err(playback("Slint is not using Direct3D 12"));
        };
        let mut owner: Option<ID3D12Device> = None;
        // SAFETY: owner is a valid place for the result.
        unsafe { resource.GetDevice(&mut owner) }.map_err(playback)?;
        if owner.as_ref() != Some(hal_device.raw_device()) {
            return Err(playback(
                "GStreamer and Slint are using different graphics devices",
            ));
        }
        if let Some((fence, value)) = fence {
            hal_queue.add_wait_fence(fence, value);
        }
        drop((hal_device, hal_queue));

        let size = wgpu::Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        // SAFETY: the resource is an RGBA texture of this size on this device, checked above and
        // by the sink's caps. GStreamer leaves it in the COMMON state, which wgpu calls PRESENT.
        let texture = unsafe {
            let hal = wgpu::hal::dx12::Device::texture_from_raw(
                resource,
                format,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            );
            device.create_texture_from_hal::<Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("video frame"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
                wgpu::TextureUses::PRESENT,
            )
        };
        self.held.push_back(frame);
        if self.held.len() > HELD_FRAMES {
            self.held.pop_front();
        }
        slint::Image::try_from(texture).map_err(|e| AppError::Playback(e.to_string()))
    }
}

type ReadyFence = Option<(ID3D12Fence, u64)>;

/// The frame's texture, and the signal that says GStreamer has finished drawing it.
fn gpu_frame(frame: &Frame) -> Option<(ID3D12Resource, ReadyFence)> {
    let memory = frame.sample.buffer()?.peek_memory(0).as_mut_ptr();
    // SAFETY: memory is valid while the sample is held, and is checked to be Direct3D 12 memory.
    // get_resource_handle lends its pointer, so it is cloned. get_fence gives a reference away.
    unsafe {
        if ffi::gst_is_d3d12_memory(memory) == 0 {
            return None;
        }
        let raw = ffi::gst_d3d12_memory_get_resource_handle(memory);
        let resource = ID3D12Resource::from_raw_borrowed(&raw)?.clone();
        let (mut fence, mut value) = (std::ptr::null_mut(), 0);
        let has_fence = ffi::gst_d3d12_memory_get_fence(memory, &mut fence, &mut value) != 0;
        let fence = (has_fence && !fence.is_null()).then(|| (ID3D12Fence::from_raw(fence), value));
        Some((resource, fence))
    }
}

/// The few calls needed from GStreamer's Direct3D 12 library, which has no Rust version.
mod ffi {
    use std::ffi::{c_int, c_void};

    use gstreamer::ffi::GstMemory;

    #[link(name = "gstd3d12-1.0")]
    unsafe extern "C" {
        pub fn gst_is_d3d12_memory(mem: *mut GstMemory) -> c_int;
        pub fn gst_d3d12_memory_get_resource_handle(mem: *mut GstMemory) -> *mut c_void;
        pub fn gst_d3d12_memory_get_fence(
            mem: *mut GstMemory,
            fence: *mut *mut c_void,
            value: *mut u64,
        ) -> c_int;
    }
}
