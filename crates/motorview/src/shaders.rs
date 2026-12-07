//! The WGSL sources (#398): every shader file of motorview, compiled into the program, with the Constants page's
//! overrides of their `const`s put in (`motor_tune::wgsl::patch`). render.rs and volfog.rs build their shader modules
//! from here, so a rebuild (`Gpu::rebuild_shaders`) picks up changed values. Without overrides a source is the file
//! byte for byte.

use std::borrow::Cow;

/// Every shader file, by name.
const FILES: [(&str, &str); 42] = [
    ("aa.wgsl", include_str!("aa.wgsl")),
    ("atmosphere.wgsl", include_str!("atmosphere.wgsl")),
    ("beam.wgsl", include_str!("beam.wgsl")),
    ("bloom.wgsl", include_str!("bloom.wgsl")),
    ("blur.wgsl", include_str!("blur.wgsl")),
    ("cumulus.wgsl", include_str!("cumulus.wgsl")),
    ("dof.wgsl", include_str!("dof.wgsl")),
    ("emblem_holo.wgsl", include_str!("emblem_holo.wgsl")),
    ("flarevis.wgsl", include_str!("flarevis.wgsl")),
    ("glass_ssr.wgsl", include_str!("glass_ssr.wgsl")),
    ("glare.wgsl", include_str!("glare.wgsl")),
    ("emissive.wgsl", include_str!("emissive.wgsl")),
    ("glow.wgsl", include_str!("glow.wgsl")),
    ("grass.wgsl", include_str!("grass.wgsl")),
    ("holofrost.wgsl", include_str!("holofrost.wgsl")),
    ("lens.wgsl", include_str!("lens.wgsl")),
    ("ocean_fft.wgsl", include_str!("ocean_fft.wgsl")),
    ("paint.wgsl", include_str!("paint.wgsl")),
    ("post.wgsl", include_str!("post.wgsl")),
    ("rain.wgsl", include_str!("rain.wgsl")),
    ("rainveil.wgsl", include_str!("rainveil.wgsl")),
    ("rt.wgsl", include_str!("rt.wgsl")),
    ("rt_stub.wgsl", include_str!("rt_stub.wgsl")),
    ("rtao.wgsl", include_str!("rtao.wgsl")),
    ("scenefrost.wgsl", include_str!("scenefrost.wgsl")),
    ("shader.wgsl", include_str!("shader.wgsl")),
    ("smaa.wgsl", include_str!("smaa.wgsl")),
    ("soft.wgsl", include_str!("soft.wgsl")),
    ("spray.wgsl", include_str!("spray.wgsl")),
    ("ssao.wgsl", include_str!("ssao.wgsl")),
    ("studioaa.wgsl", include_str!("studioaa.wgsl")),
    ("sunbeam.wgsl", include_str!("sunbeam.wgsl")),
    ("sunmask.wgsl", include_str!("sunmask.wgsl")),
    ("taa.wgsl", include_str!("taa.wgsl")),
    ("trail.wgsl", include_str!("trail.wgsl")),
    ("ui.wgsl", include_str!("ui.wgsl")),
    ("underwater.wgsl", include_str!("underwater.wgsl")),
    ("vblur.wgsl", include_str!("vblur.wgsl")),
    ("volfog.wgsl", include_str!("volfog.wgsl")),
    ("volfog_rt.wgsl", include_str!("volfog_rt.wgsl")),
    ("water.wgsl", include_str!("water.wgsl")),
    ("wet.wgsl", include_str!("wet.wgsl")),
];

/// The source of the shader file `name` (`"post.wgsl"`), overrides applied.
pub fn src(name: &str) -> Cow<'static, str> {
    let (_, text) = FILES.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("no shader file {name}"));
    motor_tune::wgsl::patch(name, text)
}

/// The scene shader: shader.wgsl plus the REMASTER paint finish model (paint.wgsl, re-notes/21), which `fs_remaster`
/// calls, and the REMASTER hologram podium emblem (emblem_holo.wgsl, #719). Every module built from shader.wgsl (grass,
/// water, holofrost) starts from this, so the `fin_*` names resolve. It ends with the ray tracing stand-in
/// (rt_stub.wgsl, #625): the `rt_*` names resolve and trace nothing.
pub fn scene() -> String {
    format!("{}\n{}\n{}\n{}", src("shader.wgsl"), src("paint.wgsl"), src("emblem_holo.wgsl"), src("rt_stub.wgsl"))
}

/// REMASTER ray tracing (#625): `scene` for the pipelines that trace, with ray queries on and rt.wgsl in the stub's
/// place. It only compiles on a device with `Features::EXPERIMENTAL_RAY_QUERY` (the `enable` is refused otherwise).
pub fn scene_rt() -> String {
    scene_rt_at(3)
}

/// `scene_rt` with rt.wgsl's bindings in bind group `group`: 3 for the mesh pass, 4 for the see-through glass (#739,
/// built on the water module, whose group 3 is the water group).
pub fn scene_rt_at(group: u32) -> String {
    let rt = src("rt.wgsl");
    let rt = if group == 3 { rt } else { Cow::Owned(rt.replace("@group(3)", &format!("@group({group})"))) };
    format!("enable wgpu_ray_query;\n{}\n{}\n{}\n{}", src("shader.wgsl"), src("paint.wgsl"), src("emblem_holo.wgsl"), rt)
}

/// REMASTER ray-traced ambient occlusion (#742): `scene_rt` with rtao.wgsl's pass after it, its depth a multisampled
/// texture when `msaa` (`fs_rtao` reads sample 0, as the SSAO does).
pub fn rtao(msaa: bool) -> String {
    let ty = if msaa { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
    format!("{}\n{}", scene_rt(), src("rtao.wgsl").replace("AO_DEPTH_TEX", ty))
}

/// REMASTER traced fog lights (#743): `scene_rt` with volfog_rt.wgsl's compute pass after it (the street lamps' and the
/// headlights' in-scatter of the volumetric fog, shadowed by `rt_blocked`).
pub fn fog_rt() -> String {
    format!("{}\n{}", scene_rt(), src("volfog_rt.wgsl"))
}

/// REMASTER sun mask (#761 phase 2): `scene_rt` with sunmask.wgsl's compute passes after it (the sun's shadow traced per
/// pixel of the prepass's image over a fixed pattern of the sun's disk, then filtered).
pub fn sun_mask() -> String {
    format!("{}\n{}", scene_rt(), src("sunmask.wgsl"))
}

/// REMASTER glass glare pass (#801): `scene_rt` with glare.wgsl's compute pass after it (the glass glare and the headlight
/// bounce traced from the sun mask's prepass at a fraction of the render size, read by the main pass).
pub fn glare() -> String {
    format!("{}\n{}", scene_rt(), src("glare.wgsl"))
}

/// REMASTER RT emissive lights (#842 phase 2): `glare` with emissive.wgsl's compute pass after it (the signs' and lit
/// windows' light summed at the prepass's texels at half the render size, read by the main pass). It takes glare.wgsl's
/// uniform, prepass and output bindings and helpers; `cs_glare`'s other bindings are not used by `cs_emissive`.
pub fn emissive() -> String {
    format!("{}\n{}", glare(), src("emissive.wgsl"))
}

#[cfg(test)]
mod tests {
    /// Every .wgsl beside this file is in `FILES` (a new shader file must be added there to be built from it).
    #[test]
    fn lists_every_shader_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for e in std::fs::read_dir(&dir).expect("src").flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".wgsl") {
                assert!(super::FILES.iter().any(|f| f.0 == n), "{n} is not in shaders::FILES");
            }
        }
    }
}
