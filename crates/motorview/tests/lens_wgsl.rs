//! lens.wgsl (REMASTER camera droplets, #201 phase 6c) validates.
use wgpu::naga;

#[test]
fn lens_wgsl_validates() {
    let src = include_str!("../src/lens.wgsl");
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("lens.wgsl: {}", e.emit_to_string(src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("lens.wgsl: {e:?}"));
}
