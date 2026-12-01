//! REMASTER water (#682, re-notes/16-water.md "FFT waves as built") [design choice]: the ocean's waves as a
//! Tessendorf FFT ocean (J. Tessendorf, "Simulating Ocean Water", SIGGRAPH 2001 course notes): a Phillips spectrum
//! per ocean body, made once on the CPU from a fixed seed, moved in time and turned into heights, horizontal chop and
//! slopes by an inverse FFT on the GPU every frame (ocean_fft.wgsl). water.wgsl `water_eval` samples the result in
//! place of the four Gerstner swells. Written from the paper; the CryEngine 2 kit the user studied
//! (`reference_materials/ocean-shader-re`, not in git) was only read for its parameter ranges (64 squared, wind
//! direction and speed, directional damping, small-wave suppression, chop).
//!
//! Layout: per body slot `b` (the water body index, < `MAX_WATER`) the output array holds two layers:
//! `2b` = (chop x, height, chop z, 0) with the waves shorter than twice `WATER_FFT_CUT` left out (the mesh's 4 m
//! vertices can't carry them), `2b + 1` = (slope x, slope z) of the same band, then (slope x, slope z) of all waves.

use std::cell::{OnceCell, RefCell};

use crate::procgen::water::ROWS;

/// grid size of the spectrum and of the output (a power of two; ocean_fft.wgsl `N` and its workgroup size)
pub const N: usize = 256;
/// body slots (render.rs `MAX_WATER`)
pub const SLOTS: usize = 4;
/// g of the sea's dispersion (not the cars' 15.81)
const G: f32 = 9.81;
/// the spectrum against the wind, a share of the one along it (Tessendorf's "directional damping")
const AGAINST: f32 = 0.05;

motor_tune::tunable! {
    /// Water: the FFT tile's side in peak wavelengths (`WaveLength`); bigger tiles repeat less, smaller ones keep more fine detail per texel [design choice].
    /// range: 3..20
    /// area: Graphics/Water
    /// applies: on the next edit of the body or track load
    pub WATER_FFT_TILE: f32 = 8.0;
    /// Water: vertex spacing the FFT heights and chop are filtered for; waves shorter than twice this only bend the normal (procgen/water.rs `OCEAN_EDGE`) [design choice].
    /// range: 1..16
    /// unit: m
    /// area: Graphics/Water
    /// applies: on the next edit of the body or track load
    pub WATER_FFT_CUT: f32 = 4.0;
    /// Water: the FFT spectrum's small-wave suppression length (Tessendorf's l); waves near it fade out [design choice].
    /// range: 0..2
    /// unit: m
    /// area: Graphics/Water
    /// applies: on the next edit of the body or track load
    pub WATER_FFT_DAMP: f32 = 0.3;
    /// Water: the FFT sea's height RMS per metre of `WaveHeight` (0.44 = as rough as the four Gerstner swells it replaced) [design choice].
    /// range: 0.05..1
    /// area: Graphics/Water
    /// applies: on the next edit of the body or track load
    pub WATER_FFT_RMS: f32 = 0.44;
}

/// What an ocean body's waves are made of (from its packed `water::Params` rows): peak wavelength, height, speed of
/// the peak wave (m/s), wind direction (radians), chop. None for still water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Waves {
    pub length: f32,
    pub height: f32,
    pub speed: f32,
    pub direction: f32,
    pub chop: f32,
}

impl Waves {
    pub fn of(rows: &[[f32; 4]; ROWS]) -> Option<Waves> {
        (rows[3][0] > 0.5).then(|| Waves { length: rows[2][0].max(0.05), height: rows[1][3].max(0.0), speed: rows[2][1], direction: rows[2][2], chop: rows[2][3].clamp(0.0, 1.0) })
    }

    /// the tile's side, metres
    pub fn tile(&self) -> f32 {
        self.length * WATER_FFT_TILE.get()
    }

    /// The spectrum's time per second [design choice]: `Speed` is the phase speed of the peak wave, as it was of the
    /// longest Gerstner swell; deep-water dispersion `ω = √(g k)` moves the others at their own speeds.
    pub fn time_scale(&self) -> f32 {
        let c = (G * self.length / std::f32::consts::TAU).sqrt();
        self.speed / c
    }
}

/// The CPU side of one grid point, as ocean_fft.wgsl `Spec` reads it: h0(k), conj(h0(-k)), then kx, kz, ω and the
/// displacement low-pass.
pub type Spec = [f32; 8];

/// splitmix64: a fixed, platform-independent sequence (shots repeat byte for byte)
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// uniform in (0, 1]
    fn unit(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 1.0) / (1u64 << 53) as f64
    }

    /// two independent standard normals (Box-Muller)
    fn gauss2(&mut self) -> (f32, f32) {
        let (u, v) = (self.unit(), self.unit());
        let r = (-2.0 * u.ln()).sqrt();
        let a = std::f64::consts::TAU * v;
        ((r * a.cos()) as f32, (r * a.sin()) as f32)
    }
}

/// The wavenumber of grid index `i` (0..N; i = N/2 is k = 0, i = 0 the Nyquist line, left empty)
fn k_of(i: usize, dk: f32) -> f32 {
    (i as f32 - (N / 2) as f32) * dk
}

/// The Phillips spectrum `exp(−1/(kL)²) / k⁴ · (k̂·ŵ)² · exp(−k² l²)` (unscaled), with the waves against the wind
/// damped. `L = λp / (2π √1.5)` puts the peak of the omnidirectional spectrum `k P(k)` at `WaveLength`.
fn phillips(kx: f32, kz: f32, w: &Waves, damp: f32) -> f32 {
    let k2 = kx * kx + kz * kz;
    if k2 < 1e-12 {
        return 0.0;
    }
    let l = w.length / (std::f32::consts::TAU * 1.5f32.sqrt());
    let (wx, wz) = (w.direction.cos(), w.direction.sin());
    let along = (kx * wx + kz * wz) / k2.sqrt();
    let dir = along * along * if along < 0.0 { AGAINST } else { 1.0 };
    (-1.0 / (k2 * l * l)).exp() / (k2 * k2) * dir * (-k2 * damp * damp).exp()
}

/// The spectrum of body slot `seed` with waves `w`, N×N row-major (row = z), height-calibrated so the sea's height RMS
/// (averaged over time) is `WATER_FFT_RMS × WaveHeight`.
pub fn spectrum(seed: u64, w: &Waves) -> Vec<Spec> {
    let tile = w.tile();
    let dk = std::f32::consts::TAU / tile;
    let damp = WATER_FFT_DAMP.get();
    let kc = std::f32::consts::PI / WATER_FFT_CUT.get().max(0.01);
    let mut rng = Rng(0x6F63_6561_6E00 ^ seed);
    let mut h0 = vec![[0.0f32; 2]; N * N];
    for z in 0..N {
        for x in 0..N {
            let (a, b) = rng.gauss2();
            if x == 0 || z == 0 {
                continue;
            }
            let p = phillips(k_of(x, dk), k_of(z, dk), w, damp).sqrt() * std::f32::consts::FRAC_1_SQRT_2;
            h0[z * N + x] = [a * p, b * p];
        }
    }
    // time-averaged variance of the real field: Σ |h0(k)|² + |h0(−k)|² = 2 Σ |h0|² (the IFFT has no 1/N²)
    let var: f64 = 2.0 * h0.iter().map(|c| (c[0] as f64).powi(2) + (c[1] as f64).powi(2)).sum::<f64>();
    let want = (WATER_FFT_RMS.get() * w.height) as f64;
    let s = if var > 0.0 { (want / var.sqrt()) as f32 } else { 0.0 };
    let mut out = vec![[0.0f32; 8]; N * N];
    for z in 0..N {
        for x in 0..N {
            if x == 0 || z == 0 {
                continue;
            }
            let (kx, kz) = (k_of(x, dk), k_of(z, dk));
            let k = (kx * kx + kz * kz).sqrt();
            let a = h0[z * N + x];
            let m = h0[(N - z) * N + (N - x)];
            let low = 1.0 - smoothstep(0.5 * kc, kc, k);
            out[z * N + x] = [a[0] * s, a[1] * s, m[0] * s, -m[1] * s, kx, kz, (G * k).sqrt(), low];
        }
    }
    out
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// ocean_fft.wgsl `U`: per active body (time, chop, slot, 0), and the count
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    bodies: [[f32; 4]; SLOTS],
    count: [u32; 4],
}

/// The compute side, built on the first frame with an ocean (20 MB: the spectra, the work buffer, the output)
struct Pipes {
    spectrum: wgpu::ComputePipeline,
    rows: wgpu::ComputePipeline,
    cols: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    spec: wgpu::Buffer,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// What was last made: each slot's waves (spectrum uploaded) and the time and tunables of the last dispatch
#[derive(Default)]
struct State {
    waves: [Option<Waves>; SLOTS],
    tunables: [f32; 4],
    last: Option<(f32, [Option<Waves>; SLOTS])>,
}

/// REMASTER the FFT ocean's GPU resources: the output array (group 3 of the water pipeline, built with `WaterGpu`) and,
/// lazily, the compute pipelines and buffers.
pub struct OceanFft {
    out: wgpu::Texture,
    pub view: wgpu::TextureView,
    pipes: OnceCell<Pipes>,
    state: RefCell<State>,
}

impl OceanFft {
    pub fn new(d: &wgpu::Device) -> Self {
        let out = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("ocean waves"),
            size: wgpu::Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: 2 * SLOTS as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let view = out.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
        OceanFft { out, view, pipes: OnceCell::new(), state: RefCell::new(State::default()) }
    }

    fn pipes(&self, d: &wgpu::Device) -> &Pipes {
        self.pipes.get_or_init(|| {
            let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("ocean fft"), source: wgpu::ShaderSource::Wgsl(crate::shaders::src("ocean_fft.wgsl")) });
            let cs = wgpu::ShaderStages::COMPUTE;
            let buf = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: cs, ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None }, count: None };
            let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ocean fft"),
                entries: &[
                    buf(0, wgpu::BufferBindingType::Uniform),
                    buf(1, wgpu::BufferBindingType::Storage { read_only: true }),
                    buf(2, wgpu::BufferBindingType::Storage { read_only: false }),
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: cs,
                        ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba16Float, view_dimension: wgpu::TextureViewDimension::D2Array },
                        count: None,
                    },
                ],
            });
            let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("ocean fft"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
            let pipe = |entry| {
                d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: Some(&pl), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
            };
            let storage = |label, size| d.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let spec = storage("ocean spectra", (SLOTS * N * N * std::mem::size_of::<Spec>()) as u64);
            let work = storage("ocean fft work", (SLOTS * 2 * N * N * 16) as u64);
            let uniform = d.create_buffer(&wgpu::BufferDescriptor { label: Some("ocean fft uniform"), size: std::mem::size_of::<Uniform>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let storage_view = self.out.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
            let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
            let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ocean fft"),
                layout: &layout,
                entries: &[entry(0, uniform.as_entire_binding()), entry(1, spec.as_entire_binding()), entry(2, work.as_entire_binding()), entry(3, wgpu::BindingResource::TextureView(&storage_view))],
            });
            Pipes { spectrum: pipe("cs_spectrum"), rows: pipe("cs_rows"), cols: pipe("cs_cols"), finish: pipe("cs_finish"), spec, uniform, bind }
        })
    }

    /// Bring the waves to time `t` (seconds of the water clock) for the bodies `rows` (the scene's packed params).
    /// Spectra are remade only when a body's waves or the tunables change; the dispatch is skipped when nothing moved
    /// since the last call (several views of one frame share it). Nothing is built or run without an ocean body.
    pub fn update(&self, d: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, rows: &[[[f32; 4]; ROWS]], t: f32) {
        let mut waves = [None; SLOTS];
        for (w, r) in waves.iter_mut().zip(rows) {
            *w = Waves::of(r);
        }
        if waves.iter().all(Option::is_none) {
            return;
        }
        let p = self.pipes(d);
        let mut st = self.state.borrow_mut();
        let tunables = [WATER_FFT_TILE.get(), WATER_FFT_CUT.get(), WATER_FFT_DAMP.get(), WATER_FFT_RMS.get()];
        let retune = st.tunables != tunables;
        for (b, w) in waves.iter().enumerate() {
            if let Some(w) = w.filter(|w| retune || st.waves[b] != Some(*w)) {
                let s = spectrum(b as u64, &w);
                queue.write_buffer(&p.spec, (b * N * N * std::mem::size_of::<Spec>()) as u64, bytemuck::cast_slice(&s));
            }
        }
        st.waves = waves;
        st.tunables = tunables;
        if !retune && st.last == Some((t, waves)) {
            return;
        }
        st.last = Some((t, waves));
        let mut u = Uniform { bodies: [[0.0; 4]; SLOTS], count: [0; 4] };
        let mut n = 0;
        for (b, w) in waves.iter().enumerate() {
            if let Some(w) = w {
                u.bodies[n] = [t * w.time_scale(), w.chop, b as f32, 0.0];
                n += 1;
            }
        }
        u.count[0] = n as u32;
        queue.write_buffer(&p.uniform, 0, bytemuck::bytes_of(&u));
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("ocean fft"), timestamp_writes: None });
        pass.set_bind_group(0, &p.bind, &[]);
        let tiles = (N as u32).div_ceil(8);
        pass.set_pipeline(&p.spectrum);
        pass.dispatch_workgroups(tiles, tiles, n as u32);
        pass.set_pipeline(&p.rows);
        pass.dispatch_workgroups(N as u32, 1, 2 * n as u32);
        pass.set_pipeline(&p.cols);
        pass.dispatch_workgroups(N as u32, 1, 2 * n as u32);
        pass.set_pipeline(&p.finish);
        pass.dispatch_workgroups(tiles, tiles, n as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ocean() -> Waves {
        Waves { length: 28.0, height: 1.2, speed: 2.5, direction: 0.35, chop: 0.6 }
    }

    /// A slow reference inverse DFT of one complex spectrum row-major N×N at a few points, with the centred-index sign.
    fn idft_at(c: &[[f32; 2]], x: usize, z: usize) -> (f64, f64) {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for kz in 0..N {
            for kx in 0..N {
                let m = (kx as f64 - (N / 2) as f64) * x as f64 + (kz as f64 - (N / 2) as f64) * z as f64;
                let a = std::f64::consts::TAU * m / N as f64;
                let v = c[kz * N + kx];
                re += v[0] as f64 * a.cos() - v[1] as f64 * a.sin();
                im += v[0] as f64 * a.sin() + v[1] as f64 * a.cos();
            }
        }
        (re, im)
    }

    /// H(k, 0) = h0(k) + conj(h0(−k)): Hermitian, so its inverse transform is real
    fn h_at_zero(s: &[Spec]) -> Vec<[f32; 2]> {
        s.iter().map(|e| [e[0] + e[2], e[1] + e[3]]).collect()
    }

    #[test]
    fn spectrum_is_hermitian_and_real() {
        let s = spectrum(0, &ocean());
        let h = h_at_zero(&s);
        for (z, x) in [(1usize, 1usize), (7, 200), (128, 130), (255, 3)] {
            let a = h[z * N + x];
            let b = h[(N - z) * N + (N - x)];
            assert!((a[0] - b[0]).abs() < 1e-6 && (a[1] + b[1]).abs() < 1e-6, "H(k) = conj(H(-k)) at {x},{z}");
        }
        for (x, z) in [(0, 0), (17, 93)] {
            let (re, im) = idft_at(&h, x, z);
            assert!(im.abs() < 1e-3 * re.abs().max(1e-2), "imaginary part {im} vs {re}");
        }
    }

    #[test]
    fn same_seed_same_spectrum() {
        assert_eq!(spectrum(1, &ocean()), spectrum(1, &ocean()));
        assert_ne!(spectrum(1, &ocean()), spectrum(2, &ocean()));
    }

    #[test]
    fn height_rms_follows_wave_height() {
        for height in [0.5, 1.2, 3.5] {
            let w = Waves { height, ..ocean() };
            let s = spectrum(0, &w);
            let var: f64 = s.iter().map(|e| e[..4].iter().map(|v| (*v as f64).powi(2)).sum::<f64>()).sum();
            let rms = var.sqrt() as f32;
            let want = WATER_FFT_RMS.get() * height;
            assert!((rms - want).abs() < 0.02 * want, "rms {rms} want {want}");
        }
    }

    #[test]
    fn speed_is_the_peak_wave_phase_speed() {
        let w = ocean();
        // the peak wave (k = 2π/λ) at the scaled time moves `speed` metres per second
        let k = std::f32::consts::TAU / w.length;
        let c = (G * k).sqrt() * w.time_scale() / k;
        assert!((c - w.speed).abs() < 1e-4);
    }
}
