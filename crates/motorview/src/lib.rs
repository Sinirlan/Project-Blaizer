//! Rendering and session code shared by `motorview` (track/car viewer and driving test) and
//! `motorhead` (the game: front end, HUD and races).

pub mod acoustics;
pub mod atmosphere;
pub mod cine;
pub mod cine_render;
pub mod cine_edit;
pub mod consts;

/// #637: the tools' messages (the library logs through the `log` facade, as the game does): the terminal only, with the
/// level and area prefix; `MOTOR_LOG` picks the detail. `MOTOR_LOG_FILE=path` also writes the log there, with the same
/// rotation, redaction and crash backtrace as the game's (every line is flushed at once; the tools write no clean-exit line).
/// The game itself sets the log up in its own `main`.
pub fn log_to_terminal() {
    motor_log::init(motor_log::Config::from_env(motor_log::Level::Normal));
    if let Some(path) = std::env::var_os("MOTOR_LOG_FILE").filter(|p| !p.is_empty()) {
        motor_log::install_panic_hook();
        if let Err(e) = motor_log::attach_file_flushing(std::path::Path::new(&path)) {
            log::warn!(target: "data", "MOTOR_LOG_FILE: no log file ({e}): the terminal only");
        }
    }
}
pub mod cumulus;
pub mod debug;
pub mod drive;
pub mod emitters;
pub mod world_edit;
pub mod fill_gizmo;
pub mod fog;
pub mod frame_stats;
pub mod fx;
pub mod carwater;
pub mod grime;
pub mod holo_emblem;
pub mod lightning;
pub mod lightsplit;
pub mod ghost;
pub mod chat_cmd;
pub mod loading;
pub mod flat_ui;
pub mod glass_ui;
pub mod gui;
pub mod icons;
pub mod inspect;
pub mod label_forge;
pub mod minimap;
pub mod nettape;
pub mod netplay;
pub mod ocean_fft;
pub mod palette;
pub mod pick;
pub mod png;
pub mod previews;
pub mod probes;
pub mod race_audio;
pub mod rain_motion;
pub mod procgen;
pub mod prop_models;
pub mod render;
pub mod revmeter;
pub mod roadwater;
pub mod rt;
pub mod scene;
pub mod shaders;
pub mod shelter_bake;
pub mod sky;
pub mod sky_dyn;
pub mod stars;
pub mod texpack;
pub mod theme;
pub mod timeline;
pub mod tune;
pub mod tune_changes;
pub mod ui;
pub mod app_icon;
pub mod ui_font;
pub mod ui_sdf;
pub mod ui_vector;
pub mod view_settings;
pub mod view_sound;
pub mod viewer;
pub mod wire;
pub mod volfog;
pub mod weather;

pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
}

/// Does the adapter have what REMASTER ray tracing (#625, rt.rs) needs: ray queries in the shaders.
pub fn adapter_has_rt(adapter: &wgpu::Adapter) -> bool {
    adapter.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
}

/// The most sampled textures one fragment stage of a renderer pipeline holds: the Remaster water layout (render.rs
/// `water layout`: groups 0-2 = 15 (#770 phase 4: the cars' running drops in group 1), plus 7 of its own = 22; the dynamic sky
/// layout needs 19). The default wgpu limit is 16.
pub const SAMPLED_TEXTURES_NEEDED: u32 = 22;

/// Why this adapter cannot run the renderer, or `None`. OpenGL is not a supported backend (#738): its adapters offer 16
/// sampled textures per stage, and the water layout, built in `Gpu::new` for every mode, needs `SAMPLED_TEXTURES_NEEDED`.
pub fn unsupported(backend: wgpu::Backend, sampled_textures: u32, name: &str) -> Option<String> {
    let why = if backend == wgpu::Backend::Gl {
        "OpenGL is not supported".to_string()
    } else if sampled_textures < SAMPLED_TEXTURES_NEEDED {
        format!("it offers {sampled_textures} sampled textures per shader stage, the renderer needs {SAMPLED_TEXTURES_NEEDED}")
    } else {
        return None;
    };
    Some(format!("{name} ({backend:?}) cannot run Motorhead: {why}. Motorhead needs Vulkan (Linux) or DirectX 12 / Vulkan (Windows); unset WGPU_BACKEND or install a Vulkan driver."))
}

/// Print the message of an unsupported GPU (or a refused device) and end the program with status 1, without a panic record.
pub fn exit_unsupported(msg: &str) -> ! {
    log::error!(target: "render", "{msg}");
    eprintln!("motorhead: {msg}");
    std::process::exit(1)
}

/// The GPU device. `rt`: REMASTER ray tracing (#625, rt.rs) may be asked for, and is when the adapter has it
/// (`adapter_has_rt`); `false` is the kill switch (`--no-rt`, settings.cfg `RayTracing Off`) and what the tools without
/// a race scene pass. A device the driver refuses with ray tracing is made without it. `Gpu::rt_available` tells which
/// it became. `Err`: the adapter cannot run the renderer (`unsupported`, #738) or refused the device.
pub async fn device(adapter: &wgpu::Adapter, rt: bool) -> Result<(wgpu::Device, wgpu::Queue), String> {
    let info = adapter.get_info();
    if let Some(msg) = unsupported(info.backend, adapter.limits().max_sampled_textures_per_shader_stage, &info.name) {
        return Err(msg);
    }
    if rt && adapter_has_rt(adapter) {
        match adapter.request_device(&device_desc(adapter, true)).await {
            Ok(d) => return Ok(d),
            Err(e) => log::warn!(target: "render", "ray tracing: the device refused it ({e}); going on without"),
        }
    }
    adapter.request_device(&device_desc(adapter, false)).await.map_err(|e| format!("{} ({:?}): the GPU device was refused: {e}", info.name, info.backend))
}

fn device_desc(adapter: &wgpu::Adapter, rt: bool) -> wgpu::DeviceDescriptor<'static> {
    let has = adapter.limits();
    let mut limits = wgpu::Limits {
        max_texture_array_layers: has.max_texture_array_layers.clamp(256, scene::MAX_LAYERS as u32),
        // REMASTER rain (#201 phase 4): the water pass's fragment stage holds 18 sampled textures (the tyre film is
        // the 17th, the FFT waves (#682) the 18th, the night glow array (#669) the 19th, the layout's own bindings 21 with groups 0-2; the default limit is 16). Every desktop GPU of the
        // target platforms has far more (D3D12 tier 1: 128); `unsupported` stops an adapter with fewer than `SAMPLED_TEXTURES_NEEDED` (#738).
        max_sampled_textures_per_shader_stage: has.max_sampled_textures_per_shader_stage.clamp(16, 32),
        ..wgpu::Limits::default().using_resolution(has.clone())
    };
    // REMASTER: MSAA counts other than 1 and 4 (8x) need the adapter's format features
    let mut features = adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    let mut experimental = wgpu::ExperimentalFeatures::disabled();
    if rt {
        // REMASTER ray tracing (#625): ray queries, the acceleration structure limits (0 by default: the adapter's own;
        // wgpu's "minimum supported" set would ask for 29 buffers per stage, over the default 28), and room for the
        // vertex pool (rt.rs: one storage buffer of every traced mesh; the defaults are 128 MiB bound, 256 MiB a buffer)
        features |= wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        limits = limits.using_acceleration_structure_values(has.clone());
        limits.max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.max(has.max_storage_buffer_binding_size.min(RT_POOL_MAX));
        limits.max_buffer_size = limits.max_buffer_size.max(has.max_buffer_size.min(RT_POOL_MAX));
        // REMASTER #739: a fifth bind group for the see-through panes' traced pipelines (rt.rs `Rt::see_layouts`: the
        // water group stays group 3, the traced scene is group 4); every ray-query GPU offers 8 or more
        limits.max_bind_groups = limits.max_bind_groups.max(has.max_bind_groups.min(5));
        // SAFETY: wgpu marks ray queries experimental: its validation of them may have holes, so a wrong call could
        // reach the driver unchecked. rt.rs is the only user, it follows the documented rules (acceleration structures
        // built before the pass that reads them, vertex data inside its buffer), and it is checked under wgpu's
        // validation in the `--debug-view rt-*` shots; `--no-rt` / `RayTracing Off` never gets here.
        experimental = unsafe { wgpu::ExperimentalFeatures::enabled() };
    }
    wgpu::DeviceDescriptor { label: Some("motorview"), required_features: features, required_limits: limits, experimental_features: experimental, ..Default::default() }
}

/// REMASTER ray tracing (#625): the most the vertex pool's buffer is asked to be allowed (1 GiB; the adapter's limit
/// when that is lower).
const RT_POOL_MAX: u64 = 1 << 30;

#[cfg(test)]
mod tests {
    use super::{unsupported, SAMPLED_TEXTURES_NEEDED};
    use wgpu::Backend;

    /// #738: OpenGL, and any adapter under the renderer's sampled-texture need, get a message; Vulkan / DX12 with room do not.
    #[test]
    fn unsupported_adapters() {
        assert!(unsupported(Backend::Gl, 32, "x").unwrap().contains("OpenGL"));
        assert!(unsupported(Backend::Vulkan, 16, "x").unwrap().contains("16 sampled textures"));
        assert!(unsupported(Backend::Vulkan, SAMPLED_TEXTURES_NEEDED, "x").is_none());
        assert!(unsupported(Backend::Dx12, 128, "x").is_none());
    }
}
