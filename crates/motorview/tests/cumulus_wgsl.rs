//! cumulus.wgsl (REMASTER Dynamic sky clouds, #439 phase 2) validates: its entry points are only built on first use
//! of the Dynamic sky, so a broken shader would otherwise show up in the game alone.
use wgpu::naga;

#[test]
fn cumulus_wgsl_validates() {
    let src = include_str!("../src/cumulus.wgsl");
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("cumulus.wgsl: {}", e.emit_to_string(src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("cumulus.wgsl: {e:?}"));
    for entry in ["cs_weather", "cs_march", "cs_compose", "cs_shadow"] {
        assert!(module.entry_points.iter().any(|e| e.name == entry), "no entry point {entry}");
    }
}
