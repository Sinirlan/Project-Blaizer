//! The ray tracing shader pair (REMASTER #625, re-notes/09-remaster.md 9.53). rt.wgsl is compiled on a device with ray
//! queries alone and only once something traces, so a broken one would show up on an RT GPU in the game; and the callers
//! in shader.wgsl must compile against rt.wgsl and against its stand-in rt_stub.wgsl alike.
use wgpu::naga;

fn validate(label: &str, src: &str) -> naga::Module {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{label}: {e:?}"));
    module
}

/// The block both files carry word for word (constants and structs the callers use).
fn shared(src: &str) -> &str {
    let from = src.find("// --- shared").expect("shared block start");
    let to = src.find("// --- end shared").expect("shared block end");
    &src[from..to]
}

/// The `rt_*` function signatures of a file, one per line as written.
fn signatures(src: &str) -> Vec<&str> {
    src.lines().filter(|l| l.starts_with("fn rt_")).collect()
}

#[test]
fn scene_validates_with_the_stub_and_with_ray_queries() {
    let stub = validate("scene (rt_stub.wgsl)", &motorview::shaders::scene());
    let rt = validate("scene_rt (rt.wgsl)", &motorview::shaders::scene_rt());
    for m in [&stub, &rt] {
        for entry in ["vs_remaster", "vs_remaster_world", "fs_remaster", "fs_remaster_shade", "fs_glass_depth", "fs_sun_pre"] {
            assert!(m.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
        }
    }
    // only the traced flavour holds an acceleration structure
    let has_tlas = |m: &naga::Module| m.global_variables.iter().any(|(_, g)| matches!(m.types[g.ty].inner, naga::TypeInner::AccelerationStructure { .. }));
    assert!(has_tlas(&rt) && !has_tlas(&stub));
}

/// (#742) the traced ambient occlusion pass, on both depth kinds
#[test]
fn rtao_validates() {
    for msaa in [false, true] {
        let m = validate("rtao", &motorview::shaders::rtao(msaa));
        for entry in ["vs_rtao", "fs_rtao"] {
            assert!(m.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
        }
    }
}

/// (#743) the traced fog lights' compute pass
#[test]
fn fog_rt_validates() {
    let m = validate("fog_rt", &motorview::shaders::fog_rt());
    assert!(m.entry_points.iter().any(|e| e.name == "cs_fog_lights"), "no entry point cs_fog_lights");
}

/// (#761 phase 2) the sun mask's trace and filter passes
#[test]
fn sun_mask_validates() {
    let m = validate("sun_mask", &motorview::shaders::sun_mask());
    for entry in ["cs_sun_trace", "cs_sun_blur_h", "cs_sun_blur_v"] {
        assert!(m.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
    }
}

/// (#801) the glass glare passes, and (#842 phases 2-3) the emissive lights passes built on their module
#[test]
fn glare_and_emissive_validate() {
    let m = validate("glare", &motorview::shaders::glare());
    for entry in ["cs_glare", "cs_glare_refine"] {
        assert!(m.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
    }
    let m = validate("emissive", &motorview::shaders::emissive());
    for entry in ["cs_emissive", "cs_emissive_blur_h", "cs_emissive_blur_v"] {
        assert!(m.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
    }
}

#[test]
fn stub_and_rt_agree() {
    let (rt, stub) = (include_str!("../src/rt.wgsl"), include_str!("../src/rt_stub.wgsl"));
    assert_eq!(shared(rt), shared(stub), "the shared block of rt.wgsl and rt_stub.wgsl differs");
    let (in_rt, in_stub) = (signatures(rt), signatures(stub));
    assert!(!in_stub.is_empty());
    for s in &in_stub {
        assert!(in_rt.contains(s), "rt.wgsl has no `{s}` (rt_stub.wgsl has)");
    }
}
