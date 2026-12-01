//! REMASTER ray tracing (#625, re-notes/09-remaster.md 9.53): the scene as acceleration structures for the ray queries
//! of rt.wgsl. Only on a device made with `Features::EXPERIMENTAL_RAY_QUERY` (`crate::device`); everything here is
//! built on first use and kept across F9.
//!
//! One vertex **pool** holds every traced mesh as plain `scene::Vertex` triangles: the world range in use, the world
//! fill, every car mesh and every scene-object mesh. It is filled on the GPU from the vertex buffers the raster passes
//! draw (the race's CPU `Scene` is gone by then), is the input of one BLAS per mesh, and is what the shader reads a
//! hit's corners from (`first vertex + 3 x primitive`). The TLAS is rebuilt every frame from the frame's cars and scene
//! objects (wgpu 30 has no refit); an instance's `custom_data` is its row of the instance table.
//!
//! Beside the pool, the **light split pool** (#625 phase 3) holds the world's and the fill's light split stream
//! (render.rs `SPLIT_ATTRS`) at the same rows, so a reflected world takes the night, the time of day and the storm as the
//! drawn world does (shader.wgsl `rt_hit_colour`).
use crate::scene::Vertex;
use glam::Mat4;
use std::cell::{OnceCell, RefCell};
use std::ops::Range;

/// Instance masks and kinds (rt.wgsl `RT_WORLD` ..): what a ray may hit.
pub const WORLD: u8 = 1;
pub const FILL: u8 = 2;
pub const CAR: u8 = 4;
pub const PROP: u8 = 8;

/// rt.wgsl's bindings in group 3, 15-18 (free in every module built from shader.wgsl: water 0-6 / 13 / 14, sky 8-12,
/// grass 0-3); in group 4 in the see-through glass's module (#739, `Rt::see_layouts`)
const TLAS_BINDING: u32 = 15;
const VERTS_BINDING: u32 = 16;
const INST_BINDING: u32 = 17;
/// (#625 phase 3) the light split pool: render.rs `SPLIT_ATTRS`, one 16-byte row per vertex of the vertex pool
const SPLIT_BINDING: u32 = 18;
const SPLIT_STRIDE: u64 = 16;
/// (#742) rtao.wgsl's own bindings in its group 2 (free in shader.wgsl's group 2, 0-6): the SSAO uniform, the depth
pub const AO_U_BINDING: u32 = 20;
pub const AO_DEPTH_BINDING: u32 = 21;
/// (#743) volfog_rt.wgsl's own bindings in its group 2: its uniform (`volfog::FlU`), the traced lights' volume
pub const FOG_U_BINDING: u32 = 22;
pub const FOG_OUT_BINDING: u32 = 23;

const STRIDE: u64 = std::mem::size_of::<Vertex>() as u64;

/// The vertex buffers a scene was built from, with the vertex range of each and its light split stream.
type SourceKey = Vec<(wgpu::Buffer, Range<u32>, Option<wgpu::Buffer>)>;

/// What the log says about ray tracing at start: `asked` = the kill switch allows it, `got` = `Gpu::rt_available`.
pub fn state(adapter: &wgpu::Adapter, asked: bool, got: bool) -> &'static str {
    match (got, asked, crate::adapter_has_rt(adapter)) {
        (true, ..) => "available",
        (false, false, _) => "switched off (--no-rt or RayTracing Off)",
        (false, true, false) => "not on this GPU or backend (no ray queries)",
        (false, true, true) => "refused by the device",
    }
}

/// The RT pipelines of one target kind: the mesh pass's `tri` and its light-split twin, built from the RT shader
/// module with `Rt::layout` (render.rs `Gpu::rt_pipes`).
pub(crate) struct RtPipes {
    pub tri: wgpu::RenderPipeline,
    pub tri_split: wgpu::RenderPipeline,
}

/// One traced mesh: its BLAS and where its triangles start in the pool.
struct RtMesh {
    blas: wgpu::Blas,
    base: u32,
    n: u32,
}

/// The mesh an instance shows: a vertex buffer the raster pass draws (from its `start` vertex), or scene-object mesh `k`.
#[derive(Clone, Copy)]
pub(crate) enum MeshRef<'a> {
    Gpu(&'a wgpu::Buffer, u32),
    Prop(usize),
}

/// One instance of the frame: `kind` is its mask (`WORLD` ..), `id` what the debug view colours it by.
pub(crate) struct Inst<'a> {
    pub mesh: MeshRef<'a>,
    pub model: Mat4,
    pub kind: u8,
    pub id: u32,
}

/// What the frame's RT scene is made of: the vertex buffers (`gpu`: buffer, vertex range, and the light split stream
/// drawn with it, indexed as the buffer: the world's and the fill's) and the scene-object meshes.
pub(crate) struct Sources<'a> {
    pub gpu: Vec<(&'a wgpu::Buffer, Range<u32>, Option<&'a wgpu::Buffer>)>,
    pub props: &'a [Vec<Vertex>],
}

struct RtScene {
    /// what it was built from: a frame with other sources builds it again
    key: SourceKey,
    prop_key: Vec<usize>,
    pool: wgpu::Buffer,
    /// the light split pool (`SPLIT_BINDING`), zeros where a mesh has no stream
    split: wgpu::Buffer,
    /// the vertex buffers' meshes, by buffer and first vertex (a hundred at most: found by a walk)
    gpu: Vec<(wgpu::Buffer, u32, RtMesh)>,
    props: Vec<Option<RtMesh>>,
    tlas: wgpu::Tlas,
    /// the instance table, `[first vertex, kind, id, vertices]` per TLAS instance
    inst: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// REMASTER ray tracing on this device (`Gpu::rt`).
pub(crate) struct Rt {
    group: wgpu::BindGroupLayout,
    /// the RT mesh pipelines' layout: the Remaster layout plus group 3
    pub layout: wgpu::PipelineLayout,
    shader: OnceCell<wgpu::ShaderModule>,
    /// per [shade][hdr][log2 samples], as `Gpu::remaster` / `remaster_shade`
    pub pipes: [[[OnceCell<RtPipes>; 5]; 2]; 2],
    /// (#739) the see-through glass's traced layouts per depth kind [single, multisampled]: the water layout plus the
    /// traced scene as group 4; None on a device with fewer than 5 bind groups (the panes then do not trace)
    pub see_layouts: Option<[wgpu::PipelineLayout; 2]>,
    /// (#739) the water module's traced flavour per depth kind (render.rs `water_rt_text`), built on first use
    pub see_shader: [OnceCell<wgpu::ShaderModule>; 2],
    /// (#739) `Pass::GlassSee` without and with the light split, per [hdr][log2 samples] (render.rs `Gpu::rt_see_pipes`)
    pub see_pipes: [[OnceCell<[wgpu::RenderPipeline; 2]>; 5]; 2],
    /// (#741) the wet road's and the water surface's traced pipelines [`Pass::Wet`, `Pass::Water`] from the same module
    /// and layouts, per [hdr][log2 samples] (render.rs `Gpu::rt_water_pipes`)
    pub water_pipes: [[OnceCell<[wgpu::RenderPipeline; 2]>; 5]; 2],
    /// (#742) the traced ambient occlusion's group 2 per depth kind [single, multisampled]: the SSAO uniform
    /// (`AO_U_BINDING`) and the depth (`AO_DEPTH_BINDING`), rtao.wgsl
    pub ao_groups: [wgpu::BindGroupLayout; 2],
    /// (#742) its pipeline layouts: the Remaster groups 0 and 1 (rt.wgsl's colour key reads them), `ao_groups`, the
    /// traced scene
    ao_layouts: [wgpu::PipelineLayout; 2],
    /// (#742) its pipelines per depth kind, each with its own module (`shaders::rtao`), built on first use
    ao_pipes: [OnceCell<wgpu::RenderPipeline>; 2],
    /// (#743) the traced fog lights' group 2 (volfog_rt.wgsl): the uniform (`FOG_U_BINDING`) and the volume it writes
    /// (`FOG_OUT_BINDING`); the bind group is the fog volume's (`volfog::VolFog::traced_bind`)
    pub fog_group: wgpu::BindGroupLayout,
    /// (#743) its pipeline layout: the Remaster groups 0 and 1 (`g`, and the colour key's), `fog_group`, the traced scene
    fog_layout: wgpu::PipelineLayout,
    /// (#743) its compute pipeline (`shaders::fog_rt`), built on first use
    fog_pipe: OnceCell<wgpu::ComputePipeline>,
    scene: RefCell<Option<RtScene>>,
    /// the sources of a build that could not be made (logged once; not tried again until they change)
    failed: RefCell<Option<SourceKey>>,
}

impl Rt {
    /// `groups`: the Remaster layout's groups 0-2 (globals, samplers, shadow maps); `water`: the water group per depth
    /// kind (render.rs `PipeSrc::water_groups`).
    pub fn new(device: &wgpu::Device, groups: [&wgpu::BindGroupLayout; 3], water: [&wgpu::BindGroupLayout; 2]) -> Rt {
        // (COMPUTE: the traced fog lights, #743)
        let traced = wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: traced,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ray tracing"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: TLAS_BINDING, visibility: traced, ty: wgpu::BindingType::AccelerationStructure { vertex_return: false }, count: None },
                storage(VERTS_BINDING),
                storage(INST_BINDING),
                storage(SPLIT_BINDING),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("remaster ray tracing layout"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(groups[2]), Some(&group)],
            immediate_size: 0,
        });
        let see_layouts = (device.limits().max_bind_groups >= 5).then(|| {
            water.map(|w| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("see-through glass ray tracing layout"),
                    bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(groups[2]), Some(w), Some(&group)],
                    immediate_size: 0,
                })
            })
        });
        let ao_groups = [false, true].map(|msaa| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("traced ambient occlusion"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: AO_U_BINDING,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: AO_DEPTH_BINDING,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: msaa },
                        count: None,
                    },
                ],
            })
        });
        let ao_layouts = [0, 1].map(|k| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("traced ambient occlusion layout"),
                bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(&ao_groups[k]), Some(&group)],
                immediate_size: 0,
            })
        });
        let fog_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("traced fog lights"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: FOG_U_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: FOG_OUT_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: crate::volfog::FORMAT, view_dimension: wgpu::TextureViewDimension::D3 },
                    count: None,
                },
            ],
        });
        let fog_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("traced fog lights layout"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(&fog_group), Some(&group)],
            immediate_size: 0,
        });
        if see_layouts.is_none() {
            log::info!(target: "render", "ray tracing: {} bind groups, the see-through glass does not trace", device.limits().max_bind_groups);
        }
        Rt { group, layout, shader: OnceCell::new(), pipes: Default::default(), see_layouts, see_shader: Default::default(), see_pipes: Default::default(), water_pipes: Default::default(), ao_groups, ao_layouts, ao_pipes: Default::default(), fog_group, fog_layout, fog_pipe: OnceCell::new(), scene: RefCell::new(None), failed: RefCell::new(None) }
    }

    /// (#742) The traced ambient occlusion pass for a depth of `msaa` kind (rtao.wgsl, `format` the SSAO's target), built
    /// on first use. Its groups: 0 and 1 the Remaster mesh pass's, 2 `ao_groups`, 3 the frame's traced scene.
    pub fn ao_pipe(&self, device: &wgpu::Device, msaa: bool, format: wgpu::TextureFormat) -> &wgpu::RenderPipeline {
        self.ao_pipes[msaa as usize].get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("traced ambient occlusion"), source: wgpu::ShaderSource::Wgsl(crate::shaders::rtao(msaa).into()) });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("traced ambient occlusion"),
                layout: Some(&self.ao_layouts[msaa as usize]),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_rtao"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_rtao"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// (#743) The traced fog lights' pass (volfog_rt.wgsl `cs_fog_lights`), built on first use. Its groups: 0 and 1 the
    /// Remaster mesh pass's, 2 `fog_group`, 3 the frame's traced scene.
    pub fn fog_pipe(&self, device: &wgpu::Device) -> &wgpu::ComputePipeline {
        self.fog_pipe.get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("traced fog lights"), source: wgpu::ShaderSource::Wgsl(crate::shaders::fog_rt().into()) });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("traced fog lights"),
                layout: Some(&self.fog_layout),
                module: &module,
                entry_point: Some("cs_fog_lights"),
                compilation_options: Default::default(),
                cache: None,
            })
        })
    }

    /// The RT flavour of the scene shader (`shaders::scene_rt`: ray queries on, rt.wgsl in the stub's place).
    pub fn shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.shader.get_or_init(|| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shader with ray tracing"), source: wgpu::ShaderSource::Wgsl(crate::shaders::scene_rt().into()) }))
    }

    /// The shaders were rebuilt (`Gpu::rebuild_shaders`): the module and its pipelines are built again on first use.
    pub fn reset_shaders(&mut self) {
        self.shader = OnceCell::new();
        self.pipes = Default::default();
        self.see_shader = Default::default();
        self.see_pipes = Default::default();
        self.water_pipes = Default::default();
        self.ao_pipes = Default::default();
        self.fog_pipe = OnceCell::new();
    }

    /// The scene went (a new one loads): its pool and acceleration structures go with it.
    pub fn drop_scene(&self) {
        *self.scene.borrow_mut() = None;
        *self.failed.borrow_mut() = None;
    }

    /// The frame's RT scene, in `enc` before the pass that traces: the pool and the BLASes on first use (or when the
    /// sources changed), then the TLAS and the instance table from `insts`. The bind group for group 3, or None when
    /// there is nothing to trace or the scene cannot be built (logged once).
    pub fn frame(&self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, src: &Sources, insts: &[Inst]) -> Option<wgpu::BindGroup> {
        let mut slot = self.scene.borrow_mut();
        let fresh = slot.as_ref().is_none_or(|s| !s.made_from(src));
        if fresh {
            if self.failed.borrow().as_ref().is_some_and(|f| same_sources(f, &src.gpu)) {
                return None;
            }
            match RtScene::build(device, queue, enc, &self.group, src, insts.len()) {
                Ok(s) => *slot = Some(s),
                Err(e) => {
                    log::warn!(target: "render", "ray tracing: no scene ({e})");
                    *slot = None;
                    *self.failed.borrow_mut() = Some(key_of(src));
                    return None;
                }
            }
        }
        let s = slot.as_mut()?;
        s.instances(device, queue, enc, &self.group, insts).then(|| s.bind.clone())
    }
}

fn same_sources(key: &[(wgpu::Buffer, Range<u32>, Option<wgpu::Buffer>)], gpu: &[(&wgpu::Buffer, Range<u32>, Option<&wgpu::Buffer>)]) -> bool {
    key.len() == gpu.len() && key.iter().zip(gpu).all(|((kb, kr, ks), (b, r, sp))| kb == *b && kr == r && ks.as_ref() == *sp)
}

fn key_of(src: &Sources) -> SourceKey {
    src.gpu.iter().map(|(b, r, sp)| ((*b).clone(), r.clone(), sp.cloned())).collect()
}

/// A model matrix as a TLAS instance's transform: 3 rows of 4, row major.
fn rows(m: Mat4) -> [f32; 12] {
    let c = m.to_cols_array_2d();
    [c[0][0], c[1][0], c[2][0], c[3][0], c[0][1], c[1][1], c[2][1], c[3][1], c[0][2], c[1][2], c[2][2], c[3][2]]
}

impl RtScene {
    fn made_from(&self, src: &Sources) -> bool {
        same_sources(&self.key, &src.gpu) && self.prop_key.len() == src.props.len() && self.prop_key.iter().zip(src.props).all(|(&n, p)| n == p.len())
    }

    fn build(device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, group: &wgpu::BindGroupLayout, src: &Sources, insts: usize) -> Result<RtScene, String> {
        let t0 = std::time::Instant::now();
        let limits = device.limits();
        // whole triangles only; an empty mesh has no BLAS
        let tri = |n: u32| n - n % 3;
        let gpu_n: Vec<u32> = src.gpu.iter().map(|(_, r, _)| tri(r.end.saturating_sub(r.start))).collect();
        let prop_n: Vec<u32> = src.props.iter().map(|p| tri(p.len() as u32)).collect();
        let total: u64 = gpu_n.iter().chain(&prop_n).map(|&n| n as u64).sum();
        if total == 0 {
            return Err("nothing to trace".into());
        }
        let bytes = total * STRIDE;
        if bytes > limits.max_storage_buffer_binding_size || bytes > limits.max_buffer_size {
            return Err(format!("the vertex pool would be {} MiB, over the device's limit", bytes >> 20));
        }
        if let Some(&n) = gpu_n.iter().chain(&prop_n).find(|&&n| n > limits.max_blas_primitive_count) {
            return Err(format!("a mesh of {n} vertices is over the device's limit"));
        }
        if let Some((b, ..)) = src.gpu.iter().find(|(b, ..)| !b.usage().contains(wgpu::BufferUsages::COPY_SRC)) {
            return Err(format!("a vertex buffer of {} bytes cannot be copied from (made before ray tracing was on?)", b.size()));
        }
        let split_bytes = total * SPLIT_STRIDE;
        let pool = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ray tracing vertex pool"),
            size: bytes,
            usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // (#625 phase 3) zeros where a mesh has no split stream: `split_sun.a` 0 = no shares
        let split = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ray tracing light split pool"), size: split_bytes, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        // the pool: the vertex buffers by GPU copies, the scene objects from their CPU meshes; the split streams beside
        // them at the same rows
        let mut base = 0u32;
        let mut bases = Vec::with_capacity(gpu_n.len() + prop_n.len());
        for ((b, r, sp), &n) in src.gpu.iter().zip(&gpu_n) {
            if n > 0 {
                enc.copy_buffer_to_buffer(b, r.start as u64 * STRIDE, &pool, base as u64 * STRIDE, n as u64 * STRIDE);
                // (a stream shorter than the range, or one that cannot be copied from, is left out: drawn as the bake)
                if let Some(sp) = sp.filter(|sp| sp.usage().contains(wgpu::BufferUsages::COPY_SRC) && sp.size() >= r.end as u64 * SPLIT_STRIDE) {
                    enc.copy_buffer_to_buffer(sp, r.start as u64 * SPLIT_STRIDE, &split, base as u64 * SPLIT_STRIDE, n as u64 * SPLIT_STRIDE);
                }
            }
            bases.push(base);
            base += n;
        }
        for (p, &n) in src.props.iter().zip(&prop_n) {
            if n > 0 {
                queue.write_buffer(&pool, base as u64 * STRIDE, bytemuck::cast_slice(&p[..n as usize]));
            }
            bases.push(base);
            base += n;
        }
        // one BLAS per mesh: unindexed triangles, the position first in the 56-byte vertex. No OPAQUE flag: the colour
        // key is tested per candidate (rt.wgsl `rt_solid`)
        let sizes: Vec<wgpu::BlasTriangleGeometrySizeDescriptor> = gpu_n
            .iter()
            .chain(&prop_n)
            .map(|&n| wgpu::BlasTriangleGeometrySizeDescriptor { vertex_format: wgpu::VertexFormat::Float32x3, vertex_count: n, index_format: None, index_count: None, flags: wgpu::AccelerationStructureGeometryFlags::empty() })
            .collect();
        let blases: Vec<Option<wgpu::Blas>> = sizes
            .iter()
            .map(|sz| {
                (sz.vertex_count > 0).then(|| {
                    device.create_blas(
                        &wgpu::CreateBlasDescriptor { label: Some("ray tracing mesh"), flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE, update_mode: wgpu::AccelerationStructureUpdateMode::Build },
                        wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![sz.clone()] },
                    )
                })
            })
            .collect();
        let entries: Vec<wgpu::BlasBuildEntry> = blases
            .iter()
            .zip(&sizes)
            .zip(&bases)
            .filter_map(|((blas, size), &first)| {
                let geometry = wgpu::BlasTriangleGeometry { size, vertex_buffer: &pool, first_vertex: first, vertex_stride: STRIDE, index_buffer: None, first_index: None, transform_buffer: None, transform_buffer_offset: None };
                blas.as_ref().map(|blas| wgpu::BlasBuildEntry { blas, geometry: wgpu::BlasGeometries::TriangleGeometries(vec![geometry]) })
            })
            .collect();
        enc.build_acceleration_structures(entries.iter(), std::iter::empty());
        drop(entries);
        let mut meshes = blases.into_iter().zip(&bases).zip(gpu_n.iter().chain(&prop_n)).map(|((blas, &base), &n)| blas.map(|blas| RtMesh { blas, base, n }));
        let mut gpu = Vec::new();
        for (b, r, _) in &src.gpu {
            if let Some(m) = meshes.next().flatten() {
                gpu.push(((*b).clone(), r.start, m));
            }
        }
        let props: Vec<Option<RtMesh>> = meshes.collect();
        let cap = insts.next_power_of_two().max(256);
        let (tlas, inst, bind) = instance_set(device, group, &pool, &split, cap);
        log::info!(target: "render", "ray tracing: scene built, {} meshes, {} triangles, pool {} MiB + {} MiB light split, {:.1} ms", gpu.len() + props.iter().flatten().count(), total / 3, bytes >> 20, split_bytes >> 20, t0.elapsed().as_secs_f64() * 1000.0);
        Ok(RtScene { key: key_of(src), prop_key: src.props.iter().map(Vec::len).collect(), pool, split, gpu, props, tlas, inst, bind })
    }

    /// The frame's instances into the TLAS and the instance table; false when none of them has a mesh here.
    fn instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, group: &wgpu::BindGroupLayout, insts: &[Inst]) -> bool {
        if insts.len() > self.tlas.get().len() {
            (self.tlas, self.inst, self.bind) = instance_set(device, group, &self.pool, &self.split, insts.len().next_power_of_two());
        }
        let mut table: Vec<[u32; 4]> = Vec::with_capacity(insts.len());
        for i in insts {
            let mesh = match i.mesh {
                MeshRef::Gpu(b, start) => self.gpu.iter().find(|(mb, ms, _)| mb == b && *ms == start).map(|(.., m)| m),
                MeshRef::Prop(k) => self.props.get(k).and_then(Option::as_ref),
            };
            let Some(m) = mesh else { continue };
            // (custom_data = the row of the table: the shader's `instance_index` would count the filled slots only)
            self.tlas[table.len()] = Some(wgpu::TlasInstance::new(&m.blas, rows(i.model), table.len() as u32, i.kind));
            table.push([m.base, i.kind as u32, i.id, m.n]);
        }
        for k in table.len()..self.tlas.get().len() {
            if self.tlas[k].is_some() {
                self.tlas[k] = None;
            }
        }
        if table.is_empty() {
            return false;
        }
        queue.write_buffer(&self.inst, 0, bytemuck::cast_slice(&table));
        enc.build_acceleration_structures(std::iter::empty(), std::iter::once(&self.tlas));
        true
    }
}

/// A TLAS of `cap` instances with its table and the group 3 bind group over them and the pools.
fn instance_set(device: &wgpu::Device, group: &wgpu::BindGroupLayout, pool: &wgpu::Buffer, split: &wgpu::Buffer, cap: usize) -> (wgpu::Tlas, wgpu::Buffer, wgpu::BindGroup) {
    let tlas = device.create_tlas(&wgpu::CreateTlasDescriptor { label: Some("ray tracing scene"), max_instances: cap as u32, flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE, update_mode: wgpu::AccelerationStructureUpdateMode::Build });
    let inst = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ray tracing instances"), size: cap as u64 * 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ray tracing"),
        layout: group,
        entries: &[
            wgpu::BindGroupEntry { binding: TLAS_BINDING, resource: wgpu::BindingResource::AccelerationStructure(&tlas) },
            wgpu::BindGroupEntry { binding: VERTS_BINDING, resource: pool.as_entire_binding() },
            wgpu::BindGroupEntry { binding: INST_BINDING, resource: inst.as_entire_binding() },
            wgpu::BindGroupEntry { binding: SPLIT_BINDING, resource: split.as_entire_binding() },
        ],
    });
    (tlas, inst, bind)
}
