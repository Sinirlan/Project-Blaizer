//! REMASTER Dynamic sky (#439 phase 1) [design choice, not in the original]: the GPU side of the simulated atmosphere
//! (`atmosphere.wgsl`, after Hillaire 2020). A transmittance LUT, a multiple-scattering LUT and an equirectangular
//! capture in the HDRI's layout, with its mip chain; the capture is bound where the HDRI is (group 0 binding 5), so the
//! dome, the env cube, the water and the sky ambient read it like an HDRI. Built on first use and rebuilt only when the
//! recipe or the track changes (the track's sun never moves): `build` runs every pass and reads a small mip back for the
//! sky ambient (SH) and the fog colour (`sky::irradiance_sh`, `sky::horizon`).
//! With the clouds (#439 phase 2, `cumulus.rs`) there are two captures: the clear one built here, which the cloud
//! march and the read-back use, and the composed one (`view`: the clear sky with the clouds over it) that is bound;
//! `Cumulus::step` writes its first level whenever a cloud layer is finished and runs `composed_mips`.

use crate::sky_dyn::Recipe;

/// The capture's size (equirectangular, 0.35 degrees per texel) and mip levels (the HDRI's cap, `sky.rs`).
pub const CAPTURE: (u32, u32) = (1024, 512);
pub const MIPS: u32 = 10;
const TRANS: (u32, u32) = (256, 64);
const MS: u32 = 32;
/// The mip level read back for the SH and the horizon: 128 x 64.
const READ_MIP: u32 = 3;
/// The camera's height above the planet (km) [APPROX: the tracks span a few hundred metres, nothing at this scale].
const CAMERA_KM: f32 = 0.1;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const WORKGROUP: u32 = 8;

/// `atmosphere.wgsl` `A`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct AtmU {
    rayleigh: [f32; 4],
    mie: [f32; 4],
    mie_absorb: [f32; 4],
    albedo: [f32; 4],
    tint: [f32; 4],
    sun_dir: [f32; 4],
    size: [f32; 4],
}

impl AtmU {
    /// The recipe in the shader's units (per km; the recipe is per Mm).
    fn new(r: &Recipe, sun_dir: [f32; 3]) -> Self {
        let km = |c: [f32; 3]| [c[0] * 1e-3, c[1] * 1e-3, c[2] * 1e-3, 0.0];
        let mut rayleigh = km(r.rayleigh);
        rayleigh[3] = 1.0 / r.rayleigh_height.max(0.01);
        let s = glam::Vec3::from(sun_dir).normalize_or(glam::Vec3::Y);
        AtmU {
            rayleigh,
            mie: [r.mie * 1e-3, 1.0 / r.mie_height.max(0.01), r.mie_g.clamp(-0.99, 0.99), r.ozone.max(0.0)],
            mie_absorb: km(r.mie_absorb),
            albedo: [r.albedo[0], r.albedo[1], r.albedo[2], r.sun.max(0.0)],
            tint: [r.tint[0], r.tint[1], r.tint[2], CAMERA_KM],
            sun_dir: [s.x, s.y, s.z, 0.0],
            size: [CAPTURE.0 as f32, CAPTURE.1 as f32, 0.0, 0.0],
        }
    }
}

/// What `build` reads back.
#[derive(Clone, Copy, Debug)]
pub struct Baked {
    /// mean radiance of the ring just above the horizon (`sky::horizon`), linear, before the exposure
    pub horizon: [f32; 3],
    /// the capture's irradiance as 9 L2 terms (`sky::irradiance_sh`)
    pub sh: [[f32; 3]; 9],
    /// the sun's light at the camera (illuminance through the air, times the grade), linear, before the exposure
    pub sun: [f32; 3],
}

pub struct Atmosphere {
    uniform: wgpu::Buffer,
    capture: wgpu::Texture,
    /// the capture with the clouds (`cumulus.wgsl` `cs_compose`), same size and mips: what the scene binds
    composed: wgpu::Texture,
    /// `cs_downsample` and its bind group per mip level of `composed` after the first
    composed_down: Vec<(wgpu::ComputePipeline, wgpu::BindGroup, (u32, u32))>,
    sun: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// (pipeline, bind groups): transmittance, multiple scattering, capture, one downsample per mip level after the first
    passes: Vec<(wgpu::ComputePipeline, wgpu::BindGroup, (u32, u32))>,
    /// a build `submit` started is being read back (`readback` is mapped or about to be)
    pending: std::cell::Cell<bool>,
    /// set by the read-back's map callback
    mapped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// The passes at the head of `Atmosphere::passes` that do not depend on the sun: transmittance, multiple scattering.
const LUT_PASSES: usize = 2;

impl Atmosphere {
    pub fn new(device: &wgpu::Device) -> Self {
        let tex = |label, (w, h): (u32, u32), mips| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let trans = tex("sky transmittance", TRANS, 1);
        let ms = tex("sky multiple scattering", (MS, MS), 1);
        let capture = tex("sky capture", CAPTURE, MIPS);
        let mip = |k: u32| capture.create_view(&wgpu::TextureViewDescriptor { base_mip_level: k, mip_level_count: Some(1), ..Default::default() });
        let (trans_v, ms_v) = (trans.create_view(&Default::default()), ms.create_view(&Default::default()));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky atmosphere"),
            size: std::mem::size_of::<AtmU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sun = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky sun"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let (rw, rh) = (CAPTURE.0 >> READ_MIP, CAPTURE.1 >> READ_MIP);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky readback"),
            size: (rw * rh * 8 + 16) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sky LUT"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky atmosphere shader"),
            source: wgpu::ShaderSource::Wgsl(crate::shaders::src("atmosphere.wgsl")),
        });
        let pass = |entry: &str, size: (u32, u32), entries: &[(u32, wgpu::BindingResource)]| {
            // auto layout: each entry point binds only what it uses
            let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            let entries: Vec<wgpu::BindGroupEntry> = entries.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(entry), layout: &pipe.get_bind_group_layout(0), entries: &entries });
            (pipe, bind, size)
        };
        use wgpu::BindingResource as R;
        let u = uniform.as_entire_binding();
        let mut passes = vec![
            pass("cs_transmittance", TRANS, &[(0, u.clone()), (1, R::TextureView(&trans_v))]),
            pass("cs_multiscatter", (MS, MS), &[(0, u.clone()), (2, R::TextureView(&trans_v)), (3, R::Sampler(&sampler)), (4, R::TextureView(&ms_v))]),
        ];
        let cap0 = mip(0);
        passes.push(pass(
            "cs_capture",
            CAPTURE,
            &[(0, u.clone()), (2, R::TextureView(&trans_v)), (3, R::Sampler(&sampler)), (5, R::TextureView(&ms_v)), (6, R::TextureView(&cap0)), (7, sun.as_entire_binding())],
        ));
        for k in 1..MIPS {
            let (src, dst) = (mip(k - 1), mip(k));
            let size = ((CAPTURE.0 >> k).max(1), (CAPTURE.1 >> k).max(1));
            passes.push(pass("cs_downsample", size, &[(8, R::TextureView(&src)), (9, R::TextureView(&dst))]));
        }
        let composed = tex("sky capture with clouds", CAPTURE, MIPS);
        // the same pipeline (the first downsample's) over the composed capture's levels
        let down = passes.last().expect("downsample passes").0.clone();
        let composed_down = (1..MIPS)
            .map(|k| {
                let level = |k: u32| composed.create_view(&wgpu::TextureViewDescriptor { base_mip_level: k, mip_level_count: Some(1), ..Default::default() });
                let (src, dst) = (level(k - 1), level(k));
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cs_downsample"),
                    layout: &down.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry { binding: 8, resource: R::TextureView(&src) }, wgpu::BindGroupEntry { binding: 9, resource: R::TextureView(&dst) }],
                });
                (down.clone(), bind, ((CAPTURE.0 >> k).max(1), (CAPTURE.1 >> k).max(1)))
            })
            .collect();
        Atmosphere { uniform, capture, composed, composed_down, sun, readback, passes, pending: std::cell::Cell::new(false), mapped: Default::default() }
    }

    /// The composed capture (the clear sky with the clouds, `cumulus.rs`) with its mips: group 0 binding 5 of the
    /// scene in Dynamic mode. Written by `Cumulus::step`, which runs before anything samples it.
    pub fn view(&self) -> wgpu::TextureView {
        self.composed.create_view(&Default::default())
    }

    /// The clear sky's capture, built by `build`: what the clouds are marched and composed over.
    pub fn clear_view(&self) -> wgpu::TextureView {
        self.capture.create_view(&Default::default())
    }

    /// The first level of the composed capture, for `cs_compose` to write.
    pub fn composed_target(&self) -> wgpu::TextureView {
        self.composed.create_view(&wgpu::TextureViewDescriptor { base_mip_level: 0, mip_level_count: Some(1), ..Default::default() })
    }

    /// The composed capture's mip chain from its first level (after `cs_compose`, in the same compute pass).
    pub fn composed_mips(&self, pass: &mut wgpu::ComputePass<'_>) {
        for (pipe, bind, (w, h)) in &self.composed_down {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(w.div_ceil(WORKGROUP), h.div_ceil(WORKGROUP), 1);
        }
    }

    /// Run every pass for `r` with the sun towards `sun_dir` (the renderer's world space) and wait for the read-back mip
    /// (a build `submit` started and nobody polled is waited for and dropped first).
    pub fn build(&self, device: &wgpu::Device, queue: &wgpu::Queue, r: &Recipe, sun_dir: [f32; 3]) -> Baked {
        self.drop_pending(device);
        self.submit(device, queue, r, sun_dir, true);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("device poll");
        self.poll(device).expect("the build just waited for")
    }

    /// REMASTER time of day (#444 phase 7 stage B): start a build and return at once; `poll` hands its read-back over on
    /// a later frame. The capture's texels change with this frame's submission (the clouds compose over them from their
    /// next layer on); what is read back (the sky ambient, the fog colour, the sun's light) stays the caller's old `Baked`
    /// until then. `luts` off: the transmittance and multiple-scattering tables are kept (they do not depend on the sun,
    /// only on the air). False (nothing started) while an earlier build is still being read back.
    pub fn submit(&self, device: &wgpu::Device, queue: &wgpu::Queue, r: &Recipe, sun_dir: [f32; 3], luts: bool) -> bool {
        if self.pending.get() {
            return false;
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&AtmU::new(r, sun_dir)));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sky atmosphere") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sky atmosphere"), timestamp_writes: None });
            for (pipe, bind, (w, h)) in &self.passes[if luts { 0 } else { LUT_PASSES }..] {
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(w.div_ceil(WORKGROUP), h.div_ceil(WORKGROUP), 1);
            }
        }
        let (rw, rh) = (CAPTURE.0 >> READ_MIP, CAPTURE.1 >> READ_MIP);
        // 128 texels x 8 bytes = 1 KB rows, a multiple of 256
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.capture, mip_level: READ_MIP, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &self.readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(rw * 8), rows_per_image: Some(rh) } },
            wgpu::Extent3d { width: rw, height: rh, depth_or_array_layers: 1 },
        );
        enc.copy_buffer_to_buffer(&self.sun, 0, &self.readback, (rw * rh * 8) as u64, 16);
        queue.submit([enc.finish()]);
        self.mapped.store(false, std::sync::atomic::Ordering::Release);
        let mapped = self.mapped.clone();
        self.readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            r.expect("map sky readback");
            mapped.store(true, std::sync::atomic::Ordering::Release);
        });
        self.pending.set(true);
        true
    }

    /// A build is on its way (`submit`, not handed over by `poll` yet).
    pub fn pending(&self) -> bool {
        self.pending.get()
    }

    /// The read-back of the build `submit` started once the GPU has finished it (checks the device without blocking);
    /// None while it runs or when none was started.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Baked> {
        if !self.pending.get() {
            return None;
        }
        if !self.mapped.load(std::sync::atomic::Ordering::Acquire) {
            let _ = device.poll(wgpu::PollType::Poll);
            if !self.mapped.load(std::sync::atomic::Ordering::Acquire) {
                return None;
            }
        }
        let (rw, rh) = (CAPTURE.0 >> READ_MIP, CAPTURE.1 >> READ_MIP);
        let (px, sun) = {
            let bytes = self.readback.slice(..).get_mapped_range().expect("mapped range");
            let f = |b: &[u8]| half::f16::from_le_bytes([b[0], b[1]]).to_f32();
            let n = (rw * rh) as usize;
            let px: Vec<[f32; 4]> = bytes[..n * 8].as_chunks::<8>().0.iter().map(|t| [f(&t[0..]), f(&t[2..]), f(&t[4..]), f(&t[6..])]).collect();
            let s: [f32; 4] = bytemuck::pod_read_unaligned(&bytes[n * 8..n * 8 + 16]);
            (px, [s[0], s[1], s[2]])
        };
        self.readback.unmap();
        self.pending.set(false);
        let (w, h) = (rw as usize, rh as usize);
        Some(Baked { horizon: crate::sky::horizon(&px, w, h), sh: crate::sky::irradiance_sh(&px, w, h), sun })
    }

    /// Wait for a build `submit` started and drop its read-back (the next build overwrites the capture anyway).
    pub fn drop_pending(&self, device: &wgpu::Device) {
        if self.pending.get() {
            device.poll(wgpu::PollType::wait_indefinitely()).expect("device poll");
            let _ = self.poll(device);
        }
    }
}
