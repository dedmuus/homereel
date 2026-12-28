use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use slint::wgpu_30::{WGPUConfiguration, WGPUSettings, wgpu};

/// Makes one graphics device for every window. Left to itself, Slint makes one for each window,
/// which takes about half a second every time.
pub fn shared_device() -> WGPUConfiguration {
    let mut settings = WGPUSettings::default();
    settings.backends = wgpu::Backends::DX12;
    make(&settings).unwrap_or_else(|| WGPUConfiguration::Automatic(settings))
}

/// Uses the same choices as Slint's own setup.
fn make(settings: &WGPUSettings) -> Option<WGPUConfiguration> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: settings.backends,
        flags: settings.instance_flags,
        backend_options: settings.backend_options.clone(),
        memory_budget_thresholds: settings.instance_memory_budget_thresholds,
        display: None,
    });
    let adapter = now(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: settings.power_preference,
        ..Default::default()
    }))?
    .ok()?;
    let limits = settings.device_required_limits.clone();
    let (device, queue) = now(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: settings.device_required_features
            | (adapter.features() - wgpu::Features::all_experimental_mask()),
        required_limits: limits.using_resolution(adapter.limits()),
        experimental_features: settings.device_experimental_features,
        memory_hints: settings.device_memory_hints.clone(),
        trace: wgpu::Trace::default(),
    }))?
    .ok()?;
    Some(WGPUConfiguration::Manual {
        instance,
        adapter,
        device,
        queue,
    })
}

/// On Windows these answers are ready at once.
fn now<T>(answer: impl Future<Output = T>) -> Option<T> {
    match pin!(answer).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}
