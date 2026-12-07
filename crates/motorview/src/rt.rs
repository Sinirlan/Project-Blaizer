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
use crate::render::Built;
use crate::scene::Vertex;
use glam::Mat4;
use std::cell::{OnceCell, RefCell};
use std::ops::Range;

/// Instance masks and kinds (rt.wgsl `RT_WORLD` ..): what a ray may hit.
pub const WORLD: u8 = 1;
pub const FILL: u8 = 2;
pub const CAR: u8 = 4;
pub const PROP: u8 = 8;

/// rt.wgsl's bindings in group 3, 15-21 (free in every module built from shader.wgsl: water 0-6 / 13 / 14, sky 8-12,
/// grass 0-3); in group 4 in the see-through glass's module (#739, `Rt::see_layouts`)
const TLAS_BINDING: u32 = 15;
const VERTS_BINDING: u32 = 16;
const INST_BINDING: u32 = 17;
/// (#625 phase 3) the light split pool: render.rs `SPLIT_ATTRS`, one 16-byte row per vertex of the vertex pool
const SPLIT_BINDING: u32 = 18;
const SPLIT_STRIDE: u64 = 16;
/// (#761) the sun mask's prepass image (render.rs `SunPreTargets`, `SUN_PRE`; rt.wgsl `rt_sun_tex`): a 1x1 dummy
/// (`Rt::dummy`) in every bind group but the main pass's in a frame with the prepass (`Rt::mask_bind`)
const SUN_MASK_BINDING: u32 = 19;
/// (#761) the format of the dummy at `SUN_MASK_BINDING`: render.rs `SUN_PRE`
const SUN_MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// (#761 phase 2) the sun mask's filtered visibility (render.rs `SunPreTargets::vis`; rt.wgsl `rt_sun_vis_tex`): a 1x1
/// dummy beside the prepass's wherever that one is
const SUN_VIS_BINDING: u32 = 20;
/// (#761 phase 2) the format of the sun mask's traced and filtered images (sunmask.wgsl `sm_out`): x the visibility, y the
/// nearest blocker's distance (0 = none)
pub const SUN_VIS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
/// (#801) the glass glare pass's image (render.rs `GlareTargets`; rt.wgsl `rt_glare_tex`): a 1x1 dummy beside the sun mask's
/// wherever the pass did not run
const GLARE_TEX_BINDING: u32 = 21;
/// (#801 phase 2) the edge refinement's full-size image (rt.wgsl `rt_glare_full`), written only where a texel round the
/// pixel at `GLARE_TEX_BINDING` is lit; the same dummy elsewhere
const GLARE_FULL_BINDING: u32 = 22;
/// (#801) its format (glare.wgsl `gl_out`): x the distance bits, y z the light as half floats, w the direction (snorm)
pub const GLARE_TEX_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
/// (#801) glare.wgsl's own bindings in its group 2: its uniform, the prepass's image, the image it writes, (phase 2) the
/// image `cs_glare` wrote, which `cs_glare_refine` reads
const GL_U_BINDING: u32 = 30;
const GL_PRE_BINDING: u32 = 31;
const GL_OUT_BINDING: u32 = 32;
const GL_HALF_BINDING: u32 = 33;
/// (#809) `cs_glare`'s tile flags: the image it writes at `GLARE_FLAG_MIP` (`glare_store_dummy` in the refinement's group)
const GL_FLAG_BINDING: u32 = 34;
/// (#809, 09-remaster 9.53.12) The mip of the glass glare image (`GLARE_TEX_BINDING`) that holds `cs_glare`'s tile flags:
/// texel t's x is non-zero where a texel of the 2^3 x 2^3 tile t has light (rt.wgsl `rt_glare_read` reads nothing more
/// where its texels' tiles have none). The image has the mips only where this one exists (both sides at least 8).
pub const GLARE_FLAG_MIP: u32 = 3;
/// (#842 phase 2) the emissive pass's image (render.rs `EmissiveTargets`; rt.wgsl `rt_emissive_tex`), `GLARE_TEX_FORMAT`:
/// the glare dummy wherever the pass did not run
const EMIT_TEX_BINDING: u32 = 23;
/// (#842 phase 2) emissive.wgsl's own bindings in its group 2 besides glare.wgsl's uniform, prepass and output (30-32, the
/// same layout): the packed emitters (`emitters::pack`) and its uniform (`EmU`)
const EM_BUF_BINDING: u32 = 35;
const EM_U_BINDING: u32 = 36;
/// (#842 phase 3) the shadow ray's ratio the filter reads and the pass writes (`SUN_VIS_FORMAT`), and the unshadowed sum
/// the last filter pass reads (`GLARE_TEX_FORMAT`); emissive.wgsl `em_vis_in`, `em_vis_out`, `em_unshadowed`
const EM_VIS_IN_BINDING: u32 = 37;
const EM_VIS_OUT_BINDING: u32 = 38;
const EM_SUM_BINDING: u32 = 39;
/// (#761 phase 2) sunmask.wgsl's own bindings in its group 2: its uniform, the prepass's image, the image it reads, the
/// image it writes
const SM_U_BINDING: u32 = 24;
const SM_PRE_BINDING: u32 = 25;
const SM_IN_BINDING: u32 = 26;
const SM_OUT_BINDING: u32 = 27;
/// (#761 phase 3) the 8x8 tiles sunmask.wgsl reads (`sm_tile_in`) and writes (`sm_tile_out`), `SUN_VIS_FORMAT`
const SM_TILE_IN_BINDING: u32 = 28;
const SM_TILE_OUT_BINDING: u32 = 29;
/// (#761 phase 3) the sun mask's tile size in pixels (sunmask.wgsl `SM_TILE`, the trace's workgroup)
pub const SUN_TILE: u32 = 8;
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

/// One twin of `RtPipes` (`Rt::glare_pipes`) per [shade][hdr][log2 samples], as `Rt::pipes`.
pub(crate) type TwinPipes = [[[OnceCell<RtPipes>; 5]; 2]; 2];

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
    /// (#761) `bind` with the sun mask's prepass image at `SUN_MASK_BINDING` and its filtered visibility at
    /// `SUN_VIS_BINDING`, (#801) the glare pass's image at `GLARE_TEX_BINDING`, for those views (`Rt::mask_bind`); dropped
    /// with the TLAS it binds
    masked: Option<([wgpu::TextureView; 5], wgpu::BindGroup)>,
}

/// REMASTER ray tracing on this device (`Gpu::rt`).
pub(crate) struct Rt {
    group: wgpu::BindGroupLayout,
    /// (#761) the 1x1 stand-ins for the sun mask's prepass image (`SUN_MASK_BINDING`) and its visibility (`SUN_VIS_BINDING`),
    /// (#801) and the glare pass's image (`GLARE_TEX_BINDING`)
    dummy: [wgpu::TextureView; 3],
    /// the RT mesh pipelines' layout: the Remaster layout plus group 3
    pub layout: wgpu::PipelineLayout,
    /// the RT scene module (`shader`), built on first use or by the race-warm worker (render.rs `RtWarmIn`, #788)
    pub shader: OnceCell<wgpu::ShaderModule>,
    /// per [shade][hdr][log2 samples], as `Gpu::remaster` / `remaster_shade`
    pub pipes: [[[OnceCell<RtPipes>; 5]; 2]; 2],
    /// (#773) `RtPipes::tri` with the running drops (shader.wgsl `CAR_RUNNERS`), the same axes (render.rs `Gpu::runner_pipe`),
    /// (#842 phase 4) per [emissive] first: with the emissive pass's read (`EMISSIVE`); the race-warm worker builds [0]
    pub run_pipes: [[[[OnceCell<wgpu::RenderPipeline>; 5]; 2]; 2]; 2],
    /// (#798 phase 2) `RtPipes` with the glass glare (shader.wgsl `GLARE`) or (#842 phase 2) the emissive pass's read
    /// (`EMISSIVE`), per [emissive][glare mode] (#801: 1 traced in the fragment, 2 read from the glare pass; [0][0] unused:
    /// that is `pipes`) and then the same axes (render.rs `Gpu::rt_glare_pipes`)
    pub glare_pipes: [[TwinPipes; 3]; 2],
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
    /// (#761 phase 2) the sun mask's trace and filter passes' group 2 (sunmask.wgsl: `SM_U_BINDING` ..)
    sun_group: wgpu::BindGroupLayout,
    /// (#761 phase 2) their pipeline layout: the Remaster groups 0 and 1, `sun_group`, the traced scene (with the dummies)
    sun_layout: wgpu::PipelineLayout,
    /// (#761 phases 2-3) [trace, tiles, horizontal filter, vertical filter] (`shaders::sun_mask`), built on first use
    sun_pipes: OnceCell<[wgpu::ComputePipeline; 4]>,
    /// (#761 phase 3) a 1x1 `SUN_VIS_FORMAT` storage image for the sun mask passes that write no tiles or no pixels
    sun_store_dummy: wgpu::TextureView,
    /// (#809) a 1x1 `GLARE_TEX_FORMAT` storage image for the glare group that writes no tile flags (`GL_FLAG_BINDING`)
    glare_store_dummy: wgpu::TextureView,
    /// (#801) the glass glare pass's group 2 (glare.wgsl: `GL_U_BINDING` ..)
    glare_group: wgpu::BindGroupLayout,
    /// (#801) its pipeline layout: the Remaster groups 0 and 1, `glare_group`, the traced scene (with the dummies)
    glare_layout: wgpu::PipelineLayout,
    /// (#801) its compute pipelines (`shaders::glare`): the trace (`cs_glare`), (phase 2) the edge refinement
    /// (`cs_glare_refine`); built on first use or by render.rs `warm_race_targets`
    glare_pipe: OnceCell<[wgpu::ComputePipeline; 2]>,
    /// (#842 phase 2) the emissive lights pass's group 2 (emissive.wgsl: glare.wgsl's `GL_U_BINDING` .. `GL_OUT_BINDING`,
    /// `EM_BUF_BINDING`, `EM_U_BINDING`, (phase 3) `EM_VIS_IN_BINDING` .. `EM_SUM_BINDING`)
    emissive_group: wgpu::BindGroupLayout,
    /// (#842 phase 2) its pipeline layout: the Remaster groups 0 and 1, `emissive_group`, the traced scene (with the dummies)
    emissive_layout: wgpu::PipelineLayout,
    /// (#842 phases 2-3) its compute pipelines (`shaders::emissive`: `cs_emissive`, the filter's `cs_emissive_blur_h` and
    /// `cs_emissive_blur_v`), built on first use
    emissive_pipe: OnceCell<[wgpu::ComputePipeline; 3]>,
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
        // an unfiltered float image read with `textureLoad`
        let image = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ray tracing"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: TLAS_BINDING, visibility: traced, ty: wgpu::BindingType::AccelerationStructure { vertex_return: false }, count: None },
                storage(VERTS_BINDING),
                storage(INST_BINDING),
                storage(SPLIT_BINDING),
                image(SUN_MASK_BINDING, traced),
                image(SUN_VIS_BINDING, traced),
                wgpu::BindGroupLayoutEntry {
                    binding: GLARE_TEX_BINDING,
                    visibility: traced,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: GLARE_FULL_BINDING,
                    visibility: traced,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: EMIT_TEX_BINDING,
                    visibility: traced,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let dummy = [(SUN_MASK_FORMAT, "ray tracing sun mask dummy"), (SUN_VIS_FORMAT, "ray tracing sun visibility dummy"), (GLARE_TEX_FORMAT, "ray tracing glare dummy")].map(|(format, label)| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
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
        let store = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: SUN_VIS_FORMAT, view_dimension: wgpu::TextureViewDimension::D2 },
            count: None,
        };
        let store_dummy = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::STORAGE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let sun_store_dummy = store_dummy("sun mask storage dummy", SUN_VIS_FORMAT);
        let glare_store_dummy = store_dummy("glass glare storage dummy", GLARE_TEX_FORMAT);
        let sun_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun mask"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: SM_U_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                image(SM_PRE_BINDING, wgpu::ShaderStages::COMPUTE),
                image(SM_IN_BINDING, wgpu::ShaderStages::COMPUTE),
                store(SM_OUT_BINDING),
                image(SM_TILE_IN_BINDING, wgpu::ShaderStages::COMPUTE),
                store(SM_TILE_OUT_BINDING),
            ],
        });
        let sun_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sun mask layout"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(&sun_group), Some(&group)],
            immediate_size: 0,
        });
        let glare_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass glare"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: GL_U_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                image(GL_PRE_BINDING, wgpu::ShaderStages::COMPUTE),
                wgpu::BindGroupLayoutEntry {
                    binding: GL_OUT_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: GLARE_TEX_FORMAT, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: GL_HALF_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: GL_FLAG_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: GLARE_TEX_FORMAT, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
            ],
        });
        let glare_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass glare layout"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(&glare_group), Some(&group)],
            immediate_size: 0,
        });
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let emissive_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("emissive lights"),
            entries: &[
                uniform(GL_U_BINDING),
                image(GL_PRE_BINDING, wgpu::ShaderStages::COMPUTE),
                wgpu::BindGroupLayoutEntry {
                    binding: GL_OUT_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: GLARE_TEX_FORMAT, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: EM_BUF_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                uniform(EM_U_BINDING),
                image(EM_VIS_IN_BINDING, wgpu::ShaderStages::COMPUTE),
                store(EM_VIS_OUT_BINDING),
                wgpu::BindGroupLayoutEntry {
                    binding: EM_SUM_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let emissive_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("emissive lights layout"),
            bind_group_layouts: &[Some(groups[0]), Some(groups[1]), Some(&emissive_group), Some(&group)],
            immediate_size: 0,
        });
        if see_layouts.is_none() {
            log::info!(target: "render", "ray tracing: {} bind groups, the see-through glass does not trace", device.limits().max_bind_groups);
        }
        Rt { group, dummy, layout, shader: OnceCell::new(), pipes: Default::default(), run_pipes: Default::default(), glare_pipes: Default::default(), see_layouts, see_shader: Default::default(), see_pipes: Default::default(), water_pipes: Default::default(), ao_groups, ao_layouts, ao_pipes: Default::default(), fog_group, fog_layout, fog_pipe: OnceCell::new(), sun_group, sun_layout, sun_pipes: OnceCell::new(), sun_store_dummy, glare_store_dummy, glare_group, glare_layout, glare_pipe: OnceCell::new(), emissive_group, emissive_layout, emissive_pipe: OnceCell::new(), scene: RefCell::new(None), failed: RefCell::new(None) }
    }

    /// (#742) The traced ambient occlusion pass for a depth of `msaa` kind (rtao.wgsl, `format` the SSAO's target), built
    /// on first use. Its groups: 0 and 1 the Remaster mesh pass's, 2 `ao_groups`, 3 the frame's traced scene.
    pub fn ao_pipe(&self, device: &wgpu::Device, msaa: bool, format: wgpu::TextureFormat) -> &wgpu::RenderPipeline {
        self.ao_pipes[msaa as usize].built("traced ambient occlusion pipeline", || {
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
        self.fog_pipe.built("traced fog pipeline", || {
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

    /// (#761 phases 2-3) The sun mask's passes [trace, tiles, horizontal filter, vertical filter] (sunmask.wgsl
    /// `cs_sun_trace`, `cs_sun_tiles`, `cs_sun_blur_h`, `cs_sun_blur_v`), built on first use. Their groups: 0 and 1 the
    /// Remaster mesh pass's, 2 `sun_binds`, 3 the frame's traced scene with the dummies (`frame`'s).
    pub fn sun_pipes(&self, device: &wgpu::Device) -> &[wgpu::ComputePipeline; 4] {
        self.sun_pipes.built("traced sun shadow pipelines", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sun mask"), source: wgpu::ShaderSource::Wgsl(crate::shaders::sun_mask().into()) });
            ["cs_sun_trace", "cs_sun_tiles", "cs_sun_blur_h", "cs_sun_blur_v"].map(|entry| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: Some(&self.sun_layout), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
            })
        })
    }

    /// (#761 phases 2-3) The sun mask passes' group 2 per pass [trace, tiles, horizontal, vertical]: the uniform `u`, the
    /// prepass's image `pre`, the chain `traced` -> `half` -> `vis`, and the tiles: the trace writes `tiles`, the tile pass
    /// widens them into `wide`, which both filter passes read (dummies in the other places).
    pub fn sun_binds(&self, device: &wgpu::Device, u: &wgpu::Buffer, pre: &wgpu::TextureView, [traced, half, vis]: [&wgpu::TextureView; 3], [tiles, wide]: [&wgpu::TextureView; 2]) -> [wgpu::BindGroup; 4] {
        let (none, nowhere) = (&self.dummy[1], &self.sun_store_dummy);
        [(none, traced, none, tiles), (none, nowhere, tiles, wide), (traced, half, wide, nowhere), (half, vis, wide, nowhere)].map(|(src, dst, tile_src, tile_dst)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sun mask"),
                layout: &self.sun_group,
                entries: &[
                    wgpu::BindGroupEntry { binding: SM_U_BINDING, resource: u.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: SM_PRE_BINDING, resource: wgpu::BindingResource::TextureView(pre) },
                    wgpu::BindGroupEntry { binding: SM_IN_BINDING, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: SM_OUT_BINDING, resource: wgpu::BindingResource::TextureView(dst) },
                    wgpu::BindGroupEntry { binding: SM_TILE_IN_BINDING, resource: wgpu::BindingResource::TextureView(tile_src) },
                    wgpu::BindGroupEntry { binding: SM_TILE_OUT_BINDING, resource: wgpu::BindingResource::TextureView(tile_dst) },
                ],
            })
        })
    }

    /// (#801) The glass glare passes (glare.wgsl): [the trace `cs_glare`, (phase 2) the edge refinement `cs_glare_refine`],
    /// built on first use. Their groups: 0 and 1 the Remaster mesh pass's, 2 `glare_bind`'s, 3 the frame's traced scene with
    /// the dummies (`frame`'s).
    pub fn glare_pipe(&self, device: &wgpu::Device) -> &[wgpu::ComputePipeline; 2] {
        self.glare_pipe.built("glass glare pipelines", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("glass glare"), source: wgpu::ShaderSource::Wgsl(crate::shaders::glare().into()) });
            [("glass glare", "cs_glare"), ("glass glare refinement", "cs_glare_refine")]
                .map(|(label, entry)| device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(label), layout: Some(&self.glare_layout), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None }))
        })
    }

    /// (#801) The glass glare pass's group 2: the uniform `u` (glare.wgsl `GlU`), the prepass's image `pre`, the image `out`
    /// it writes (`GLARE_TEX_FORMAT`), (phase 2) the image `half` it reads (the refinement's: the trace's image; the trace's
    /// own group: none, a dummy in its place), (#809) the tile flags `flags` it writes (the image's `GLARE_FLAG_MIP`; none: a
    /// dummy).
    pub fn glare_bind(&self, device: &wgpu::Device, u: &wgpu::Buffer, pre: &wgpu::TextureView, out: &wgpu::TextureView, half: Option<&wgpu::TextureView>, flags: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass glare"),
            layout: &self.glare_group,
            entries: &[
                wgpu::BindGroupEntry { binding: GL_U_BINDING, resource: u.as_entire_binding() },
                wgpu::BindGroupEntry { binding: GL_PRE_BINDING, resource: wgpu::BindingResource::TextureView(pre) },
                wgpu::BindGroupEntry { binding: GL_OUT_BINDING, resource: wgpu::BindingResource::TextureView(out) },
                wgpu::BindGroupEntry { binding: GL_HALF_BINDING, resource: wgpu::BindingResource::TextureView(half.unwrap_or(&self.dummy[2])) },
                wgpu::BindGroupEntry { binding: GL_FLAG_BINDING, resource: wgpu::BindingResource::TextureView(flags.unwrap_or(&self.glare_store_dummy)) },
            ],
        })
    }

    /// (#842 phases 2-3) The emissive lights passes (emissive.wgsl): [the sum and the shadow ray `cs_emissive`, the filter
    /// across `cs_emissive_blur_h`, the filter down and the product `cs_emissive_blur_v`], built on first use. Their groups:
    /// 0 and 1 the Remaster mesh pass's, 2 `emissive_binds`', 3 the frame's traced scene with the dummies (`frame`'s).
    pub fn emissive_pipe(&self, device: &wgpu::Device) -> &[wgpu::ComputePipeline; 3] {
        self.emissive_pipe.built("emissive lights pipelines", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("emissive lights"), source: wgpu::ShaderSource::Wgsl(crate::shaders::emissive().into()) });
            ["cs_emissive", "cs_emissive_blur_h", "cs_emissive_blur_v"].map(|entry| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: Some(&self.emissive_layout), module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
            })
        })
    }

    /// (#842 phases 2-3) The emissive passes' group 2 per pass [sum and ray, filter across, filter down]: the `GlU`-shaped
    /// uniform `u` (glare.wgsl's, for `gl_dir`), the prepass's image `pre`, the packed emitters `emit`, its own uniform
    /// `eu`; the first writes the unshadowed sum `sum` and the ray's ratio `vis[0]`, the second filters that into `vis[1]`,
    /// the third filters that and writes the sum times the ratio into `out` (dummies in the other places).
    #[allow(clippy::too_many_arguments)]
    pub fn emissive_binds(&self, device: &wgpu::Device, u: &wgpu::Buffer, pre: &wgpu::TextureView, sum: &wgpu::TextureView, vis: [&wgpu::TextureView; 2], out: &wgpu::TextureView, emit: &wgpu::Buffer, eu: &wgpu::Buffer) -> [wgpu::BindGroup; 3] {
        let (none, nowhere, no_sum, no_out) = (&self.dummy[1], &self.sun_store_dummy, &self.dummy[2], &self.glare_store_dummy);
        [(sum, none, vis[0], no_sum), (no_out, vis[0], vis[1], no_sum), (out, vis[1], nowhere, sum)].map(|(dst, vis_src, vis_dst, sum_src)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("emissive lights"),
                layout: &self.emissive_group,
                entries: &[
                    wgpu::BindGroupEntry { binding: GL_U_BINDING, resource: u.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: GL_PRE_BINDING, resource: wgpu::BindingResource::TextureView(pre) },
                    wgpu::BindGroupEntry { binding: GL_OUT_BINDING, resource: wgpu::BindingResource::TextureView(dst) },
                    wgpu::BindGroupEntry { binding: EM_BUF_BINDING, resource: emit.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: EM_U_BINDING, resource: eu.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: EM_VIS_IN_BINDING, resource: wgpu::BindingResource::TextureView(vis_src) },
                    wgpu::BindGroupEntry { binding: EM_VIS_OUT_BINDING, resource: wgpu::BindingResource::TextureView(vis_dst) },
                    wgpu::BindGroupEntry { binding: EM_SUM_BINDING, resource: wgpu::BindingResource::TextureView(sum_src) },
                ],
            })
        })
    }

    /// The RT flavour of the scene shader (`shaders::scene_rt`: ray queries on, rt.wgsl in the stub's place).
    pub fn shader(&self, device: &wgpu::Device) -> &wgpu::ShaderModule {
        self.shader.built("traced scene shader", || device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shader with ray tracing"), source: wgpu::ShaderSource::Wgsl(crate::shaders::scene_rt().into()) }))
    }

    /// The shaders were rebuilt (`Gpu::rebuild_shaders`): the module and its pipelines are built again on first use.
    pub fn reset_shaders(&mut self) {
        self.shader = OnceCell::new();
        self.pipes = Default::default();
        self.run_pipes = Default::default();
        self.glare_pipes = Default::default();
        self.see_shader = Default::default();
        self.see_pipes = Default::default();
        self.water_pipes = Default::default();
        self.ao_pipes = Default::default();
        self.fog_pipe = OnceCell::new();
        self.sun_pipes = OnceCell::new();
        self.glare_pipe = OnceCell::new();
        self.emissive_pipe = OnceCell::new();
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
            match RtScene::build(device, queue, enc, &self.group, &self.dummy, src, insts.len()) {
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
        s.instances(device, queue, enc, &self.group, &self.dummy, insts).then(|| s.bind.clone())
    }

    /// (#761) The frame's group 3 (`frame`'s, built before it) with the sun mask's prepass image and its filtered
    /// visibility (`sun`: at `SUN_MASK_BINDING` / `SUN_VIS_BINDING`) and (#801) the glare pass's image (`glare`, at
    /// `GLARE_TEX_BINDING`; phase 2: with the edge refinement's full-size image at `GLARE_FULL_BINDING`) in the place of the
    /// dummies where given, (#842) and the emissive pass's image (`emissive`, at `EMIT_TEX_BINDING`): the main pass's in a
    /// frame with the prepass. Made once per set of images and TLAS; None without a scene.
    pub fn mask_bind(&self, device: &wgpu::Device, sun: Option<(&wgpu::TextureView, &wgpu::TextureView)>, glare: Option<(&wgpu::TextureView, Option<&wgpu::TextureView>)>, emissive: Option<&wgpu::TextureView>) -> Option<wgpu::BindGroup> {
        let views = [sun.map_or(&self.dummy[0], |s| s.0), sun.map_or(&self.dummy[1], |s| s.1), glare.map_or(&self.dummy[2], |g| g.0), glare.and_then(|g| g.1).unwrap_or(&self.dummy[2]), emissive.unwrap_or(&self.dummy[2])];
        let mut slot = self.scene.borrow_mut();
        let s = slot.as_mut()?;
        if let Some((_, b)) = s.masked.as_ref().filter(|(k, _)| k.iter().zip(views).all(|(a, b)| a == b)) {
            return Some(b.clone());
        }
        let b = bind_group(device, &self.group, &s.tlas, &s.pool, &s.inst, &s.split, views);
        s.masked = Some((views.map(|v| v.clone()), b.clone()));
        Some(b)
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

    fn build(device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, group: &wgpu::BindGroupLayout, dummy: &[wgpu::TextureView; 3], src: &Sources, insts: usize) -> Result<RtScene, String> {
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
        let (tlas, inst, bind) = instance_set(device, group, dummy, &pool, &split, cap);
        log::info!(target: "render", "ray tracing: scene built, {} meshes, {} triangles, pool {} MiB + {} MiB light split, {:.1} ms", gpu.len() + props.iter().flatten().count(), total / 3, bytes >> 20, split_bytes >> 20, t0.elapsed().as_secs_f64() * 1000.0);
        Ok(RtScene { key: key_of(src), prop_key: src.props.iter().map(Vec::len).collect(), pool, split, gpu, props, tlas, inst, bind, masked: None })
    }

    /// The frame's instances into the TLAS and the instance table; false when none of them has a mesh here.
    fn instances(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, group: &wgpu::BindGroupLayout, dummy: &[wgpu::TextureView; 3], insts: &[Inst]) -> bool {
        if insts.len() > self.tlas.get().len() {
            (self.tlas, self.inst, self.bind) = instance_set(device, group, dummy, &self.pool, &self.split, insts.len().next_power_of_two());
            self.masked = None;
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

/// A TLAS of `cap` instances with its table and the group 3 bind group over them and the pools (the sun mask's dummies at
/// `SUN_MASK_BINDING` and `SUN_VIS_BINDING`).
fn instance_set(device: &wgpu::Device, group: &wgpu::BindGroupLayout, dummy: &[wgpu::TextureView; 3], pool: &wgpu::Buffer, split: &wgpu::Buffer, cap: usize) -> (wgpu::Tlas, wgpu::Buffer, wgpu::BindGroup) {
    let tlas = device.create_tlas(&wgpu::CreateTlasDescriptor { label: Some("ray tracing scene"), max_instances: cap as u32, flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE, update_mode: wgpu::AccelerationStructureUpdateMode::Build });
    let inst = device.create_buffer(&wgpu::BufferDescriptor { label: Some("ray tracing instances"), size: cap as u64 * 16, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let bind = bind_group(device, group, &tlas, pool, &inst, split, [&dummy[0], &dummy[1], &dummy[2], &dummy[2], &dummy[2]]);
    (tlas, inst, bind)
}

/// Group 3 over a TLAS, the pools, the instance table, the sun mask's prepass image and visibility at
/// `SUN_MASK_BINDING` / `SUN_VIS_BINDING`, the glare pass's images at `GLARE_TEX_BINDING` / `GLARE_FULL_BINDING` and (#842)
/// the emissive pass's at `EMIT_TEX_BINDING`.
fn bind_group(device: &wgpu::Device, group: &wgpu::BindGroupLayout, tlas: &wgpu::Tlas, pool: &wgpu::Buffer, inst: &wgpu::Buffer, split: &wgpu::Buffer, [mask, vis, glare, full, emissive]: [&wgpu::TextureView; 5]) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ray tracing"),
        layout: group,
        entries: &[
            wgpu::BindGroupEntry { binding: TLAS_BINDING, resource: wgpu::BindingResource::AccelerationStructure(tlas) },
            wgpu::BindGroupEntry { binding: VERTS_BINDING, resource: pool.as_entire_binding() },
            wgpu::BindGroupEntry { binding: INST_BINDING, resource: inst.as_entire_binding() },
            wgpu::BindGroupEntry { binding: SPLIT_BINDING, resource: split.as_entire_binding() },
            wgpu::BindGroupEntry { binding: SUN_MASK_BINDING, resource: wgpu::BindingResource::TextureView(mask) },
            wgpu::BindGroupEntry { binding: SUN_VIS_BINDING, resource: wgpu::BindingResource::TextureView(vis) },
            wgpu::BindGroupEntry { binding: GLARE_TEX_BINDING, resource: wgpu::BindingResource::TextureView(glare) },
            wgpu::BindGroupEntry { binding: GLARE_FULL_BINDING, resource: wgpu::BindingResource::TextureView(full) },
            wgpu::BindGroupEntry { binding: EMIT_TEX_BINDING, resource: wgpu::BindingResource::TextureView(emissive) },
        ],
    })
}
