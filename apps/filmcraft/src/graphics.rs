//! User-facing descriptions of graphics startup failures.

use craft::gpu::startup::{LADDER, Mode};
use std::path::Path;

/// The English name of a graphics mode, translated by the notice.
pub fn label(mode: Mode) -> String {
    match mode {
        Mode::Default => "default graphics",
        Mode::Dx12 => "DirectX 12 only",
        #[cfg(all(windows, not(target_arch = "x86")))]
        Mode::OpenGl => "OpenGL",
        Mode::LowPower => "integrated GPU",
        Mode::Software => "software rendering",
    }
    .to_string()
}

/// Describes the failed modes and how to select another one.
pub fn failure_message(error: &str, failed: &[(Mode, String)], log: Option<&Path>) -> String {
    failure_message_for(error, failed, log, LADDER)
}

fn failure_message_for(error: &str, failed: &[(Mode, String)], log: Option<&Path>, ladder: &[Mode]) -> String {
    let shorten = |text: &str| -> String {
        let text = text.trim();
        match text.char_indices().nth(400) {
            Some((end, _)) => format!("{}…", text.get(..end).unwrap_or(text)),
            None => text.to_string(),
        }
    };
    let mut msg = format!("Cutkala could not start its window: {}\n", shorten(error));
    if !failed.is_empty() {
        msg.push_str("\nGraphics modes tried:\n");
        for (mode, err) in failed {
            msg.push_str(&format!("• {} (--graphics {}): {}\n", label(*mode), mode.name(), shorten(err)));
        }
    }
    msg.push_str("\nUpdating the graphics driver usually fixes this.");
    if ladder.len() > 1 {
        let names: Vec<String> = ladder.iter().map(|m| format!("--graphics {}", m.name())).collect();
        msg.push_str(&format!(" To choose a graphics mode yourself, start Cutkala with {}.", names.join(", ")));
    }
    msg.push_str(&format!("\n\nCutkala {} ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
    if let Some(log) = log {
        msg.push_str(&format!("\nDetails are in {}", log.display()));
    }
    msg
}

/// Use a Vulkan device that NVDEC can hand its pictures to, so they are not copied through system
/// memory: by default on Windows (`FILMCRAFT_NVDEC_VULKAN=0` turns it off), with
/// `FILMCRAFT_NVDEC_VULKAN=1` on Linux. The normal graphics setup stays when the adapter cannot share
/// memory, or when an environment variable asks for another adapter.
#[cfg(all(any(target_os = "linux", target_os = "windows"), target_pointer_width = "64"))]
pub fn enable_nvdec_vulkan(options: &mut eframe::NativeOptions) {
    use eframe::egui_wgpu::{WgpuSetup, wgpu};

    let wanted = std::env::var("FILMCRAFT_NVDEC_VULKAN").map_or(cfg!(target_os = "windows"), |v| v == "1");
    let other_adapter = ["WGPU_POWER_PREF", "WGPU_BACKEND", "WGPU_ADAPTER_NAME"].into_iter().any(|name| std::env::var_os(name).is_some());
    if !wanted || other_adapter || std::env::var_os("FILMCRAFT_CPU_COMPOSITE").is_some() || filmcraft_platform::system_decoder_only() {
        return;
    }
    let setup = &options.wgpu_options.wgpu_setup;
    let WgpuSetup::CreateNew(create) = setup else { return };
    if !create.instance_descriptor.backends.contains(wgpu::Backends::VULKAN) {
        return;
    }
    let instance = pollster::block_on(setup.new_instance());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    for adapter in adapters.into_iter().filter(|a| a.get_info().vendor == 0x10de) {
        let desc = (create.device_descriptor)(&adapter);
        match filmcraft_platform::nvdec::vulkan::open_device(&adapter, &desc) {
            Ok(Some((device, queue))) => {
                options.wgpu_options.wgpu_setup = eframe::egui_wgpu::WgpuSetupExisting { instance, adapter, device, queue }.into();
                return;
            }
            Ok(None) => {}
            Err(err) => log::warn!("NVDEC Vulkan device unavailable: {err}"),
        }
    }
}

#[cfg(test)]
mod tests;
