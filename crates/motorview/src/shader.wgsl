// Colour model recovered from motor.exe (re-notes/05-formats.md "Rendering colour model").
// Everything is in gamma space, like the original's D3D5 pipeline (MODULATE, vertex fog).
struct Globals {
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    model: mat4x4<f32>,
    // env-probe faces: inverse view-projection (sky directions)
    sky_inv: mat4x4<f32>,
    cam_pos: vec4<f32>,
    // x: fog start, y: fog end, z: brightness, w: fog enabled
    params: vec4<f32>,
    fog: vec4<f32>,
    // rgb: ObjectAmbient, w: 1 = lit object (cars), 0 = pre-lit world
    ambient: vec4<f32>,
    // rgb: sun colour * intensity, w: SpecularFactor
    sun: vec4<f32>,
    // xyz: towards the sun
    sun_dir: vec4<f32>,
    sky_top: vec4<f32>,
    sky_bottom: vec4<f32>,
    // x: image top (0 = screen top), y: image height, z: u at screen centre, w: u per screen width
    sky_geom: vec4<f32>,
    // x: car shading (0 none, 1 Reflection, 2 Enhanced), y: env-map layer, z: dynamic lights,
    // w: REMASTER flags (1 per-pixel light, 2 per-pixel fog, 4 clear coat, 8 linear output)
    env: vec4<f32>,
    // x: car light spots in use
    spot_n: vec4<f32>,
    // dynamic lights: (position, range), (rgb, 0)
    lights: array<vec4<f32>, 64>,
    // REMASTER car lights: (position, range), (rgb, kind: 0 headlight, 1 tail light),
    // (beam axis, 0), (car up, 0)
    spots: array<vec4<f32>, 128>,
    // MYW point lights (05-formats section 8) of the lit object being drawn:
    // (position, range), (rgb, LightIntensity * intensity) per light
    myw: array<vec4<f32>, 32>,
    // x: lights in use, y: 1 = the light origin is the model's translation (cars, wheels), 0 =
    // the vertex (scene objects, already in world space), 2 = CLASSIC scene objects with their own
    // light records (`prop_myw`, `prop_of`)
    myw_n: vec4<f32>,
    // REMASTER street lamps: (position, range), (rgb, 0)
    lamps: array<vec4<f32>, 64>,
    // x: lamps in use, y/z: cosine of the cone's inner and outer half angle
    lamp_n: vec4<f32>,
    // REMASTER (#687): each lamp's cone, (axis x, axis z, cos inner, cos outer); `lamp_axis` rebuilds the downward axis
    lamp_aim: array<vec4<f32>, 32>,
    // REMASTER water: 7 vec4 per body (procgen/water.rs `Params::packed`; the code is water.wgsl)
    water: array<vec4<f32>, 28>,
    // x: animation time (s), y: 1 = the water pass has the scene copy and depth (group 3),
    // z: near plane, w: far plane
    water_t: vec4<f32>,
    // REMASTER fog (render.rs FogTune, 17-fog-rework.md): x density per metre at the ground, y ground
    // height, z 1 / height scale, w sun glow strength
    fog2: vec4<f32>,
    // x: sun glow anisotropy (HG g); y/z: the sky dome's turn, exposure; w: the fog volume's far distance in a volumetric view (0 otherwise)
    fog3: vec4<f32>,
    // rgb: the fog colour in linear light, w: sky haze (how far up the sky the fog climbs)
    fog4: vec4<f32>,
    // x: start, y: full (m), z: opacity, w: curve of the distance ramp
    fog5: vec4<f32>,
    // REMASTER grass: 5 vec4 per body (procgen/grass.rs `Params::packed`; the code is grass.wgsl)
    grass: array<vec4<f32>, 20>,
    // REMASTER grass: the cars pressing the blades, 3 vec4 per car: (position, hull half
    // length), (forward xz, hull half width, 0), (velocity xz, 0, 0); grass_n.x of them in use
    grass_cars: array<vec4<f32>, 24>,
    // x: cars pressing; y: the edge map's metres at 1 (0: no map, the vertex fade is used);
    // z: 1 = the Ultra blades are drawn (the shells hand over to them near the camera);
    // w: pixels per metre at 1 m depth (the blades' pixel floor)
    grass_n: vec4<f32>,
    // REMASTER grass: the edge map's transform, uv = (p.xz - xy) * zw
    grass_map: vec4<f32>,
    // REMASTER sky ambient: the HDRI's irradiance as 9 L2 terms (rgb, linear; render.rs `sky_sh`,
    // sky.rs `irradiance_sh`); [0].w = 1 when it replaces `ambient` on lit objects
    sky_sh: array<vec4<f32>, 9>,
    // REMASTER local light (#83): x 1 = the probe volume is bound, y bounce gain, z sky
    // occlusion strength
    local: vec4<f32>,
    // xyz: the brick coordinates of the volume's low corner
    local_box: vec4<f32>,
    // REMASTER hologram clip (`HoloClip::rects`, the glass cards): centre xy, half extents zw
    holo_rects: array<vec4<f32>, 16>,
    // x: those rectangles' corner radius, y: how many are in use
    holo_n: vec4<f32>,
    // REMASTER live paint (`LivePaint`, car bodies only): 0..2 = stock colour k as emitted, w 1 = on;
    // 3..5 = its new colour, w = brightness gain
    paint: array<vec4<f32>, 6>,
    // rgb: the user's Brightness per channel, times the lightning gain in lemmy / ace "Hell mode" (#316)
    gain: vec4<f32>,
    // Hell mode's cloud-ceiling sky (`0x443570`): 2 vec4 per vertex, 4 for the textured quad, 4 for the plain one below:
    // (ndc x, ndc y, w = 1 / rhw, 1 textured), (u, v, 0 top colour .. 1 bottom colour, 0)
    hell: array<vec4<f32>, 16>,
    // CHEAT tribute to tron, REMASTER Neon grid (#320): x = half the edge width in render pixels
    tron: vec4<f32>,
    // the flashlight (motorview): xyz the beam axis, w the cosine of the outer half angle
    flash: vec4<f32>,
    // rgb the light colour, w the range in metres (0 = off)
    flash_col: vec4<f32>,
    // CLASSIC: rgb the track's ObjectBrightness (lit textured faces: `D3D_TEX_FACE`, `D3D_PROP_TEX_FACE`)
    obj_bright: vec4<f32>,
    // REMASTER clouds (#470, procgen/fill.rs `Cloud::packed`): 4 vec4 per cloud, (centre, density per metre) and the
    // three rows of the view offset -> unit sphere matrix; cloud_n.x of them in use
    clouds: array<vec4<f32>, 64>,
    cloud_n: vec4<f32>,
    // CLASSIC wheel spin blur (0x40ca90, render.rs `wheel_tex`): x the alloy's layer, drawn as layer y (x < 0: none)
    wheel_tex: vec4<f32>,
    // REMASTER the ghost's hologram colour (render.rs `Frame::ghost_tint`, #578): rgb, w = its gain (#718); w = 0 = `HOLO` at full gain
    holo_tint: vec4<f32>,
    // CLASSIC Glenz (#549, render.rs `Globals::glenz`): x the Reflection map's layer, y the Phong map's, z the
    // odometer, w 1 = on; glenz_eye.xyz the camera in the car's own MYO frame
    glenz: vec4<f32>,
    glenz_eye: vec4<f32>,
    // REMASTER Dynamic sky (#439, render.rs `Globals::sky_sun`): rgb the sun disc's radiance, w cos of its radius
    sky_sun: vec4<f32>,
    // REMASTER Dynamic sky clouds (#439 phase 2, cumulus.rs `Cumulus::dome_rows`): [0] xyz the older layer's lookup
    // offset (m), w the newer layer's weight; [1] xyz the newer layer's offset, w the reference cloud height above
    // the camera (m); [2] x, y the two layers' indices, z the map's scale (0.5 / its edge radius), w 1 = clouds on
    sky_cu: array<vec4<f32>, 3>,
    // REMASTER Dynamic sky light (#439 phase 3, cumulus.rs `Cumulus::shade_rows`): [0] xy the cloud shadow map's
    // corner (x, z; m), z 1 / its span (0 = off), w the height its ground points stand at; [1] xy the lookup's slope
    // along the sun per metre of height, z the clouds' strength on lit objects, w on the world
    sky_shade: array<vec4<f32>, 2>,
    // REMASTER Dynamic sky moon (#630, render.rs `Globals::sky_moon`, `moon_disc`)
    sky_moon: array<vec4<f32>, 4>,
    // REMASTER Dynamic sky stars (#630 phase 3, render.rs `Globals::sky_star`, `star_field`)
    sky_star: array<vec4<f32>, 5>,
    // REMASTER rain (#201 phase 2, render.rs `Globals::weather`, wet.wgsl): x wet, y 0, z intensity, w the rain on the
    // water map (mm/h, #744 phase 2); 0 when dry
    weather: vec4<f32>,
    // REMASTER rain drops (#201 phase 3, #774, render.rs `Globals::rain`, rain.wgsl): [0] xyz the drops' fall (m/s), w the
    // exposure (s); [1] xyz the camera's velocity (m/s), w the drops in the near box; [2] the distant rain (rainveil.wgsl):
    // x its strength (0 = no shells), y the gusts' depth, z the wet air's wash (1/m), w the ground mist's density (1/m);
    // [3] x the ground's height under the camera, y 1 / the mist's height scale (#774 phase 3)
    rain: array<vec4<f32>, 4>,
    // REMASTER rain (#201 phase 4, render.rs `Globals::film`, wet.wgsl `wet_film`): the tyre-film window: origin xz,
    // 1 / span xz (0 = none)
    film: vec4<f32>,
    // REMASTER rain (#744 phase 2, render.rs `Globals::road_water`, wet.wgsl `wet_pool`): the water map's window: its corner
    // (game x, z), 1 / the cell size, its side in cells (0 = none)
    road_water: vec4<f32>,
    // REMASTER rain (#201 phase 5, render.rs `Globals::car_fx`, `car_weather`): x wet, y mud, z the part (1 body,
    // 2 wheel, 0 none; set on every car part in Remaster, dry and clean too, #758), w the wheel radius (0 when dry and clean)
    car_fx: vec4<f32>,
    // REMASTER rain (#201 phase 5, `Globals::car_frame`): half track, front axle z, rear axle z, hub height (car-local)
    car_frame: vec4<f32>,
    // REMASTER rain (#201 phase 4g, render.rs `Globals::wet_look`, wet.wgsl): the film's roughness, a puddle's, the film's mirror
    // strength, Fresnel at normal incidence
    wet_look: vec4<f32>,
    // REMASTER rain (#201 phase 5b, #770, render.rs `Globals::car_bead`, `car_weather`): the car part's water beads: x the cell's
    // size (m), y the share of cells holding a bead, z how much of the rain reaches the car (0..1), w 0
    car_bead: vec4<f32>,
    // REMASTER light split (#444 phase 2, render.rs `Globals::split`): the gains of the baked world light's shares, x the
    // ambient (rest), y the directional light, z the lamps; all 1 = the bake (times the weather's in a storm)
    split: vec4<f32>,
    // REMASTER storm light (#444 phase 3 stage B, render.rs `Globals::storm`, `storm_on`): x 1 = on, y the car shadow's
    // strength left on the world, z the clouds' strength on the sun share; all 0 = off. w (#639, `rain_shadow_take`): the
    // share of the sun shadows the rain takes under the HDRI and Classic skies (`rain_keep`), set whether or not x is on
    storm: vec4<f32>,
    // REMASTER local lights (#444 phase 4, render.rs `Globals::wlight`, `wl_on`): x 1 = the dynamic lights on a world surface
    // with shares are summed in linear light (`world_lit`), y the surface colour's strength, z the lamp share a car's lamp
    // shadow takes, w the car lights' gain in linear light (`WORLD_LIGHT_GAIN`, `dynamic_light_lin`); x 0 = every old
    // expression
    wlight: vec4<f32>,
    // rgb: the world's white balance for `world_tint` (render.rs `tint_balance`)
    wbal: vec4<f32>,
    // REMASTER street-lamp pools (#444 phase 4 stage C, render.rs `world_pools`, `pool_share`): (position, reach), (colour,
    // intensity) per light; `pool_n` x lights in use (0 = the baked pools), y / z the hand-over's start and end distance from
    // `pool_c.xyz`, w the formula (lightsplit.rs `PL_NAMES` 0..3)
    pools: array<vec4<f32>, 64>,
    pool_n: vec4<f32>,
    pool_c: vec4<f32>,
    // REMASTER night versions (#444 phase 5, render.rs `Globals::night`, `night_on`): rgb the tint of the world's light that is
    // not lamp light, w how much darker than its own night the track is drawn; all 0 = off
    night: vec4<f32>,
    // REMASTER night sky (#444 phase 5 stage B, render.rs `night_sky`, `night_floor`): rgb the floor added to the Dynamic sky
    // at the zenith (exposed linear radiance), w its multiple at the horizon; all 0 = off
    night_sky: vec4<f32>,
    // REMASTER time of day (#444 phase 7): rgb the colour of a placed sun's light on the world's directional share (per channel
    // over `split.y`; render.rs `day_light`, `split_sun_gain`), 0 = off; w how much of the overhead car shadow is still
    // missing at nightfall (render.rs `overhead_fade`, 0 = all of it)
    day: vec4<f32>,
    // REMASTER time of day, night tracks by day (#444 phase 7 stage D, render.rs `day_world`, `day_world_on`): rgb the time's
    // sun on the scenery (linear at N.L 1 on a surface colour of 1, times the lift), w the lift (0 = off)
    day_sun: vec4<f32>,
    // x the day sky's light on the scenery (times `sky_ambient`, linear, times the lift), y what a window painted lit keeps at
    // full day, zw 0
    day_sky: vec4<f32>,
    // REMASTER glass curtain walls (#626, procgen/glass.rs `Style::packed`): 3 vec4 per style, (grid across, grid down,
    // frame, bow), (tint rgb, reflect), (reach, 0, 0, 0)
    glass: array<vec4<f32>, 48>,
    // x 1 = glass on, y the pane atlas's colour layer in `tex` (its normal + roughness the next), z 1 = this view draws the
    // see-through panes in a pass of their own (#694 phase 2, `glass_hole`), w 1 = that pass adds the screen-space reflections
    glass_n: vec4<f32>,
    // REMASTER glass reach (#626 follow-up, `glass_env`): xyz the env cube's probe centre, w 1 = the cube was drawn there
    glass_probe: vec4<f32>,
    // REMASTER cover boxes (#649, procgen/fill.rs `Cover::packed`): 5 vec4 per box, nearest first: (base centre, 0),
    // the 3 rows of view offset -> box axes with (half width, height, half depth) in w, (rain share, shade gate, 0, 0), -1 = auto
    covers: array<vec4<f32>, 80>,
    // x: boxes in use, y: the edge fade (m)
    cover_n: vec4<f32>,
    // REMASTER glass glare (#798 phase 2, procgen/glass.rs `Mirror::packed`, render.rs `pack_mirrors`): 4 vec4 per mirror,
    // (centre, style), (unit normal, 0), (u axis, half extent), (v axis, half extent); mirror_n.x of them in use
    mirrors: array<vec4<f32>, 64>,
    // y (#798 phase 3): the headlight bounces in `bounces`
    mirror_n: vec4<f32>,
    // (#801 phase 2) the screen rectangle the glare pass ran over, render pixels [x0, y0, x1, y1) (rt.wgsl `rt_glare_read`)
    glare_rect: vec4<f32>,
    // REMASTER headlight bounce (#798 phase 3, render.rs `pack_bounces`): 8 vec4 per (headlight, mirror) pair, the headlight
    // mirrored by the glass (position, range), (rgb, owner as `spot_owner` reads it), (beam axis, 0), (up, 0), then the
    // mirror's 4 rows as in `mirrors`; mirror_n.y of them in use
    bounces: array<vec4<f32>, 128>,
    // #718 phase 2 (render.rs `Globals::fade`, `fade_cut`): x how far the car drawn with this uniform is dithered away
    // (0 = solid: every other draw); y the shadow rays' TAA frame (#625), zw the traced lamps' shadow reach and cone
    fade: vec4<f32>,
    // #625 phase 5 (render.rs `Globals::rt_cars`, `rt_cars_on`): the car bodies (origin, grid slot), `rt_car_n.x` of them
    rt_cars: array<vec4<f32>, 16>,
    rt_car_n: vec4<f32>,
    // #760 phase 2 (render.rs `Globals::rt_tune`): x the traced shadows' softness (a factor on `RT_SUN_CONE` and
    // `RT_LIGHT_SOFT`, 1 = 100 %, 0 = hard edges), y a factor on `RT_REFL_FAR` (the reflection distance over 400 m);
    // z (#800 phase 3) with glare mirrors the car windows' fade (`glare_throw`, render.rs `CAR_GLARE_FADE`), else 0;
    // w (#842 phase 2) with the emissive pass its render pixels per texel (rt.wgsl `rt_emissive_read`), else 0
    rt_tune: vec4<f32>,
    // REMASTER rain (#770, render.rs `Globals::car_air`): the rain's velocity as the car meets it, in `car_space` (m/s), w 0
    car_air: vec4<f32>,
    // REMASTER rain (#770, render.rs `Globals::car_dose`, `car_weather`): the rain the car's faces have taken, in bead lives, by
    // the way the face looks in `car_space`: [0] +x, -x, +y, +z (the rear); [1] x: -z (the nose); [1] y (#800 phase 3) a
    // Remaster car draw's slot + 1 (the traced car's id; 0 = not a car), for `fs_sun_pre`'s receiver class
    car_dose: array<vec4<f32>, 2>,
    // REMASTER rain (#770 phase 4, render.rs `Globals::car_chart`, `car_runners`): the car's running drops in `tex_carwater`:
    // [0] its box's low corner (`car_space`), w 1 / the atlas's texel (m); [1] the box's size, w the slot's clock (ticks of
    // 1/16 s, modulo 255); [2] the atlas origins (texels) of the right and left charts; [3] of the top and nose charts;
    // [4] xy of the tail chart, z the seconds until swept beads are back, w the seconds a drop's residue takes to dry.
    // Read only where `car_bead.w` > 0
    car_chart: array<vec4<f32>, 5>,
    // REMASTER car headlight beam (#777, render.rs `head_beam`, `headlight`): x, y tan of the pool's half width and half
    // height, z the hot spot's strength, w the share of light above the cutoff
    head_beam: vec4<f32>,
    // REMASTER rain lightning (#810 phase 2, render.rs `storm_glow`, `storm_glow_at`): xyz the glow's world direction, w its
    // strength (0 = no flash)
    storm_glow: vec4<f32>,
    // REMASTER sun beams (#839, render.rs `Globals::sunbeam`, sunbeam.wgsl): [0] x the strength (0 = no pass), y the reach
    // (m), z the forward scattering g, w the share scattered evenly; [1] x, y the open share above of fully dusty / clear
    // air, z the dust zones in use, w their fade (m); [2..6] the zones (centre, radius), [6] their factors; [7] x, y the
    // probes' sky visibility of fully dusty / clear air (#848: closed in, not just roofed); [8] xyz the beams' colour gain
    // (#856, `FogTune::beam_tint`, luma 1)
    sunbeam: array<vec4<f32>, 9>,
    // REMASTER night glow maps (#852, render.rs `Globals::glow`, `glow_weight`): x how much of a pack texture's night glow map
    // shows (1 at a night track's own night, the glass share on its day side, the night's excess on a day track's night
    // version), 0 = none; y the sun's hue on the world's sunlit colour (#856, render.rs `sun_hue_weight`, `sun_hue_k`), 0 = the
    // bake's hue
    glow: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var tex: texture_2d_array<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var sky_tex: texture_2d<f32>;
// Enhanced car shading: the surroundings around the followed car, world directions
@group(0) @binding(4) var env_cube: texture_cube<f32>;
// REMASTER sky dome HDRI, equirectangular, linear radiance (render.rs `dome_azimuth`)
@group(0) @binding(5) var sky_hdri: texture_2d<f32>;
// REMASTER local light (#83, probes.rs `Packed`): slot + 1 per 8 m brick (0 = none), and the
// atlas of the bricks' probes, the L1 terms of vis, bounce r, g, b a quarter of the depth each
@group(0) @binding(6) var irr_index: texture_3d<u32>;
@group(0) @binding(7) var irr_atlas: texture_3d<f32>;
// and the probes' share of the sun (#192), laid out like one quarter of the atlas
@group(0) @binding(8) var irr_sun: texture_3d<f32>;
// REMASTER: the same filtering with the chosen anisotropy (render.rs `Gpu::aniso_bind`)
@group(1) @binding(0) var samp_hq: sampler;
// #528 `samp_hq` clamped to the edge (binding 4: the blade pass's group 1 holds 1-3)
@group(1) @binding(4) var samp_hq_clamp: sampler;
// REMASTER cliff material (#725, 09-remaster "Cliff material"; render.rs `ensure_fill_material`): the embedded maps of the
// fill's cliff rock and scree gravel, 1024² each: 0 the rock's colour (a: its height), 1 its normal (rgb, OpenGL) +
// roughness (a), 2 and 3 the gravel's. A 1x1 dummy until a fill carries the tag `CLIFF_ENV`; read by no other face.
@group(1) @binding(5) var tex_mat: texture_2d_array<f32>;
// REMASTER rain (#770 phase 4, carwater.rs; render.rs `CarWaterGpu`): the running drops of the cars near the camera, per
// car slot two layers (`g.car_bead.w` - 1 the slot): 2 x slot the state (r when a drop last passed, on the slot's clock,
// 0 never; g where in the texel, 4 + 4 bits; b its radius over CARWET_HEAD_R; a the chart's height there in the upper 7
// bits, 0 nothing, and in the lowest bit whether any drop or stamp is within a texel),
// 2 x slot + 1 the heads (r, g: the drop's place in the texel in the upper 6 bits, its tail in the lower 2 + 2; b its
// radius; a the way it runs, in 256ths of a turn in the chart's plane). A 1x1 dummy until a car has drops. `textureLoad` only.
@group(1) @binding(6) var tex_carwater: texture_2d_array<f32>;
// REMASTER texture pack (#211, texpack.rs): the user's upscaled colour and normal + roughness
// layers, and per layer of `tex` the ids of its pair (x colour, y normal; -1 = the original),
// two layers to a vec4; then the World mapping scales (#521, render.rs `pack_map`): per layer (u, v) =
// texels per metre / the original's size, two layers to a vec4, 0 = the layer's own UVs
struct PackMap {
    ids: array<vec4<i32>, 256>,
    world: array<vec4<f32>, 256>,
    // #528 one bit per base layer: sampled clamp-to-edge (render.rs `pack_map`, `Scene::layer_clamp`)
    clamp: array<vec4<u32>, 4>,
    // #663 per layer the id of its night glow (`NAME_e.png`) in `tex_glow`, four layers to a vec4; -1 = none
    emit: array<vec4<i32>, 128>,
    // #804 one bit per base layer: no texel below full alpha, its texture pack colour's neither (render.rs `pack_map`,
    // `SceneUpload::solid`), so the cut-outs (`cut_texel`) need not sample it
    solid: array<vec4<u32>, 4>,
    // #852 per layer the gain of its night glow map (the recipe's `GlowGain`, 1 = none), four layers to a vec4
    emit_gain: array<vec4<f32>, 128>,
}
@group(0) @binding(9) var tex_hi: texture_2d_array<f32>;
@group(0) @binding(10) var<uniform> pack_map: PackMap;
// #669 the night glow maps, an array of their own smaller than `tex_hi` (render.rs `begin_load`)
@group(0) @binding(15) var tex_glow: texture_2d_array<f32>;
fn pack_ids(layer: f32) -> vec2<i32> {
    if (layer < 0.0) {
        return vec2<i32>(-1);
    }
    let l = min(u32(layer + 0.5), 511u);
    let m = pack_map.ids[l >> 1u];
    return select(m.xy, m.zw, (l & 1u) == 1u);
}
// #663 the night glow layer of `layer` (-1 = none)
fn pack_emit(layer: f32) -> i32 {
    if (layer < 0.0) {
        return -1;
    }
    let l = min(u32(layer + 0.5), 511u);
    return pack_map.emit[l >> 2u][l & 3u];
}
// #852 the gain of `layer`'s night glow map
fn pack_emit_gain(layer: f32) -> f32 {
    let l = min(u32(max(layer, 0.0) + 0.5), 511u);
    return pack_map.emit_gain[l >> 2u][l & 3u];
}
// #528 the layer is sampled clamp-to-edge: its polygons stay within one tile, so wrapping would only blend the
// texture's opposite edge in where two polygons meet (a seam line, worst in the mips)
fn layer_clamps(layer: f32) -> bool {
    // REMASTER a world fill piece (`fill::TILE_MARK`, layer + 0.25) tiles its texture: always wrapping
    if (layer < 0.0 || abs(fract(layer) - 0.25) < 0.125) {
        return false;
    }
    let l = min(u32(layer + 0.5), 511u);
    return (pack_map.clamp[l >> 7u][(l >> 5u) & 3u] & (1u << (l & 31u))) != 0u;
}
// #804 whether `layer`'s colour key cannot cut (`PackMap::solid`); a layer past the bits is not
fn layer_solid(layer: f32) -> bool {
    if (layer < 0.0 || layer + 0.5 >= 512.0) {
        return false;
    }
    let l = u32(layer + 0.5);
    return (pack_map.solid[l >> 7u][(l >> 5u) & 3u] & (1u << (l & 31u))) != 0u;
}
fn pack_world(layer: f32) -> vec2<f32> {
    if (layer < 0.0) {
        return vec2<f32>(0.0);
    }
    let l = min(u32(layer + 0.5), 511u);
    let m = pack_map.world[l >> 1u];
    return select(m.xy, m.zw, (l & 1u) == 1u);
}
// REMASTER World mapping (#521, texpack.rs `world_uv` is the tested copy): the texture projected from the
// face's plane, u along its horizontal (to the right seen from the front `n`), v down its slope; a level
// face uses x and z [design choice]
fn world_uv(p: vec3<f32>, n: vec3<f32>, scale: vec2<f32>) -> vec2<f32> {
    let h = cross(vec3<f32>(0.0, 1.0, 0.0), n);
    let t = select(vec3<f32>(1.0, 0.0, 0.0), normalize(h), dot(h, h) > 1e-6);
    let b = cross(n, t);
    return vec2<f32>(dot(p, t), -dot(p, b)) * scale;
}
// the pack's sun highlight strength, and the clamp of its normal map's relight of the baked
// world light [design choice]
const PACK_SPEC: f32 = 0.35;
const PACK_RELIGHT_MIN: f32 = 0.5;
const PACK_RELIGHT_MAX: f32 = 1.5;

// REMASTER cliff material (#725) [design choice, tuned by eye on track 2]: a fill face on the embedded rock or gravel
// carries the tag `CLIFF_ENV` + its share of gravel in `env` (procgen/fill.rs `CLIFF_ENV`, 0 all rock .. 1 all gravel)
const CLIFF_ENV: f32 = 20.0;
// the gravel's tiles per tile of the rock (its photo covers about the same ground, and stones want to stay stones)
const CLIFF_SCREE_UV: f32 = 3.0;
// the mix: how far the two height maps move the vertex's share where both show (the gravel fills the rock's hollows
// first), and half the width of the step from rock to gravel around a share of 0.5
const CLIFF_BLEND_HEIGHT: f32 = 0.35;
const CLIFF_BLEND_WIDTH: f32 = 0.12;
// against the visible repeat along a long wall: the rock's colour read again at this scale (a tile five times the
// size), its brightness against the map's mean (`CLIFF_MEAN`) multiplied in by this much
const CLIFF_MACRO_UV: f32 = 0.19;
const CLIFF_MACRO: f32 = 0.5;
const CLIFF_MEAN: f32 = 0.342;
// the limit of a tagged face's vertex colour (`remaster_vertex`; 1 everywhere else): its light times the piece's Tint
const CLIFF_COLOUR_MAX: f32 = 8.0;
struct CliffTexel {
    colour: vec3<f32>,
    // the normal map texel (rgb) and the roughness (a)
    nr: vec4<f32>,
}
// The cliff material at `uv` (the rock's; derivatives `dx`, `dy`) for a share of gravel `w`: a side whose share is
// nothing is not read.
fn cliff_texel(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, w: f32) -> CliffTexel {
    var rock = vec4<f32>(0.5);
    var rock_n = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    var scree = vec4<f32>(0.5);
    var scree_n = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    if (w < 0.999) {
        rock = textureSampleGrad(tex_mat, samp_hq, uv, 0, dx, dy);
        rock_n = textureSampleGrad(tex_mat, samp_hq, uv, 1, dx, dy);
    }
    if (w > 0.001) {
        scree = textureSampleGrad(tex_mat, samp_hq, uv * CLIFF_SCREE_UV, 2, dx * CLIFF_SCREE_UV, dy * CLIFF_SCREE_UV);
        scree_n = textureSampleGrad(tex_mat, samp_hq, uv * CLIFF_SCREE_UV, 3, dx * CLIFF_SCREE_UV, dy * CLIFF_SCREE_UV);
    }
    let both = w * (1.0 - w) * 4.0;
    let m = select(smoothstep(0.5 - CLIFF_BLEND_WIDTH, 0.5 + CLIFF_BLEND_WIDTH, w + (scree.a - rock.a) * CLIFF_BLEND_HEIGHT * both), w, w < 0.001 || w > 0.999);
    let macro_c = textureSampleGrad(tex_mat, samp_hq, uv * CLIFF_MACRO_UV + vec2<f32>(0.37, 0.11), 0, dx * CLIFF_MACRO_UV, dy * CLIFF_MACRO_UV).rgb;
    let macro_k = mix(1.0, dot(macro_c, vec3<f32>(0.299, 0.587, 0.114)) / CLIFF_MEAN, CLIFF_MACRO);
    return CliffTexel(mix(rock.rgb, scree.rgb, m) * macro_k, mix(rock_n, scree_n, m));
}

// REMASTER car shadows: the sun's depth map of the cars near the camera (render.rs `ShadowMap`)
struct ShadowU {
    // world -> light clip space (orthographic, depth 0..1 over p.x metres)
    vp: mat4x4<f32>,
    // x: depth range in metres, y: 1 / map size, z: depth bias (map units)
    p: vec4<f32>,
};
@group(2) @binding(0) var<uniform> sh_u: ShadowU;
@group(2) @binding(1) var sh_map: texture_depth_2d;
@group(2) @binding(2) var sh_samp: sampler_comparison;

// REMASTER lamp shadows (render.rs `SpotU`, 11-dynamic-shadows.md): the depth atlas of the cars
// seen from the street lamps, one perspective map per layer
struct SpotU {
    vp: array<mat4x4<f32>, 6>,
    // (lamp position, shadow range)
    light: array<vec4<f32>, 6>,
    // x: fade (0..1), y: depth bias in metres towards the lamp, z: 1 / map size,
    // w: cosine of the shadow cone's half angle
    p: array<vec4<f32>, 6>,
    // x: tan of the view angle per texel, y: PCF radius in texels
    q: array<vec4<f32>, 6>,
};
@group(2) @binding(3) var sp_map: texture_depth_2d_array;
@group(2) @binding(4) var<uniform> sp_u: SpotU;

// REMASTER world sun shadows (#444 phase 6, render.rs `Cascades`, 09-remaster 9.15): the world, its fill and the scene
// objects seen from the live sun, one orthographic map per layer round a slice of the main view's frustum
struct CascadeU {
    vp: array<mat4x4<f32>, 3>,
    // per layer: x texel (m), y depth range (m), z depth bias (map units), w 1 / map size
    l: array<vec4<f32>, 3>,
    // x: strength by the sun's elevation (0..1), y / z: fade start / end (m from `c`), w: SUN_SHADOW_SHARE_K
    p: vec4<f32>,
    // xyz: the main view's camera, w: the blend band at a layer's edge (map uv)
    c: vec4<f32>,
    // x: the dry clouds' share of a sun shadow's depth (render.rs `CASCADE_CLOUDS`), y: how many near layers the cars also
    // cast into (stage B, `CAR_CASCADES` layers after the world's three; 0 = the car map everywhere), z / w: the probes' open
    // share a place counts as covered at / as open from (`CASCADE_OPEN_MIN` / `CASCADE_OPEN_FULL`, #665)
    q: vec4<f32>,
    // the unshade step (#691, `unshade`): x its strength (render.rs `WORLD_UNSHADE`, 0 = off); y, z, w unused
    r: vec4<f32>,
};
// (layers 0-2 the world's, 3 and up the cars' at the matrices of layers 0, 1)
@group(2) @binding(5) var cs_map: texture_depth_2d_array;
@group(2) @binding(6) var<uniform> cs_u: CascadeU;
// a receiver is lifted along its normal by this many texels of its cascade x (1 - N.L) (the #340 lift of the car map)
const CASCADE_NORMAL_TEXELS: f32 = 1.5;
// the facing term of the world: a face turning away from the sun is in its own shade, smoothly over this N.L
const CASCADE_FACING: f32 = 0.15;
// the world's own faces: the depth test fades out where the flat face turns from the sun (N.L from this down to 0), so its
// terminator is the smoothed facing term's and not the polygons' (a low hill's back faces shade themselves in steps)
const CASCADE_GRAZE: f32 = 0.1;
// the world's shade is off under cover (`cascade_open_at`), looked up this far off the face (m: one probe step, probes.rs `STEP`)
const CASCADE_OPEN_OFFSET: f32 = 2.0;

// How open the world at `p` (normal `n` on the eye's side) is to the sky above: the smallest of the probes' open share one
// probe step off the face, as far again up, and one step straight up from `p` (the lattice row under a road sees the sky
// through it, which a point low on a tunnel wall or a down-facing panel reads at the first two)
fn cascade_open(p: vec3<f32>, n: vec3<f32>) -> f32 {
    let a = cascade_open_auto(p, n);
    // REMASTER cover boxes (#649): a box's Shade setting over the automatic gate, tested at the point itself
    if (g.cover_n.x < 0.5) {
        return a;
    }
    return cover_mix(p, a, 1u);
}

// `cascade_open` from the probes alone
fn cascade_open_auto(p: vec3<f32>, n: vec3<f32>) -> f32 {
    let up = vec3<f32>(0.0, CASCADE_OPEN_OFFSET, 0.0);
    let q = p + n * CASCADE_OPEN_OFFSET;
    return min(min(cascade_open_at(q), cascade_open_at(q + up)), cascade_open_at(p + up));
}

// a cover box holds points from this far under its base (m; `fill::COVER_SINK`): the road a box stands on is in it
const COVER_SINK: f32 = 0.25;

// REMASTER cover boxes (#649, `fill::cover_rain` is the CPU twin): `auto` (the automatic test's value at view-space `p`)
// blended towards each box's forced value (`which` 0 = the rain share, 1 = the shade gate; -1 = auto, skipped) by how deep
// `p` lies inside it: 1 from the edge fade `g.cover_n.y` in from the sides and the top, a hard base. In order, so a later box
// wins where boxes overlap.
fn cover_mix(p: vec3<f32>, auto_v: f32, which: u32) -> f32 {
    var a = auto_v;
    let n = u32(g.cover_n.x + 0.5);
    for (var i = 0u; i < n; i++) {
        let b = 5u * i;
        let t = g.covers[b + 4u][which];
        if (t < 0.0) {
            continue;
        }
        let d = p - g.covers[b].xyz;
        let r0 = g.covers[b + 1u];
        let r1 = g.covers[b + 2u];
        let r2 = g.covers[b + 3u];
        let l = vec3<f32>(dot(r0.xyz, d), dot(r1.xyz, d), dot(r2.xyz, d));
        let e = min(min(r0.w - abs(l.x), r2.w - abs(l.z)), r1.w - l.y);
        if (l.y < -COVER_SINK || e < 0.0) {
            continue;
        }
        let w = select(1.0, clamp(e / g.cover_n.y, 0.0, 1.0), g.cover_n.y > 0.0);
        a = mix(a, t, w);
    }
    return a;
}
// The world's gate at one lookup (#665): 0 where the probe's unclamped open share (`Probe::open`) is `cs_u.q.z` or less,
// 1 from `cs_u.q.w` up, and 1 outside the bricks and with the volume off. Not `local_open`: its half-open-is-open reads the
// light slots over the lower walls of the Olympos tunnel (0.5 and more) as open sky
fn cascade_open_at(p: vec3<f32>) -> f32 {
    if (!probe_on()) {
        return 1.0;
    }
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return 1.0;
    }
    let s = textureSampleLevel(irr_sun, samp, at.xyz / vec3<f32>(textureDimensions(irr_sun)), 0.0).g;
    return mix(1.0, clamp((s - cs_u.q.z) / (cs_u.q.w - cs_u.q.z), 0.0, 1.0), min(g.local.w, 1.0));
}

// REMASTER car shadows [design choice]: the world keeps its baked light, so a shadow on it
// only darkens, by the sun's share of the light (sun / (sun + ambient), times the gain, up to
// SHADOW_WORLD; the original's projected shadow darkens to 0.4). Cars lose the sun term of
// their light instead.
const SHADOW_WORLD: f32 = 0.6;
const SHADOW_SHARE_GAIN: f32 = 1.5;
// Overhead mode (dim tracks, render.rs `OVERHEAD_DARKNESS`; `sh_u.p.w` > 0 = soft radius in map uv): the
// map looks straight down, the world darkens by a fixed amount, lit objects are not shadowed.
const OVERHEAD_WORLD: f32 = 0.55;
const OVERHEAD_TAPS: i32 = 16;
// Lit surfaces (cars, scene objects) are lifted by a few map texels before the lookup (#340): along
// the normal by SHADOW_NORMAL_TEXELS x (1 - N.L), along the sun by SHADOW_DEPTH_TEXELS, each at least
// SHADOW_LIFT_MIN metres. A fixed 6 cm + 8 cm lift erased the shadow of parts closer to the body than
// that (the Serpent's wing over its deck, 8-12 cm) and left diagonal stripes where the test sat on its
// threshold. The world keeps the fixed `sh_u.p.z` (it casts nothing into the map).
const SHADOW_NORMAL_TEXELS: f32 = 1.5;
const SHADOW_DEPTH_TEXELS: f32 = 1.0;
const SHADOW_LIFT_MIN: f32 = 0.005;

// REMASTER: set on the multisampled mesh pipelines, where colour-keyed texels turn into
// sample coverage instead of a hard discard (alpha to coverage)
override ALPHA_TO_COVERAGE: bool = false;

// REMASTER spoke blur disc (#77 phase 2, procgen/rimblur.rs): set on its own pipeline (render.rs `Pass::WheelDisc`).
// The disc keeps still like the calipers (`unspin`), its opacity is the vertex alpha x the wheel's `wheel_tex.z`
// (`drive::wheel_disc_strength`), and blends as is (no shadow darkening curve)
override WHEEL_DISC: bool = false;

// CLASSIC world fog (#461): set by render.rs on the Classic `Pass::Mesh` / `Pass::Far` pipelines, whose only unlit draw
// (`ambient.w` 0) is the world: the D3D world pass (0x438f34 -> 0x43911c -> 0x441098, draw mode 1) goes through the
// converter 0x43faac like the objects, so the world takes their depth fog and far test (`vs_main`). Shadows (Pass::Shadow),
// debug lines (Pass::Opaque) and skid marks (`vs_skid`) share the world's bind group and keep `fog_at`.
override D3D_WORLD: bool = false;

// REMASTER rain (#773): set on the pipelines that draw a car body with running drops (render.rs `Gpu::runner_pipe`, only
// for a body whose `car_bead.w` > 0). Every other pipeline is built without `car_runners`: its code alone costs every
// Remaster frame about 0.25 ms at 2560x1440 ([O] RX 7900 XT, #773), whether it runs or not
override CAR_RUNNERS: bool = false;

// REMASTER glass glare (#798 phase 2): set on the glare twin of the traced mesh pipelines (render.rs `Gpu::rt_glare_pipes`),
// drawn for the world and the scene objects of a main view with mirrors; every other pipeline is built without `rt_glare`,
// whose code would cost where it does not run (#773). (#801) The mode: 0 none, 1 the glare traced here per fragment (a view
// without the glare pass: no main-view targets), 2 read from the glare pass (glare.wgsl, rt.wgsl `rt_glare_read`)
override GLARE: u32 = 0u;

// REMASTER RT emissive lights (#842 phase 2): set on the emissive twin of the traced mesh pipelines (render.rs
// `Gpu::rt_glare_pipes`, its emissive axis), drawn for the world, the scene objects and the cars of a main view with the
// emissive pass; every other pipeline is built without its read (#773)
override EMISSIVE: bool = false;

// The env cube holds linear HDR light (render.rs `EnvProbe`: the sun and the lamps are over 1);
// the paint models mix in gamma space, so a sample is decoded first.
fn env_gamma(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
}
// REMASTER clear coat over the Reflection env layer [design choice]: Schlick Fresnel with a
// lacquer's head-on reflectance, so the sphere map shows mostly at grazing angles.
const GLOSS_F0: f32 = 0.04;
// REMASTER polished metal (generated rims, procgen.rs `METAL_ENV`) [design choice]: head-on
// reflectance tinted by the part's hue, a tight sun highlight and its gain (times
// SpecularFactor), the diffuse of a bright aluminium base, how far the reflection is greyed
// (aluminium, not chrome) and the spread of the 5 cube taps that soften it (the cube has no
// mips).
const METAL_F0: f32 = 0.6;
const METAL_SHINE: f32 = 220.0;
const METAL_SPEC: f32 = 2.0;
const METAL_BASE: f32 = 0.6;
const METAL_DIFFUSE: f32 = 0.5;
const METAL_GREY: f32 = 0.35;
const METAL_SPREAD: f32 = 0.08;
// REMASTER car paint finishes (#136, #351, scene.rs `METALLIC_ENV` / `PEARL_ENV`, paint.wgsl, 09-remaster 9.41) [design
// choice]: the spread of the 5 cube taps of the metallic flakes' reflection (blurrier than polished metal), how far
// the sun's colour takes the paint's hue on the flake glints, the grey stand-in's share where there is no reflection
// source, and the flake glints': the pixels a cell spans at least (coarser cells, doubling, further off), then per
// finish the finest cell (m, car space), normal tilt, exponent and gain (divided by 1 + the doublings).
const METALLIC_SPREAD: f32 = 0.15;
const PAINT_FLAKE_PX: f32 = 2.0;
const PAINT_FLAKE_SUN_TINT: f32 = 0.6;
const PAINT_PLAIN_ENV: f32 = 0.6;
const METALLIC_FLAKE_CELL: f32 = 0.001;
const METALLIC_FLAKE_TILT: f32 = 0.35;
const METALLIC_FLAKE_SHINE: f32 = 400.0;
const METALLIC_FLAKE_GAIN: f32 = 3.0;
const PEARL_FLAKE_CELL: f32 = 0.001;
const PEARL_FLAKE_TILT: f32 = 0.2;
const PEARL_FLAKE_SHINE: f32 = 250.0;
const PEARL_FLAKE_GAIN: f32 = 0.5;
// REMASTER env-mapped scene objects (scene.rs `PROP_ENV`, 05-formats "Env-mapped polygons") [design
// choice]: the share of the original's picture kept under the live reflection, the gain of this
// frame's env cube, the spread of the 5 cube taps (as METAL_SPREAD), and the sun glint's
// exponent and gain (times SpecularFactor).
const PROP_ENV_BASE: f32 = 0.35;
const PROP_ENV_GAIN: f32 = 1.6;
const PROP_ENV_SPREAD: f32 = 0.08;
const PROP_ENV_SHINE: f32 = 90.0;
const PROP_ENV_SPEC: f32 = 1.5;
// REMASTER glass curtain walls (#626, procgen/glass.rs, 09-remaster) [design choice]: the pane atlas (assets/textures/glass,
// ambientCG Facade005 baked by tools/glass-bake [O]: 4 x 3 panes, half a mullion / transom at each cell edge, the mean pane
// colour), then the look: the share of the original's pane colour under the reflection (its texel at the pane's centre,
// GLASS_BASE_LOD mips down, so its painted frames do not show), the strength of the atlas's pane-to-pane tint, the
// reflection's cube taps, the sun glint's exponent and gain (times SpecularFactor), the frames' gain over their colour,
// and the roughness between pane (~0.02) and frame (~0.25) (frameless glass, #694; the grid's frames are drawn, below).
// Since #747 the grid's frames are not sampled from the atlas (a half mullion there is 1.5 texels, its bevel 1-2: stretched
// over the frame band they showed wobbly edges and a bright rim inside every pane): a flat band of the atlas's mean frame
// colour GLASS_FRAME_COLOUR (texels of roughness > 0.2 [O]), edges one pixel wide; the atlas gives only the pane's tint
// (at its centre, GLASS_PANE_LOD mips down), its normal / roughness layer is no longer read by the grid
const GLASS_ATLAS_PANES: vec2<f32> = vec2<f32>(4.0, 3.0);
const GLASS_ATLAS_FRAME: vec2<f32> = vec2<f32>(0.0234, 0.0352);
const GLASS_ATLAS_MEAN: vec3<f32> = vec3<f32>(0.3001, 0.3534, 0.3549);
const GLASS_FRAME_COLOUR: vec3<f32> = vec3<f32>(0.0693, 0.0771, 0.0945);
const GLASS_PANE_LOD: f32 = 2.0;
const GLASS_BASE: f32 = 0.5;
const GLASS_BASE_LOD: f32 = 3.0;
const GLASS_TINT_VAR: f32 = 1.0;
const GLASS_SPREAD: f32 = 0.02;
// REMASTER glass reach (#626 follow-up) [design choice]: the share of a style's `Reach` where its glass starts to blend from
// the env cube to the sky alone (`glass_env`)
const GLASS_REACH_FADE: f32 = 0.7;
const GLASS_SHINE: f32 = 800.0;
const GLASS_SPEC: f32 = 4.0;
// REMASTER glass glints (#798 phase 1): the gain on the lamp balls `rt_lamps` adds to a pane's reflection with RT reflections off
const GLASS_GLINT_GAIN: f32 = 1.0;
const GLASS_FRAME_GAIN: f32 = 2.0;
const GLASS_ROUGH_EDGE: vec2<f32> = vec2<f32>(0.08, 0.16);

fn glass_on() -> bool {
    return g.glass_n.x > 0.5;
}

// how much of a texel is pane (1) or frame (0), from its roughness (the atlas's, or a pack map's from motortex, #694)
fn glass_pane_w(rough: f32) -> f32 {
    return 1.0 - smoothstep(GLASS_ROUGH_EDGE.x, GLASS_ROUGH_EDGE.y, rough);
}

// REMASTER see-through glass (#694 phase 2, re-notes/09-remaster.md 9.50) [design choice]: whether a fragment (`env`, its
// pane weight `pane_w`) is a see-through pane texel, a "hole": a frameless style with `GlassSee` above 0, more pane than
// frame, in a view that draws the see-through pass (`g.glass_n.z`; the mirror, the env cube and the previews keep such
// glass opaque). The opaque pass leaves the holes out, so its colour (the scene copy) holds what lies behind them;
// `fs_glass_depth` then writes their depth and `fs_glass_see` (glass_ssr.wgsl) draws the pane over the copy. One test for
// the three passes and `fs_glass_ssr`, so they agree texel for texel.
fn glass_hole(env: f32, pane_w: f32) -> bool {
    if (!glass_hole_env(env)) {
        return false;
    }
    let st2 = g.glass[3u * u32(clamp(round((env - 11.0) * 64.0), 0.0, 15.0)) + 2u];
    return st2.y > 0.5 && st2.z > 0.0 && pane_w > 0.5;
}

// (#804) `glass_hole`'s test without the pane weight: whether a fragment of `env` can be a hole at all
fn glass_hole_env(env: f32) -> bool {
    return !(!(env > 10.5 && env < 11.5) || g.glass_n.x < 0.5 || g.glass_n.z < 0.5);
}

// a pane's random number in [0, 1) from its cell and a salt
fn glass_hash(cell: vec2<f32>, salt: f32) -> f32 {
    return fract(sin(dot(cell, vec2<f32>(127.1, 311.7)) + salt * 74.7) * 43758.5453);
}

// REMASTER glass grid frames (#747) [design choice]: how much of a pixel at `l` across its cell (0..1 per axis) is pane, with
// the frame band at each edge `f` times the atlas's own `w` wide (cell units) and the pixel's footprint `fp` (cell units):
// straight edges, one pixel of smoothstep, so far frames thin out to their coverage instead of shimmering
fn glass_grid_pane_w(l: vec2<f32>, f: f32, w: vec2<f32>, fp: vec2<f32>) -> f32 {
    let d = min(l, vec2<f32>(1.0) - l);
    let fw = clamp(f * w, vec2<f32>(1e-3), vec2<f32>(0.45));
    let aa = max(fp, vec2<f32>(1e-5));
    let p = smoothstep(fw - aa, fw + aa, d);
    return min(p.x, p.y);
}

// REMASTER glass curtain walls (#626): one pixel's pane, shared by `fs_remaster` and the screen-space reflection pass
// (glass_ssr.wgsl): the bowed normal (the cell's tilt; a frameless pack's own normal map), how much is pane (1) or frame
// (0), the atlas's pane tint, the original's texel at the pane's centre, the style's tint, the sky / env cube reflection
// along the normal (gamma), its Schlick fresnel and the coat tint the reflection takes; `bn` the bowed normal without detail
struct GlassPane {
    gn: vec3<f32>,
    // the pane's bow alone, without per-pixel normal detail (#626 phase 3: the screen-space rays, which per-pixel detail
    // would scatter into speckle at a distance; the grid's equals `gn` since #747, a frameless pack's is the face's)
    bn: vec3<f32>,
    pane_w: f32,
    ac: vec3<f32>,
    tb: vec3<f32>,
    tint: vec3<f32>,
    sky: vec3<f32>,
    fr: f32,
    coat_k: vec3<f32>,
}

// The sky alone towards `r` (gamma): the dome when the view has one, else the sky colours
fn glass_sky(r: vec3<f32>) -> vec3<f32> {
    if (g.fog3.z > 0.0) {
        return dome_gamma(dome_radiance(r, 0.0));
    }
    return mix(g.sky_bottom.rgb, g.sky_top.rgb, clamp(r.y * 2.0, 0.0, 1.0));
}

// REMASTER glass reach (#626 follow-up) [design choice]: what glass at `p` mirrors along unit `r` (gamma). The env cube is
// drawn at the followed car (`g.glass_probe`), so looked up at infinity it pastes the car's surroundings, huge, onto far
// towers. Within `reach` metres of the probe the cube is parallax-corrected on a sphere of that radius around it (the
// lookup runs from the probe to where the ray leaves the sphere); from GLASS_REACH_FADE of it out the glass blends to the
// sky alone (`glass_sky`), which a far mirror shows at its true size. Without a probe in this view (w 0): the cube at
// infinity, as before; without a cube: the sky.
fn glass_env(p: vec3<f32>, r: vec3<f32>, reach: f32) -> vec3<f32> {
    if (g.env.x <= 1.5) {
        return glass_sky(r);
    }
    if (g.glass_probe.w < 0.5) {
        return env_gamma(cube_soft(r, GLASS_SPREAD));
    }
    let d = p - g.glass_probe.xyz;
    let far = smoothstep(GLASS_REACH_FADE * reach, reach, length(d));
    var c = vec3<f32>(0.0);
    if (far < 1.0) {
        let b = dot(d, r);
        let t = -b + sqrt(max(b * b - dot(d, d) + reach * reach, 0.0));
        c = env_gamma(cube_soft(normalize(d + r * t), GLASS_SPREAD));
    }
    if (far > 0.0) {
        c = mix(c, glass_sky(r), far);
    }
    return c;
}

fn glass_pane(p: vec3<f32>, env: f32, layer: f32, uv: vec2<f32>, duv_x: vec2<f32>, duv_y: vec2<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, face_n: vec3<f32>, clamps: bool, vd: vec3<f32>) -> GlassPane {
    var o: GlassPane;
    let gi = u32(clamp(round((env - 11.0) * 64.0), 0.0, 15.0));
    let st0 = g.glass[3u * gi];
    let st1 = g.glass[3u * gi + 1u];
    let st2 = g.glass[3u * gi + 2u];
    let coat = st1.rgb / max(max(st1.r, max(st1.g, st1.b)), 1e-3);
    if (st2.y > 0.5) {
        // REMASTER frameless glass (#694, motortex `GlassRect`, texpack.rs `glass`) [design choice]: no grid and no atlas.
        // The texture pack's roughness tells pane from frame as the atlas's does (motortex writes 0.02 on the panes, at
        // least 0.2 elsewhere; without a pack map, or with the pack off, all is frame); the pane's normal is the pack's,
        // the colour under the reflection the texel itself. `fs_remaster` keeps the frames as the plain textured world.
        var nr = vec4<f32>(0.5, 0.5, 1.0, 1.0);
        var texel = vec3<f32>(1.0);
        let pack = pack_ids(layer);
        // (#806 one sampler each, `cut_sample`)
        if (flag(4096u) && pack.y >= 0) {
            nr = cut_sample(tex_hi, uv, pack.y, duv_x, duv_y, clamps);
        }
        if (flag(4096u) && pack.x >= 0) {
            texel = cut_sample(tex_hi, uv, pack.x, duv_x, duv_y, clamps).rgb;
        } else if (layer >= 0.0) {
            texel = cut_sample(tex, uv, i32(layer + 0.5), duv_x, duv_y, clamps).rgb;
        }
        let gn = map_normal(nr, face_n, dp_x, dp_y, duv_x, duv_y);
        let gdv = clamp(dot(gn, vd), 0.0, 1.0);
        o.gn = gn;
        o.bn = face_n;
        o.pane_w = glass_pane_w(nr.a);
        o.ac = GLASS_ATLAS_MEAN;
        o.tb = texel;
        o.tint = st1.rgb;
        o.sky = glass_env(p, reflect(-vd, gn), st2.x);
        o.fr = st1.w + (1.0 - st1.w) * pow(1.0 - gdv, 5.0);
        o.coat_k = mix(vec3<f32>(1.0), coat, 0.5);
        return o;
    }
    let grid = max(st0.xy, vec2<f32>(1.0));
    let q = uv * grid;
    let cell = floor(q);
    let l = q - cell;
    // (#747) the frames drawn, not sampled: flat, straight, one pixel of edge; the atlas gives the pane's tint at its centre
    let fp = 0.5 * (abs(duv_x * grid) + abs(duv_y * grid));
    let pane_w = glass_grid_pane_w(l, st0.z, GLASS_ATLAS_FRAME, fp);
    let pane = floor(glass_hash(cell, f32(gi)) * 12.0);
    let auv = (vec2<f32>(pane - 4.0 * floor(pane / 4.0), floor(pane / 4.0)) + vec2<f32>(0.5)) / GLASS_ATLAS_PANES;
    let ag_x = duv_x * grid / GLASS_ATLAS_PANES;
    let ag_y = duv_y * grid / GLASS_ATLAS_PANES;
    let al = i32(g.glass_n.y + 0.5);
    let ac = textureSampleLevel(tex, samp_hq, auv, al, GLASS_PANE_LOD);
    // the pane's bow alone (tangent space, as a normal map texel); the frames keep the face's normal
    let tilt = (vec2<f32>(glass_hash(cell, f32(gi) + 7.3), glass_hash(cell, f32(gi) + 13.1)) * 2.0 - 1.0) * st0.w * pane_w;
    let gn = map_normal(vec4<f32>(normalize(vec3<f32>(tilt, 1.0)) * 0.5 + vec3<f32>(0.5), 1.0), face_n, dp_x, dp_y, ag_x, ag_y);
    // (a flat-colour face, layer < 0, has no texel: its colour is already in the baked light, #626 phase 4; #806 one
    // sampler, none there)
    o.tb = vec3<f32>(1.0);
    if (layer >= 0.0) {
        o.tb = level_sample(tex, (cell + vec2<f32>(0.5)) / grid, i32(layer + 0.5), GLASS_BASE_LOD, clamps).rgb;
    }
    let sky = glass_env(p, reflect(-vd, gn), st2.x);
    let gdv = clamp(dot(gn, vd), 0.0, 1.0);
    o.gn = gn;
    o.bn = gn;
    o.pane_w = pane_w;
    o.ac = ac.rgb;
    o.tint = st1.rgb;
    o.sky = sky;
    o.fr = st1.w + (1.0 - st1.w) * pow(1.0 - gdv, 5.0);
    o.coat_k = mix(vec3<f32>(1.0), coat, 0.5);
    return o;
}

// REMASTER glass curtain walls (#626, #694): a glass texel's colour from its pane `gp`, before the sun glint. `c_tex` is the
// textured colour, `c_lit` the light before the texel. A frameless style (`GlassRect`, #694): the panes are the darkened,
// tinted texel under the reflection, giving way to what lies behind by `see_w` (the see-through pass), and the frames
// are `c_tex`. A grid style: the flat frame band (#747) and the atlas-varied panes. Shared by `fs_remaster` and the glass
// met by a reflected ray (`rt_glass`, #739 follow-up).
fn glass_colour(c_tex: vec3<f32>, c_lit: vec3<f32>, gp: GlassPane, frameless: bool, see_w: f32) -> vec3<f32> {
    if (frameless) {
        if (gp.pane_w <= 0.0) {
            return c_tex;
        }
        let panes = mix(c_tex * gp.tint * GLASS_BASE * (1.0 - see_w), gp.sky * gp.coat_k, gp.fr);
        return mix(c_tex, cap(panes), gp.pane_w);
    }
    // frames (flat since #747: the face's own light)
    let frame = c_lit * GLASS_FRAME_COLOUR * GLASS_FRAME_GAIN;
    // panes
    let var_k = mix(vec3<f32>(1.0), gp.ac / GLASS_ATLAS_MEAN, GLASS_TINT_VAR);
    let body = c_lit * gp.tb * gp.tint * var_k * GLASS_BASE;
    let panes = mix(body, gp.sky * gp.coat_k, gp.fr);
    return cap(mix(frame, panes, gp.pane_w));
}

// REMASTER per-pixel car light [design choice]: Blinn-Phong exponent of the highlight, scaled
// by (p + 8) / (4 + 8) so it holds the energy of the original's (N.H)^4 lobe.
const PP_SHINE: f32 = 12.0;
// REMASTER carbon fibre (generated parts, procgen.rs `CARBON_ENV`) [design choice]: the weave's
// own highlight (exponent from the roughness map, gain times SpecularFactor) under a thin
// lacquer (head-on reflectance, tight sun highlight)
const CARBON_SPEC: f32 = 0.6;
// REMASTER tyre rubber (procgen.rs `TYRE_ENV`) [design choice]: matte, a faint highlight
const TYRE_SPEC: f32 = 0.12;
const CARBON_F0: f32 = 0.05;
const CARBON_COAT_SHINE: f32 = 96.0;
const CARBON_COAT_SPEC: f32 = 0.8;
// REMASTER HDR: the gamma of the 1998 colours. A pure power keeps products exact
// (lin(a) * lin(b) = lin(a * b)), so textured, lit surfaces look the same as in gamma space
// and only sums (blending, halos, MSAA resolve, bloom) change.
const GAMMA: f32 = 2.2;
// REMASTER HDR: halo light gain in linear light (fs_halo; smooth halos without bloom)
const HALO_HDR_GAIN: f32 = 1.0;
// REMASTER smooth halos (fs_halo_remaster) [design choice]: radial profile in quad UV space,
// core exp(-r^2 / sigma^2) plus tail (1 - smoothstep(0, R, r)) / (1 + k r^2). Least-squares
// fit to the radial profile of the original halo IFFs (peak 1, mean 0.047 over the quad vs
// their 0.049), so a halo keeps its brightness and extent.
const HALO_SIGMA: f32 = 0.12;
const HALO_TAIL_K: f32 = 4.0;
const HALO_TAIL_R: f32 = 0.8;
const HALO_CORE_W: f32 = 0.6;
const HALO_TAIL_W: f32 = 0.4;
// REMASTER HDR with bloom: the core goes over the bloom threshold, the bloom makes the glow
// and the tail stays faint (in place of HALO_HDR_GAIN; on a quad of REMASTER_HALO_SIZE)
const HALO_CORE_GAIN: f32 = 1.5;
const HALO_TAIL_GAIN: f32 = 1.0;
// REMASTER lens look of smooth halos [design choice]: a second, square, screen-aligned quad
// per halo (colour alpha 2, render.rs halo_quads) adds what a stopped-down lens (~f/9) adds
// to a point light: diffraction spikes of an 8-blade aperture (8 rays, fixed on screen, each
// a little longer or shorter), fine streaks between them, and a faint ring with a red outer
// and blue inner edge. The glare is the elongated quad above.
const BURST_RAYS: f32 = 8.0;
const BURST_ANGLE: f32 = 0.3;
const BURST_WIDTH: f32 = 0.018;
const BURST_GAIN: f32 = 0.5;
const STREAKS: f32 = 47.0;
const STREAK_WIDTH: f32 = 0.006;
const STREAK_GAIN: f32 = 0.12;
const RING_R: f32 = 0.42;
const RING_W: f32 = 0.05;
const RING_CHROMA: f32 = 0.03;
const RING_GAIN: f32 = 0.03;
const BURST_LDR_GAIN: f32 = 1.5;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) layer: f32,
    @location(4) normal: vec3<f32>,
    @location(5) env: f32,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) layer: f32,
    @location(4) env_uv: vec2<f32>,
    @location(5) env: f32,
    @location(6) wpos: vec3<f32>,
    @location(7) wnormal: vec3<f32>,
    // what the dynamic lights multiply: the face colour of lit objects, 1 for the world
    @location(8) albedo: vec3<f32>,
    // CHEAT tribute to tron (#320): the triangle's corner as a one-hot (vs_main), 0 at the edge opposite each corner
    @location(9) bary: vec3<f32>,
    // CLASSIC object fog (#460, `vs_main`), lit objects and the world (#461, `D3D_WORLD`) with the fog on: x 1 at a corner nearer than `D3D_FAR_TEST` x far, else
    // 0, so it stays > 0 inside any triangle with such a corner; y the far silhouette's alpha; z 1 (0 in every other draw
    // and entry point, which leaves the far test off)
    @location(10) obj: vec3<f32>,
    // REMASTER light split (#444 phase 2, `vs_remaster_world`, lightsplit.rs): a world corner's share of the baked light that is
    // the directional light (rgb; a 1 = the corner has shares) and the lamps' share; 0 in every other draw and entry point
    @location(11) split_sun: vec4<f32>,
    // (w: the corner's ambient part, lightsplit.rs `ambient_byte`, for the street-lamp pools: `pool_share`)
    @location(12) split_lamp: vec4<f32>,
    // REMASTER local lights (#444 phase 4, `vs_remaster_world`): the corner's smoothed normal (lightsplit.rs `smooth_normals`);
    // 0 in every other draw and entry point. w (#444 phase 5): 1 on a texture painted lit (scene.rs `is_night_lit`)
    @location(13) snormal: vec4<f32>,
    // REMASTER unshade (#691, `vs_remaster_world`, lightsplit.rs `Split::world_lift`): what the corner's colour gains without
    // the 1998 authored shade (rgb; a: the part of the growth that is the directional light's); 0 in every other draw and
    // entry point
    @location(14) lift: vec4<f32>,
    // xyz REMASTER (#740, `remaster_vertex`): the corner's position relative to the camera, whose screen derivatives are
    // the precise ones (`surf_dp`); 0 in every other entry point. w: the vertex fog (the particles', Classic's), in here
    // to stay within 16 inter-stage variables (a fragment stage reading `front_facing` counts that too)
    @location(3) rel: vec4<f32>,
};

// The flashlight (motorview, `DebugView::flashlight`) [design choice]: a soft round cone from the camera along its view
// axis, (1 - d/range)^2 falloff, wrapped N.L like the dynamic lights (no normal: half). Only called when `flash_col.w` > 0.
fn flashlight(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let d = p - g.cam_pos.xyz;
    let dist = length(d);
    if (dist >= g.flash_col.w || dist < 1e-3) {
        return vec3<f32>(0.0);
    }
    let dir = d / dist;
    let inner = g.flash.w + (1.0 - g.flash.w) * 0.5;
    let cone = smoothstep(g.flash.w, inner, dot(dir, g.flash.xyz));
    let f = 1.0 - dist / g.flash_col.w;
    let nn = dot(n, n);
    let nl = select(0.5, max(dot(n * inverseSqrt(max(nn, 1e-12)), -dir), 0.0), nn > 1e-6);
    return g.flash_col.rgb * (cone * f * f * (0.35 + 0.65 * nl));
}

// Dynamic lights (ours, render.rs PROP_LIGHT_RANGE) [design choice]: (1 - d/range)^2 falloff
// like the original's point lights (0x4353cc), times a wrapped N.L so the road under a light
// that sits barely above it is still lit.
fn point_term(i: u32, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let a = g.lights[2u * i];
    let d = a.xyz - p;
    let dist = length(d);
    if (dist < a.w) {
        let f = 1.0 - dist / a.w;
        let nl = max(dot(n, d / max(dist, 1e-3)), 0.0);
        return g.lights[2u * i + 1u].rgb * f * f * (0.35 + 0.65 * nl);
    }
    return vec3<f32>(0.0);
}

// REMASTER ray tracing (#625 phase 5, 09-remaster 9.53.4) [design choice]: the receiver of a light's traced shadow. The
// main view's world and scene-object pixels (`remaster`) pass a live one when render.rs sets `RT_LIGHT_FLAG` (the car
// lights and the scene objects' lamps: `on` bit `RX_SPOT`) or `RT_LAMP_FLAG` (the street lamps: `RX_LAMP`); everything
// else (car bodies, grass, particles, reflection hits, the mirror, the see-through panes) passes `rt_rx_off()` and keeps
// the atlas (`spot_vis`). `n` is the geometric normal turned to the eye, `foot` the pixel's width (m: the colour key's
// level at the caster), `px` the pixel (the jitter's noise), `mask` the casters of the light the surface adds (`RT_CAR`:
// only a car near the way sends a ray, `rt_cars_on`; a street lamp's baked share on the world takes `RT_CAR` too).
struct RtRx {
    n: vec3<f32>,
    foot: f32,
    px: vec2<f32>,
    mask: u32,
    on: u32,
}
const RX_SPOT: u32 = 1u;
const RX_LAMP: u32 = 2u;
fn rt_rx_off() -> RtRx {
    return RtRx(vec3<f32>(0.0), 0.0, vec2<f32>(0.0), 0u, 0u);
}

// How much of a car light, lamp or street lamp at `lp` (ball radius `rad`, the soft edge's size with TAA) reaches `p`: traced
// for a live receiver with `bit` on (casters `mask` but the light's own instance `skip`, `spot_owner`; no ray for a light
// whose `term` on the pixel is under `RT_LIGHT_MIN`; `key` its index in its list), else the atlas `layer` (-1: none) where
// flag 512 says it is drawn
fn light_vis(rx: RtRx, bit: u32, key: u32, layer: f32, p: vec3<f32>, n: vec3<f32>, lp: vec3<f32>, rad: f32, mask: u32, skip: vec2<u32>, term: vec3<f32>) -> f32 {
    if ((rx.on & bit) != 0u) {
        if (lamp_luma(term) < RT_LIGHT_MIN) {
            return 1.0;
        }
        return rt_light_vis(rx, p, lp, rad, mask, skip, lamp_luma(term) >= RT_LIGHT_SOFT_MIN);
    }
    if (layer >= 0.0 && flag(512u)) {
        return spot_vis(u32(layer + 0.5), p, n);
    }
    return 1.0;
}

// The traced scene's instance (kind, id) a car light sits on (render.rs `dynamic_lights`: `spots[4i + 2].w` the car's grid
// slot + 1, or minus 1 + a scene object's index; kind 0 = none)
fn spot_owner(i: u32) -> vec2<u32> {
    return owner_of(g.spots[4u * i + 2u].w);
}

// The (kind, id) a car light's owner code `w` names (`spot_owner`; #798 phase 3: a headlight bounce's too)
fn owner_of(w: f32) -> vec2<u32> {
    if (w > 0.5) {
        return vec2<u32>(RT_CAR, u32(w - 0.5));
    }
    if (w < -0.5) {
        return vec2<u32>(RT_PROP, u32(-w - 0.5));
    }
    return vec2<u32>(0u);
}

// One car light spot (render.rs `dynamic_lights`): the headlight cookie or the tail light's cone, the same falloff and N.L
fn spot_term(i: u32, p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    let a = g.spots[4u * i];
    let d = p - a.xyz;
    let dist = length(d);
    if (dist < a.w && dist > 1e-3) {
        let l = d / dist;
        let axis = g.spots[4u * i + 2u].xyz;
        let z = dot(l, axis);
        if (z > 0.1) {
            let up = g.spots[4u * i + 3u].xyz;
            let x = dot(l, cross(axis, up)) / z;
            let y = dot(l, up) / z;
            let f = 1.0 - dist / a.w;
            let nl = max(dot(n, -l), 0.0);
            let c = g.spots[4u * i + 1u];
            // tail lights: a wide cone, fading out towards the side
            let cone = select(headlight(x, y), smoothstep(0.1, 0.6, z), c.w > 0.5);
            // REMASTER headlight shadows: a car with an atlas layer (`up.w`) blocks its beam (#625 phase 5: or the traced ray,
            // for every car light; only where the light reaches, the ray's cost)
            var vis = 1.0;
            let term = c.rgb * cone * f * f * (0.35 + 0.65 * nl);
            if (any(term > vec3<f32>(0.0))) {
                vis = light_vis(rx, RX_SPOT, i, g.spots[4u * i + 3u].w, p, n, a.xyz, select(RT_HEAD_R, RT_TAIL_R, c.w > 0.5), select(rx.mask, rx.mask | RT_HEAD_CAST, c.w < 0.5 && head_rank(i) < RT_HEAD_WORLD_N), spot_owner(i), term);
            }
            return term * vis;
        }
    }
    return vec3<f32>(0.0);
}

fn dynamic_light(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.env.z + 0.5);
    for (var i = 0u; i < count; i++) {
        sum += point_term(i, p, n);
    }
    let spots = u32(g.spot_n.x + 0.5);
    for (var i = 0u; i < spots; i++) {
        sum += spot_term(i, p, n, rx);
    }
    return sum;
}

// REMASTER local lights (#444 phase 4) [design choice]: `dynamic_light` with each light's term taken as its look on an unlit
// white surface (gamma) and summed in linear light, so two lights add as light does. Gains (stage B, tuned by eye): the car
// lights `g.wlight.w` (`WORLD_LIGHT_GAIN`: a car's two headlights no longer double up, and a light adds less to a dark but
// not black road than it did in gamma, so the beam's hot spot keeps its old brightness), the scene objects' `g.wbal.w`
fn dynamic_light_lin(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    var pts = vec3<f32>(0.0);
    let count = u32(g.env.z + 0.5);
    for (var i = 0u; i < count; i++) {
        pts += lin(point_term(i, p, n));
    }
    var sum = vec3<f32>(0.0);
    let spots = u32(g.spot_n.x + 0.5);
    for (var i = 0u; i < spots; i++) {
        sum += lin(spot_term(i, p, n, rx));
    }
    // REMASTER planted lamp posts (#673): weighed like the spots
    let lamps = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < lamps; i++) {
        if (lamp_world(i)) {
            sum += lin(lamp_term(i, p, n, rx));
        }
    }
    return sum * g.wlight.w + pts * g.wbal.w;
}

// REMASTER lamp shadows: how much of lamp layer `layer` reaches `p` (1 = all). The point moves
// `bias` metres towards the lamp and a little along its normal, so the map's depth needs no
// bias of its own; PCF 3x3 (5x5 at Ultra); no shadow outside the map or past its depth range.
const SPOT_NORMAL_OFFSET: f32 = 0.06;
fn spot_vis(layer: u32, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let lt = sp_u.light[layer];
    // the bias grows with the texel's size at this distance (a fitted map needs little)
    let bias = max(sp_u.p[layer].y, 1.5 * sp_u.q[layer].x * distance(lt.xyz, p));
    let q = p + n * SPOT_NORMAL_OFFSET + normalize(lt.xyz - p) * bias;
    let lp = sp_u.vp[layer] * vec4<f32>(q, 1.0);
    if (lp.w <= 0.0) {
        return 1.0;
    }
    let ndc = lp.xyz / lp.w;
    if (ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    // the fitted window leaves no use for an edge fade: outside it nothing casts
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return 1.0;
    }
    let k = i32(sp_u.q[layer].y);
    var sum = 0.0;
    for (var y = -k; y <= k; y++) {
        for (var x = -k; x <= k; x++) {
            sum += textureSampleCompareLevel(sp_map, sh_samp, uv + vec2<f32>(f32(x), f32(y)) * sp_u.p[layer].z, layer, ndc.z);
        }
    }
    let taps = f32((2 * k + 1) * (2 * k + 1));
    return mix(1.0, sum / taps, sp_u.p[layer].x);
}

// REMASTER lamp shadows on the baked world: it keeps its pool of light, which a car's shadow
// only darkens, by `lamp_n.w` times the lamp's cone and (square-rooted) falloff (an estimate: the bake does not
// say how much of its light is the lamp's [U]). Returns the factor for the colour.
fn lamp_world_shadow(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> f32 {
    var m = 1.0;
    let count = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < count; i++) {
        let b = lamp_block(i, p, n, rx);
        m *= 1.0 - min(b.x * g.lamp_n.w * b.y * b.z, 1.0);
    }
    return m;
}

// REMASTER lamp shadows on the baked world: of street lamp `i` at `p`, x how much a car blocks (1 - vis), y and z its
// weight (the shadow's cone, the sqrt falloff over its reach; apart, so the old products round as before); zero for a planted lamp post (#673: not in the bake, its
// light carries its own shadow, `lamp_world_light`) and outside the reach. The shadow has its own, wider reach and cone
// than the lamp's light: the atlas layer's (SpotU), or with a traced lamp (#625 phase 5) the same from `g.fade.zw` (the
// reach over the light's range, the cone's cosine), only for a lamp whose shadow holds a car (`lamp_cast`).
fn lamp_block(i: u32, p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    if (lamp_world(i)) {
        return vec3<f32>(0.0);
    }
    let a = g.lamps[2u * i];
    let d = p - a.xyz;
    let dist = length(d);
    if ((rx.on & RX_LAMP) != 0u) {
        let range = a.w * g.fade.z;
        if (!lamp_cast(i) || dist >= range || dist <= 1e-3) {
            return vec3<f32>(0.0);
        }
        let cs = g.fade.w;
        let cone = smoothstep(cs, mix(cs, 1.0, 0.3), -d.y / dist);
        let f = sqrt(1.0 - dist / range);
        if (cone * f <= 0.0) {
            return vec3<f32>(0.0);
        }
        return vec3<f32>(1.0 - rt_light_vis(rx, p, a.xyz, RT_LAMP_R, RT_CAR, vec2<u32>(0u), true), cone, f);
    }
    let layer = lamp_slot(i);
    if (layer < 0.0) {
        return vec3<f32>(0.0);
    }
    let k = u32(layer + 0.5);
    let range = sp_u.light[k].w;
    if (dist < range && dist > 1e-3) {
        let cs = sp_u.p[k].w;
        let cone = smoothstep(cs, mix(cs, 1.0, 0.3), -d.y / dist);
        // sqrt: a gentler falloff than the light's own, so the shadow stays strong near the car
        let f = sqrt(1.0 - dist / range);
        return vec3<f32>(1.0 - spot_vis(k, p, n), cone, f);
    }
    return vec3<f32>(0.0);
}

// REMASTER local lights (#444 phase 4 stage B): the lamp share a car's lamp shadow takes, one for all channels (the share's
// luma), so the shadow darkens without a colour of its own
fn lamp_luma(fl: vec3<f32>) -> f32 {
    return dot(fl, vec3<f32>(0.3, 0.59, 0.11));
}

// REMASTER local lights (#444 phase 4): how much of the lamps' light the cars' shadows block at `p` (0 none .. 1 all), the
// shadows' reach and cone as `lamp_world_shadow`'s but without its strength: the caller takes it off the lamps' share
fn lamp_world_block(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> f32 {
    var m = 1.0;
    let count = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < count; i++) {
        let b = lamp_block(i, p, n, rx);
        m *= 1.0 - b.x * b.y * b.z;
    }
    return 1.0 - m;
}

// REMASTER planted lamp posts (#673): render.rs adds `LAMP_WORLD_MARK` (16) to the shadow layer in `.w` of a lamp that
// lights the world too, and (#625 phase 5) `LAMP_CAST_MARK` (32) to a lamp whose traced shadow on the world holds a car.
// `lamp_cast`: lamp `i` has the cast mark; `lamp_world`: it is a planted one; `lamp_slot`: its shadow layer (-1 none).
fn lamp_cast(i: u32) -> bool {
    return g.lamps[2u * i + 1u].w > 23.5;
}
fn lamp_w0(i: u32) -> f32 {
    let w = g.lamps[2u * i + 1u].w;
    return select(w, w - 32.0, w > 23.5);
}
fn lamp_world(i: u32) -> bool {
    return lamp_w0(i) > 7.5;
}
fn lamp_slot(i: u32) -> f32 {
    let w = lamp_w0(i);
    return select(w, w - 16.0, w > 7.5);
}

// REMASTER (#687): the axis of a lamp cone packed as `Globals::lamp_aim` (x, z; y < 0): exactly (0, -1, 0) for a lamp that
// points straight down, and the cone at the unit direction `l` from the lamp
fn lamp_axis(b: vec4<f32>) -> vec3<f32> {
    return vec3<f32>(b.x, -sqrt(max(1.0 - b.x * b.x - b.y * b.y, 0.0)), b.y);
}
fn lamp_cone(i: u32, l: vec3<f32>) -> f32 {
    let b = g.lamp_aim[i];
    return smoothstep(b.w, b.z, dot(l, lamp_axis(b)));
}

// REMASTER street lamps (render.rs `LampLight`, 11-dynamic-shadows.md): a downward cone with the
// same (1 - d/range)^2 falloff and wrapped N.L as the other dynamic lights; a lamp with a shadow
// layer (`lamp_slot`) is multiplied by its visibility. Lamp `i` at `p`.
fn lamp_term(i: u32, p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    let a = g.lamps[2u * i];
    let d = p - a.xyz;
    let dist = length(d);
    if (dist < a.w && dist > 1e-3) {
        let l = d / dist;
        let cone = lamp_cone(i, l);
        let f = 1.0 - dist / a.w;
        let nl = max(dot(n, -l), 0.0);
        // (#625 phase 5: or the traced ray, for every lamp, where its light reaches)
        var vis = 1.0;
        let term = g.lamps[2u * i + 1u].rgb * cone * f * f * (0.35 + 0.65 * nl);
        if (any(term > vec3<f32>(0.0))) {
            vis = light_vis(rx, RX_LAMP, i, lamp_slot(i), p, n, a.xyz, RT_LAMP_R, rx.mask, vec2<u32>(0u), term);
        }
        return term * vis;
    }
    return vec3<f32>(0.0);
}

// Every lamp on a lit object (cars, props, rain, spray, smoke).
fn lamp_light(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < count; i++) {
        sum += lamp_term(i, p, n, rx);
    }
    return sum;
}

// REMASTER planted lamp posts (#673): the lamps that light the world and the grass (`lamp_world`), whose light no bake holds.
fn lamp_world_light(p: vec3<f32>, n: vec3<f32>, rx: RtRx) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < count; i++) {
        if (lamp_world(i)) {
            sum += lamp_term(i, p, n, rx);
        }
    }
    return sum;
}

// REMASTER retro-reflective signs [design choice, 09-remaster 9.14]: a retro-reflector sends
// light back towards its source, so the headlights (spot kind 0) count by how closely the eye
// sits on the light's line (a lobe wider than a real sheet's 1-2 degrees, so the chase camera
// sees the flare too), with the beam's cone, the range falloff and a fade for grazing light.
const RETRO_K: f32 = 60.0;
// reach of the flare in metres: the headlight spots' own 40 m stops short of the signs a driver sees
const RETRO_RANGE: f32 = 140.0;
const RETRO_GAIN: f32 = 1.0;
const RETRO_MAX: f32 = 4.0;
const RETRO_F0: f32 = 0.04;
const RETRO_SHEEN: f32 = 0.6;
fn retro_light(p: vec3<f32>, n: vec3<f32>, vd: vec3<f32>, rx: RtRx) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let spots = u32(g.spot_n.x + 0.5);
    for (var i = 0u; i < spots; i++) {
        let a = g.spots[4u * i];
        let c = g.spots[4u * i + 1u];
        let d = p - a.xyz;
        let dist = length(d);
        if (c.w < 0.5 && dist < RETRO_RANGE && dist > 1e-3) {
            let l = d / dist;
            let axis = g.spots[4u * i + 2u].xyz;
            let z = dot(l, axis);
            if (z > 0.1) {
                let up = g.spots[4u * i + 3u].xyz;
                let cone = headlight_open(dot(l, cross(axis, up)) / z, dot(l, up) / z);
                let f = 1.0 - dist / RETRO_RANGE;
                let lobe = pow(max(dot(-l, vd), 0.0), RETRO_K);
                let enter = smoothstep(0.2, 0.6, abs(dot(n, l)));
                // a car in the beam blocks the flare (beyond the map's reach: unshadowed, APPROX; #625 phase 5: traced, any
                // car or scene object at any distance)
                var vis = 1.0;
                // linear falloff: a reflector keeps its flare at a distance, unlike a lit surface
                let term = c.rgb * cone * f * lobe * enter;
                if (any(term > vec3<f32>(0.0))) {
                    vis = light_vis(rx, RX_SPOT, i, g.spots[4u * i + 3u].w, p, n, a.xyz, RT_HEAD_R, select(rx.mask, rx.mask | RT_HEAD_CAST, head_rank(i) < RT_HEAD_WORLD_N), spot_owner(i), term);
                }
                sum += term * vis;
            }
        }
    }
    return min(sum * RETRO_GAIN, vec3<f32>(RETRO_MAX));
}

// REMASTER headlight cookie [design choice, procedural: no shipped art]: a low beam in the
// lamp's tangent plane (x right, y up, both tan of the angle off the car's forward axis).
// A wide flat pool with a soft edge, a hot spot about 10 m ahead of a lamp 0.5 m up
// (y = -0.05), and a cutoff just above the axis that lets 12 % through (walls and cars
// ahead still catch a little light). The pool's size, the hot spot's strength and the light
// above the cutoff are tuned (`g.head_beam`, #777); volfog.wgsl `headlight` is the copy.
fn headlight(x: f32, y: f32) -> f32 {
    let yc = y + 0.05;
    let b = g.head_beam;
    let e = (x * x) / (b.x * b.x) + (yc * yc) / (b.y * b.y);
    let pool = 1.0 - smoothstep(0.4, 1.0, e);
    let hot = exp(-(x * x) / 0.05 - (yc * yc) / 0.0015);
    let cut = mix(b.w, 1.0, 1.0 - smoothstep(-0.02, 0.03, y));
    return (0.5 * pool + b.z * hot) * cut;
}

// REMASTER the same beam without the cutoff, for retro-reflective signs: a sign face hangs
// above the cutoff line, and real low beams do light signs [design choice]
fn headlight_open(x: f32, y: f32) -> f32 {
    let yc = y + 0.05;
    let b = g.head_beam;
    let h = 1.6 * b.y; // taller than the road's pool (#777: follows its width, height and hot spot)
    let e = (x * x) / (b.x * b.x) + (yc * yc) / (h * h);
    return 0.5 * (1.0 - smoothstep(0.4, 1.0, e)) + b.z * exp(-(x * x) / 0.05 - (yc * yc) / 0.02);
}

// CLASSIC scene objects: the point lights of each object's own cell and its own origin (0x439134 ->
// 0x4353cc), 17 vec4 per object: (origin, count), then (position, range), (rgb, scale) per light
// (render.rs `PropLightGpu`). `prop_of` = the record of each vertex of the props buffer.
@group(0) @binding(11) var<storage, read> prop_myw: array<vec4<f32>>;
@group(0) @binding(12) var<storage, read> prop_of: array<u32>;
// #528 `samp` clamped to the edge, for the layers of polygons within one tile (`layer_clamps`)
@group(0) @binding(13) var samp_clamp: sampler;
const MYW_REC: u32 = 18u;
// the record of the vertex being lit (`vs_main` sets it when `myw_n.y` = 2), -1: `g.myw`, the
// light list of the draw
var<private> prop_rec: i32 = -1;

fn myw_count() -> u32 {
    if (prop_rec >= 0) {
        return u32(prop_myw[u32(prop_rec) * MYW_REC].w + 0.5);
    }
    return u32(g.myw_n.x + 0.5);
}

// CLASSIC: the centreline tint of the scene object being lit (the last row of its record, 0x439134
// multiplies ObjectAmbient and the sun colour by it); 1 for everything else
fn obj_tint() -> vec3<f32> {
    if (prop_rec >= 0) {
        return prop_myw[u32(prop_rec) * MYW_REC + MYW_REC - 1u].rgb;
    }
    return vec3<f32>(1.0);
}

fn myw_pos(i: u32) -> vec4<f32> {
    if (prop_rec >= 0) {
        return prop_myw[u32(prop_rec) * MYW_REC + 1u + 2u * i];
    }
    return g.myw[2u * i];
}

fn myw_col(i: u32) -> vec4<f32> {
    if (prop_rec >= 0) {
        return prop_myw[u32(prop_rec) * MYW_REC + 2u + 2u * i];
    }
    return g.myw[2u * i + 1u];
}

// MYW point light strength (0x4353cc): k = (1 - d/range)^2 * LightIntensity * intensity, above
// 0.4 -> 0.4, a negative k (a light that darkens) x 0.25. `b` = LightIntensity * intensity.
fn myw_k(b: f32, range: f32, d: f32) -> f32 {
    var f = 0.0;
    if (range > 1.0 && d <= range) {
        f = 1.0 - d / range;
    }
    let k = min(f * f * b, 0.4);
    return select(k, k * 0.25, k < 0.0);
}

// CLASSIC: the lights of the object's cell (0x42ce44), light direction and eye taken from the
// object's origin `o`: N.L, plus (N.L + (R.E)^4 * SpecularFactor) for positive lights when
// R.E > 0.5, R = 2 (N.L) N - L, times the light's colour * k.
fn myw_object(n: vec3<f32>, o: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let e = normalize(g.cam_pos.xyz - o);
    let count = myw_count();
    for (var i = 0u; i < count; i++) {
        let a = myw_pos(i);
        let b = myw_col(i);
        let d = a.xyz - o;
        let dist = length(d);
        let l = d / max(dist, 1e-3);
        let nl = dot(n, l);
        if (nl > 0.0) {
            var s = nl;
            if (b.w > 0.0) {
                let rs = dot(2.0 * nl * n - l, e);
                if (rs > 0.5) {
                    s += rs * rs * rs * rs * g.sun.w;
                }
            }
            sum += s * myw_k(b.w, a.w, dist) * b.rgb;
        }
    }
    return sum;
}

// REMASTER: the same lights per pixel (true distance and direction from the surface point),
// the (R.E)^4 cut-off lobe replaced by the smooth Blinn-Phong of `object_light_pp`.
fn myw_light_pp(n: vec3<f32>, p: vec3<f32>, vd: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.myw_n.x + 0.5);
    for (var i = 0u; i < count; i++) {
        let a = g.myw[2u * i];
        let b = g.myw[2u * i + 1u];
        let d = a.xyz - p;
        let dist = length(d);
        let l = d / max(dist, 1e-3);
        let nl = dot(n, l);
        if (nl > 0.0) {
            var s = nl;
            if (b.w > 0.0) {
                s += pow(max(dot(n, normalize(l + vd)), 0.0), PP_SHINE) * (PP_SHINE + 8.0) / 12.0 * g.sun.w;
            }
            sum += s * myw_k(b.w, a.w, dist) * b.rgb;
        }
    }
    return sum;
}

// The even light of a polygon (the software path's 0x42d044): ObjectAmbient plus 1.5 x the colours of the
// cell's point lights (k as `myw_k`, measured from `o`), no sun and no N.L, clamped to 0..1. The software
// renderer lights env-mapped scene-object polygons and, with Flat car shading, every polygon of a lit object this
// way; Classic follows the D3D path instead (`d3d_light`, #458 / #459), REMASTER keeps it (`prop_env_light`).
fn flat_light(o: vec3<f32>) -> vec3<f32> {
    return clamp(even_light(o), vec3<f32>(0.0), vec3<f32>(1.0));
}

// `flat_light` before its clamp: ObjectAmbient x t + 1.5 x the cell's point lights
fn even_light(o: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = myw_count();
    for (var i = 0u; i < count; i++) {
        let a = myw_pos(i);
        let b = myw_col(i);
        sum += myw_k(b.w, a.w, distance(a.xyz, o)) * b.rgb;
    }
    return g.ambient.rgb * obj_tint() + 1.5 * sum;
}

// CLASSIC 0x43eb98 (cars, wheels: draw mode 4) / 0x43ecfc (scene objects: draw mode 2): the D3D renderer's light of an
// object vertex (05-formats "Object polygons, D3D path"): 1.4 x ObjectAmbient x t + the cell's point lights with N.L > 0,
// each (1.5 N.L + `spec` (R.E)^4 when the light is positive and R.E > 0.5) x its colour x k, R = 2 (N.L) N - L; `spec` =
// `D3D_SPEC` (mode 4) or `D3D_SPEC_PROP` (mode 2). No sun term and no clamp (unlike the software 0x42ce44). Light
// direction and eye from the object's origin `o`, as `myw_object`.
fn d3d_light(n: vec3<f32>, o: vec3<f32>, spec: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let e = normalize(g.cam_pos.xyz - o);
    let count = myw_count();
    for (var i = 0u; i < count; i++) {
        let a = myw_pos(i);
        let b = myw_col(i);
        let d = a.xyz - o;
        let dist = length(d);
        let l = d / max(dist, 1e-3);
        let nl = dot(n, l);
        if (nl > 0.0) {
            var s = D3D_DIFFUSE * nl;
            if (b.w > 0.0) {
                let rs = dot(2.0 * nl * n - l, e);
                if (rs > 0.5) {
                    s += spec * rs * rs * rs * rs;
                }
            }
            sum += s * myw_k(b.w, a.w, dist) * b.rgb;
        }
    }
    return D3D_AMBIENT * g.ambient.rgb * obj_tint() + sum;
}

// CLASSIC 0x43eb98 constants: ambient 1.4 (0x4d36cd), diffuse 1.5 (0x4d36dd), highlight 4 (0x4d36d5). 0x43ecfc has the
// same ambient and diffuse (0x4d36ed, 0x4d36f5) and its highlight unscaled (`D3D_SPEC_PROP`); both cut R.E at 0.5
const D3D_AMBIENT: f32 = 1.4;
const D3D_DIFFUSE: f32 = 1.5;
const D3D_SPEC: f32 = 4.0;
const D3D_SPEC_PROP: f32 = 1.0;
// CLASSIC 0x43faac mode 4: a textured car face's base is 120 x ObjectBrightness (0x4d370d), not its face byte
const D3D_TEX_FACE: f32 = 120.0 / 255.0;
// CLASSIC 0x43faac mode 4: the k of `colour = (base + k L) L` in bytes, env paint and textured faces (0x440888,
// 0x440ac1); other Gouraud faces take 1 (0x440b11)
const D3D_K: f32 = 50.0;
// CLASSIC 0x43faac mode 2: a textured scene-object face's base is 200 x ObjectBrightness (0x4d3715)
const D3D_PROP_TEX_FACE: f32 = 200.0 / 255.0;
// CLASSIC: `VsOut.env` of a D3D env polygon vertex (Reflection car paint, env-mapped scene objects): `fs_main`
// MODULATEs it with the plain env texel (no 3DAccBrightness, #458)
const D3D_ENV: f32 = 11.0;

// REMASTER: the env-mapped scene object's light: from the object's origin when it has its own record,
// else from the vertex [APPROX]
fn prop_env_light(vertex: vec3<f32>) -> vec3<f32> {
    var o = vertex;
    if (prop_rec >= 0) {
        o = prop_myw[u32(prop_rec) * MYW_REC].xyz;
    }
    return flat_light(o);
}

// CLASSIC: the env texture's coordinates of an env-mapped scene-object vertex (0x433354 / 0x434080):
// texel = S (0.5 + 0.2475 (n + s)), n the normal in view space, s the screen position in half
// widths from the centre (x right, y up, both over the half *width*), each clamped to the image
// (0..255). The image is square, so these are uv. `v_sign` 1 = the original's (#451): rows grow with n.y + s.y (y up),
// so up-facing faces take the picture's lower half, where the env_*.iff have their bright clouds (pixmatch track 8:
// the ASC's roof and rear window match only this way). REMASTER keeps -1 (its blend was tuned on it).
// `f` = 0.2475 in the software builders (REMASTER), 0.2495 in the D3D converter (0x4402f3, CLASSIC env polygons).
// CLASSIC Glenz (#549): the Reflection map UV of an env vertex, 3.1 0x458a93..0x458d5a, in the object's own MYO frame (p the
// vertex, n its normal, eye the camera): the eye ray reflected meets the ellipsoid x² + y² + z²/2 = 5.5² at h (far root);
// u = 0.1945 (π/2 - acos series of -h.x/5.5 + 1) with the binary's x⁷ term, v = 0.1945 h.z (±5) + 0.03 odo; no hit: odo.
// The same as render.rs `glenz_uv` (the scene objects' copy, on the CPU): change both.
fn glenz_uv(p: vec3<f32>, n: vec3<f32>, eye: vec3<f32>, odo: f32) -> vec2<f32> {
    let e = eye - p;
    let r = 2.0 * dot(n, e) * n - e;
    let a = r.x * r.x + r.y * r.y + 0.5 * r.z * r.z;
    if (a <= 0.0) {
        return vec2<f32>(odo);
    }
    let b = 2.0 * (r.x * p.x + r.y * p.y + 0.5 * r.z * p.z) / a;
    let c = p.x * p.x + p.y * p.y + 0.5 * p.z * p.z - 30.25;
    let d = 0.25 * b * b - c / a;
    let t = -0.5 * b + sqrt(max(d, 0.0));
    if (d < 0.0 || t < 0.0) {
        return vec2<f32>(odo);
    }
    let h = p + t * r;
    let x = -h.x / 5.5;
    let x2 = x * x;
    let s = x * (1.0 + x2 * (1.0 / 6.0 + x2 * (0.075 + x2 * 0.44642857)));
    return vec2<f32>(0.1945 * (1.5707964 - s + 1.0), clamp(0.1945 * h.z, -5.0, 5.0) + 0.03 * odo);
}

fn prop_env_uv(n_world: vec3<f32>, clip: vec4<f32>, v_sign: f32, f: f32) -> vec2<f32> {
    let nv = normalize((g.view * vec4<f32>(n_world, 0.0)).xyz);
    let s = clip.xy / clip.w;
    let uv = vec2<f32>(0.5 + f * (nv.x + s.x), 0.5 + v_sign * f * (nv.y + s.y * g.cam_pos.w));
    return clamp(uv, vec2<f32>(0.0), vec2<f32>(255.0 / 256.0));
}

// REMASTER: the software path's per-vertex object light (0x42ce44: ambient + max(0, N.L) x sun + the MYW point
// lights, clamped to 0..1 per channel; the sun has no highlight) with the ambient term and the share of the sun
// given (`sky_ambient`, `local_sun`)
fn object_light_amb(n: vec3<f32>, world: vec3<f32>, amb: vec3<f32>, sun: f32) -> vec3<f32> {
    let k = max(dot(n, g.sun_dir.xyz), 0.0) * sun;
    var o = select(world, g.model[3].xyz, g.myw_n.y > 0.5);
    if (prop_rec >= 0) {
        o = prop_myw[u32(prop_rec) * MYW_REC].xyz;
    }
    let tint = obj_tint();
    return clamp(amb * tint + k * g.sun.rgb * tint + myw_object(n, o), vec3<f32>(0.0), vec3<f32>(1.0));
}

// REMASTER sky ambient (09-remaster 9.32) [design choice]: the ambient light of a lit object from the
// sky dome's irradiance (L2 spherical harmonics, already scaled to the luminance of ObjectAmbient),
// gamma-encoded like the rest of the object light. The normal is turned into the image's frame by
// the dome's turn (fog3.y), the same turn `dome_radiance` applies. Without a dome: `ambient`.
// REMASTER rain lightning (#201 phase 7, lightning.rs) [design choice]: `g.gain.w` is the flash of this moment (0 = none:
// every term below is skipped then, so a dry race and a wet one between the strikes are drawn as before). The flash is a
// cold white. It multiplies the dome (and its reflections in the wet road and the water), lights the cloud bases from
// below, and adds to the ambient of the cars and props, to the baked world (a little more on the faces that look up) and
// to the rain streaks.
const STORM_TINT: vec3<f32> = vec3<f32>(0.85, 0.9, 1.0);
const STORM_DOME: f32 = 0.6;
const STORM_CLOUD: f32 = 0.5;
const STORM_BAND: f32 = 1.5;
const STORM_AMBIENT: f32 = 0.35;
const STORM_WORLD: f32 = 0.25;
const STORM_RAIN: f32 = 0.9;

// REMASTER rain lightning (#810 phase 2) [design choice, the idea after Shadertoy WscyWB, no code taken]: the glow lit in
// the clouds round where the bolt leaves them (sheet lightning: a spot that wanders with each flicker), towards `d`. A power
// law in the angle from `g.storm_glow.xyz`, (STORM_GLOW_R / (a + STORM_GLOW_R))^STORM_GLOW_POW, times the strength, in a cold
// tint; linear radiance before the exposure. The angle counts STORM_GLOW_FLAT times up and down, so the glow spreads along
// the cloud deck (a round one read as a sun behind the clouds). The Dynamic sky takes STORM_GLOW_CLOUD of it where its clouds are thick and
// STORM_GLOW_AIR in clear air (`fs_sky_dynamic`); the dome (the HDRI sky, every reflection of a dome) is multiplied by 1 +
// STORM_GLOW_HDRI of it (`dome_radiance`: the photo's own clouds light up, an added glow was lost on them). Callers test `g.storm_glow.w > 0.0` first, so a frame with no flash runs the old expressions.
const STORM_GLOW_TINT: vec3<f32> = vec3<f32>(0.75, 0.82, 1.0);
const STORM_GLOW_R: f32 = 0.3;
const STORM_GLOW_POW: f32 = 2.0;
const STORM_GLOW_FLAT: f32 = 2.0;
const STORM_GLOW_CLOUD: f32 = 2.0;
const STORM_GLOW_AIR: f32 = 0.3;
const STORM_GLOW_HDRI: f32 = 20.0;

fn storm_glow_at(d: vec3<f32>) -> vec3<f32> {
    let e = d - g.storm_glow.xyz;
    let a = length(vec3<f32>(e.x, e.y * STORM_GLOW_FLAT, e.z));
    return STORM_GLOW_TINT * (g.storm_glow.w * pow(STORM_GLOW_R / (a + STORM_GLOW_R), STORM_GLOW_POW));
}

// The Dynamic sky's storm deck is flat, and a smooth glow on it reads as a sun behind fog: `fs_sky_dynamic` breaks it into
// lumps of cloud lit from inside (three octaves of value noise fixed to the sky, flattened like the deck, STORM_GLOW_LUMP
// cells across a radian; STORM_GLOW_LUMPS how much of the glow they take: 0 smooth). Only while a flash is on.
const STORM_GLOW_LUMP: f32 = 7.0;
const STORM_GLOW_LUMPS: f32 = 0.85;

fn storm_glow_lumps(d: vec3<f32>) -> f32 {
    let p = vec3<f32>(d.x, d.y * STORM_GLOW_FLAT, d.z) * STORM_GLOW_LUMP;
    let n = 0.5 * grime_noise(p) + 0.3 * grime_noise(p * 2.03 + 17.0) + 0.2 * grime_noise(p * 4.11 + 41.0);
    return mix(1.0, 2.0 * smoothstep(0.3, 0.7, n), STORM_GLOW_LUMPS);
}

fn storm_ambient() -> vec3<f32> {
    return STORM_TINT * (STORM_AMBIENT * g.gain.w);
}

fn sky_ambient(n: vec3<f32>) -> vec3<f32> {
    if (g.sky_sh[0].w < 0.5) {
        return g.ambient.rgb + storm_ambient();
    }
    let c = cos(g.fog3.y);
    let s = sin(g.fog3.y);
    let d = vec3<f32>(n.x * c + n.z * s, n.y, n.z * c - n.x * s);
    var e = g.sky_sh[0].rgb + g.sky_sh[1].rgb * d.y + g.sky_sh[2].rgb * d.z + g.sky_sh[3].rgb * d.x;
    e += g.sky_sh[4].rgb * (d.x * d.y) + g.sky_sh[5].rgb * (d.y * d.z) + g.sky_sh[6].rgb * (3.0 * d.z * d.z - 1.0);
    e += g.sky_sh[7].rgb * (d.x * d.z) + g.sky_sh[8].rgb * (d.x * d.x - d.y * d.y);
    return pow(max(e, vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA)) + storm_ambient();
}

// REMASTER local light (#83) [design choice]: the ambient of a lit object at `p` from the probe
// volume, `lin(sky) * vis(n) + bounce(n)` gamma-encoded like `sky_ambient` (`sky`, returned as
// it is outside the bricks). The probes hold L1 terms folded like `sky_ambient`'s (probes.rs
// `Probe`); the border probes are in both bricks, so the hardware trilinear needs no seams.
const IRR_BRICK: f32 = 8.0;
const IRR_STEP: f32 = 2.0;
const IRR_SIDE: f32 = 5.0;
const IRR_SLOTS: u32 = 32u;
// The atlas coordinates of `p` in its brick's slot (.w = 1), .w = 0 outside the bricks.
fn local_uvw(p: vec3<f32>) -> vec4<f32> {
    let bf = floor(p / IRR_BRICK);
    let b = vec3<i32>(bf) - vec3<i32>(g.local_box.xyz);
    let dim = vec3<i32>(textureDimensions(irr_index));
    if (any(b < vec3<i32>(0)) || any(b >= dim)) {
        return vec4<f32>(0.0);
    }
    let slot = textureLoad(irr_index, b, 0).r;
    if (slot == 0u) {
        return vec4<f32>(0.0);
    }
    let k = slot - 1u;
    let corner = vec3<f32>(f32(k % IRR_SLOTS), f32((k / IRR_SLOTS) % IRR_SLOTS), f32(k / (IRR_SLOTS * IRR_SLOTS))) * IRR_SIDE;
    let f = clamp((p - bf * IRR_BRICK) / IRR_STEP, vec3<f32>(0.0), vec3<f32>(IRR_SIDE - 1.0));
    return vec4<f32>(corner + 0.5 + f, 1.0);
}

fn local_ambient(n: vec3<f32>, p: vec3<f32>, sky: vec3<f32>) -> vec3<f32> {
    if (g.local.x <= 0.0) {
        return sky;
    }
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return sky;
    }
    let size = vec3<f32>(textureDimensions(irr_atlas));
    let uvw = at.xyz / size;
    let q = vec3<f32>(0.0, 0.0, 0.25);
    let vis = textureSampleLevel(irr_atlas, samp, uvw, 0.0);
    let r = textureSampleLevel(irr_atlas, samp, uvw + q, 0.0);
    let gg = textureSampleLevel(irr_atlas, samp, uvw + 2.0 * q, 0.0);
    let bb = textureSampleLevel(irr_atlas, samp, uvw + 3.0 * q, 0.0);
    let d = vec4<f32>(1.0, n.y, n.z, n.x);
    let v = clamp(dot(vis, d), 0.0, 1.0);
    let bounce = max(vec3<f32>(dot(r, d), dot(gg, d), dot(bb, d)), vec3<f32>(0.0));
    let lin = pow(sky, vec3<f32>(GAMMA)) * mix(1.0, v, g.local.z) + bounce * g.local.y;
    let out = pow(lin, vec3<f32>(1.0 / GAMMA));
    // fading in after a background bake (render.rs LOCAL_FADE)
    if (g.local.x < 1.0) {
        return mix(sky, out, g.local.x);
    }
    return out;
}

// REMASTER local light (#192) [design choice]: the share of the sun that reaches a lit object
// at `p` past the world (tunnels, bridges), baked per probe towards the view's sun (probes.rs
// `Probe::sun`); 1 outside the bricks and with the option off (`g.local.x`: the lighting of lit
// objects only; the shelter's uses go through `local_sun_raw`). The Remaster sun shadow map
// casts only the cars.
fn local_sun(p: vec3<f32>) -> f32 {
    if (g.local.x <= 0.0) {
        return 1.0;
    }
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return 1.0;
    }
    let s = textureSampleLevel(irr_sun, samp, at.xyz / vec3<f32>(textureDimensions(irr_sun)), 0.0).r;
    return mix(1.0, s, min(g.local.x, 1.0));
}

// REMASTER shelter (#641) [design choice, re-notes/09-remaster.md 9.47.8]: the probe volume is bound for the rain's
// shelter, the car shadow on the world, lightning and particle light (`g.local.w`: Local light on, a wet race, or the world's sun shadows (#668);
// fading in like `x`). Off, every use below returns 1 and its caller keeps its old expression.
fn probe_on() -> bool {
    return g.local.w > 0.0;
}

// A place counts as fully open from this share of the sky straight above (`Probe::open`) up [design choice]: a thin
// gantry or a canopy's edge high over the road blocks part of the cone, but the wind blows the rain under it; only
// real cover (a tunnel, a bridge, a roof) keeps it off. Lower = less is sheltered.
const SHELTER_OPEN_FULL: f32 = 0.5;

// The baked (sun share, open sky above) at `p`, (1, 1) outside the bricks or with the volume off; y is the shelter's
// (`SHELTER_OPEN_FULL` and up read as 1).
fn local_shelter(p: vec3<f32>) -> vec2<f32> {
    let s = local_shelter_auto(p);
    // REMASTER cover boxes (#649): a box's Rain setting over the automatic open share
    if (g.cover_n.x < 0.5) {
        return s;
    }
    return vec2<f32>(s.x, cover_mix(p, s.y, 0u));
}

// `local_shelter` from the probes alone (#641)
fn local_shelter_auto(p: vec3<f32>) -> vec2<f32> {
    if (!probe_on()) {
        return vec2<f32>(1.0);
    }
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return vec2<f32>(1.0);
    }
    let s = textureSampleLevel(irr_sun, samp, at.xyz / vec3<f32>(textureDimensions(irr_sun)), 0.0).rg;
    let open = clamp(s.y / SHELTER_OPEN_FULL, 0.0, 1.0);
    return mix(vec2<f32>(1.0), vec2<f32>(s.x, open), min(g.local.w, 1.0));
}

// How open `p` is to the rain (probes.rs `Probe::open`, the share of the sky straight above that no face covers, over
// `SHELTER_OPEN_FULL`): 0 in a tunnel or under a roof, 1 in the open, outside the bricks and with the volume off.
fn local_open(p: vec3<f32>) -> f32 {
    return local_shelter(p).y;
}

// The share of the sun that reaches `p` past the world (`Probe::sun`), for what the Local light option does not
// light: the baked world's car shadows and the particles.
fn local_sun_raw(p: vec3<f32>) -> f32 {
    return local_shelter_auto(p).x;
}

// The sky's share of the light at `p` towards unit `n` (the probes' visibility term), 1 outside the bricks and with
// the volume off.
fn local_sky(p: vec3<f32>, n: vec3<f32>) -> f32 {
    if (!probe_on()) {
        return 1.0;
    }
    let at = local_uvw(p);
    if (at.w < 0.5) {
        return 1.0;
    }
    let vis = textureSampleLevel(irr_atlas, samp, at.xyz / vec3<f32>(textureDimensions(irr_atlas)), 0.0);
    let v = clamp(dot(vis, vec4<f32>(1.0, n.y, n.z, n.x)), 0.0, 1.0);
    return mix(1.0, v, min(g.local.w, 1.0));
}

// REMASTER Dynamic sky light (#439 phase 3, cumulus.wgsl `cs_shadow`) [design choice]: what the clouds let through
// of the sun over the ground round the camera, marched each frame; 0 everywhere but a view of the Dynamic sky with
// clouds (`cloud_on`). Every use sits behind `cloud_on()`, so the other views run their old expressions.
@group(0) @binding(14) var cloud_shade: texture_2d<f32>;

fn cloud_on() -> bool {
    return g.sky_shade[0].z > 0.0;
}

// what reaches `p` (1 = all): a point at another height than the map's shares the sun's way with the ground point
// along the sun; 1 outside the map
fn cloud_sun(p: vec3<f32>) -> f32 {
    let q = p.xz + g.sky_shade[1].xy * (p.y - g.sky_shade[0].w);
    let uv = (q - g.sky_shade[0].xy) * g.sky_shade[0].z;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return 1.0;
    }
    return textureSampleLevel(cloud_shade, samp, uv, 0.0).r;
}

// (#798 phase 2c) the same lookup of the map's g: how much of the sun *disc* shows through the clouds at `p` (full
// extinction, the cirrus' veil as the sky's disc has it; `cloud_sun`'s r keeps the forward-scattered light a diffuse surface
// still gets). What a mirror image of the sun, the glass glare and the panes' glint, is made of. 1 outside the map
fn cloud_disc(p: vec3<f32>) -> f32 {
    let q = p.xz + g.sky_shade[1].xy * (p.y - g.sky_shade[0].w);
    let uv = (q - g.sky_shade[0].xy) * g.sky_shade[0].z;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return 1.0;
    }
    return textureSampleLevel(cloud_shade, samp, uv, 0.0).g;
}

// the sun's share at a lit object (cars, props) and at the baked world (a gentle tint: its light is baked)
fn cloud_lit(p: vec3<f32>) -> f32 {
    return mix(1.0, cloud_sun(p), g.sky_shade[1].z);
}

fn cloud_world(p: vec3<f32>) -> f32 {
    return mix(1.0, cloud_sun(p), g.sky_shade[1].w);
}

// the baked world's light where `vis` of the sun reaches it, without the car shadow map (fs_remaster's darkening by
// the sun's share)
fn cloud_world_dark(vis: f32) -> f32 {
    let luma = vec3<f32>(0.3, 0.59, 0.11);
    let sun = dot(g.sun.rgb, luma);
    let share = sun / (sun + dot(g.ambient.rgb, luma) + 1e-3);
    return 1.0 - (1.0 - vis) * min(share * SHADOW_SHARE_GAIN, SHADOW_WORLD);
}

// REMASTER Dynamic sky, the sun's hue on the world (#856, render.rs `sun_hue_weight`, 09-remaster) [design choice]: the sun's
// part `s` of a baked light (what the sun's shadow takes away) in the sun's own hue (`g.sun`, which the sun beams take too),
// its luma kept, by the strength `g.glow.y`: the 1998 bake lit Olympos' sunlit road green-white under a gold sun
fn sun_hue_k(s: vec3<f32>) -> vec3<f32> {
    let luma = vec3<f32>(0.3, 0.59, 0.11);
    let h = g.sun.rgb / max(dot(g.sun.rgb, luma), 1e-4);
    return mix(s, h * dot(s, luma), g.glow.y);
}

// REMASTER light split (#444 phases 2, 3; lightsplit.rs, 09-remaster 9.48) [design choice]: a baked colour (the world, the
// fill, the water bed, the tree models, the grass shells and blades) whose vertices carry shares (`sun.a` = 1) and a gain
// that is not 1 (`g.split`: x the ambient rest, y the directional light, z the lamps); all gains at 1 = the bake as it is,
// and every caller skips the step
fn split_on(sun: vec4<f32>) -> bool {
    return sun.a > 0.5 && (any(g.split.xyz != vec3<f32>(1.0)) || g.day.r > 0.0);
}

// the gain on the directional share per channel: `g.split.y`, coloured by a placed sun (#444 phase 7, `g.day`)
fn split_sun_gain() -> vec3<f32> {
    if (g.day.r > 0.0) {
        return g.split.y * g.day.rgb;
    }
    return vec3<f32>(g.split.y);
}

// the gain on the ambient rest per channel: `g.split.x`; on a night track's day side (#444 phase 7 stage D, `day_world_on`)
// white balanced by the lift (the track's ambient colour divided out, `g.wbal`, its luma kept): the night's tinted ambient
// becomes the day's grey
fn split_rest_gain() -> vec3<f32> {
    if (g.day_sun.w > 0.0) {
        let bal = g.wbal.rgb / max(dot(g.wbal.rgb, vec3<f32>(0.3, 0.59, 0.11)), 1e-3);
        return g.split.x * mix(vec3<f32>(1.0), bal, g.day_sun.w);
    }
    return vec3<f32>(g.split.x);
}

// what is left of the baked colour: each share times its gain
fn split_k(fs: vec3<f32>, fl: vec3<f32>) -> vec3<f32> {
    let k = vec3<f32>(1.0) - fs * (vec3<f32>(1.0) - split_sun_gain()) - fl * (1.0 - g.split.z) - (vec3<f32>(1.0) - fs - fl) * (vec3<f32>(1.0) - split_rest_gain());
    return max(k, vec3<f32>(0.0));
}

// REMASTER storm light (#444 phase 3 stage B, render.rs `storm_light`, 09-remaster 9.48) [design choice]: in a wet race a
// baked colour with shares takes the weather through them (`split_storm_k`) instead of the Dynamic sky's even cloud tint
// (`cloud_world`) and the flat lightning add; fragments without shares (self-lit corners) keep the old paths.
fn storm_on(sun: vec4<f32>) -> bool {
    return g.storm.x > 0.5 && sun.a > 0.5;
}

// REMASTER night versions (#444 phase 5, render.rs `night_light`, 09-remaster 9.48) [design choice]: a track drawn darker than
// its own night; its shares are dimmed by `g.split` already, here the light that is not lamp light turns blue (`g.night.rgb`)
// and a texture painted lit glows (`NIGHT_LIT` by `g.night.w`). Off (all 0) at the track's own night.
fn night_on() -> bool {
    return g.night.w > 0.0;
}

// the brightness a texture painted lit takes at full night (times its texel)
const NIGHT_LIT: f32 = 1.0;

// REMASTER #663 the strength of a pack texture's night glow map (`NAME_e.png`) at full night: its colour times this, added
// as the window's own light (no shadow, no texel)
const NIGHT_EMIT: f32 = 1.0;

// `c` of a fragment with shares (`sun.a` the interpolated flag) whose lamp part is `lp`: the rest tinted
fn night_tint(c: vec3<f32>, lp: vec3<f32>, sun_a: f32) -> vec3<f32> {
    let l = min(lp, c);
    return mix(c, l + (c - l) * g.night.rgb, clamp(sun_a, 0.0, 1.0));
}

// the share of the sun the Dynamic sky's clouds let through to `p`, at the storm's strength (1 without clouds)
fn storm_cloud(p: vec3<f32>) -> f32 {
    if (cloud_on() && g.storm.z > 0.0) {
        return mix(1.0, cloud_sun(p), g.storm.z);
    }
    return 1.0;
}

// The lightning flash's light on the ambient share (the cold `STORM_TINT`, more on faces that look up, as much as `sky`, the
// face's share of the open sky, so tunnels stay dark): relative to that share, so bright faces flash and dark ones stay
// dark, and the hue is kept.
const STORM_WORLD_FLASH: f32 = 0.6;

fn storm_flash(n: vec3<f32>, sky: f32) -> vec3<f32> {
    return STORM_TINT * (STORM_WORLD_FLASH * g.gain.w * (0.5 + 0.5 * n.y) * sky);
}

// `split_k` in the storm: the sun share times the clouds at `p` (`cloud`, `storm_cloud`), the ambient rest plus the flash
// (`flash`, `storm_flash`). Under the Dynamic sky no lighter than its dry clouds' even tint at `p` (`cloud_world_dark`): a
// face that holds little of the sun share would otherwise come out lighter in the rain than in the dry (the walls of the
// night tracks); the flash comes on top [design choice]
fn split_storm_k(fs: vec3<f32>, fl: vec3<f32>, p: vec3<f32>, cloud: f32, flash: vec3<f32>) -> vec3<f32> {
    let rest = max(vec3<f32>(1.0) - fs - fl, vec3<f32>(0.0));
    var k = max(fs * (split_sun_gain() * cloud) + fl * g.split.z + rest * split_rest_gain(), vec3<f32>(0.0));
    if (cloud_on()) {
        k = min(k, vec3<f32>(cloud_world_dark(cloud_world(p))));
    }
    return k + rest * flash;
}

// REMASTER local lights (#444 phase 4, 09-remaster 9.48) [design choice]: a baked colour with shares (`sun.a` = 1) takes the
// dynamic lights through `world_lit` when the switch is on (`g.wlight.x`); off, every caller keeps the gamma-space add
fn wl_on(sun: vec4<f32>) -> bool {
    return g.wlight.x > 0.5 && sun.a > 0.5;
}

// The colour a dynamic light takes on a baked surface: the hue of the corner colour `col`, white balanced against the
// track's ambient colour (`g.wbal`), its largest channel 1, by `g.wlight.y` (0 = white, as before). The brightness is not
// used (the bake's hand edits and unexplained shade are in it). Stage B [design choice]: the shares do not take their light
// out per channel: RedRock's fit puts more red in the lamps than its grey road holds and turned the road cyan (a share's
// luma would cancel in the hue).
fn world_tint(col: vec3<f32>) -> vec3<f32> {
    let m = col * g.wbal.rgb;
    let top = max(m.r, max(m.g, m.b));
    let hue = select(vec3<f32>(1.0), m / max(top, 1e-4), top > 1e-3);
    return mix(vec3<f32>(1.0), hue, g.wlight.y);
}

// The baked colour `c` (gamma) with the dynamic lights `light` (linear, `dynamic_light_lin`) on the surface colour `tint`:
// summed in linear light, so a light adds as much to a lit stretch as to a dark one and two lights add up, back in gamma
// (the texel multiplies after, as before). On a black surface a light at gain 1 (`dynamic_light_lin`) looks as it did added
// in gamma.
fn world_lit(c: vec3<f32>, tint: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    return pow(lin(c) + lin(tint) * light, vec3<f32>(1.0 / GAMMA));
}

// REMASTER time of day, night tracks by day (#444 phase 7 stage D, render.rs `day_world`, 09-remaster 9.48) [design choice]:
// on a night track's day side the scenery takes the time's sun and the day sky in linear light (`world_lit`), on the corner's
// material: the hue of its ambient rest (`col` times the rest share, white balanced like `world_tint`, its largest channel
// 1; white where the rest is too dark to tell), as the texel multiplies after. Off (`g.day_sun.w` 0) everywhere else.
fn day_world_on() -> bool {
    return g.day_sun.w > 0.0;
}

fn day_tint(col: vec3<f32>, fs: vec3<f32>, fl: vec3<f32>) -> vec3<f32> {
    let m = col * max(vec3<f32>(1.0) - fs - fl, vec3<f32>(0.0)) * g.wbal.rgb;
    let top = max(m.r, max(m.g, m.b));
    let hue = select(vec3<f32>(1.0), m / max(top, 1e-4), top > 1e-3);
    return mix(vec3<f32>(1.0), hue, smoothstep(0.02, 0.08, top));
}

// The day light at a world fragment (linear, for `world_lit`): the sun on normal `n` past `shade` (car and world shadows,
// clouds), the sky's irradiance towards `n` times the face's share of the open sky (the probes). [APPROX] the bake's
// authored shade is not taken: on the night tracks the fit leaves many open roads no ambient part (all their light is the
// city's from above and the lamps'), so it cannot tell shade from light.
fn day_light(p: vec3<f32>, n: vec3<f32>, shade: f32) -> vec3<f32> {
    let sun = g.day_sun.rgb * (max(dot(n, g.sun_dir.xyz), 0.0) * shade);
    let sky = lin(sky_ambient(n)) * (g.day_sky.x * local_sky(p + n * 0.5, n));
    return sun + sky;
}

// REMASTER time of day (#444 phase 8, `sky_dyn::TimeTune::day_neutral`): the light a world fragment keeps from the bake by
// day (`c` before the texel: the rest share and what the gains left of the others, white balanced over the whole world by
// `split_rest_gain`), turned `g.day_sky.z` of the way to its own grey; the day's sun and sky are added after it in their
// own colours (`day_light`)
fn day_neutral(c: vec3<f32>) -> vec3<f32> {
    return mix(c, vec3<f32>(dot(c, vec3<f32>(0.3, 0.59, 0.11))), g.day_sky.z);
}

// What a lit window (a texture painted lit, a self-lit corner: `w` 1) keeps of its glow by day; a lamp head (`lamp` 1, #745)
// keeps `g.day_sky.w` of it
fn day_glass(w: f32, lamp: f32) -> f32 {
    return mix(1.0, mix(g.day_sky.y, g.day_sky.w, lamp), clamp(w, 0.0, 1.0) * g.day_sun.w);
}

// The normal the dynamic lights take on a world fragment with shares: the smoothed one (`snormal`), with a texture pack's
// normal map bent by the smoothing as it bends the face normal [APPROX]; the face's where there is none
fn world_light_normal(sn: vec3<f32>, n0: vec3<f32>, nn: vec3<f32>, packed: bool) -> vec3<f32> {
    if (dot(sn, sn) < 0.25) {
        return select(n0, nn, packed);
    }
    let ns = normalize(sn);
    return select(ns, normalize(nn + ns - n0), packed);
}

// REMASTER street-lamp pools (#444 phase 4 stage C, render.rs `world_pools`, 09-remaster 9.48) [design choice]: the lamps'
// part of the light at `p` with the normal `n`, in units of the ambient light, from the MYW positive lights that made the baked
// pools, with the track's fitted formula (`g.pool_n.w`, lightsplit.rs `pool_term`: f = 1 - d/reach, hard N.L as in the bake)
fn pool_light(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let count = u32(g.pool_n.x + 0.5);
    let form = u32(g.pool_n.w + 0.5);
    for (var i = 0u; i < count; i++) {
        let a = g.pools[2u * i];
        let to = a.xyz - p;
        let d = length(to);
        if (d < a.w) {
            let b = g.pools[2u * i + 1u];
            let f = 1.0 - d / a.w;
            let ndl = max(dot(n, to / max(d, 1e-3)), 0.0);
            var k = f * f * b.w;
            switch form {
                case 0u: {
                    k = min(k, 0.4) * ndl;
                }
                case 1u: {
                    k = k * ndl;
                }
                case 2u: {
                    k = f * b.w * ndl;
                }
                default: {}
            }
            sum += b.rgb * k;
        }
    }
    return sum;
}

// The lamp share a world fragment with shares takes (`sun` / `lamp`: the interpolated `split_sun` / `split_lamp`): near the
// camera (`g.pool_c`, the hand-over `g.pool_n.yz`) the per-pixel pool laid on the corner's material, rest share / ambient part
// (`lamp.w`, lightsplit.rs `ambient_byte`): at a corner with the face normal that is the baked share
// (`pools_give_the_lamp_share_back_at_a_corner`), so nothing jumps and what the fit does not explain stays in the bake; beyond
// the hand-over the baked share `lamp.rgb`. The shares are interpolated over the corners that have them (divided by the
// interpolated flag `sun.a`) and the change fades out towards a corner without (a self-lit plaza: else its rest share of 1
// over an ambient part of 0 made a glowing rim, RuhrStadt). Likewise towards a corner whose ambient part is 0 (authored
// shade keeps its baked pool), over the last `POOL_AMB_FLOOR` of the part, which it never divides by less than.
const POOL_AMB_FLOOR: f32 = 0.1;

fn pool_share(sun: vec4<f32>, lamp: vec4<f32>, p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if (g.pool_n.x < 0.5 || lamp.w <= 0.0 || sun.a <= 0.0) {
        return lamp.rgb;
    }
    let k = 1.0 / sun.a;
    let amb = lamp.w * k;
    let fade = (1.0 - smoothstep(g.pool_n.y, g.pool_n.z, distance(p, g.pool_c.xyz))) * min(amb / POOL_AMB_FLOOR, 1.0) * min(sun.a, 1.0);
    if (fade <= 0.0) {
        return lamp.rgb;
    }
    let fl = lamp.rgb * k;
    let rest = max(vec3<f32>(1.0) - sun.rgb * k - fl, vec3<f32>(0.0));
    return lamp.rgb + (rest / max(amb, POOL_AMB_FLOOR) * pool_light(p, n) - fl) * fade;
}

// REMASTER rain (#639, render.rs `rain_shadow_take`) [design choice]: the share of a sun shadow's strength the rain leaves
// (1 dry: every old expression; 0 = none behind the overcast). `shadow_vis`, `car_cascade` and `cascade_vis` take it, so
// the cars, props, grass, skid marks and the world's shade fade together; the lamps' and headlights' maps keep theirs.
fn rain_keep() -> f32 {
    return 1.0 - g.storm.w;
}

// REMASTER car shadows: how much of the sun reaches `p` (1 = all), 3x3 PCF on the comparison
// sampler's bilinear taps, fading out towards the edge of the map. The depth lookup needs no
// uniform control flow (Level variant).
// `bias`: the depth bias in map units.
fn shadow_vis(p: vec3<f32>, bias: f32) -> f32 {
    let lp = sh_u.vp * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(lp.x * 0.5 + 0.5, 0.5 - lp.y * 0.5);
    let z = lp.z - bias;
    var sum = 0.0;
    if (sh_u.p.w > 0.0) {
        // overhead: 16 taps on a Vogel disk of the soft radius, turned by a position hash
        let h = fract(sin(dot(floor(p.xz * 256.0), vec2<f32>(12.9898, 78.233))) * 43758.5453);
        for (var k = 0; k < OVERHEAD_TAPS; k++) {
            let a = 2.39996323 * f32(k) + 6.2831853 * h;
            let r = sqrt((f32(k) + 0.5) / f32(OVERHEAD_TAPS)) * sh_u.p.w;
            sum += textureSampleCompareLevel(sh_map, sh_samp, uv + vec2<f32>(cos(a), sin(a)) * r, z);
        }
        sum = sum / f32(OVERHEAD_TAPS) * 9.0;
    } else {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                sum += textureSampleCompareLevel(sh_map, sh_samp, uv + vec2<f32>(f32(x), f32(y)) * sh_u.p.y, z);
            }
        }
    }
    let e = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    var inside = smoothstep(0.0, 0.06, e) * select(0.0, 1.0, lp.z > 0.0 && lp.z < 1.0);
    if (g.storm.w > 0.0) {
        inside = inside * rain_keep();
    }
    return mix(1.0, sum / 9.0, inside);
}

// REMASTER world sun shadows (#444 phase 6): the view samples the cascades (render.rs `CASCADE_FLAG`)
fn cascade_on() -> bool {
    return flag(8192u);
}

// layer `k` at `p`: (3x3 PCF visibility, the layer's weight: 0 outside it, rising over the blend band at its edge)
fn cascade_layer(k: i32, p: vec3<f32>) -> vec2<f32> {
    let lp = cs_u.vp[k] * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(lp.x * 0.5 + 0.5, 0.5 - lp.y * 0.5);
    let e = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    if (e <= 0.0 || lp.z <= 0.0 || lp.z >= 1.0) {
        return vec2<f32>(1.0, 0.0);
    }
    let z = lp.z - cs_u.l[k].z;
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            sum += textureSampleCompareLevel(cs_map, sh_samp, uv + vec2<f32>(f32(x), f32(y)) * cs_u.l[k].w, k, z);
        }
    }
    return vec2<f32>(sum / 9.0, smoothstep(0.0, cs_u.c.w, e));
}

// How much of the live sun the world lets reach `p` (normal `n` for the lift; `facing` multiplies the lookup: the world's
// own shade on faces turned away), as a shadow factor (1 = all), and how much the cascades cover `p` (0 past them, where
// the probes' `local_sun` is the shade). The sharpest layer that holds `p` wins; at its edge it blends into the next.
// `world`: a world face (its depth test fades out as the face turns from the sun, `CASCADE_GRAZE`).
fn cascade_vis(p: vec3<f32>, n: vec3<f32>, facing: f32, world: bool) -> vec2<f32> {
    let cover = 1.0 - smoothstep(cs_u.p.y, cs_u.p.z, distance(p, cs_u.c.xyz));
    if (cover <= 0.0) {
        return vec2<f32>(1.0, 0.0);
    }
    let ndl = clamp(dot(n, g.sun_dir.xyz), 0.0, 1.0);
    var acc = 0.0;
    var left = 1.0;
    for (var k = 0; k < 3; k++) {
        let r = cascade_layer(k, p + n * (cs_u.l[k].x * CASCADE_NORMAL_TEXELS * (1.0 - ndl)));
        acc += left * r.y * r.x;
        left = left * (1.0 - r.y);
        if (left <= 0.0) {
            break;
        }
    }
    // past every layer: lit
    var depth_vis = acc + left;
    if (world) {
        depth_vis = mix(1.0, depth_vis, smoothstep(0.0, CASCADE_GRAZE, dot(n, g.sun_dir.xyz)));
    }
    let vis = depth_vis * facing;
    var k = cover * cs_u.p.x;
    if (g.storm.w > 0.0) {
        k = k * rain_keep();
    }
    return vec2<f32>(mix(1.0, vis, k), cover);
}

// REMASTER world sun shadows (#444 phase 6 stage B) [design choice]: the cars cast into the near layers too (their own
// layers, render.rs `CAR_CASCADES`), sharper than the car map, whose window spans the field; the sun mode only
fn cascade_cars() -> bool {
    return cascade_on() && cs_u.q.y > 0.5 && sh_u.p.w <= 0.0;
}

// The cars' shadow at `p` from their layers: (the visibility over the layers that hold `p`, the weight left for the car map
// past them). `lift`: a lit object (the car map's #340 lift and depth bias in the layer's texels, so a car does not shade
// itself in acne); the world casts nothing into these layers and takes the layer's own bias
fn car_cascade(p: vec3<f32>, n: vec3<f32>, lift: bool) -> vec2<f32> {
    let ndl = clamp(dot(n, g.sun_dir.xyz), 0.0, 1.0);
    var acc = 0.0;
    var left = 1.0;
    for (var k = 0; k < 2; k++) {
        if (f32(k) >= cs_u.q.y) {
            break;
        }
        var q = p;
        var bias = cs_u.l[k].z;
        if (lift) {
            let texel = cs_u.l[k].x;
            q = p + n * max(texel * SHADOW_NORMAL_TEXELS * (1.0 - ndl), SHADOW_LIFT_MIN);
            bias = max(texel * SHADOW_DEPTH_TEXELS, SHADOW_LIFT_MIN) / cs_u.l[k].y;
        }
        let lp = cs_u.vp[k] * vec4<f32>(q, 1.0);
        let uv = vec2<f32>(lp.x * 0.5 + 0.5, 0.5 - lp.y * 0.5);
        let e = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
        if (e <= 0.0 || lp.z <= 0.0 || lp.z >= 1.0) {
            continue;
        }
        var sum = 0.0;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                sum += textureSampleCompareLevel(cs_map, sh_samp, uv + vec2<f32>(f32(x), f32(y)) * cs_u.l[k].w, k + 3, lp.z - bias);
            }
        }
        let w = smoothstep(0.0, cs_u.c.w, e);
        acc += left * w * sum / 9.0;
        left = left * (1.0 - w);
    }
    // (#639: with the car map past the layers faded too, the whole visibility goes to 1 by `rain_keep`)
    if (g.storm.w > 0.0) {
        acc = mix(1.0 - left, acc, rain_keep());
    }
    return vec2<f32>(acc, left);
}

// The dry clouds' share of the sun at `p` within the cascades: the same rule as a sun shadow, at `CASCADE_CLOUDS`
fn cloud_cascade(p: vec3<f32>) -> f32 {
    return mix(1.0, cloud_sun(p), cs_u.q.x);
}

// The world's facing term at a face with smoothed normal `ns` (phase 4's, so a hill does not show its polygons)
fn cascade_facing(ns: vec3<f32>) -> f32 {
    return smoothstep(0.0, CASCADE_FACING, dot(ns, g.sun_dir.xyz));
}

// How dark a sun shadow makes the baked world (#444 phase 6) [design choice]: `dark` (the car shadow's strength), capped
// by the 1998 light's own sun share (`sun`: the light split's directional share, a = 1 known) times SUN_SHADOW_SHARE_K, so
// authored shade (under bridges, in tunnels) has little left to lose and does not go double dark
fn sun_shadow_dark(dark: f32, sun: vec4<f32>) -> f32 {
    if (sun.a < 0.5) {
        return dark;
    }
    return min(dark, dot(sun.rgb, vec3<f32>(0.3, 0.59, 0.11)) * cs_u.p.w);
}

// REMASTER unshade (#691, lightsplit.rs `Split::world_lift`, 09-remaster 9.48) [design choice]: where the moving sun
// shadows stand in, the baked world gives up the 1998 authored shade (the tracks' negative lights and the hand edits
// round them: fixed dark patches under bridges, beside buildings and on open roads): the corner colour becomes the
// material of its unshaded neighbours under the light without those lights, its shares follow, and the sun's shade falls
// under a cover that is no tunnel.
// (lightsplit.rs `LIFT_LUMA_FLOOR` / `LIFT_K_MAX`, the same numbers)
const LIFT_LUMA_FLOOR: f32 = 0.004;
const LIFT_K_MAX: f32 = 64.0;

// The world's cover gate with the unshade step: x the gate (`cascade_open`, opened by the step's strength: with the 1998
// shade gone the sun's shade falls under every cover, a deck's shadow is one piece; a cover box's Shade setting stays over
// it), y the probes' own gate, z what a cover box leaves of the gate (0 in a `Shade off` box: the 1998 look, no lift).
// No automatic exception for tunnels [design choice, the user's views of 2026-11-28]: the sky a place sees, the open
// road round it, lines with the sky at both ends and the baked lamp share were tried, and none tells the Olympos tunnel
// (light slots, open air behind both walls, lamps) from the Olympos arches (lamps) and the Atlantika overpass; a tunnel
// in the sun's shade stays lamp-lit. With the step off (`cs_u.r.x` 0): (`cascade_open`, `cascade_open`, 1), so every old
// expression runs.
fn world_gate(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if (cs_u.r.x <= 0.0) {
        let o = cascade_open(p, n);
        return vec3<f32>(o, o, 1.0);
    }
    let a = cascade_open_auto(p, n);
    var keep = 1.0;
    var gate = max(a, cs_u.r.x);
    if (g.cover_n.x >= 0.5) {
        let boxed = cover_mix(p, gate, 1u);
        keep = min(boxed / max(gate, 1e-3), 1.0);
        gate = boxed;
    }
    return vec3<f32>(gate, a, keep);
}

// a world fragment whose corners carry a lift, in a view that takes it out
fn unshade_on(lift: vec4<f32>) -> bool {
    return cascade_on() && cs_u.r.x > 0.0 && any(lift.rgb > vec3<f32>(0.0));
}

// How much of its lift the world at `p` takes (`gate`: its `world_gate`): the step's strength by the sun's elevation (the
// moving shadows' own fade), none in a `Shade off` cover box; in the open at every distance, under cover only as far as the
// cascades reach (past them the 1998 shade stands in for the moving one).
fn unshade_w(p: vec3<f32>, gate: vec3<f32>) -> f32 {
    let cover = 1.0 - smoothstep(cs_u.p.y, cs_u.p.z, distance(p, cs_u.c.xyz));
    return cs_u.r.x * cs_u.p.x * mix(cover, 1.0, gate.y) * gate.z;
}

struct Unshaded {
    color: vec3<f32>,
    sun: vec4<f32>,
    lamp: vec4<f32>,
    // the colour gained, per channel
    wv: vec3<f32>,
};

// A baked colour `c` with its shares and lift at the weight `w` (lightsplit.rs `unshade` is the CPU twin): the colour gains
// `w` of the lift (never past white); by the luma it grew, `k`, the directional share takes the part `lift.a` of the growth,
// the lamps' light stays what it was (so their share shrinks), and the ambient part (`lamp.w`) grows so that rest share /
// ambient part is still 1 / the light (`pool_share` lays the pools on the same material).
fn unshade(c: vec3<f32>, sun: vec4<f32>, lamp: vec4<f32>, lift: vec4<f32>, w: f32) -> Unshaded {
    let luma = vec3<f32>(0.3, 0.59, 0.11);
    let add = lift.rgb * w;
    let k = clamp((dot(c, luma) + dot(add, luma)) / max(dot(c, luma), LIFT_LUMA_FLOOR), 1.0, LIFT_K_MAX);
    let back = (k - 1.0) * lift.a * sun.a;
    let rest = max(dot(vec3<f32>(sun.a) - sun.rgb - lamp.rgb, luma), 1e-3);
    let amb = min(lamp.w * (1.0 + (k - 1.0) * (1.0 - lift.a) / rest), 1.0);
    return Unshaded(min(c + add, max(c, vec3<f32>(1.0))), vec4<f32>((sun.rgb + vec3<f32>(back)) / k, sun.a), vec4<f32>(lamp.rgb / k, amb), add);
}

// REMASTER world sun shadows: the cascades' caster pass, with the texture's colour key (fences and cards cast their shape)
struct ShadowUvOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) layer: f32,
};

@vertex
fn vs_shadow_uv(v: VsIn) -> ShadowUvOut {
    return ShadowUvOut(sh_u.vp * (g.model * vec4<f32>(v.pos, 1.0)), v.uv, v.layer);
}

@fragment
fn fs_shadow_alpha(i: ShadowUvOut) {
    let t = textureSample(tex, samp, i.uv, max(i32(i.layer + 0.5), 0));
    if (i.layer >= 0.0 && t.a < 0.5) {
        discard;
    }
}

// REMASTER generated brake calipers (procgen.rs `CALIPER_ENV`) sit in the wheel mesh but must
// not spin: turned back by the wheel's spin angle (`spot_n.z` of the car uniform, 0 on bodies)
// before the wheel's model matrix spins them, so they keep their place.
fn unspin(p: vec3<f32>, env: f32) -> vec3<f32> {
    if (!WHEEL_DISC && (env < 4.5 || env > 5.5)) {
        return p;
    }
    let s = sin(g.spot_n.z);
    let c = cos(g.spot_n.z);
    return vec3<f32>(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
}

// The shadow map's caster pass: cars only, from the light.
@vertex
fn vs_shadow(v: VsIn) -> @builtin(position) vec4<f32> {
    return sh_u.vp * (g.model * vec4<f32>(unspin(v.pos, v.env), 1.0));
}

// REMASTER: `object_light_amb` per pixel, with a smooth normalized Blinn-Phong highlight in place
// of the (N.H)^4 cut off at N.H = 0.5 (no Gouraud popping on low-poly cars). `vis` scales the
// sun (car shadows); `extra` is added before the limit (the MYW point lights).
fn object_light_pp(n: vec3<f32>, vd: vec3<f32>, vis: f32, extra: vec3<f32>, amb: vec3<f32>) -> vec3<f32> {
    let l = g.sun_dir.xyz;
    var k = max(dot(n, l), 0.0);
    if (k > 0.0) {
        let s = max(dot(n, normalize(l + vd)), 0.0);
        k = k + pow(s, PP_SHINE) * (PP_SHINE + 8.0) / 12.0 * g.sun.w;
    }
    return cap(max(amb + k * vis * g.sun.rgb + extra, vec3<f32>(0.0)));
}

// REMASTER option flags (env.w)
fn flag(bit: u32) -> bool {
    return (u32(g.env.w + 0.5) & bit) != 0u;
}

// REMASTER HDR: this draw goes to the linear float target (render.rs LINEAR_FLAG)
fn linear() -> bool {
    return flag(8u);
}

fn lin(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(GAMMA));
}

// The output in the target's space: gamma (as computed) or linear.
fn out_rgb(c: vec3<f32>) -> vec3<f32> {
    return select(c, lin(c), linear());
}

// Colour limit: 1 like the original's 8-bit maths, none in HDR (highlights and lights over
// 1 feed the bloom).
fn cap(c: vec3<f32>) -> vec3<f32> {
    return select(min(c, vec3<f32>(1.0)), max(c, vec3<f32>(0.0)), linear());
}

// Sphere-map coordinates of the view-space reflection vector (the original approximates it
// as 0.5 + 0.2495 * (normal + screen position), 0x4402fd).
fn sphere_uv(n: vec3<f32>, world: vec3<f32>) -> vec2<f32> {
    let nv = normalize((g.view * vec4<f32>(n, 0.0)).xyz);
    let pv = normalize((g.view * vec4<f32>(world, 1.0)).xyz);
    let r = reflect(pv, nv);
    let m = 2.0 * sqrt(r.x * r.x + r.y * r.y + (r.z + 1.0) * (r.z + 1.0));
    return vec2<f32>(r.x / m + 0.5, 0.5 - r.y / m);
}

// Linear fog from CueStart to the view distance (0x439e84).
fn fog_at(world: vec3<f32>) -> f32 {
    let d = distance(world, g.cam_pos.xyz);
    return g.params.w * clamp((d - g.params.x) / (g.params.y - g.params.x), 0.0, 1.0);
}

// CLASSIC 0x43faac (05-formats "Fog per vertex", #460): the D3D converter fogs every object vertex itself by its depth
// sz = view z / far (0x43eebe, far = `params.y`): none nearer than 0.2 (0x4d3765), full at 0.7 (`0x440b44`: specular
// alpha 255 clamp(2 (0.7 - sz)), 0x4d3775 0.5 + 0x4d376d -0.2, 0x4d373d 2), linear in depth, not by distance.
const D3D_FOG_START: f32 = 0.2;
const D3D_FOG_FULL: f32 = 0.7;
// CLASSIC 0x43fc4a: a polygon with no corner at sz <= 0.7 (0x4d3755) takes the far branch 0x440bbb
const D3D_FAR_TEST: f32 = 0.7;
// CLASSIC 0x440c33: the far polygon's alpha = clamp(7 (sz - 0.8)) (0x4d375d -0.8, 0x4d372d 7.0): drawn as
// CueColour (1 - a) + frame a, so solid to 0.8 x far and gone at 0.943 x far
const D3D_FAR_START: f32 = 0.8;
const D3D_FAR_RAMP: f32 = 7.0;

// CLASSIC: the D3D depth of a point, view z / far
fn d3d_depth(world: vec3<f32>) -> f32 {
    return -(g.view * vec4<f32>(world, 1.0)).z / g.params.y;
}

// CLASSIC: a far triangle of a lit object or the world (#461) (no corner at sz <= 0.7), drawn by the silhouette pass (`fs_far`) instead.
// APPROX: per triangle; the original tests its polygons, so half of a quad can go far without the other.
fn d3d_far_poly(i: VsOut) -> bool {
    return i.obj.z > 0.5 && i.obj.x <= 0.0;
}

// REMASTER fog (17-fog-rework.md) [design choice]: a distance ramp Start..Full to Opacity (shape
// t^curve), an exponential height haze rho0 * exp(-(y - ground) / H) integrated along the ray in
// closed form, and a guard that reaches 100 % at the clip plane. The in-scatter colour is the fog
// colour plus a Henyey-Greenstein sun glow. Mixed in linear light under HDR, in gamma otherwise.

// Henyey-Greenstein lobe, normalised to 1 towards the sun (g = anisotropy)
fn hg_phase(cos_t: f32, g_: f32) -> f32 {
    let k = max(1.0 + g_ * g_ - 2.0 * g_ * cos_t, 1e-4);
    let a = 1.0 - g_;
    return a * a * a / (k * sqrt(k));
}

// the in-scatter colour (linear light) of a ray towards `dir`
fn fog_colour(dir: vec3<f32>) -> vec3<f32> {
    let c = g.fog4.rgb + lin(g.sun.rgb) * (hg_phase(dot(dir, g.sun_dir.xyz), g.fog3.x) * g.fog2.w);
    if (cloud_on()) {
        // REMASTER Dynamic sky (#439 phase 3): the glow as dim as the clouds make the sun at the camera
        return g.fog4.rgb + (c - g.fog4.rgb) * cloud_sun(g.cam_pos.xyz);
    }
    return c;
}

// the height haze's transmittance from the camera to `world` (closed form over the exponential profile)
fn haze_trans(world: vec3<f32>, d: f32) -> f32 {
    let k = g.fog2.z;
    let base = exp(clamp(-(g.cam_pos.y - g.fog2.y) * k, -20.0, 2.0));
    let a = clamp((world.y - g.cam_pos.y) * k, -8.0, 8.0);
    // (1 - exp(-a)) / a, finite at a = 0
    let ratio = select((1.0 - exp(-a)) / a, 1.0 - 0.5 * a, abs(a) < 1e-3);
    return exp(-g.fog2.x * base * d * ratio);
}

// REMASTER clouds (#470, 12-world-fill 12.14) [design choice]: the optical depth of the fill's cloud ellipsoids
// along o + t dir (dir unit), t in 0..t_max. Density rho0 (1 - q), q = |M (p - centre)|^2, is quadratic along the
// ray: integrated in closed form round the ray's closest point to the centre (fill.rs `packed_tau` is the CPU copy).
fn cloud_tau(o: vec3<f32>, dir: vec3<f32>, t_max: f32) -> f32 {
    var tau = 0.0;
    let n = u32(g.cloud_n.x + 0.5);
    for (var i = 0u; i < n; i++) {
        let c = g.clouds[4u * i];
        let r0 = g.clouds[4u * i + 1u].xyz;
        let r1 = g.clouds[4u * i + 2u].xyz;
        let r2 = g.clouds[4u * i + 3u].xyz;
        let d = o - c.xyz;
        let u0 = vec3<f32>(dot(r0, d), dot(r1, d), dot(r2, d));
        let v = vec3<f32>(dot(r0, dir), dot(r1, dir), dot(r2, dir));
        let a = max(dot(v, v), 1e-12);
        let tm = -dot(u0, v) / a;
        let pm = u0 + v * tm;
        let qmin = dot(pm, pm);
        if (qmin < 1.0) {
            let h = sqrt((1.0 - qmin) / a);
            let s0 = max(tm - h, 0.0) - tm;
            let s1 = min(tm + h, t_max) - tm;
            if (s1 > s0) {
                tau += c.w * ((1.0 - qmin) * (s1 - s0) - a * (s1 * s1 * s1 - s0 * s0 * s0) / 3.0);
            }
        }
    }
    return tau;
}

// the clouds' transmittance from the camera to `world` (1: no cloud on the way)
fn cloud_trans(world: vec3<f32>, d: f32) -> f32 {
    if (g.cloud_n.x < 0.5) {
        return 1.0;
    }
    return exp(-cloud_tau(g.cam_pos.xyz, (world - g.cam_pos.xyz) / max(d, 1e-4), d));
}

// how much fog lies between the camera and `world` (0..1)
fn fog_amount(world: vec3<f32>) -> f32 {
    let d = distance(world, g.cam_pos.xyz);
    let t = clamp((d - g.fog5.x) / max(g.fog5.y - g.fog5.x, 1e-3), 0.0, 1.0);
    let dist = g.fog5.z * pow(t, g.fog5.w);
    // water_t.w is the view's clip plane: the fog is complete there whatever Full says
    let clip = g.water_t.w;
    let guard = smoothstep(0.9 * clip, clip, d);
    return 1.0 - (1.0 - dist) * haze_trans(world, d) * cloud_trans(world, d) * (1.0 - guard);
}

// `c` (gamma) fogged by the amount `f` towards `dir`: the result is gamma too (callers go through
// out_rgb), the mix itself is linear under HDR
fn fog_blend(c: vec3<f32>, dir: vec3<f32>, f: f32) -> vec3<f32> {
    let col = fog_colour(dir);
    if (linear()) {
        return pow(mix(lin(c), col, f), vec3<f32>(1.0 / GAMMA));
    }
    return mix(c, min(pow(col, vec3<f32>(1.0 / GAMMA)), vec3<f32>(1.0)), f);
}

// fog on the sky by direction: the distance ramp at infinity (scaled down above the horizon by the
// sky haze), the height haze integrated to infinity, and everything below the horizon fogged (the
// void past the world's edge)
fn fog_sky_amount(dir: vec3<f32>) -> f32 {
    let w = 1.0 - smoothstep(0.0, max(g.fog4.w, 1e-3) * 0.5, dir.y);
    let k = g.fog2.z;
    let rho = g.fog2.x * exp(clamp(-(g.cam_pos.y - g.fog2.y) * k, -20.0, 2.0));
    let haze = 1.0 - exp(-min(rho / (k * max(dir.y, 0.02)), 20.0));
    let below = 1.0 - smoothstep(-0.02, 0.0, dir.y);
    return max(1.0 - (1.0 - g.fog5.z * w) * (1.0 - haze), below);
}

// REMASTER: a sky colour (gamma) fogged towards `dir`; Classic views and volumetric views (the
// volume pass fogs the sky from its depth) leave it alone
fn fog_sky(c: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    if (flag(2048u)) {
        return c;
    }
    // REMASTER clouds (#470): the sky behind them is fogged too (not in the water's mirrored sky [APPROX])
    if (g.cloud_n.x > 0.5 && g.params.w >= 0.5 && flag(1024u)) {
        let f = 1.0 - (1.0 - fog_sky_amount(dir)) * exp(-cloud_tau(g.cam_pos.xyz, dir, 1e7));
        return fog_blend(c, dir, f);
    }
    return fog_sky_dir(c, dir);
}

// `fog_sky` without the volumetric exception: the water's mirrored sky, where the volume covers only
// the way from the camera to the surface (water.wgsl)
fn fog_sky_dir(c: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    if (g.params.w < 0.5 || !flag(1024u)) {
        return c;
    }
    return fog_blend(c, dir, fog_sky_amount(dir));
}

// the distance ramp and the clip guard without the haze (volfog.wgsl `fog_dist`: the volume holds the haze)
fn fog_ramp(d: f32) -> f32 {
    let t = clamp((d - g.fog5.x) / max(g.fog5.y - g.fog5.x, 1e-3), 0.0, 1.0);
    let clip = g.water_t.w;
    let guard = smoothstep(0.9 * clip, clip, d);
    return 1.0 - (1.0 - g.fog5.z * pow(t, g.fog5.w)) * (1.0 - guard);
}

// the world direction of a sky pixel (screen 0..1)
fn sky_dir(screen: vec2<f32>) -> vec3<f32> {
    let p = g.sky_inv * vec4<f32>(screen.x * 2.0 - 1.0, 1.0 - screen.y * 2.0, 1.0, 1.0);
    return normalize(p.xyz / p.w - g.cam_pos.xyz);
}

fn fog_remaster(c: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if (g.params.w < 0.5) {
        return c;
    }
    return fog_blend(c, normalize(world - g.cam_pos.xyz), fog_amount(world));
}

// Fog over a colour: Classic (a given amount, mixed in gamma space), Remaster, or none (Volumetric).
fn fog_mix(c: vec3<f32>, world: vec3<f32>, amount: f32) -> vec3<f32> {
    // Volumetric (2048): the volume pass fogs the opaque scene from its depth (render.rs `VolFog`)
    if (flag(2048u)) {
        return c;
    }
    return select(mix(c, g.fog.rgb, amount), fog_remaster(c, world), flag(1024u));
}

// CLASSIC: the original's per-vertex light and fog.
@vertex
fn vs_main(v: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
    var o: VsOut;
    if (g.myw_n.y > 1.5) {
        // scene objects: the lights of the object's own cell (`prop_myw`)
        prop_rec = i32(prop_of[vi]);
    }
    let world = g.model * vec4<f32>(v.pos, 1.0);
    o.clip = g.view_proj * world;
    o.uv = v.uv;
    var c = v.color.rgb;
    o.env_uv = vec2<f32>(0.0);
    o.env = 0.0;
    o.wpos = world.xyz;
    o.wnormal = (g.model * vec4<f32>(v.normal, 0.0)).xyz;
    o.albedo = vec3<f32>(1.0);
    if (g.ambient.w > 0.5) {
        let n = normalize((g.model * vec4<f32>(v.normal, 0.0)).xyz);
        // the light origin of the even light: the model's translation (cars, wheels), the scene object's
        // own record, else the vertex
        var lo = select(world.xyz, g.model[3].xyz, g.myw_n.y > 0.5);
        if (prop_rec >= 0) {
            lo = prop_myw[u32(prop_rec) * MYW_REC].xyz;
        }
        let textured = v.layer >= 0.0;
        if (g.myw_n.y > 0.5 && g.myw_n.y < 1.5) {
            // CLASSIC 0x43faac / 0x43eb98: a car or wheel draw (object +0xac set: draw mode 4, 0x4391bf) through the
            // D3D converter, the original's renderer: per vertex colour = clamp((base + k L) L) in bytes. Flat car
            // shading (0x4ebfd8) is read only by the software builders, so it does not change this; flag 0x10 is
            // dropped on textured faces (`SELF_LIT_ENV` ignored), and no car Gouraud face carries it.
            // Reflection paint (Gouraud 8/9 with flags 0x60 -> env polygons): base face x OB, k 50, then MODULATEd
            // with the env texel; textured faces: base 120 x OB, k 50; other faces: base face x OB, k 1.
            let paint = !textured && v.env > 0.5 && v.env < 7.5 && g.env.x > 0.5;
            let base = select(v.color.rgb, D3D_TEX_FACE * g.obj_bright.rgb, textured);
            let k = select(1.0, D3D_K, textured || paint) / 255.0;
            let l = d3d_light(n, lo, D3D_SPEC);
            c = clamp((base + k * l) * l, vec3<f32>(0.0), vec3<f32>(1.0));
            o.albedo = base * g.gain.rgb;
            if (paint) {
                o.env_uv = prop_env_uv(n, o.clip, 1.0, 0.2495);
                o.env = D3D_ENV;
                // CLASSIC Glenz (#549): the Reflection map's UV rides in `uv` (the paint is untextured); `env_uv` stays
                // Reflection's, for the Phong map (`fs_glenz`). The car's frame is ours with z negated (`to_view`)
                if (g.glenz.w > 0.5) {
                    let flip = vec3<f32>(1.0, 1.0, -1.0);
                    o.uv = glenz_uv(v.pos * flip, v.normal * flip, g.glenz_eye.xyz, g.glenz.z);
                }
            }
        } else {
            // CLASSIC 0x43faac / 0x43ecfc: a scene object (draw mode 2, 0x440517) through the D3D converter: per vertex
            // colour = clamp(base L) in bytes, no k L term, no sun, Flat car shading not read. Untextured faces with flag
            // 0x10 (scene.rs `SELF_LIT_ENV`; the converter puts it in byte1, 0x441146) are face x OB, unlit (0x44073d);
            // on textured faces the converter drops it. Textured faces: base 200 x OB (0x4407b6); env polygons (Gouraud
            // 8/9 with 0x60, `PROP_ENV`) and the rest: base face x OB. Types 0..7 carry one normal (the plane's), so the
            // light is the same at every corner: the original's flat draw of vertex 0's colour (0x442e2f) [O].
            let base = select(v.color.rgb, D3D_PROP_TEX_FACE * g.obj_bright.rgb, textured);
            if (!textured && v.env > 9.5 && v.env < 10.5) {
                c = v.color.rgb;
            } else {
                c = clamp(base * d3d_light(n, lo, D3D_SPEC_PROP), vec3<f32>(0.0), vec3<f32>(1.0));
            }
            o.albedo = base * g.gain.rgb;
            if (v.env > 8.5 && v.env < 9.5) {
                // the D3D env polygon (0x4402f3): MODULATEd with the plain env texel at the converter's 0.2495
                o.env_uv = prop_env_uv(n, o.clip, 1.0, 0.2495);
                o.env = D3D_ENV;
            }
        }
    }
    o.color = vec4<f32>(min(c * g.gain.rgb, vec3<f32>(1.0)), v.color.a);
    o.layer = wheel_layer(v.layer);
    o.rel.w = fog_at(world.xyz);
    if (g.ambient.w > 0.5 || D3D_WORLD) {
        // CLASSIC 0x4402c7 / 0x440b44 (#460): objects fog by depth on the D3D converter's own ramp, not the software
        // path's CueStart one; the far test and silhouette alpha of 0x43fc4a / 0x440c33 go to `fs_main` / `fs_far`. The
        // world too (#461): its mode 1 colours face x WorldBrightness (0x440161) after the far test 0x44013a, then the same fog
        let sz = d3d_depth(world.xyz);
        o.rel.w = g.params.w * clamp((sz - D3D_FOG_START) / (D3D_FOG_FULL - D3D_FOG_START), 0.0, 1.0);
        o.obj = vec3<f32>(f32(sz <= D3D_FAR_TEST), clamp(D3D_FAR_RAMP * (sz - D3D_FAR_START), 0.0, 1.0), g.params.w);
    }
    // CHEAT tribute to tron: every draw is a non-indexed triangle list, so the vertex index gives the corner
    let corner = vi % 3u;
    o.bary = vec3<f32>(f32(corner == 0u), f32(corner == 1u), f32(corner == 2u));
    return o;
}

// CLASSIC 0x43fca4 (#253): a remote car (object +0xa8: Ghost-mode recordings; ours also the Time Attack ghost and
// casper) and its wheels. The converter tests the flag before the far test and the mode switch: per vertex colour (bytes)
// = clamp(face x 0.4 x (1 - sz) x L, 5, 70), the MYO face byte without ObjectBrightness on every polygon, textured or
// not, L the mode-2 light 0x43ecfc; no texture, env map or fog. List 0x4ebe3c is drawn last, ONE / ONE, no z write
// (0x442c94..0x442dcb). APPROX: per vertex on every polygon (the original colours only Gouraud and env polygons per
// vertex; the flat types carry one normal, so only the 1 - sz term differs across a face).
const GHOST_FACE: f32 = 0.4;
const GHOST_MIN: f32 = 5.0 / 255.0;
const GHOST_MAX: f32 = 70.0 / 255.0;

@vertex
fn vs_ghost(v: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
    var o: VsOut;
    let world = g.model * vec4<f32>(v.pos, 1.0);
    o.clip = g.view_proj * world;
    o.uv = v.uv;
    o.env_uv = vec2<f32>(0.0);
    o.env = 0.0;
    o.wpos = world.xyz;
    o.wnormal = (g.model * vec4<f32>(v.normal, 0.0)).xyz;
    o.albedo = vec3<f32>(1.0);
    let n = normalize(o.wnormal);
    // scene.rs stores face x ObjectBrightness (`rgba_obj`, unclamped): take the face byte back
    let ob = g.obj_bright.rgb;
    let face = select(vec3<f32>(0.0), v.color.rgb / ob, ob > vec3<f32>(0.0));
    let sz = d3d_depth(world.xyz);
    let c = clamp(face * GHOST_FACE * (1.0 - sz) * d3d_light(n, g.model[3].xyz, D3D_SPEC_PROP), vec3<f32>(GHOST_MIN), vec3<f32>(GHOST_MAX));
    o.color = vec4<f32>(min(c * g.gain.rgb, vec3<f32>(1.0)), 1.0);
    o.layer = -1.0;
    o.rel.w = 0.0;
    o.obj = vec3<f32>(1.0, 0.0, 0.0);
    let corner = vi % 3u;
    o.bary = vec3<f32>(f32(corner == 0u), f32(corner == 1u), f32(corner == 2u));
    return o;
}

@fragment
fn fs_ghost(i: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(i.color.rgb, 1.0);
}

// DEBUG (motorview wire styles, wire.rs): flat colours, no light, no fog, no debug view. Fill
// triangles (a normal in the vertex) get a head-light shade so panels read; edges carry no
// normal and keep their colour.
@vertex
fn vs_flat(v: VsIn) -> VsOut {
    var o: VsOut;
    let world = g.model * vec4<f32>(v.pos, 1.0);
    o.clip = g.view_proj * world;
    o.uv = vec2<f32>(0.0);
    o.env_uv = vec2<f32>(0.0);
    o.env = 0.0;
    o.wpos = world.xyz;
    o.wnormal = vec3<f32>(0.0);
    o.albedo = vec3<f32>(1.0);
    var shade = 1.0;
    if (dot(v.normal, v.normal) > 1e-8) {
        let n = normalize((g.model * vec4<f32>(v.normal, 0.0)).xyz);
        let vd = normalize(g.cam_pos.xyz - world.xyz);
        shade = 0.55 + 0.45 * abs(dot(n, vd));
    }
    o.color = vec4<f32>(v.color.rgb * shade, 1.0);
    o.layer = -1.0;
    o.rel.w = 0.0;
    return o;
}

@fragment
fn fs_flat(i: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // the back of a mesh (a face seen from inside) tints red: face orientation
    let c = select(mix(i.color.rgb, vec3<f32>(0.55, 0.12, 0.1), 0.65), i.color.rgb, front);
    return vec4<f32>(out_rgb(c), 1.0);
}

// DEBUG (#792): motorview's gizmos (World / Cine editors, `--debug` layers): the vertex colour as is, no light, no fog.
// Their vertices carry no normal, so `vs_flat` leaves the colour alone; both faces look the same.
@fragment
fn fs_gizmo(i: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(out_rgb(i.color.rgb), 1.0);
}

// REMASTER front-end hologram (`Frame::hologram`): additive cyan. The edges keep the vertex
// alpha as their strength; the shell glows towards the silhouette (fresnel).
const HOLO: vec3<f32> = vec3<f32>(0.25, 0.7, 1.0);

// the hologram's colour: its own times its gain (a weekly run's best-lap ghosts, #578 / #718), else the cyan
fn holo_colour() -> vec3<f32> {
    return select(HOLO, g.holo_tint.rgb * g.holo_tint.w, g.holo_tint.w > 0.0);
}

// the hologram clip (`HoloClip`: sky_geom = circle + chord or rectangle, myw_n.z mode, .w gain): soft 2 px edge.
// The coverage of the clip region (the circle / rectangle and the listed glass cards) at window pixel p.
fn holo_mask(p: vec2<f32>) -> f32 {
    var e: f32;
    if (g.sky_bottom.w == 1.0) {
        // rounded rectangle: sky_geom = centre, half extents; sky_top.w = corner radius
        let r = g.sky_top.w;
        let q = abs(p - g.sky_geom.xy) - (g.sky_geom.zw - vec2<f32>(r));
        e = r - length(max(q, vec2<f32>(0.0))) - min(max(q.x, q.y), 0.0);
    } else {
        e = min(g.sky_geom.z - distance(p, g.sky_geom.xy), g.sky_geom.w - p.y);
    }
    // the listed rounded rectangles (glass cards): the union with the shape above
    let rr = g.holo_n.x;
    for (var i = 0u; i < u32(g.holo_n.y); i++) {
        let rc = g.holo_rects[i];
        let q = abs(p - rc.xy) - (rc.zw - vec2<f32>(rr));
        e = max(e, rr - length(max(q, vec2<f32>(0.0))) - min(max(q.x, q.y), 0.0));
    }
    return clamp(e * 0.5 + 0.5, 0.0, 1.0);
}

// mode 1 keeps the inside, 2 the outside; 0 (no clip) and 3 (frosted: masked later, holofrost.wgsl) draw all
fn holo_gain(p: vec2<f32>) -> f32 {
    let mode = g.myw_n.z;
    if (mode == 0.0 || mode == 3.0) {
        return 1.0;
    }
    let s = holo_mask(p);
    return g.myw_n.w * select(1.0 - s, s, mode == 1.0);
}

@fragment
fn fs_holo(i: VsOut) -> @location(0) vec4<f32> {
    // spot_n.w = the road's fade distance (0: none): full to half of it, gone at it
    let far = g.spot_n.w;
    let fade = select(1.0, 1.0 - smoothstep(0.5 * far, far, distance(i.wpos, g.cam_pos.xyz)), far > 0.0);
    return vec4<f32>(holo_colour() * i.color.a * fade * holo_gain(i.clip.xy), 1.0);
}

@fragment
fn fs_holo_fill(i: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(i.wnormal);
    let v = normalize(g.cam_pos.xyz - i.wpos);
    let rim = pow(1.0 - abs(dot(n, v)), 2.5);
    return vec4<f32>(holo_colour() * (0.015 + 0.16 * rim) * holo_gain(i.clip.xy), 1.0);
}

// DEBUG (motorview, render.rs `DebugShade` in spot_n.y): is this a mesh pixel to replace?
// Lines, projected shadows and skid marks have no normal and keep their colour.
fn debug_on(i: VsOut) -> bool {
    return g.spot_n.y > 0.5 && dot(i.wnormal, i.wnormal) > 1e-6;
}

// DEBUG: what a mesh pixel shows instead of its colour. `t` = the texel, `light` = the colour
// before the texture and the fog.
fn debug_view(i: VsOut, t: vec3<f32>, light: vec3<f32>) -> vec3<f32> {
    let textured = i.layer >= 0.0;
    switch u32(g.spot_n.y + 0.5) {
        case 1u: {
            // normal in game axes (view z is game -z)
            return normalize(i.wnormal) * vec3<f32>(0.5, 0.5, -0.5) + 0.5;
        }
        case 2u: {
            if (!textured) {
                return vec3<f32>(0.2);
            }
            let cell = vec2<i32>(floor(i.uv * 8.0));
            let k = select(0.45, 1.0, ((cell.x + cell.y) & 1) == 0);
            return k * vec3<f32>(fract(i.uv.x), fract(i.uv.y), 0.6);
        }
        case 3u: {
            return select(vec3<f32>(0.5), t, textured);
        }
        case 4u: {
            return light;
        }
        // REMASTER light split (#444): the shares (`split_sun.a` 0 = none: grey)
        case 7u, 8u, 9u: {
            if (i.split_sun.a < 0.5) {
                return vec3<f32>(0.25);
            }
            let fs = i.split_sun.rgb;
            let fl = i.split_lamp.rgb;
            let ls = (fs.r + fs.g + fs.b) / 3.0;
            let ll = (fl.r + fl.g + fl.b) / 3.0;
            switch u32(g.spot_n.y + 0.5) {
                case 8u: {
                    return fs;
                }
                case 9u: {
                    return fl;
                }
                default: {
                    return vec3<f32>(ls, 0.35 * (1.0 - ls - ll), ll);
                }
            }
        }
        // REMASTER local lights (#444 phase 4): the smoothed normal (as case 1), the dynamic lights' surface colour
        case 10u: {
            if (dot(i.snormal.xyz, i.snormal.xyz) < 0.25) {
                return vec3<f32>(0.25);
            }
            return normalize(i.snormal.xyz) * vec3<f32>(0.5, 0.5, -0.5) + 0.5;
        }
        case 11u: {
            if (i.split_sun.a < 0.5) {
                return vec3<f32>(0.25);
            }
            return world_tint(i.color.rgb);
        }
        // REMASTER street-lamp pools (#444 phase 4 stage C): the lamp share as the world takes it (`pool_share`; case 9 the
        // baked one), on the smoothed normal without a texture pack's normal map
        case 12u: {
            if (i.split_sun.a < 0.5) {
                return vec3<f32>(0.25);
            }
            let n0 = i.wnormal * inverseSqrt(max(dot(i.wnormal, i.wnormal), 1e-12));
            return pool_share(i.split_sun, i.split_lamp, i.wpos, world_light_normal(i.snormal.xyz, n0, n0, false));
        }
        // REMASTER night versions (#444 phase 5): what glows at night
        case 13u: {
            if (i.snormal.w > 0.1) {
                return vec3<f32>(1.0, 0.45, 0.0);
            }
            if (dot(i.snormal.xyz, i.snormal.xyz) < 0.25) {
                return vec3<f32>(0.12);
            }
            return select(vec3<f32>(0.45), vec3<f32>(1.0), i.split_sun.a < 0.5);
        }
        default: {
            let d = distance(i.wpos, g.cam_pos.xyz);
            return vec3<f32>(1.0 - clamp(log2(1.0 + d) / log2(2001.0), 0.0, 1.0));
        }
    }
}

// DEBUG (#444 phase 6, case 14): the cascade a pixel reads (red the near one, green, blue the far one, blended at their
// edges) times the world's shade there (the world with its facing term); grey past them or off. Remaster only (group 2).
fn cascade_debug(i: VsOut) -> vec3<f32> {
    if (!cascade_on()) {
        return vec3<f32>(0.25);
    }
    let n_raw = i.wnormal * inverseSqrt(max(dot(i.wnormal, i.wnormal), 1e-12));
    let lit = g.ambient.w > 0.5;
    // as fs_remaster: the side the eye is on, the open sky gate on the world
    let back = !lit && dot(n_raw, g.cam_pos.xyz - i.wpos) < 0.0;
    let n0 = select(n_raw, -n_raw, back);
    let ns = select(world_light_normal(i.snormal.xyz, n_raw, n_raw, false), -world_light_normal(i.snormal.xyz, n_raw, n_raw, false), back);
    let facing = select(cascade_facing(ns), 1.0, lit);
    let open = select(world_gate(i.wpos, n0).x, 1.0, lit);
    var col = vec3<f32>(0.0);
    var left = 1.0;
    let ndl = clamp(dot(n0, g.sun_dir.xyz), 0.0, 1.0);
    for (var k = 0; k < 3; k++) {
        let r = cascade_layer(k, i.wpos + n0 * (cs_u.l[k].x * CASCADE_NORMAL_TEXELS * (1.0 - ndl)));
        col += left * r.y * select(select(vec3<f32>(0.3, 0.4, 1.0), vec3<f32>(0.3, 1.0, 0.3), k == 1), vec3<f32>(1.0, 0.3, 0.3), k == 0) * r.x;
        left = left * (1.0 - r.y);
    }
    let cover = 1.0 - smoothstep(cs_u.p.y, cs_u.p.z, distance(i.wpos, cs_u.c.xyz));
    let shade = (col + left * vec3<f32>(0.8)) * facing;
    return mix(vec3<f32>(0.25), mix(vec3<f32>(0.8), shade, open), cover);
}

// DEBUG (#693, case 15): the world's covered gate (`cascade_open`, #665, with the cover boxes): red where the world keeps
// its baked light (covered: no sun shade), green where it takes the cascades' shade, over the texel's brightness; grey
// without the cascades or on lit objects. Remaster only (group 2).
fn gate_debug(i: VsOut, t: vec3<f32>) -> vec3<f32> {
    if (!cascade_on() || g.ambient.w > 0.5) {
        return vec3<f32>(0.25);
    }
    let n_raw = i.wnormal * inverseSqrt(max(dot(i.wnormal, i.wnormal), 1e-12));
    let n0 = select(n_raw, -n_raw, dot(n_raw, g.cam_pos.xyz - i.wpos) < 0.0);
    let open = world_gate(i.wpos, n0).x;
    let k = 0.4 + 0.6 * select(0.5, dot(t, vec3<f32>(0.333)), i.layer >= 0.0);
    return mix(vec3<f32>(1.0, 0.15, 0.1), vec3<f32>(0.15, 0.9, 0.2), open) * k;
}

// CHEAT tribute to tron (#320, `0x48e964`, 08 section 8.14): render.rs `TRON_FLAG`
const TRON_FLAG: u32 = 16384u;
// the fill's blue = (R + G + B) x 0.33 of the lit colour (`0x4d8f26`), colour-keyed textures x 0.25 more (`0x4d8f66`)
const TRON_FILL: f32 = 0.33;
const TRON_KEYED: f32 = 0.25;
// half the outline in pixels: the two triangles of a shared edge draw a half each, about the 1 px of `grDrawLine`
const TRON_HALF_PX: f32 = 0.5;

// The Glide Tron look of one pixel of a coded MYO triangle (scene.rs `TRON_CODE` in the colour's alpha: bits 0..2 = the
// edge opposite corner k is outlined, 8 = black fill, 16 = colour-keyed). `w` = fwidth(bary), taken in uniform control
// flow. No texture: pure blue by the lit colour, the polygon's sides in (0, 0, 1) over it, both fogged to black.
fn tron_code(i: VsOut) -> u32 {
    return u32(max(round(i.color.a - 2.0), 0.0));
}

fn tron_shade(i: VsOut, w: vec3<f32>) -> vec3<f32> {
    let code = tron_code(i);
    var b = min((i.color.r + i.color.g + i.color.b) * TRON_FILL, 1.0);
    if ((code & 16u) != 0u) {
        b = b * TRON_KEYED;
    }
    if ((code & 8u) != 0u) {
        b = 0.0;
    }
    // pixels to each edge: bary[k] is 0 on the edge opposite corner k
    let px = i.bary / max(w, vec3<f32>(1e-6));
    var line = false;
    for (var k = 0u; k < 3u; k++) {
        line = line || ((code & (1u << k)) != 0u && px[k] < TRON_HALF_PX);
    }
    let c = select(vec3<f32>(0.0, 0.0, b), vec3<f32>(0.0, 0.0, 1.0), line);
    return mix(c, vec3<f32>(0.0), i.rel.w);
}

// REMASTER Neon grid (#320 phase 3, design choice; 09-remaster "Tron: Neon grid"): the Tron Legacy take on the Glide
// look. The same codes as `tron_shade`; near-black navy surfaces by their light with a faint Fresnel mirror of the
// grid (this frame's env cube), polygon sides anti-aliased at `g.tron.x` px each side and emissive above the bloom
// threshold, a soft glow inside them, faded where a triangle is only a few pixels across, all fogged to black.
const NEON_FILL: vec3<f32> = vec3<f32>(0.03, 0.07, 0.14);
// gamma space: 1.5^2.2 is about 2.4 in linear light, over BLOOM_THRESHOLD and under BLOOM_MAX
const NEON_EDGE: vec3<f32> = vec3<f32>(0.45, 1.25, 1.5);
// the glow inside a side: its strength and its reach in edge widths
const NEON_HALO: f32 = 0.18;
const NEON_HALO_REACH: f32 = 4.0;
// triangles thinner than this many pixels lose their sides (from the first to the second)
const NEON_THIN: vec2<f32> = vec2<f32>(1.5, 6.0);
const NEON_GLOSS: f32 = 0.5;
const NEON_F0: f32 = 0.04;

fn neon_shade(i: VsOut, c: vec3<f32>, w: vec3<f32>, n: vec3<f32>, vd: vec3<f32>) -> vec3<f32> {
    let code = tron_code(i);
    var b = min((c.r + c.g + c.b) * TRON_FILL, 1.0);
    if ((code & 16u) != 0u) {
        b = b * TRON_KEYED;
    }
    if ((code & 8u) != 0u) {
        b = 0.0;
    }
    var col = NEON_FILL * b;
    // the gloss: the grid in this frame's env cube, at grazing angles mostly
    if (g.env.x > 1.5 && dot(i.wnormal, i.wnormal) > 1e-6) {
        let fr = NEON_F0 + (1.0 - NEON_F0) * pow(1.0 - clamp(dot(n, vd), 0.0, 1.0), 5.0);
        col += env_gamma(textureSampleLevel(env_cube, samp, reflect(-vd, n), 0.0).rgb) * fr * NEON_GLOSS;
    }
    // pixels to each side (bary[k] is 0 on the side opposite corner k), the nearest coded one
    let px = i.bary / max(w, vec3<f32>(1e-6));
    var d = 1e9;
    for (var k = 0u; k < 3u; k++) {
        if ((code & (1u << k)) != 0u) {
            d = min(d, px[k]);
        }
    }
    let hw = max(g.tron.x, 0.25);
    let line = 1.0 - smoothstep(hw - 0.5, hw + 0.5, d);
    let halo = NEON_HALO * exp(-d / (hw * NEON_HALO_REACH));
    // the triangle's smallest height in pixels: 1 / the steepest corner weight
    let thin = smoothstep(NEON_THIN.x, NEON_THIN.y, 1.0 / max(max(w.x, w.y), max(w.z, 1e-6)));
    col += NEON_EDGE * max(line, halo) * thin;
    return cap(col) * (1.0 - fog_at(i.wpos));
}

// #718 phase 2 (design choice): a weekly run's other player near the followed car is dithered away, `g.fade.x` of its
// pixels by a 4x4 Bayer pattern on the screen (the TAA and the MSAA resolve soften it). Called last in each entry point:
// a discard before a texture sample breaks the uniformity naga checks.
fn fade_cut(p: vec2<f32>) -> bool {
    if (g.fade.x <= 0.0) {
        return false;
    }
    let x = u32(p.x) & 3u;
    let y = u32(p.y) & 3u;
    let v = x ^ y;
    let rank = ((v & 1u) << 3u) | ((y & 1u) << 2u) | (v & 2u) | ((y & 2u) >> 1u);
    return (f32(rank) + 0.5) / 16.0 < g.fade.x;
}

// CLASSIC far silhouettes (#460, `Pass::Far`): an object or world (#461) triangle with no corner nearer than 0.7 x far takes the D3D
// converter's far branch 0x440bbb: flat colour 0x4ec124 (the packed CueColour, 0x43a048), no texture (so no colour
// key either), alpha clamp(7 (sz - 0.8)) per vertex, list 0x4ebe10 drawn first in the flush 0x442028 with FOGENABLE 0,
// SRCBLEND INVSRCALPHA, DESTBLEND SRCALPHA (0x442148..0x442183), z test and write on: CueColour (1 - a) + frame a.
@fragment
fn fs_far(i: VsOut) -> @location(0) vec4<f32> {
    if (!d3d_far_poly(i) || fade_cut(i.clip.xy)) {
        discard;
    }
    return vec4<f32>(g.fog.rgb, i.obj.y);
}

// CLASSIC: texture * colour (MODULATE), colour-keyed texels discarded, vertex fog.
@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    // sample in uniform control flow, then decide
    // CLASSIC D3D Begin3D 0x482af4: LINEAR filtering, no mips, WRAP [O]. Ours keeps the mips [design choice, #528]
    // and samples a layer whose polygons stay within one tile clamped, so the mips do not blend the far edge in
    let tw = textureSample(tex, samp, i.uv, max(i32(i.layer + 0.5), 0));
    let tc = textureSample(tex, samp_clamp, i.uv, max(i32(i.layer + 0.5), 0));
    let t = select(tw, tc, layer_clamps(i.layer));
    let bary_w = fwidth(i.bary);
    let textured = i.layer >= 0.0;
    // CLASSIC 0x440142 (#460): an object's or the world's far triangle is drawn by `fs_far`, not here
    if ((textured && t.a < 0.5) || d3d_far_poly(i)) {
        discard;
    }
    // (after the samples above, like the test before it)
    if (fade_cut(i.clip.xy)) {
        discard;
    }
    if (flag(TRON_FLAG)) {
        return vec4<f32>(tron_shade(i, bary_w), 1.0);
    }
    if (debug_on(i)) {
        return vec4<f32>(debug_view(i, t.rgb, i.color.rgb), i.color.a);
    }
    let e = textureSample(tex, samp, i.env_uv, max(i32(g.env.y + 0.5), 0));
    var c = i.color.rgb;
    if (textured) {
        c = c * t.rgb;
    }
    // CLASSIC Glenz (#549): its first pass, the Reflection map at the traced UV, takes the env texel's place (3.1 list
    // 0x530f18, drawn at 0x45ac1d: MODULATE, opaque, fogged as every env list); WRAP addressing (`samp`)
    let ge = textureSample(tex, samp, i.uv, max(i32(g.glenz.x + 0.5), 0));
    if (i.env > D3D_ENV - 0.5) {
        // the D3D env polygon (`D3D_ENV`: Reflection car paint, env-mapped scene objects; list 0x4ebe08, drawn at
        // 0x4424c4): MODULATE with the plain texel [D, #458: pixmatch track 8 matches without 3DAccBrightness (car
        // region lum 1.01) and is 1.31x bright with it, so the gain does not reach the surface 0x4ebe04]
        c = min(c * select(e.rgb, ge.rgb, g.glenz.w > 0.5), vec3<f32>(1.0));
    }
    // CLASSIC + flashlight (motorview only): added to the lit colour in gamma space, before the fog hides it
    if (g.flash_col.w > 0.0) {
        c = min(c + flashlight(i.wpos, i.wnormal) * select(vec3<f32>(1.0), t.rgb, textured) * i.albedo, vec3<f32>(1.0));
    }
    return vec4<f32>(mix(c, g.fog.rgb, i.rel.w), i.color.a);
}

// CLASSIC Glenz's second pass (#549, render.rs `Pass::Glenz`): a copy of each env polygon with its colour and the plain
// Reflection UV, MODULATEd with the Phong map and added ONE / ONE, unfogged (3.1 0x458f7e..0x459578, list 0x530f20 drawn
// at 0x45ad4a). Everything else adds nothing.
@fragment
fn fs_glenz(i: VsOut) -> @location(0) vec4<f32> {
    let p = textureSample(tex, samp, i.env_uv, max(i32(g.glenz.y + 0.5), 0));
    if (i.env < D3D_ENV - 0.5 || d3d_far_poly(i) || fade_cut(i.clip.xy)) {
        discard;
    }
    return vec4<f32>(min(i.color.rgb, vec3<f32>(1.0)) * p.rgb, 0.0);
}

// REMASTER paint finish of a paint vertex tag (scene.rs `METALLIC_ENV`, `PEARL_ENV`): 0 gloss (1), 2 pearl (1.75),
// 1 metallic (2); the same numbers `live_paint` returns
fn tag_finish(env: f32) -> f32 {
    return select(select(0.0, 2.0, env > 1.5), 1.0, env > 1.9);
}

// REMASTER menu car preview (#91, 09-remaster 9.39): a body paint colour (env 1, 1.75 or 2) that is
// a stock Colour1..3 takes its new colour; the three tests run in order on the updated colour, as
// CustomCarColours does (`scene::repaint`, 0x47b9c4). The tolerance covers the generated bodies'
// interpolated colours. Off (w 0) for every other draw. w of the result: -1 no zone matched, else the finish of
// the last zone that matched (#136, #351: its row's w is 1 gloss, 2 metallic, 3 pearl; returned as 0, 1, 2).
fn live_paint(c: vec3<f32>, env: f32) -> vec4<f32> {
    if (g.paint[0].w < 0.5 || env < 0.5 || env > 2.5) {
        return vec4<f32>(c, -1.0);
    }
    var o = c;
    var gain = 0.0;
    var finish = -1.0;
    for (var k = 0u; k < 3u; k++) {
        if (all(abs(o - g.paint[k].rgb) < vec3<f32>(1e-3))) {
            o = g.paint[k + 3u].rgb;
            gain = g.paint[k + 3u].w;
            finish = clamp(g.paint[k].w - 1.0, 0.0, 2.0);
        }
    }
    return vec4<f32>(o * (1.0 + gain), finish);
}

// CLASSIC wheel spin blur (0x40ca90): a wheel's alloy layer drawn as its blurred level's (`g.wheel_tex`)
fn wheel_layer(layer: f32) -> f32 {
    if (g.wheel_tex.x >= 0.0 && abs(layer - g.wheel_tex.x) < 0.5) {
        return g.wheel_tex.y;
    }
    return layer;
}

// REMASTER (#770 phase 2): a car's window glass, scene.rs `CAR_GLASS_ENV` (inside the gloss band), and the fragment codes
// `remaster_vertex` hands it on as: Reflection (the Classic blend's band, as 1) and Enhanced (the gloss finish's, as 4.75)
const CAR_GLASS_ENV: f32 = 1.25;
const CAR_GLASS_REFLECT: f32 = 1.25;
const CAR_GLASS_FINISH: f32 = 4.6;
// REMASTER (#800 phase 1) [design choice]: a car window's glints, as the building glass's (`GLASS_SHINE`, `GLASS_SPEC`,
// `GLASS_GLINT_GAIN`): the sun's sharp glint (exponent, gain), the car lights' and street lamps' glints (gain; the distance
// they are looked for along the mirrored eye ray, m) and their Schlick base (a window of plain glass)
const CAR_GLASS_SHINE: f32 = 150.0;
const CAR_GLASS_SPEC: f32 = 3.0;
const CAR_GLASS_GLINT_GAIN: f32 = 1.0;
const CAR_GLASS_REACH: f32 = 120.0;
const CAR_GLASS_F0: f32 = 0.04;

// REMASTER (#770 phase 2): is the fragment code `env` a car's window glass?
fn car_glass(env: f32) -> bool {
    return abs(env - CAR_GLASS_FINISH) < 0.05 || abs(env - CAR_GLASS_REFLECT) < 0.05;
}

// REMASTER: the vertex stage only places things; lit objects keep their unlit colour and
// marks for fs_remaster (1 = Reflection, 4.75 / 5 / 5.25 = gloss / metallic / pearl finish, 1.25 / 4.6 car glass), which does its own fog (the
// vertex fog is for the particles).
@vertex
fn vs_remaster(v: VsIn, @builtin(vertex_index) vi: u32) -> VsOut {
    return remaster_vertex(v, vi);
}

// REMASTER light split (#444 phase 2): the world with its second stream (render.rs `SPLIT_ATTRS`, `lightsplit::world_shares`)
@vertex
fn vs_remaster_world(v: VsIn, @location(6) split_sun: vec4<f32>, @location(7) split_lamp: vec4<f32>, @location(8) split_n: vec4<f32>, @location(9) lift: vec4<f32>, @builtin(vertex_index) vi: u32) -> VsOut {
    var o = remaster_vertex(v, vi);
    o.split_sun = split_sun;
    o.split_lamp = split_lamp;
    o.lift = lift;
    o.snormal = vec4<f32>((g.model * vec4<f32>(split_n.xyz, 0.0)).xyz, split_n.w);
    return o;
}

// REMASTER (#740) [O]: a fragment's position derivatives (the face normal, the normal maps' tangent frames). Those of
// the world position carry its f32 rounding: about 3e-5 m at 500 m from the origin (Atlantika's café, -380, 466) against
// a step of a few mm per pixel, a 1 % tilt that differs from pixel to pixel, which a mirror (frameless glass) turned
// into grain over its reflection, RT or not. The camera-relative position (`VsOut::rel`) holds small numbers, so its
// derivatives are clean; a stage that leaves it 0 gets the world position's.
struct SurfDp {
    x: vec3<f32>,
    y: vec3<f32>,
}

fn surf_dp(i: VsOut) -> SurfDp {
    let rel = any(i.rel.xyz != vec3<f32>(0.0));
    var o: SurfDp;
    o.x = select(dpdx(i.wpos), dpdx(i.rel.xyz), rel);
    o.y = select(dpdy(i.wpos), dpdy(i.rel.xyz), rel);
    return o;
}

fn remaster_vertex(v: VsIn, vi: u32) -> VsOut {
    var o: VsOut;
    // CHEAT tribute to tron (#320): the corner of the non-indexed triangle, as vs_main (the Neon grid's edges)
    let corner = vi % 3u;
    o.bary = vec3<f32>(f32(corner == 0u), f32(corner == 1u), f32(corner == 2u));
    let world = g.model * vec4<f32>(unspin(v.pos, v.env), 1.0);
    o.clip = g.view_proj * world;
    o.uv = v.uv;
    o.layer = wheel_layer(v.layer);
    o.env_uv = vec2<f32>(0.0);
    o.env = 0.0;
    o.rel.w = fog_at(world.xyz);
    o.wpos = world.xyz;
    o.rel = vec4<f32>(world.xyz - g.cam_pos.xyz, o.rel.w);
    o.wnormal = (g.model * vec4<f32>(unspin(v.normal, v.env), 0.0)).xyz;
    let live = live_paint(v.color.rgb, v.env);
    // REMASTER (#467): a lit textured scene-object face (cars and wheels set myw_n.y = 1) takes the base the original's
    // object renderer gives it, 200 x ObjectBrightness (0x4407b6, as Classic's `D3D_PROP_TEX_FACE`), not its MYO face
    // colour, which is only ~0.08 on the airship, hovercraft, helicopters and tanks and left their textures black
    let prop_tex = g.ambient.w > 0.5 && g.myw_n.y < 0.5 && v.layer >= 0.0;
    let col = select(live.rgb, D3D_PROP_TEX_FACE * g.obj_bright.rgb, prop_tex);
    o.albedo = select(vec3<f32>(1.0), col * g.gain.rgb, g.ambient.w > 0.5);
    // (REMASTER cliff material, #725: a tagged face's colour is its light times the piece's Tint, which may brighten the
    // rock past 1, procgen/fill.rs `TINT_MAX`; every other face keeps the limit at 1)
    let colour_max = select(1.0, CLIFF_COLOUR_MAX, v.env > CLIFF_ENV - 0.5 && v.env < CLIFF_ENV + 1.5);
    o.color = vec4<f32>(min(col * g.gain.rgb, vec3<f32>(colour_max)), select(v.color.a, v.color.a * g.wheel_tex.z, WHEEL_DISC));
    if (g.ambient.w > 0.5 && v.env > 0.5 && v.env < 2.5) {
        // gloss: 0 Flat / Gouraud, 1 Reflection (the Classic blend), 4.75 Enhanced paint (paint.wgsl's gloss finish); a car's
        // window glass (scene.rs `CAR_GLASS_ENV`, #770 phase 2) 1.25 / 4.6, the same to everything but `car_glass`
        // (APPROX: Flat / Gouraud carry no glass tag)
        let pane = abs(v.env - CAR_GLASS_ENV) < 0.05;
        o.env = select(select(0.0, select(1.0, CAR_GLASS_REFLECT, pane), g.env.x > 0.5), select(4.75, CAR_GLASS_FINISH, pane), g.env.x > 1.5);
        // REMASTER metallic and pearl paint (#136, #351): tagged `scene::METALLIC_ENV` (2) / `PEARL_ENV` (1.75) at
        // load, or a live-painted zone of that finish; fragment code 5 / 5.25 (free there: the calipers' vertex 5
        // is plain paint, 0), lit per pixel whatever the car shading, as polished metal
        let finish = select(tag_finish(v.env), live.w, live.w > -0.5);
        if (finish > 0.5) {
            o.env = select(5.0, 5.25, finish > 1.5);
            o.env_uv = sphere_uv(normalize(o.wnormal), world.xyz);
        }
    }
    if (g.ambient.w > 0.5 && v.env > 2.5 && v.env < 3.5) {
        // polished metal, lit per pixel whatever the options (3)
        o.env = 3.0;
        o.env_uv = sphere_uv(normalize(o.wnormal), world.xyz);
    }
    if (g.ambient.w > 0.5 && v.env > 3.5 && v.env < 4.5) {
        // self-lit lamp parts (generated lenses and LED bars, procgen.rs `LAMP_ENV`): their
        // own colour, unlit (4)
        o.env = 4.0;
    }
    // generated calipers (5) are plain lit paint; carbon fibre (6) is lit per pixel whatever
    // the options
    if (g.ambient.w > 0.5 && v.env > 5.5 && v.env < 7.5) {
        o.env = select(6.0, 7.0, v.env > 6.5);
    }
    // retro-reflective road sign faces (scene.rs `RETRO_ENV`), props and world alike (8)
    if (v.env > 7.5 && v.env < 8.5) {
        o.env = 8.0;
    }
    // glass curtain walls (procgen/glass.rs `GLASS_ENV`, #626): 11 + the style index / 64, when the option is on
    if (v.env > 10.5 && v.env < 11.5 && glass_on()) {
        o.env = v.env;
    }
    // REMASTER cliff material (#725, procgen/fill.rs `CLIFF_ENV`): 20 + the share of gravel, for `remaster`'s mix
    if (v.env > CLIFF_ENV - 0.5 && v.env < CLIFF_ENV + 1.5) {
        o.env = v.env;
    }
    if (g.ambient.w > 0.5 && (o.env < 1.5 || o.env > 7.5) && !flag(1u)) {
        // per-pixel light off: the Classic vertex light and sphere map
        let n = normalize(o.wnormal);
        var sun_share = local_sun(world.xyz);
        if (cloud_on()) {
            sun_share = sun_share * cloud_lit(world.xyz);
        }
        o.color = vec4<f32>(min(v.color.rgb * object_light_amb(n, world.xyz, local_ambient(n, world.xyz, sky_ambient(n)), sun_share) * g.gain.rgb, vec3<f32>(1.0)), v.color.a);
        o.env_uv = sphere_uv(n, world.xyz);
    }
    // env-mapped scene objects (scene.rs `PROP_ENV`, 9): the Classic light and texture coordinates
    if (g.ambient.w > 0.5 && v.env > 8.5 && v.env < 9.5) {
        let n = normalize(o.wnormal);
        o.env = 9.0;
        o.env_uv = prop_env_uv(n, o.clip, -1.0, 0.2475);
        o.color = vec4<f32>(min(v.color.rgb * prop_env_light(world.xyz) * g.gain.rgb, vec3<f32>(1.0)), v.color.a);
    }
    return o;
}

// REMASTER DEBUG view 6: lamp shadow layers, a colour per layer, dark where a car shadows the
// point (fs_remaster only: Classic layouts have no group 2)
fn lamp_shadow_debug(i: VsOut) -> vec3<f32> {
    var c = vec3<f32>(1.0);
    let count = u32(g.lamp_n.x + 0.5);
    let n = normalize(i.wnormal);
    for (var k = 0u; k < count; k++) {
        let layer = lamp_slot(k);
        if (layer >= 0.0 && flag(512u)) {
            let l = u32(layer + 0.5);
            let tint = vec3<f32>(f32(l % 2u), f32((l / 2u) % 2u), 1.0 - f32(l % 2u));
            c = min(c, mix(tint, vec3<f32>(1.0), spot_vis(l, i.wpos, n)));
        }
    }
    // the headlight layers
    let spots = u32(g.spot_n.x + 0.5);
    for (var k = 0u; k < spots; k++) {
        let layer = g.spots[4u * k + 3u].w;
        if (layer >= 0.0 && flag(512u)) {
            let l = u32(layer + 0.5);
            let tint = vec3<f32>(f32(l % 2u), 1.0, 0.0);
            c = min(c, mix(tint, vec3<f32>(1.0), spot_vis(l, i.wpos, n)));
        }
    }
    return c;
}

// REMASTER: anisotropic sampling, alpha to coverage (MSAA), per-pixel object light, fog and
// sphere map, clear coat on the Reflection layer, Enhanced paint.
// REMASTER: this frame's env cube towards `r`, softened by 5 taps `spread` apart (the cube has no mips);
// linear light, as sampled
fn cube_soft(r: vec3<f32>, spread: f32) -> vec3<f32> {
    let t1 = normalize(cross(r, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(r.y) > 0.9))) * spread;
    let t2 = cross(normalize(r), t1);
    var e0 = textureSampleLevel(env_cube, samp, r, 0.0).rgb;
    e0 += textureSampleLevel(env_cube, samp, r + t1, 0.0).rgb + textureSampleLevel(env_cube, samp, r - t1, 0.0).rgb;
    e0 += textureSampleLevel(env_cube, samp, r + t2, 0.0).rgb + textureSampleLevel(env_cube, samp, r - t2, 0.0).rgb;
    return e0 / 5.0;
}

// REMASTER paint flakes' glint towards the half vector `h` at car-space point `lp`, in cells of `size`: the normal
// tilted by up to `tilt` per cell, raised to `shine`
fn flake_glint(lp: vec3<f32>, size: f32, n: vec3<f32>, h: vec3<f32>, tilt: f32, shine: f32) -> f32 {
    let nf = normalize(n + (flake_hash(vec3<i32>(floor(lp / size))) * 2.0 - 1.0) * tilt);
    return pow(max(dot(nf, h), 0.0), shine);
}

// REMASTER a world point in the car's own space (the rigid `g.model` undone), so paint flakes ride with the car
fn car_space(p: vec3<f32>) -> vec3<f32> {
    let d = p - g.model[3].xyz;
    return vec3<f32>(dot(g.model[0].xyz, d) / dot(g.model[0].xyz, g.model[0].xyz), dot(g.model[1].xyz, d) / dot(g.model[1].xyz, g.model[1].xyz), dot(g.model[2].xyz, d) / dot(g.model[2].xyz, g.model[2].xyz));
}

// REMASTER the flakes' brightness in a pixel (0.. about 1): the cells start at `cell` and double in size so one spans
// PAINT_FLAKE_PX pixels or more (never finer: no shimmer), blended between two sizes, and dim with each doubling
fn paint_flake(lp: vec3<f32>, n: vec3<f32>, h: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, cell: f32, tilt: f32, shine: f32) -> f32 {
    let lod = max(log2(max(length(dp_x), length(dp_y)) * PAINT_FLAKE_PX / cell), 0.0);
    let l0 = floor(lod);
    let size = cell * exp2(l0);
    return mix(flake_glint(lp, size, n, h, tilt, shine), flake_glint(lp, 2.0 * size, n, h, tilt, shine), lod - l0) / (1.0 + lod);
}

// REMASTER paint flakes: three uniform numbers per lattice cell (PCG 3D)
fn flake_hash(c: vec3<i32>) -> vec3<f32> {
    var v = bitcast<vec3<u32>>(c) * 1664525u + vec3<u32>(1013904223u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v = v ^ (v >> vec3<u32>(16u));
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v) / 4294967295.0;
}

// REMASTER rain (#201 phase 5, 09-remaster 9.47.5) [design choice]: wet and dirty cars. `g.car_fx` x how wet the paint is,
// y the mud, z the part (1 body, 2 wheel), w the wheel radius; `g.car_frame` the body's wheel frame in car-local view space
// (forward = -z): half track, front axle z, rear axle z, hub height. Both 0 on every other draw, in Classic and when dry.
// water beads (#770 phase 1; the cell's size, the amount and the rain are `g.car_bead`, live: grime.rs CAR_BEAD_*): pinned.
// A face's beads lie in the plane across the car axis its normal follows most (top, sides, nose and tail). Where the next
// axis comes within CARWET_BLEND of it both planes' beads show, at CARWET_SEAM of their size on the seam itself
const CARWET_BLEND: f32 = 0.25;
const CARWET_SEAM: f32 = 0.75;
// a plane's beads stay round on a face that leans away from it, up to this stretch of the projection
const CARWET_SLOPE_MAX: f32 = 3.0;
// the cells holding a bead on fully wet paint: `g.car_bead.y`, of which the upright faces keep this share (the water runs off)
const CARWET_SIDE: f32 = 0.6;
// a bead's radius as a share of its cell: smallest, largest
const CARWET_SIZE_MIN: f32 = 0.22;
const CARWET_SIZE_MAX: f32 = 0.45;
// shape: a bead is out of round by up to CARWET_WARP (an ellipse's long axis over its short one, less 1); on upright faces
// it sags instead (taller by up to CARWET_SAG, its top narrower by CARWET_DROOP); CARWET_MERGE of the beads are two drops
// that ran together
const CARWET_WARP: f32 = 0.3;
const CARWET_SAG: f32 = 0.45;
const CARWET_DROOP: f32 = 0.3;
const CARWET_MERGE: f32 = 0.35;
// life (`g.car_dose`: the rain a face has taken, in bead lives): a bead pops in over CARWET_BORN of its life at CARWET_YOUNG
// of its size, grows as more rain joins it and drains away over the last CARWET_GONE of it; then the cell's next bead lands
// somewhere else in it. A cell's beads live 1 / (CARWET_PACE_MIN .. CARWET_PACE_MAX) of the mean life
const CARWET_BORN: f32 = 0.012;
const CARWET_YOUNG: f32 = 0.8;
const CARWET_GONE: f32 = 0.06;
const CARWET_PACE_MIN: f32 = 0.6;
const CARWET_PACE_MAX: f32 = 1.6;
// a bead the rain has just made is this much bigger and mirrors this much more for a moment (the splash)
const CARWET_SPLASH: f32 = 0.35;
const CARWET_FLASH: f32 = 2.0;
// how strongly a bead mirrors the surroundings (in full at its edge, CARWET_ENV_CROWN of it on its crown)
const CARWET_ENV: f32 = 0.35;
const CARWET_ENV_CROWN: f32 = 0.7;
// the sky's window on a bead (the soft bright spot on the side that mirrors straight up): Blinn-Phong exponent and gain on
// the surroundings overhead
const CARWET_SKY_SHINE: f32 = 40.0;
const CARWET_SKY: f32 = 0.6;
// a bead's sun glint: Blinn-Phong exponent and gain
const CARWET_SHINE: f32 = 900.0;
const CARWET_GLINT: f32 = 3.0;
// the bead as a lens: its contact edge this much darker, its side towards the sun darker by CARWET_SHADE, and the light it
// gathers on the far side brighter by CARWET_CAUSTIC (both with the sun's strength)
const CARWET_RIM: f32 = 0.35;
const CARWET_SHADE: f32 = 0.3;
const CARWET_CAUSTIC: f32 = 0.6;
// beads fade into the sheen when a cell spans fewer pixels than this (twice this: fully shown), so they never shimmer
const CARWET_PX: f32 = 2.0;
// bead sizes (#655): three layers of beads, small / medium / big, each its own lattice (a bead stays inside its cell). A
// layer's cell is this many times `g.car_bead.x`
const CARWET_CELL_SMALL: f32 = 0.6;
const CARWET_CELL_MEDIUM: f32 = 1.0;
const CARWET_CELL_BIG: f32 = 1.6;
// the share of the cells holding a bead (`g.car_bead.y`) each layer takes (they add up to 1: many small drops, few big ones)
const CARWET_SHARE_SMALL: f32 = 0.55;
const CARWET_SHARE_MEDIUM: f32 = 0.3;
const CARWET_SHARE_BIG: f32 = 0.15;
// the water film's extra mirror: Schlick F0 and gain
const CARWET_F0: f32 = 0.04;
const CARWET_COAT: f32 = 0.6;
// glass (#770 phase 2, `car_glass`): its beads this much wider and flatter (the dome's slope over this), their contact
// edge's darkening this share of the paint's (the dark cabin behind shows little of it)
const CARWET_GLASS_FLAT: f32 = 1.6;
const CARWET_GLASS_RIM: f32 = 0.4;
// a bead's mirrored ray that would dive into the paint is lifted this share over the face (`car_wet_reflect`)
const CARWET_HORIZON: f32 = 0.05;
// the wind (#770 phase 2): the air's speed along a face (m/s, `g.car_air`) where it starts to move the water, and where in full
const CARWET_WIND_MIN: f32 = 25.0;
const CARWET_WIND_MAX: f32 = 60.0;
// the film's ripple in the wind: its slope, the crests' spacing (m), how fast they drift (a share of the air's speed)
const CARWET_FILM_RIPPLE: f32 = 0.04;
const CARWET_FILM_WAVE: f32 = 0.03;
const CARWET_FILM_DRIFT: f32 = 0.01;
// the ripple fades out when one of its waves spans fewer pixels than this (twice this: in full), so it never aliases into moire
const CARWET_FILM_PX: f32 = 10.0;
// small and medium beads shiver along the flow by up to this share of their radius, about this often a second
const CARWET_SHIVER: f32 = 0.15;
const CARWET_SHIVER_HZ: f32 = 9.0;
// big beads stretch along the flow and flatten by 1 + this in full wind
const CARWET_THIN: f32 = 0.5;
// the sparkle of beads too small to draw (`car_wet_sparkle`): its cells span this many pixels or more; the mean share of a
// cell a bead covers (pi x the mean square radius over CARWET_SIZE_MIN..MAX: [D] 0.366); its gain (1 = the drawn beads' energy)
const CARWET_SPARK_PX: f32 = 1.5;
const CARWET_SPARK_AREA: f32 = 0.366;
const CARWET_SPARK_GAIN: f32 = 1.0;
// running drops (#770 phase 4, `car_runners`; carwater.rs simulates them and writes them into `tex_carwater`): the radius
// bytes are full at CARWET_HEAD_R (m, carwater.rs `HEAD_R`); a part further than CARWET_CHART_TOL (m) from the chart's
// height is another surface under or over it and takes none
const CARWET_HEAD_R: f32 = 0.008;
const CARWET_CHART_TOL: f32 = 0.05;
// 1: the running drops are drawn (only by the pipelines built with `CAR_RUNNERS`, #773). 0 takes `car_runners` out of
// those too
const CARWET_RUN_ON: f32 = 1.0;
// they are drawn while an atlas texel spans this many pixels (twice this: in full)
const CARWET_RUN_LOD: f32 = 0.5;
// a running drop is never drawn thinner than this many pixels (its coverage falls instead)
const CARWET_STREAK_PX: f32 = 1.2;
// a running drop's footprint on the paint over the radius carwater.rs gives it (that of a ball of its water)
const CARWET_RUN_SIZE: f32 = 2.4;
// its tail at full speed: this many radii longer than a round drop, its end narrower by CARWET_RUN_TAPER, its dome
// flatter by 1 + CARWET_RUN_FLAT
const CARWET_RUN_STRETCH: f32 = 1.6;
const CARWET_RUN_TAPER: f32 = 0.55;
const CARWET_RUN_FLAT: f32 = 0.25;
// what it leaves behind: a wet streak CARWET_TRAIL_WET of its width along the points it passed (two points passed within
// CARWET_TRAIL_LINK seconds are joined), which thins and breaks within CARWET_TRAIL_BREAK of the trail's life into a bead
// at each point, of CARWET_TRAIL_SIZE of the drop's size; the beads dry away one by one, the first after
// CARWET_TRAIL_FIRST of the life
const CARWET_TRAIL_WET: f32 = 0.55;
const CARWET_TRAIL_SIZE: f32 = 0.45;
const CARWET_TRAIL_BREAK: f32 = 0.3;
const CARWET_TRAIL_FIRST: f32 = 0.45;
const CARWET_TRAIL_LINK: f32 = 0.2;
// the still beads a drop swept away: the first are back after this share of the regrow time (the last at all of it), each
// growing over the last CARWET_REGROW_FADE of its own wait
const CARWET_REGROW_MIN: f32 = 0.4;
const CARWET_REGROW_FADE: f32 = 0.25;
// mud on the body: full up to the hubs, gone this high over them, fading over CARDIRT_FADE (m)
const CARDIRT_HIGH: f32 = 0.22;
const CARDIRT_FADE: f32 = 0.3;
// the wheel arches: full within this many wheel radii of the axle, gone at CARDIRT_ARCH_OUT
const CARDIRT_ARCH_IN: f32 = 1.0;
const CARDIRT_ARCH_OUT: f32 = 1.55;
// ... at this share
const CARDIRT_ARCH: f32 = 0.85;
// ahead of the front axle the body takes this share (the wheels throw the mud backwards)
const CARDIRT_FRONT: f32 = 0.25;
// the rear behind the rear axle (below CARDIRT_REAR_HIGH m over the hubs) at this share
const CARDIRT_REAR: f32 = 0.6;
const CARDIRT_REAR_HIGH: f32 = 0.25;
// the rims at this share towards the tyre, CARDIRT_HUB of it at the hub
const CARDIRT_RIM: f32 = 0.8;
const CARDIRT_HUB: f32 = 0.6;
// the mud's colour (gamma), its opacity, this much darker when soaked, its wet sheen
const CARDIRT_COL: vec3<f32> = vec3<f32>(0.42, 0.38, 0.32);
const CARDIRT_ALPHA: f32 = 0.75;
const CARDIRT_WET: f32 = 0.85;
const CARDIRT_SHEEN: f32 = 0.25;
// the mud's noise: coarse and fine cell sizes (m), the fine one's share, the soft edge; CARDIRT_SPAN: how far up the mask
// the noise carries specks (0: a hard line at the mask's edge)
const CARDIRT_COARSE: f32 = 0.22;
const CARDIRT_FINE: f32 = 0.05;
const CARDIRT_FINE_SHARE: f32 = 0.35;
const CARDIRT_EDGE: f32 = 0.12;
const CARDIRT_SPAN: f32 = 0.8;
// mud x mask x this over 1 - CARDIRT_SPAN x noise is covered (0.3 mud: specks, 0.6: the lowest band filled)
const CARDIRT_GAIN: f32 = 1.9;

// REMASTER rain: the surroundings along `r`, as the paint finds them: this frame's env cube (Enhanced paint), else the
// sphere-mapped env layer `e`, else a dim grey from the track's light
fn car_env(r: vec3<f32>, e: vec3<f32>) -> vec3<f32> {
    if (g.env.x > 1.5) {
        return env_gamma(textureSampleLevel(env_cube, samp, r, 0.0).rgb);
    }
    if (g.env.x > 0.5) {
        return e;
    }
    return (g.ambient.rgb + 0.5 * g.sun.rgb) * PAINT_PLAIN_ENV;
}

// REMASTER rain: smooth value noise 0..1 over unit cells (the paint flakes' hash at the corners)
fn grime_noise(p: vec3<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * (3.0 - 2.0 * f);
    let i = vec3<i32>(c);
    let x00 = mix(flake_hash(i).x, flake_hash(i + vec3<i32>(1, 0, 0)).x, u.x);
    let x10 = mix(flake_hash(i + vec3<i32>(0, 1, 0)).x, flake_hash(i + vec3<i32>(1, 1, 0)).x, u.x);
    let x01 = mix(flake_hash(i + vec3<i32>(0, 0, 1)).x, flake_hash(i + vec3<i32>(1, 0, 1)).x, u.x);
    let x11 = mix(flake_hash(i + vec3<i32>(0, 1, 1)).x, flake_hash(i + vec3<i32>(1, 1, 1)).x, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

// REMASTER rain (#770): one plane of a car part's water beads, as `car_bead_plane` sets it for a fragment
struct BeadPlane {
    // the plane for the hash: 0 top, 1 tail, 2 right, 3 left, 4 nose
    id: i32,
    // the fragment in the plane (m)
    q: vec2<f32>,
    // the plane's axes in the world (the model's columns)
    ax_u: vec3<f32>,
    ax_v: vec3<f32>,
    // xy the way the face leans in the plane (unit, or 0), z how much longer the face is that way than its projection, less 1
    lean: vec3<f32>,
    // the rain the faces of this plane have taken (bead lives)
    dose: f32,
    // the share of the cells holding a bead
    amount: f32,
    // the beads' size here (1; less towards a seam and under the car)
    grow: f32,
    // an upright plane: its beads sag
    upright: bool,
    // the air's velocity along the plane (m/s, its axes; `g.car_air` without the rain's fall, #770 phase 2)
    flow: vec2<f32>,
    // (#770 phase 4) the chart of `tex_carwater` in this plane (0 right, 1 left, 2 top, 3 nose, 4 tail: its (u, v) is `q`),
    // the fragment's height over the far side of the car's box along the chart's axis (m) and the box's size that way
    chart: i32,
    hgt: f32,
    span: f32,
}

// REMASTER rain (#770 phase 4): where the point `q` (m) of chart `c`'s plane is in the car's atlas (`g.car_chart`), in texels
fn car_chart_at(c: i32, q: vec2<f32>) -> vec2<f32> {
    let lo = g.car_chart[0].xyz;
    var o = g.car_chart[4].xy;
    var l = lo.xy;
    if (c == 0) {
        o = g.car_chart[2].xy;
        l = lo.zy;
    } else if (c == 1) {
        o = g.car_chart[2].zw;
        l = lo.zy;
    } else if (c == 2) {
        o = g.car_chart[3].xy;
        l = lo.xz;
    } else if (c == 3) {
        o = g.car_chart[3].zw;
    }
    return o + (q - l) * g.car_chart[0].w;
}

// REMASTER rain (#770 phase 4): the atlas texel under `p` (`car_chart_at`), kept inside the texture
fn car_chart_texel(p: vec2<f32>) -> vec2<i32> {
    return clamp(vec2<i32>(floor(p)), vec2<i32>(0), vec2<i32>(textureDimensions(tex_carwater)) - 1);
}

// REMASTER rain (#770 phase 4): how far (m) a fragment of the plane `pl` is from the surface the atlas holds there (`a`: the
// state layer's alpha, the height in its upper 7 bits); far away where it holds none
fn car_chart_off(pl: BeadPlane, a: f32) -> f32 {
    let h = floor(floor(a * 255.0 + 0.5) / 2.0);
    return select(abs(pl.hgt - (h - 1.0) / 126.0 * pl.span), 1e3, h < 0.5);
}

// REMASTER rain (#770 phase 4): the seconds since a running drop passed a state texel (`s` its stamp: the slot clock's
// tick then, modulo 255, plus 1; the clock now is `g.car_chart[1].w`); very long where none has, or longer ago than half
// the clock's round (carwater.rs zeroes those)
fn car_stamp_age(s: f32) -> f32 {
    let b = floor(s * 255.0 + 0.5);
    let a = g.car_chart[1].w - (b - 1.0);
    let t = a - 255.0 * floor(a / 255.0);
    return select(t / 16.0, 1e3, b < 0.5 || t > 127.0);
}

// REMASTER rain (#770): the bead plane across car axis `axis` (0 x: the sides, 1 y: the top, 2 z: nose and tail) for a
// fragment at `lp` with the normal `ln` (both `car_space`)
fn car_bead_plane(axis: i32, lp: vec3<f32>, ln: vec3<f32>, amount: f32, grow: f32) -> BeadPlane {
    var pl: BeadPlane;
    pl.grow = grow;
    var lean = vec2<f32>(0.0);
    var across = 1.0;
    if (axis == 1) {
        pl.id = 0;
        pl.q = lp.xz;
        pl.ax_u = g.model[0].xyz;
        pl.ax_v = g.model[2].xyz;
        lean = ln.xz;
        across = abs(ln.y);
        pl.dose = g.car_dose[0].z;
        pl.amount = amount;
        pl.upright = false;
        pl.chart = 2;
        pl.hgt = lp.y - g.car_chart[0].y;
        pl.span = g.car_chart[1].y;
    } else if (axis == 0) {
        let right = ln.x > 0.0;
        pl.id = select(3, 2, right);
        pl.q = lp.zy;
        pl.ax_u = g.model[2].xyz;
        pl.ax_v = g.model[1].xyz;
        lean = ln.zy;
        across = abs(ln.x);
        pl.dose = select(g.car_dose[0].y, g.car_dose[0].x, right);
        pl.amount = amount * CARWET_SIDE;
        pl.upright = true;
        pl.chart = select(1, 0, right);
        pl.span = g.car_chart[1].x;
        pl.hgt = select(g.car_chart[0].x + pl.span - lp.x, lp.x - g.car_chart[0].x, right);
    } else {
        let rear = ln.z > 0.0;
        pl.id = select(4, 1, rear);
        pl.q = lp.xy;
        pl.ax_u = g.model[0].xyz;
        pl.ax_v = g.model[1].xyz;
        lean = ln.xy;
        across = abs(ln.z);
        pl.dose = select(g.car_dose[1].x, g.car_dose[0].w, rear);
        pl.amount = amount * CARWET_SIDE;
        pl.upright = true;
        pl.chart = select(3, 4, rear);
        pl.span = g.car_chart[1].z;
        pl.hgt = select(g.car_chart[0].z + pl.span - lp.z, lp.z - g.car_chart[0].z, rear);
    }
    let air = g.car_air.xyz;
    pl.flow = select(select(vec2<f32>(air.x, 0.0), vec2<f32>(air.z, 0.0), axis == 0), air.xz, axis == 1);
    let l = length(lean);
    pl.lean = vec3<f32>(select(vec2<f32>(0.0), lean / max(l, 1e-6), l > 1e-4), min(1.0 / max(across, 1e-3), CARWET_SLOPE_MAX) - 1.0);
    return pl;
}

// REMASTER rain (#770 phase 2, 09-remaster 9.47.5) [design choice]: the water on a wet car part at one pixel, worked out
// before its material (`car_wet_pre`) so the paint's own reflection, traced or not, sees the beads and the film, and then
// laid over the shaded colour (`car_weather`). On a dry part, or any other draw, `car_wet_none`: the normal as it is
struct CarWet {
    // the shading normal with the water on it: the film's ripple, bent by a bead's dome where one lies
    n: vec3<f32>,
    // the film's normal (the wind's ripple on the unbent normal)
    film_n: vec3<f32>,
    // how much of the pixel a drawn bead covers (its edge a pixel wide, faded in with its size in pixels)
    mask: f32,
    // the bead there: 0 on its crown .. 1 at its edge; its slope towards the sun (above 0 its sun side); its splash
    s: f32,
    lee: f32,
    splash: f32,
    // the share of the surface under beads too small to draw (`car_wet_sparkle`)
    spark: f32,
    // the mud's cover (0..CARDIRT_ALPHA)
    cover: f32,
    // a pixel's size on the car (m)
    px_m: f32,
    // window glass (`car_glass`)
    glass: bool,
}

fn car_wet_none(n: vec3<f32>) -> CarWet {
    return CarWet(n, n, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, false);
}

// REMASTER rain (#770 phase 2): the eye ray mirrored by the water's normal `w.n`; a bead's edge leaning away mirrors it
// under the unbent face `n`, into the paint it sits on: kept just over the face (the paint's horizon), not the
// ground the cube holds there. `reflect(-vd, n)` itself on a dry car.
fn car_wet_reflect(w: CarWet, n: vec3<f32>, vd: vec3<f32>) -> vec3<f32> {
    let r = reflect(-vd, w.n);
    let dn = dot(r, n);
    return select(r, normalize(r - n * (dn * (1.0 + CARWET_HORIZON))), dn < 0.0 && w.mask > 0.0);
}

// REMASTER rain (#770 phase 2): the wind's strength on a bead plane (0 .. 1): the air's speed along it (`pl.flow`)
fn car_wind(pl: BeadPlane) -> f32 {
    return smoothstep(CARWET_WIND_MIN, CARWET_WIND_MAX, length(pl.flow));
}

// REMASTER rain (#655, #770): one layer `k` of a car part's water beads in the plane `pl` (see CARWET_CELL_*): its cells are
// `scale` x `g.car_bead.x` and it holds `share` of the beads. A cell holds one bead at most, pinned: an out-of-round blob or
// two that ran together, which lives through one of the cell's generations (`pl.dose`) and is then replaced by another
// somewhere else in the cell. `inv` 1 / the model's scale, `n` the unbent normal; the bead, if the pixel is in one, goes on
// top of `wet` (#770 phase 2: its dome as a normal, not a colour), and a layer too fine to draw adds to `wet.spark`.
// Wind (`wind`, the flow's direction `fd` in the plane): the small and medium beads shiver, the big ones stretch and thin.
fn car_bead_layer(wet: ptr<function, CarWet>, k: i32, scale: f32, share: f32, pl: BeadPlane, inv: f32, n: vec3<f32>, wind: f32, fd: vec2<f32>) {
    let size = max(g.car_bead.x, 1e-3) * scale;
    // shown once a cell spans a few pixels; finer, the layer's beads sparkle (`car_wet_sparkle`)
    let big_px = smoothstep(CARWET_PX, 2.0 * CARWET_PX, size / max((*wet).px_m, 1e-7));
    (*wet).spark += (1.0 - big_px) * pl.amount * share * CARWET_SPARK_AREA * pl.grow * pl.grow * (1.0 - (*wet).cover);
    let show = big_px * (1.0 - (*wet).cover);
    if (show <= 0.0 || pl.grow <= 0.0) {
        return;
    }
    let cell = pl.q / size;
    let id = floor(cell);
    let key = vec3<i32>(i32(id.x), i32(id.y), pl.id * 3 + k);
    let h0 = flake_hash(key);
    // the cell's generation and how far its bead is through its life
    let life = h0.x + pl.dose * mix(CARWET_PACE_MIN, CARWET_PACE_MAX, h0.y);
    let gen = floor(life);
    let p = life - gen;
    let gk = key + vec3<i32>(i32(gen) * 7919, i32(gen) * 3571, 31);
    let h = flake_hash(gk);
    if (h.x >= pl.amount * share) {
        return;
    }
    let h2 = flake_hash(gk + vec3<i32>(11, 5, 101));
    // the wind (#770 phase 2): a big bead is stretched along the flow by `stretch` and flattened as much
    let stretch = 1.0 + select(0.0, CARWET_THIN * wind, k == 2);
    // its shape at full size, in cells: the main blob's short radius `r0`, long by `asp`, with a second drop it reaches
    // 1.6 radii from its centre; all of it stays inside the cell. On glass wider and flatter (CARWET_GLASS_FLAT)
    let merged = h2.y < CARWET_MERGE;
    let asp = (1.0 + select(CARWET_WARP, CARWET_SAG, pl.upright) * h2.x) * stretch;
    let reach = select(asp, max(asp, 1.6), merged);
    let flat = select(1.0, CARWET_GLASS_FLAT, (*wet).glass);
    let r0 = min(mix(CARWET_SIZE_MIN, CARWET_SIZE_MAX, h.z) * flat, 0.5 / reach);
    let centre = 0.5 + (vec2<f32>(h.y, h2.z) - 0.5) * (1.0 - 2.0 * r0 * reach);
    // its age: popped in by a rain drop (a moment bigger and brighter), growing, draining away at the end
    let splash = (1.0 - smoothstep(0.0, 2.0 * CARWET_BORN, p)) * g.car_bead.z;
    let age = smoothstep(0.0, CARWET_BORN, p) * mix(CARWET_YOUNG, 1.0, sqrt(p)) * (1.0 - smoothstep(1.0 - CARWET_GONE, 1.0, p));
    // (#770 phase 4) a running drop that passed over the bead's place took it along: it is back after its own share of the
    // regrow time, growing (the state layer of `tex_carwater` at the bead's centre; a car without running drops: 1)
    var back = 1.0;
    if (g.car_bead.w > 0.5) {
        let st = textureLoad(tex_carwater, car_chart_texel(car_chart_at(pl.chart, (id + centre) * size)), 2 * (i32(g.car_bead.w + 0.5) - 1), 0);
        let wait = g.car_chart[4].z * mix(CARWET_REGROW_MIN, 1.0, fract(h0.y * 13.7 + h0.z));
        back = select(smoothstep((1.0 - CARWET_REGROW_FADE) * wait, wait, car_stamp_age(st.r)), 1.0, car_chart_off(pl, st.a) > CARWET_CHART_TOL);
    }
    let r1 = r0 * age * pl.grow * (1.0 + CARWET_SPLASH * splash) * back;
    if (r1 <= 1e-4) {
        return;
    }
    // from its centre, measured on the face (the projection is shorter along the face's lean)
    var d = cell - id - centre;
    // the wind (#770 phase 2): a small or medium bead shivers along the flow, as far as its cell has room
    if (k < 2 && wind > 0.0) {
        let room = max(min(min(centre.x, 1.0 - centre.x), min(centre.y, 1.0 - centre.y)) - r1 * reach, 0.0);
        d = d - fd * (min(CARWET_SHIVER * r1, room) * wind * sin(6.2831853 * (g.water_t.x * CARWET_SHIVER_HZ * mix(0.7, 1.3, h2.x) + h0.z)));
    }
    d = d + pl.lean.xy * (dot(d, pl.lean.xy) * pl.lean.z);
    let ang = fract(h0.z + 3.0 * h.y) * 3.14159265;
    var ax = select(vec2<f32>(cos(ang), sin(ang)), vec2<f32>(0.0, 1.0), pl.upright);
    if (k == 2 && wind > 0.0) {
        // (a stretched bead lies along the flow; `ax` and the flow are unit, `select` keeps their sign together)
        let along = select(fd, -fd, dot(fd, ax) < 0.0);
        ax = normalize(mix(ax, along, wind) + vec2<f32>(1e-5, 0.0));
    }
    let ay = vec2<f32>(-ax.y, ax.x);
    let loc = vec2<f32>(dot(d, ax), dot(d, ay));
    // the main blob: an ellipse; a sagging one is narrower towards its top
    let wide = select(1.0, 1.0 - CARWET_DROOP * clamp(loc.x / (r1 * asp), -1.0, 1.0), pl.upright);
    let pe = loc / vec2<f32>(r1 * asp, r1 * wide);
    let s1 = length(pe);
    var sdf = (s1 - 1.0) * r1;
    var grad = ax * (pe.x / asp) + ay * (pe.y / wide);
    var rr = r1;
    if (merged) {
        // the drop that ran into it: a smooth union
        let dir = normalize(ax * (2.0 * h2.z - 1.0) + ay * select(-0.7, 0.7, h2.y * 2.0 > CARWET_MERGE));
        let r2 = r1 * mix(0.5, 0.75, fract(h2.y * 37.0));
        let d2 = d - dir * (0.75 * r1);
        let l2 = length(d2);
        let sdf2 = l2 - r2;
        let kk = 0.6 * r2;
        let hh = clamp(0.5 + 0.5 * (sdf2 - sdf) / kk, 0.0, 1.0);
        sdf = mix(sdf2, sdf, hh) - kk * hh * (1.0 - hh);
        grad = mix(d2 / max(l2, 1e-5), grad / max(length(grad), 1e-5), hh);
        rr = mix(r2, r1, hh);
    }
    if (sdf >= 0.0) {
        return;
    }
    // a dome: the normal tilts outwards towards the bead's edge (`s` 0 on the crown, 1 at the edge), less on glass and
    // on a bead the wind has stretched
    let s = clamp(1.0 + sdf / rr, 0.0, 1.0);
    let gd = grad / max(length(grad), 1e-5);
    let t = (pl.ax_u * gd.x + pl.ax_v * gd.y) * inv;
    let st = s / (flat * stretch);
    let nb = normalize(n * sqrt(max(1.0 - st * st, 0.05)) + t * st);
    // the edge takes a pixel; on top of what the layers below left
    let w = show * clamp(-sdf * size / max((*wet).px_m, 1e-7), 0.0, 1.0);
    (*wet).n = normalize(mix((*wet).n, nb, w));
    (*wet).s = mix((*wet).s, s, w);
    (*wet).lee = mix((*wet).lee, dot(t, g.sun_dir.xyz) * s, w);
    (*wet).splash = mix((*wet).splash, splash, w);
    (*wet).mask = w + (*wet).mask * (1.0 - w);
}

// REMASTER rain (#770 phase 4): a dome of the running drops' water on top of `wet`, in the plane `pl`: `gd` the way out of
// it at the pixel (unit, in the plane), `s` 0 on its crown .. 1 at its edge, `edge` how far the pixel is inside (m), `flat`
// how much flatter than a still bead it is, `gain` its coverage. As the still beads' (`car_bead_layer`).
fn car_dome(wet: ptr<function, CarWet>, pl: BeadPlane, inv: f32, n: vec3<f32>, gd: vec2<f32>, s: f32, edge: f32, flat: f32, gain: f32) {
    let t = (pl.ax_u * gd.x + pl.ax_v * gd.y) * inv;
    let st = s / (select(1.0, CARWET_GLASS_FLAT, (*wet).glass) * flat);
    let nb = normalize(n * sqrt(max(1.0 - st * st, 0.05)) + t * st);
    let w = gain * clamp(edge / max((*wet).px_m, 1e-7), 0.0, 1.0) * (1.0 - (*wet).cover);
    (*wet).n = normalize(mix((*wet).n, nb, w));
    (*wet).s = mix((*wet).s, s, w);
    (*wet).lee = mix((*wet).lee, dot(t, g.sun_dir.xyz) * s, w);
    (*wet).splash = (*wet).splash * (1.0 - w);
    (*wet).mask = w + (*wet).mask * (1.0 - w);
}

// REMASTER rain (#770 phase 4): the point a running drop passed in state texel `t` of car slot `slot`, as `car_runners` draws
// what it left there: `d` from the point to the pixel at `tf` (m, measured on the face of `pl`), the radius of the bead
// there and of the wet streak through it (both 0: nothing, or dried up), the seconds since the drop passed
struct TrailPoint {
    d: vec2<f32>,
    bead: f32,
    streak: f32,
    age: f32,
}

fn car_trail_point(pl: BeadPlane, slot: i32, t: vec2<i32>, tf: vec2<f32>, tex_m: f32, reach: f32) -> TrailPoint {
    let v = textureLoad(tex_carwater, car_chart_texel(vec2<f32>(t)), 2 * slot, 0);
    let life = max(g.car_chart[4].w, 0.05);
    let age = car_stamp_age(v.r);
    if (v.b <= 0.0 || age >= life) {
        return TrailPoint(vec2<f32>(0.0), 0.0, 0.0, 1e3);
    }
    let a = age / life;
    let by = u32(v.g * 255.0 + 0.5);
    var d = (tf - (vec2<f32>(t) + (vec2<f32>(f32(by >> 4u), f32(by & 15u)) + 0.5) / 16.0)) * tex_m;
    d = d + pl.lean.xy * (dot(d, pl.lean.xy) * pl.lean.z);
    let h = flake_hash(vec3<i32>(t.x, t.y, 977 + pl.id));
    let end = mix(CARWET_TRAIL_FIRST, 1.0, h.x);
    let r = min(v.b * CARWET_HEAD_R * CARWET_RUN_SIZE, reach) * (1.0 - smoothstep(0.7 * end, end, a));
    let broke = smoothstep(0.5 * CARWET_TRAIL_BREAK, CARWET_TRAIL_BREAK, a);
    return TrailPoint(d, r * mix(CARWET_TRAIL_WET, CARWET_TRAIL_SIZE * mix(0.6, 1.0, h.y), broke), r * CARWET_TRAIL_WET * (1.0 - broke), age);
}

// REMASTER rain (#770 phase 4, 09-remaster 9.47.5) [design choice]: the running drops of a car near the camera, on top of
// its still beads (`wet`): the drops carwater.rs simulates, read from the car's two layers of `tex_carwater` in the 3 x 3
// texels round the pixel of the plane `pl` (the one its normal follows most; near an edge carwater.rs puts a drop into
// both charts).
// First what the drops left (the state layer): every texel a drop passed holds the point it passed at. Points next to
// each other that were passed within CARWET_TRAIL_LINK seconds are one drop's way: a wet streak joins them, which thins
// and breaks (CARWET_TRAIL_BREAK), leaving a bead at each point; the beads dry one by one. Of all that the pixel is in,
// the one it is deepest in is drawn.
// Then the drops themselves (the head layer): round ahead of the centre, behind it a tail as long as the drop is fast.
// Nothing is drawn thinner than CARWET_STREAK_PX pixels (it covers less instead).
fn car_runners(wet: ptr<function, CarWet>, pl: BeadPlane, inv: f32, n: vec3<f32>) {
    let slot = i32(g.car_bead.w + 0.5) - 1;
    let tex_m = 1.0 / max(g.car_chart[0].w, 1.0);
    let px = max((*wet).px_m, 1e-7);
    let show = smoothstep(CARWET_RUN_LOD, 2.0 * CARWET_RUN_LOD, tex_m / px);
    if (slot < 0 || show <= 0.0) {
        return;
    }
    let tf = car_chart_at(pl.chart, pl.q);
    let ti = car_chart_texel(tf);
    // (a part under or over the surface the chart holds, a mirror's stalk, the boot under a wing: none; and nothing more
    // to read where no drop or stamp is within a texel, the state alpha's lowest bit)
    let here = textureLoad(tex_carwater, ti, 2 * slot, 0).a;
    if (car_chart_off(pl, here) > CARWET_CHART_TOL || (u32(here * 255.0 + 0.5) & 1u) == 0u) {
        return;
    }
    // (a drop reaches one texel at most from its centre) and the thinnest thing drawn
    let reach = 0.95 * tex_m;
    let thin = 0.5 * CARWET_STREAK_PX * px;
    // the deepest of the beads and streaks: x how far out of it (0 centre .. 1 edge), y its radius there, z its radius as drawn
    // (no arrays here: the points are read again for their streaks; indexed arrays slow the whole scene shader down)
    var best = vec3<f32>(1.0, 0.0, 0.0);
    var best_g = vec2<f32>(0.0);
    for (var k = 0; k < 9; k++) {
        let a = car_trail_point(pl, slot, ti + vec2<i32>(k % 3 - 1, k / 3 - 1), tf, tex_m, reach);
        if (a.bead <= 0.0) {
            continue;
        }
        let la = length(a.d);
        let ra = max(a.bead, thin);
        if (la < ra * best.x) {
            best = vec3<f32>(la / ra, a.bead, ra);
            best_g = a.d / max(la, 1e-9);
        }
        if (a.streak <= 0.0) {
            continue;
        }
        // its streaks to the points after it: right, below left, below, below right
        for (var q = 0; q < 4; q++) {
            let x = k % 3 + select(q - 2, 1, q == 0);
            let y = k / 3 + select(1, 0, q == 0);
            if (x < 0 || x > 2 || y > 2) {
                continue;
            }
            let b = car_trail_point(pl, slot, ti + vec2<i32>(x - 1, y - 1), tf, tex_m, reach);
            if (b.streak <= 0.0 || abs(a.age - b.age) > CARWET_TRAIL_LINK) {
                continue;
            }
            // (the pixel is at the origin: the points are at -a.d and -b.d)
            let ab = a.d - b.d;
            let t = clamp(dot(a.d, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
            let c = a.d - ab * t;
            let lc = length(c);
            let r = mix(a.streak, b.streak, t);
            let rc = max(r, thin);
            if (lc < rc * best.x) {
                best = vec3<f32>(lc / rc, r, rc);
                best_g = c / max(lc, 1e-9);
            }
        }
    }
    if (best.x < 1.0) {
        car_dome(wet, pl, inv, n, best_g, best.x, (1.0 - best.x) * best.z, 1.0 + CARWET_RUN_FLAT, show * best.y / best.z);
    }
    // the drops
    for (var k = 0; k < 9; k++) {
        let t = ti + vec2<i32>(k % 3 - 1, k / 3 - 1);
        let v = textureLoad(tex_carwater, car_chart_texel(vec2<f32>(t)), 2 * slot + 1, 0);
        if (v.b <= 0.0) {
            continue;
        }
        let bx = u32(v.r * 255.0 + 0.5);
        let by = u32(v.g * 255.0 + 0.5);
        let r = min(v.b * CARWET_HEAD_R * CARWET_RUN_SIZE, reach);
        let rr = max(r, thin);
        var d = (tf - (vec2<f32>(t) + (vec2<f32>(f32(bx >> 2u), f32(by >> 2u)) + 0.5) / 64.0)) * tex_m;
        d = d + pl.lean.xy * (dot(d, pl.lean.xy) * pl.lean.z);
        let ang = (v.a * 255.0 + 0.5) / 256.0 * 6.2831853;
        var dir = vec2<f32>(cos(ang), sin(ang));
        dir = normalize(dir + pl.lean.xy * (dot(dir, pl.lean.xy) * pl.lean.z));
        let tail = min(f32(((bx & 3u) << 2u) | (by & 3u)) / 15.0, max(reach / rr - 1.0, 0.0) / CARWET_RUN_STRETCH);
        // round ahead of its centre; behind it longer by the tail and narrower towards its end
        let perp = vec2<f32>(-dir.y, dir.x);
        let along = dot(d, dir);
        let len = rr * select(1.0 + CARWET_RUN_STRETCH * tail, 1.0, along > 0.0);
        let u = along / len;
        let wide = rr * (1.0 - CARWET_RUN_TAPER * tail * clamp(-u, 0.0, 1.0));
        let pe = vec2<f32>(u, dot(d, perp) / wide);
        let s = length(pe);
        if (s >= 1.0) {
            continue;
        }
        let grad = dir * (pe.x / len) + perp * (pe.y / wide);
        car_dome(wet, pl, inv, n, grad / max(length(grad), 1e-9), s, (1.0 - s) * min(len, wide), 1.0 + CARWET_RUN_FLAT * tail, show * r / rr);
    }
}

// REMASTER rain: a car part's mud cover (0..CARDIRT_ALPHA) at `lp` (`car_space`): where the wheels throw it (body), or the
// rim towards the tyre (wheel; car_space is the wheel's own, it turns)
fn car_mud_cover(lp: vec3<f32>) -> f32 {
    let dirt = g.car_fx.y;
    if (dirt <= 0.0) {
        return 0.0;
    }
    let radius = max(g.car_fx.w, 0.1);
    var mask = 0.0;
    if (g.car_fx.z < 1.5) {
        let hub_y = g.car_frame.w;
        let low = 1.0 - smoothstep(hub_y + CARDIRT_HIGH - CARDIRT_FADE, hub_y + CARDIRT_HIGH, lp.y);
        let df = length(vec2<f32>(lp.y - hub_y, lp.z - g.car_frame.y));
        let dr = length(vec2<f32>(lp.y - hub_y, lp.z - g.car_frame.z));
        let arch = CARDIRT_ARCH * (1.0 - smoothstep(radius * CARDIRT_ARCH_IN, radius * CARDIRT_ARCH_OUT, min(df, dr)));
        let rear = CARDIRT_REAR * smoothstep(g.car_frame.z, g.car_frame.z + 0.5, lp.z) * (1.0 - smoothstep(hub_y + CARDIRT_REAR_HIGH - CARDIRT_FADE, hub_y + CARDIRT_REAR_HIGH, lp.y));
        // forward is -z: less ahead of the front axle
        let front = mix(CARDIRT_FRONT, 1.0, smoothstep(g.car_frame.y - 0.4, g.car_frame.y, lp.z));
        mask = max(max(low, arch), rear) * front;
    } else {
        mask = CARDIRT_RIM * mix(CARDIRT_HUB, 1.0, smoothstep(0.2 * radius, 0.8 * radius, length(lp.yz)));
    }
    let noise = mix(grime_noise(lp / CARDIRT_COARSE), grime_noise(lp / CARDIRT_FINE + 17.0), CARDIRT_FINE_SHARE);
    // the mask's lower part fills first, its edge breaks into specks; more mud reaches higher
    return CARDIRT_ALPHA * smoothstep(0.0, CARDIRT_EDGE, mask * dirt * CARDIRT_GAIN - 1.0 + CARDIRT_SPAN * noise);
}

// REMASTER rain (#770 phase 2): the water on a wet car part (`CarWet`) for the unbent normal `n`, before its material.
// `glass` its window glass (`car_glass`). Only maths, hashes and `textureLoad` (it runs in non-uniform control flow)
fn car_wet_pre(n: vec3<f32>, wpos: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, glass: bool) -> CarWet {
    var w = car_wet_none(n);
    let lp = car_space(wpos);
    w.cover = car_mud_cover(lp);
    let wet = g.car_fx.x;
    if (g.car_fx.z > 1.5 || wet <= 0.0) {
        return w;
    }
    w.glass = glass;
    // the beads (#770): pinned, in the plane across the car axis the face looks along most (`first`), and near a seam in
    // the next one's too (`second`), each shrinking towards where the other takes over
    let m0 = g.model[0].xyz;
    let inv = inverseSqrt(max(dot(m0, m0), 1e-12));
    let ln = normalize(vec3<f32>(dot(m0, n), dot(g.model[1].xyz, n), dot(g.model[2].xyz, n)));
    let a = abs(ln);
    var first = 1;
    var second = select(2, 0, a.x >= a.z);
    var next = max(a.x, a.z) / max(a.y, 1e-4);
    if (a.x > a.y && a.x >= a.z) {
        first = 0;
        second = select(2, 1, a.y >= a.z);
        next = max(a.y, a.z) / a.x;
    } else if (a.z > a.y && a.z > a.x) {
        first = 2;
        second = select(0, 1, a.y >= a.x);
        next = max(a.x, a.y) / a.z;
    }
    let seam = smoothstep(1.0 - CARWET_BLEND, 1.0, next);
    // a pixel's size on the car (m), the beads' amount, and none under the car
    w.px_m = max(length(dp_x), length(dp_y)) * inv;
    let amount = g.car_bead.y * wet;
    let under = smoothstep(-0.7, -0.3, ln.y);
    // the film's ripple in the wind (#770 phase 2): crests across the flow of the face's main plane, drifting with it,
    // their fronts broken by a slow noise across; a slope along the flow
    let pf = car_bead_plane(first, lp, ln, amount, 1.0);
    let wind_f = car_wind(pf);
    // each wave fades out when it spans fewer pixels than CARWET_FILM_PX (twice that: in full), so the ripple never aliases
    // into moire (the second wave is 2.3 times finer)
    let px_inv = 1.0 / max(w.px_m, 1e-7);
    let film_f1 = smoothstep(CARWET_FILM_PX, 2.0 * CARWET_FILM_PX, CARWET_FILM_WAVE * px_inv);
    let film_f2 = smoothstep(CARWET_FILM_PX, 2.0 * CARWET_FILM_PX, CARWET_FILM_WAVE / 2.3 * px_inv);
    if (wind_f > 0.0 && film_f1 > 0.0) {
        let fd = pf.flow / max(length(pf.flow), 1e-4);
        let along = dot(pf.q, fd);
        let across = dot(pf.q, vec2<f32>(-fd.y, fd.x));
        let ph = 6.2831853 * ((along - g.water_t.x * CARWET_FILM_DRIFT * length(pf.flow)) / CARWET_FILM_WAVE) + 6.0 * grime_noise(vec3<f32>(across / (4.0 * CARWET_FILM_WAVE), along / (8.0 * CARWET_FILM_WAVE), 3.0));
        let slope = film_f1 * sin(ph) + 0.5 * film_f2 * sin(2.3 * ph + 1.7);
        let t = (pf.ax_u * fd.x + pf.ax_v * fd.y) * inv;
        w.film_n = normalize(n + t * (CARWET_FILM_RIPPLE * wind_f * slope));
        w.n = w.film_n;
    }
    for (var j = 0; j < 2; j++) {
        let grow = under * select(mix(1.0, CARWET_SEAM, seam), CARWET_SEAM * seam, j == 0);
        if (grow <= 0.0) {
            continue;
        }
        let pl = car_bead_plane(select(first, second, j == 0), lp, ln, amount, grow);
        let wind = car_wind(pl);
        let fd = pl.flow / max(length(pl.flow), 1e-4);
        // three layers, small to big (the big beads lie over the small)
        car_bead_layer(&w, 0, CARWET_CELL_SMALL, CARWET_SHARE_SMALL, pl, inv, n, wind, fd);
        car_bead_layer(&w, 1, CARWET_CELL_MEDIUM, CARWET_SHARE_MEDIUM, pl, inv, n, wind, fd);
        car_bead_layer(&w, 2, CARWET_CELL_BIG, CARWET_SHARE_BIG, pl, inv, n, wind, fd);
    }
    // (#770 phase 4) the running drops of a car near the camera lie over the still beads
    if (CAR_RUNNERS && CARWET_RUN_ON > 0.5 && g.car_bead.w > 0.5 && under > 0.0) {
        car_runners(&w, pf, inv, n);
    }
    return w;
}

// REMASTER rain (#770 phase 2): the glints of the beads too small to draw (`w.spark`, the surface share under them), kept
// to the energy the drawn beads would give: car-space cells of CARWET_SPARK_PX pixels or more (never finer: no shimmer;
// two sizes blended as `paint_flake`), each holding a bead with the chance `w.spark`, which takes one normal of a
// dome's (uniform over its disc) and mirrors the surroundings, the sky overhead and the sun with it as a drawn bead does
fn car_wet_sparkle(w: CarWet, lp: vec3<f32>, n: vec3<f32>, vd: vec3<f32>, e: vec3<f32>, sky: vec3<f32>, vis: f32) -> vec3<f32> {
    let base = max(g.car_bead.x, 1e-3) * CARWET_CELL_SMALL;
    let lod = max(log2(w.px_m * CARWET_SPARK_PX / base), 0.0);
    let l0 = floor(lod);
    let size = base * exp2(l0);
    let tu = normalize(cross(n, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9)));
    let tv = cross(n, tu);
    let hs = normalize(vec3<f32>(0.0, 1.0, 0.0) + vd);
    let hv = normalize(g.sun_dir.xyz + vd);
    let sun = g.sun.w * vis;
    var out = vec3<f32>(0.0);
    for (var k = 0; k < 2; k++) {
        let sz = size * select(1.0, 2.0, k == 1);
        let h = flake_hash(vec3<i32>(floor(lp / sz)) + vec3<i32>(17, 29, 43));
        if (h.x < w.spark) {
            let s = sqrt(fract(h.y * 7.31)) * 0.95;
            let ang = 6.2831853 * h.z;
            let nf = normalize(n * sqrt(1.0 - s * s) + (tu * cos(ang) + tv * sin(ang)) * s);
            var c = CARWET_ENV * mix(CARWET_ENV_CROWN, 1.0, (1.0 - abs(dot(nf, vd))) * (1.0 - abs(dot(nf, vd)))) * car_env(reflect(-vd, nf), e);
            c += (pow(max(dot(nf, hs), 0.0), CARWET_SKY_SHINE) * CARWET_SKY) * sky;
            c += (pow(max(dot(nf, hv), 0.0), CARWET_SHINE) * CARWET_GLINT * sun) * g.sun.rgb;
            out += c * select(1.0 - (lod - l0), lod - l0, k == 1);
        }
    }
    return out * CARWET_SPARK_GAIN;
}

// REMASTER rain: a car part's shaded colour `c0` (gamma) with its mud, its water film and its water beads (`w`, from
// `car_wet_pre`). `bent`: the material already mirrored the surroundings along `w.n` (the paint finishes, polished metal,
// #770 phase 2), so a bead adds only its lens, the sky's window, the sun's glint and a splash's flash; otherwise it mirrors
// them itself. `n` the unbent normal, `light` the diffuse light (ambient, sun, dynamic lights), `e` the sphere-mapped env
// layer, `vis` the sun's visibility.
fn car_weather(c0: vec3<f32>, w: CarWet, bent: bool, n: vec3<f32>, vd: vec3<f32>, wpos: vec3<f32>, light: vec3<f32>, e: vec3<f32>, vis: f32) -> vec3<f32> {
    var c = c0;
    let wet = g.car_fx.x;
    let body = g.car_fx.z < 1.5;
    let ndv = clamp(dot(n, vd), 0.0, 1.0);
    let fr = CARWET_F0 + (1.0 - CARWET_F0) * pow(1.0 - ndv, 5.0);
    let cover = w.cover;
    if (cover > 0.0) {
        let mud = CARDIRT_COL * mix(1.0, CARDIRT_WET, wet) * light + wet * CARDIRT_SHEEN * fr * car_env(reflect(-vd, n), e);
        c = mix(c, cap(mud), cover);
    }
    if (!body || wet <= 0.0) {
        return c;
    }
    // the water film: a little more mirror over the paint, none on the mud (rippled by the wind, `w.film_n`)
    let ndv_f = clamp(dot(w.film_n, vd), 0.0, 1.0);
    let fr_f = CARWET_F0 + (1.0 - CARWET_F0) * pow(1.0 - ndv_f, 5.0);
    c = c + wet * CARWET_COAT * fr_f * car_env(reflect(-vd, w.film_n), e) * (1.0 - cover);
    let sky = car_env(vec3<f32>(0.0, 1.0, 0.0), e);
    if (w.mask > 0.0) {
        let nb = w.n;
        let s = w.s;
        let sun = g.sun.w * vis;
        // the lens: the paint under it, darker at the contact edge (less on glass) and on the sun's side, the gathered
        // light on the far side
        let rim = CARWET_RIM * select(1.0, CARWET_GLASS_RIM, w.glass);
        var bead = c * (1.0 - rim * smoothstep(0.55, 1.0, s)) * (1.0 - CARWET_SHADE * sun * max(w.lee, 0.0));
        bead += c * (CARWET_CAUSTIC * sun * smoothstep(0.2, 0.8, -w.lee));
        // the surroundings in its skin, most at the edge, and more for a moment when the rain has just made it (with
        // `bent` the material mirrored them already: only the flash)
        let fres = 1.0 - clamp(dot(nb, vd), 0.0, 1.0);
        let skin = select(CARWET_ENV * mix(CARWET_ENV_CROWN, 1.0, fres * fres) * (1.0 + CARWET_FLASH * w.splash), CARWET_ENV * CARWET_FLASH * w.splash, bent);
        if (skin > 0.0) {
            bead += skin * car_env(car_wet_reflect(w, n, vd), e);
        }
        let hs = normalize(vec3<f32>(0.0, 1.0, 0.0) + vd);
        bead += (pow(max(dot(nb, hs), 0.0), CARWET_SKY_SHINE) * CARWET_SKY) * sky;
        let hv = normalize(g.sun_dir.xyz + vd);
        bead += (pow(max(dot(nb, hv), 0.0), CARWET_SHINE) * CARWET_GLINT * sun) * g.sun.rgb;
        c = mix(c, bead, w.mask);
    }
    if (w.spark > 0.0) {
        c = c + car_wet_sparkle(w, car_space(wpos), n, vd, e, sky, vis) * (1.0 - w.mask);
    }
    return c;
}

// REMASTER velocity blur (#690, 09-remaster 9.17): what the car shadows left of this fragment's colour (1 = none), in the
// colour space of `c` (gamma), set where the world's darkening is applied (`remaster`, `grass_light`). The `_shade` entry
// points write it to the scene pass's second target, which vblur.wgsl divides out of its taps and puts back on the centre,
// so the blur takes exactly the shadow that was drawn. A new receiver of the car shadow sets it too; lit objects and the
// early returns leave 1.
var<private> px_shade: f32 = 1.0;

// `px_shade` in the target's space (linear with HDR)
fn shade_out() -> f32 {
    return select(px_shade, pow(px_shade, GAMMA), linear());
}

// The car shadows' factor from a colour with them (`c`) and the same colour without them (`free`), after a step that is not
// a plain multiply (the day light of a night track); 1 where both are black
fn shade_ratio(c: vec3<f32>, free: vec3<f32>) -> f32 {
    let luma = vec3<f32>(0.3, 0.59, 0.11);
    let f = dot(free, luma);
    return select(1.0, clamp(dot(c, luma) / max(f, 1e-4), 0.02, 1.0), f > 1e-4);
}

// REMASTER see-through glass (#694 phase 2): `glass_see_pass` is set by the see-through pass's entry point (glass_ssr.wgsl
// `fs_glass_see`) before it calls `remaster`, which then keeps only the hole texels (`glass_hole`) and draws their pane
// without what lies behind it; it leaves the share of the scene behind that the pane lets through in `px_see` (a gamma
// space factor: tint x see-through x (1 - fresnel) x pane) and the pane in `px_pane` (for the screen-space reflections).
var<private> glass_see_pass: bool = false;
var<private> px_see: vec3<f32> = vec3<f32>(0.0);
var<private> px_pane: GlassPane;

struct ShadeOut {
    @location(0) c: vec4<f32>,
    @location(1) shade: f32,
}

@fragment
fn fs_remaster(i: VsOut) -> @location(0) vec4<f32> {
    let c = remaster(i);
    if (fade_cut(i.clip.xy)) {
        discard;
    }
    return c;
}

// REMASTER velocity blur (#690): `fs_remaster` plus the car shadows' factor
@fragment
fn fs_remaster_shade(i: VsOut) -> ShadeOut {
    let c = remaster(i);
    if (fade_cut(i.clip.xy)) {
        discard;
    }
    return ShadeOut(c, shade_out());
}

// REMASTER see-through glass (#694 phase 2, render.rs `Pass::GlassDepth`): the depth of the pane texels the opaque pass
// left out (`glass_hole`, derived as `remaster` does: the pack roughness under the same mapping, the colour key), written
// right after it, so the nearest pane wins the see-through pass and everything that reads the depth later (halos, smoke,
// the water, ambient occlusion, the fog volume, the blurs) takes the pane as the surface. No colour.
@fragment
fn fs_glass_depth(i: VsOut) {
    let c = cut_texel(i);
    if (!glass_hole(i.env, c.pane_w) || (i.layer >= 0.0 && c.a < 0.5)) {
        discard;
    }
}

// What the depth-only stages (`fs_glass_depth`, `fs_sun_pre`) cut a fragment by, derived as `remaster` does: the colour
// key's alpha (the pack's colour where there is one), the pane weight of the pack roughness under the same mapping
// (`glass_hole`), and the face normal from the screen derivatives turned to the eye. Call in uniform control flow.
struct CutTexel {
    a: f32,
    pane_w: f32,
    face_n: vec3<f32>,
}

fn cut_texel(i: VsOut) -> CutTexel {
    let vd = normalize(g.cam_pos.xyz - i.wpos);
    let dp = surf_dp(i);
    let dp_x = dp.x;
    let dp_y = dp.y;
    let wscale = pack_world(i.layer);
    let fn_raw = cross(dp_x, dp_y);
    let fn_w = fn_raw * inverseSqrt(max(dot(fn_raw, fn_raw), 1e-20));
    let face_n = select(-fn_w, fn_w, dot(fn_w, vd) >= 0.0);
    let uv = select(i.uv, world_uv(i.wpos, face_n, wscale), flag(4096u) && wscale.x > 0.0);
    let duv_x = dpdx(uv);
    let duv_y = dpdy(uv);
    let clamps = layer_clamps(i.layer) && !(flag(4096u) && wscale.x > 0.0);
    // (#804) only the samples it uses, each through one sampler: the colour key's alpha where the layer can cut (textured,
    // not `layer_solid`: there it is 1), from the pack's colour where it has one, else the layer's; the pane's roughness
    // only where `glass_hole` can take it (a `select` of the wrapping and the clamped sample took both, and the layer's
    // colour was taken under the pack's too). Explicit gradients, so the branches change no texel.
    let pack = select(vec2<i32>(-1), pack_ids(i.layer), flag(4096u));
    var t = vec4<f32>(1.0);
    var pane_w = 0.0;
    if (i.layer >= 0.0 && !layer_solid(i.layer)) {
        if (pack.x >= 0) {
            t = cut_sample(tex_hi, uv, pack.x, duv_x, duv_y, clamps);
        } else {
            t = cut_sample(tex, uv, max(i32(i.layer + 0.5), 0), duv_x, duv_y, clamps);
        }
    }
    if (pack.y >= 0 && dot(i.wnormal, i.wnormal) > 1e-6 && glass_hole_env(i.env)) {
        pane_w = glass_pane_w(cut_sample(tex_hi, uv, pack.y, duv_x, duv_y, clamps).a);
    }
    return CutTexel(t.a, pane_w, face_n);
}

// (#804, #806) the texel of layer `l` of `t`, through the clamped sampler where `clamps` says so, else the wrapping one:
// one sample taken, where a `select` of the two takes both. Explicit gradients (`cut_sample`) or level (`level_sample`),
// so the branch changes no texel. Used by `cut_texel`, `glass_pane`, `rt_texel` and the glass glare's roughness.
fn cut_sample(t: texture_2d_array<f32>, uv: vec2<f32>, l: i32, dx: vec2<f32>, dy: vec2<f32>, clamps: bool) -> vec4<f32> {
    if (clamps) {
        return textureSampleGrad(t, samp_hq_clamp, uv, l, dx, dy);
    }
    return textureSampleGrad(t, samp_hq, uv, l, dx, dy);
}

fn level_sample(t: texture_2d_array<f32>, uv: vec2<f32>, l: i32, lod: f32, clamps: bool) -> vec4<f32> {
    if (clamps) {
        return textureSampleLevel(t, samp_hq_clamp, uv, l, lod);
    }
    return textureSampleLevel(t, samp_hq, uv, l, lod);
}

// A unit vector in two numbers (octahedral) and back: the sun mask's face normal (#761)
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select((1.0 - abs(p.yx)) * s, p, n.z >= 0.0);
}

fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
    n = vec3<f32>(select(n.xy, (1.0 - abs(n.yx)) * s, n.z < 0.0), n.z);
    return normalize(n);
}

// REMASTER soft ray-traced sun shadows without TAA (#761 phase 1, render.rs `Pass::SunPre`, 09-remaster 9.53.11) [design
// choice]: the sun mask's prepass. The main view's opaque meshes, single sample at the render size, through the main
// pass's vertex stages and its cut-outs (the colour key, the see-through panes' holes, the car fade); the cliff material
// is solid as in `remaster`. Writes the distance from the eye, the receiver class (0 world, 1 scenery, 2 a car part: the
// tests `remaster` makes for `rt_sun_vis`'s masks) and the face normal (`oct_encode`); 0 where nothing is drawn (sky).
// The main pass finds its own texel in it by distance and normal (rt.wgsl `sun_mask_find`).
@fragment
fn fs_sun_pre(i: VsOut) -> @location(0) vec4<f32> {
    let c = cut_texel(i);
    let cliff = i.env > CLIFF_ENV - 0.5 && i.env < CLIFF_ENV + 1.5;
    if (!cliff && ((i.layer >= 0.0 && c.a < 0.5) || glass_hole(i.env, c.pane_w))) {
        discard;
    }
    if (fade_cut(i.clip.xy)) {
        discard;
    }
    let lit = g.ambient.w > 0.5 && dot(i.wnormal, i.wnormal) > 1e-6;
    // (#800 phase 3) a car part's class 2 carries its car's slot + 1 over 256 (`g.car_dose[1].y`, at most 64 cars: under
    // 2.25), for the glare pass to skip the car's own windows (glare.wgsl `gl_rx_car`); every reader of the class tests
    // only < 0.5, > 1.5 or a difference over 0.5
    let rx_class = select(select(0.0, 1.0, lit), 2.0 + g.car_dose[1].y / 256.0, lit && g.car_fx.z > 0.5);
    return vec4<f32>(length(i.rel.xyz), rx_class, oct_encode(c.face_n));
}

// REMASTER ray tracing (#625 phase 2, 09-remaster 9.53) [design choice]: car paint mirrors the traced scene. The main
// view's paint pixels (render.rs `RT_REFL_FLAG`, only with `rt_bind`) send one ray along the mirrored eye ray; a hit
// takes the place of the env cube's texel, a miss keeps the cube (sky, the world past `RT_REFL_FAR`).
const RT_REFL_FLAG: u32 = 32768u;
// the ray starts this far off the face (m), along its geometric normal, so it does not hit its own triangle
const RT_REFL_BIAS: f32 = 0.02;
// how far a reflection reaches (m; render.rs `PROBE_FAR`, the env cube's far plane); the Reflection distance slider's 400 m,
// scaled by `g.rt_tune.y` (#760 phase 2)
const RT_REFL_FAR: f32 = 400.0;
// the texel of `layer` at `uv` for a ray cone `foot` uv units wide there: the texture pack's colour where it has one,
// else the layer's
fn rt_texel(layer: f32, uv: vec2<f32>, foot: f32) -> vec4<f32> {
    let l = i32(layer + 0.5);
    let clamps = layer_clamps(layer);
    let pack = pack_ids(layer);
    if (flag(4096u) && pack.x >= 0) {
        let lod = log2(max(foot * f32(textureDimensions(tex_hi).x), 1.0));
        return level_sample(tex_hi, uv, pack.x, lod, clamps);
    }
    let lod = log2(max(foot * f32(textureDimensions(tex).x), 1.0));
    return level_sample(tex, uv, l, lod, clamps);
}

// The colour of the hit `h` of a reflected ray from `o` along the unit vector `r` (`rt_env`), in gamma space as `remaster`
// would draw it before the surface limit. `cone` is the pixel's ray cone (Akenine-Möller et al., "Texture Level of Detail Strategies for Real-Time Ray Tracing"):
// x its width on the paint (m), y its spread (rad) after the mirror, from the screen derivatives (`remaster`), so the hit
// texel's level follows the distance and the paint's curvature (the asphalt sparkled at level 0).
//  world / fill: the bake, vertex colour × gain × texel, through its light split stream where it has one (phase 3:
//                the night, the time of day; APPROX: no unshade, storm, pools, cascades, car shadows, local lights);
//  cars / props: the vertex path's object light at the hit (`object_light_amb`: the sky ambient, the probes' sun
//                share and the clouds), no shadow ray of its own and the base paint colour (APPROX: no live paint, no
//                finish, no MYW point lights); self-lit lamp parts as they are;
// then the fog at the hit point (the Enhanced curve under Volumetric, whose pass fogs only the drawn depth).
fn rt_hit_colour(h: RtHit, o: vec3<f32>, r: vec3<f32>, cone: vec2<f32>) -> vec3<f32> {
    let s = rt_surface(h, r);
    let hp = o + r * h.t;
    let textured = s.layer >= 0.0;
    var c = s.color.rgb;
    if (s.kind == RT_CAR || s.kind == RT_PROP) {
        if (textured && s.kind == RT_PROP) {
            c = vec3<f32>(D3D_PROP_TEX_FACE) * g.obj_bright.rgb;
        }
        if (s.env < 3.5 || s.env > 4.5) {
            var sun = local_sun(hp);
            // REMASTER ray tracing (#625 phase 4): with the RT shadows its own sun ray (against everything)
            if (rt_shadow_on()) {
                sun = rt_sun_vis(hp, s.normal, RT_ALL, hp.xz * 64.0, cone.x + cone.y * h.t, 1u);
            }
            if (cloud_on()) {
                sun = sun * cloud_lit(hp);
            }
            // (`object_light_amb` without the scene objects' MYW records and tint, which only the vertex stage sees)
            let amb = local_ambient(s.normal, hp, sky_ambient(s.normal));
            // (#625 phase 3: and the car lights, point lights and street lamps on it, as `dl` on a drawn car)
            var dyn = vec3<f32>(0.0);
            if (g.env.z + g.spot_n.x + g.lamp_n.x > 0.5) {
                dyn = dynamic_light(hp, s.normal, rt_rx_off()) + lamp_light(hp, s.normal, rt_rx_off());
            }
            c = c * clamp(amb + max(dot(s.normal, g.sun_dir.xyz), 0.0) * sun * g.sun.rgb + dyn, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    // REMASTER ray tracing (#625 phase 3): a world or fill hit with a light split stream (rt.rs's split pool) takes it as
    // `remaster` takes it for the drawn world (#444): the shares' gains, the night version's tint and its textures painted
    // lit, a night track's day light by day (APPROX: no unshade lift, street-lamp pools, storm, car or cascade shadows,
    // `day_glass`; the interpolated normal for the split stream's)
    if ((s.kind == RT_WORLD || s.kind == RT_FILL) && s.split_sun.a > 0.0) {
        let base = c;
        if (split_on(s.split_sun)) {
            c = c * split_k(s.split_sun.rgb, s.split_lamp.rgb);
        }
        if (night_on()) {
            c = night_tint(c, base * s.split_lamp.rgb * g.split.z, s.split_sun.a);
            if (s.lit > 0.1) {
                c = mix(c, vec3<f32>(NIGHT_LIT), g.night.w);
            }
        }
        if (day_world_on()) {
            var shade = local_sun_raw(hp + s.normal * 0.5);
            if (cloud_on()) {
                shade = shade * cloud_lit(hp);
            }
            let k = 1.0 / s.split_sun.a;
            let light = day_light(hp, s.normal, shade) * min(s.split_sun.a, 1.0);
            var tint = day_tint(base, s.split_sun.rgb * k, s.split_lamp.rgb * k);
            if (g.day_sky.z > 0.0) {
                c = day_neutral(c);
                tint = mix(tint, vec3<f32>(1.0), g.day_sky.z);
            }
            c = cap(world_lit(c, tint, light));
        }
    }
    // REMASTER ray tracing (#625 phase 3): the dynamic lights on a reflected world, as `remaster` adds them (the headlight
    // beams and tail light glow on the road, point lights, planted lamp posts): in linear light through the stream's
    // tint with local lights on and shares, else added in gamma space (a world face's albedo is 1)
    if ((s.kind == RT_WORLD || s.kind == RT_FILL) && g.env.z + g.spot_n.x + g.lamp_n.x > 0.5) {
        if (wl_on(s.split_sun)) {
            let wlin = dynamic_light_lin(hp, s.normal, rt_rx_off());
            if (any(wlin > vec3<f32>(0.0))) {
                c = cap(world_lit(c, world_tint(s.color.rgb), wlin));
            }
        } else {
            c = cap(c + dynamic_light(hp, s.normal, rt_rx_off()) + lamp_world_light(hp, s.normal, rt_rx_off()));
        }
    }
    c = min(c * g.gain.rgb, vec3<f32>(1.0));
    // (the cone's width at the hit, onto the face it meets at an angle)
    let foot = (cone.x + cone.y * h.t) / max(abs(dot(s.normal, r)), 0.2);
    if ((s.kind == RT_WORLD || s.kind == RT_FILL) && s.env > 10.5 && s.env < 11.5 && glass_on()) {
        c = rt_glass(s, hp, r, foot, c);
    } else if (textured) {
        c = c * rt_texel(s.layer, s.uv, foot * s.uv_per_m).rgb;
    }
    c = cap(c);
    return select(fog_mix(c, hp, fog_at(hp)), fog_remaster(c, hp), flag(2048u));
}

// REMASTER ray tracing (#739 follow-up, 09-remaster 9.53.2) [design choice]: a glass face (world or fill, env 11 + style)
// met by a reflected ray, drawn as `remaster` draws it (`glass_pane`, `glass_colour`) instead of its Classic painted
// texel: `c_lit` the hit's light (before the texel), `foot` the cone's width there (m). The pane's derivatives come from
// the triangle's edges, each scaled to `foot` (the texel level, and a tangent frame for the pack's normal map; world and
// fill instances have no model transform). APPROX: the pane mirrors `glass_env` (the env cube within the style's
// reach, else the sky), not a second traced ray; a see-through pane stays opaque; no sun glint.
fn rt_glass(s: RtSurf, hp: vec3<f32>, r: vec3<f32>, foot: f32, c_lit: vec3<f32>) -> vec3<f32> {
    let k1 = foot * inverseSqrt(max(dot(s.dp1, s.dp1), 1e-8));
    let k2 = foot * inverseSqrt(max(dot(s.dp2, s.dp2), 1e-8));
    let gp = glass_pane(hp, s.env, s.layer, s.uv, s.duv1 * k1, s.duv2 * k2, s.dp1 * k1, s.dp2 * k2, s.normal, layer_clamps(s.layer), -r);
    let gi = u32(clamp(round((s.env - 11.0) * 64.0), 0.0, 15.0));
    return glass_colour(c_lit * gp.tb, c_lit, gp, g.glass[3u * gi + 2u].y > 0.5, 0.0);
}

// REMASTER ray tracing (#625 phase 3, 09-remaster 9.53.2) [design choice]: the lamps in reflections, as light. The halos
// are camera-facing sprites, not in the traced scene, so the reflected ray is tested against a ball at each light the
// shader knows (no BVH): the street lamps of `g.lamps` and the car lights of `g.spots`, a car light from its front and
// sides like its halo, none from behind (a tail light from behind the car). The ball's radius (m) and its gain over the
// light's colour (capped at 1 per channel; well over 1, as a light is far brighter than what it lights: glass and paint
// mirror only their Fresnel share, 5-20 %, and at 1.5 a car's lamps vanished in a shop window on Goldbridge); the
// profile (1 - b^2 / R^2)^2 over the ray's miss distance b gives it a soft edge. No fog (like the halos, which fade
// themselves).
const RT_LAMP_R: f32 = 0.35;
const RT_LAMP_GAIN: f32 = 8.0;
const RT_HEAD_R: f32 = 0.2;
const RT_TAIL_R: f32 = 0.12;
const RT_CAR_LAMP_GAIN: f32 = 8.0;
// the half width of a car light's fade around side-on (cosine to its beam)
const RT_CAR_LAMP_SIDE: f32 = 0.4;

// how much of a ball of radius `rad` at `c` the ray `o` + t `r` (unit) passes through before `tmax`, 0..1. The ball's near
// side counts: a car light sits on the body, so the ray meets the body at the ball's centre or before it
fn rt_ball(o: vec3<f32>, r: vec3<f32>, c: vec3<f32>, rad: f32, tmax: f32) -> f32 {
    let d = c - o;
    let t = dot(d, r);
    let x = 1.0 - (dot(d, d) - t * t) / (rad * rad);
    return select(0.0, x * x, x > 0.0 && t > 0.0 && t - rad < tmax);
}

// the lamps along the ray `o` + t `r` (unit) nearer than `tmax` (gamma, added light)
fn rt_lamps(o: vec3<f32>, r: vec3<f32>, tmax: f32) -> vec3<f32> {
    var c = vec3<f32>(0.0);
    let lamps = u32(g.lamp_n.x + 0.5);
    for (var i = 0u; i < lamps; i++) {
        c += min(g.lamps[2u * i + 1u].rgb, vec3<f32>(1.0)) * rt_ball(o, r, g.lamps[2u * i].xyz, RT_LAMP_R, tmax);
    }
    c *= RT_LAMP_GAIN;
    let spots = u32(g.spot_n.x + 0.5);
    for (var i = 0u; i < spots; i++) {
        let col = g.spots[4u * i + 1u];
        // (the halos are seen from the side too: their directions, render.rs `halo_facing`, point partly sideways; half
        // the glow side-on, all of it head-on, none from behind)
        let facing = smoothstep(-RT_CAR_LAMP_SIDE, RT_CAR_LAMP_SIDE, -dot(r, g.spots[4u * i + 2u].xyz));
        if (facing > 0.0) {
            let rad = select(RT_HEAD_R, RT_TAIL_R, col.w > 0.5);
            c += min(col.rgb, vec3<f32>(1.0)) * (facing * RT_CAR_LAMP_GAIN) * rt_ball(o, r, g.spots[4u * i].xyz, rad, tmax);
        }
    }
    return c;
}

// REMASTER ray tracing (#625 phases 2-3): what the surface at `p` (geometric normal `face_n`, turned to the eye) mirrors
// along the unit vector `r`, for the main view's reflective surfaces (render.rs `RT_REFL_FLAG`): the traced scene where
// the ray hits it (`rt_hit_colour`), else `miss` (the surface's own env cube or sky: the world past `RT_REFL_FAR`), plus
// the lamps on the way (`rt_lamps`). `cone` as `rt_hit_colour`'s, also the level of the colour-key test (`rt_trace`,
// #740). In a module that does not trace (rt_stub.wgsl: the
// see-through glass pass) every ray misses, so that gets `miss` and the lamps.
fn rt_env(p: vec3<f32>, face_n: vec3<f32>, r: vec3<f32>, cone: vec2<f32>, miss: vec3<f32>) -> vec3<f32> {
    // (the interpolated normal can mirror the eye ray into the body)
    if (dot(r, face_n) <= 0.0) {
        return miss;
    }
    let o = p + face_n * RT_REFL_BIAS;
    // (#760 phase 2: the reflection distance slider, a factor on the 400 m)
    let reach = RT_REFL_FAR * g.rt_tune.y;
    let h = rt_trace(o, r, 0.0, reach, RT_ALL, RT_FLAG_NONE, cone);
    var c = miss;
    var far = reach;
    if (h.hit) {
        c = rt_hit_colour(h, o, r, cone);
        far = h.t;
    }
    return c + rt_lamps(o, r, far);
}

// REMASTER ray tracing (#625 phase 4, 09-remaster 9.53.3) [design choice]: the sun's shadow traced. The main view's pixels
// (render.rs `RT_SHADOW_FLAG`, only with `rt_bind` and where the car map is drawn in its sun mode) send one ray towards the
// sun in place of the lookups of the car map, the cars' cascade layers and, on lit objects, the world's cascades and the
// probes' `local_sun`: lit objects against everything, the baked world against the cars (and the scene objects where the
// cascades, which hold them, are off). Its stub (`rt_available` false: the see-through pass) keeps the lookups.
const RT_SHADOW_FLAG: u32 = 65536u;
// the ray starts this far off the face (m), along its geometric normal turned to the eye, plus the slope part times
// 1 - N.L (the low-poly bodies' faces near the terminator: the car map's #340 lift in metres)
const RT_SHADOW_BIAS: f32 = 0.02;
const RT_SHADOW_SLOPE: f32 = 0.06;
// how far a shadow ray looks for a caster (m)
const RT_SHADOW_FAR: f32 = 2000.0;
// the half angle (rad) of the cone the sun ray is jittered in per TAA frame (soft edges growing with the caster's distance);
// no jitter without TAA (`g.fade.y` 0): there the sun mask's fixed 16 points spread over the same cone (#761, sunmask.wgsl)
const RT_SUN_CONE: f32 = 0.05;
// how many rays the sun takes per pixel and frame with TAA (#758): for the car parts (whose paint and highlights show the
// noise as a stipple) and for the world, where only the cars cast (their shadow edges); the other lit objects, the scenery,
// keep one (their pixels cover much of the screen: each ray costs about 0.4 ms at 1440p)
const RT_SUN_RAYS: u32 = 4u;
const RT_SUN_RAYS_WORLD: u32 = 2u;

fn rt_shadow_on() -> bool {
    return flag(RT_SHADOW_FLAG) && rt_available();
}

// The TAA jitter of a shadow ray (#625 phases 4-5, #743): a point of the disk of radius `r` across the unit direction `l`.
// Each pixel starts from its own interleaved gradient noise (Jimenez 2014) and steps on per frame by the R2 sequence
// (Roberts 2018: its points fill the unit square evenly after any number of frames), so the 16 frames TAA averages cover
// the disk without the cross-hatch of a plain per-frame shift; `g.fade.y` is the frame (kept in 0..1023 to stay exact)
fn rt_jitter(px: vec2<f32>, l: vec3<f32>, r: f32) -> vec3<f32> {
    return rt_jitter_turn(px, l, r, 0.0);
}

// `rt_jitter` with the point turned `turn` of a circle round the light's axis (0.5: the opposite point of the disk)
fn rt_jitter_turn(px: vec2<f32>, l: vec3<f32>, r: f32, turn: f32) -> vec3<f32> {
    let n = f32(u32(g.fade.y) % 1024u);
    let b1 = fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
    let b2 = fract(52.9829189 * fract(dot(px.yx + vec2<f32>(17.0, 59.0), vec2<f32>(0.06711056, 0.00583715))));
    let u1 = fract(b1 + n * 0.75487766);
    let u2 = fract(b2 + n * 0.56984029);
    let t = normalize(cross(l, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(l.y) > 0.9)));
    let b = cross(l, t);
    let a = 6.2831853 * fract(u2 + turn);
    return (t * cos(a) + b * sin(a)) * (r * sqrt(u1));
}

// What reaches `p` of the sun (1 = all, 0 = a caster in `mask` is in the way), `face_n` the geometric normal turned to the
// eye, `px` the pixel (the jitter's noise), `foot` the receiver's pixel width (m: the colour key's level at the caster).
// With TAA `rays` rays go to points of the sun cone evenly turned round its axis and their results are averaged: one
// hit-or-miss ray a frame left a stipple in every soft edge after TAA's history (the car's body in a tree's shade, #758),
// as the lamps' (#743, `rt_light_vis`); no TAA, or `rays` 1: one ray to the sun's centre or a jittered point
fn rt_sun_vis(p: vec3<f32>, face_n: vec3<f32>, mask: u32, px: vec2<f32>, foot: f32, rays: u32) -> f32 {
    // (#760 phase 2: the softness slider scales the cone; at 0 % one ray to the centre, a hard edge)
    let soft = g.fade.y > 0.0 && g.rt_tune.x > 0.0;
    var n = 1u;
    if (soft) {
        n = max(rays, 1u);
    }
    // (one call site of the ray in a loop: two inlined copies cost ~1 ms of the whole shader, #743)
    var sum = 0.0;
    for (var k = 0u; k < n; k++) {
        var l = g.sun_dir.xyz;
        if (soft) {
            l = normalize(l + rt_jitter_turn(px, l, RT_SUN_CONE * g.rt_tune.x, f32(k) / f32(n)));
        }
        let ndl = clamp(dot(face_n, l), 0.0, 1.0);
        let o = p + face_n * (RT_SHADOW_BIAS + RT_SHADOW_SLOPE * (1.0 - ndl));
        let h = rt_trace(o, l, 0.0, RT_SHADOW_FAR, mask, RT_FLAG_FIRST_HIT, vec2<f32>(foot, 0.0));
        sum += select(1.0, 0.0, h.hit);
    }
    return sum / f32(n);
}

// REMASTER glass glare (#798 phase 2, 09-remaster 9.53.12) [design choice]: the sun mirrored by a flat glass front lights
// what faces it, a patch the shape of the panes. The CPU keeps the nearest mirrors the sun strikes (render.rs `pack_mirrors`:
// the glass faces of a style in one plane that touch, procgen/glass.rs `mirrors`). A receiver at `p` sees the sun's mirror
// image along d = reflect(sun, m) seen back from the receiver; where that ray meets the mirror's plane near its rectangle,
// one ray is traced to it: only a glass face hit there (within `GLARE_SLACK`) passes light, then one ray from that point to
// the sun (a glass front in shade throws nothing). Light = the sun's colour in linear light x Schlick (F0 the style's
// `Reflect`, at the sun's angle to the glass: strongest grazing) x the panes (`glare_panes`) x the receiver's N.d x the
// coat's tint x `GLARE_GAIN`: linear, as the mirror passes that share of the sun's light (scaling the gamma colour instead
// left a 20 % pane at a few levels of 255).
// Phase 2b (the natural look): the sun is a disc, so every edge of the patch blurs with the distance the light travels
// (`pen`, analytic: smooth without TAA); with TAA the two rays also go to jittered points of the disc, softening the
// shadows of what stands in between. APPROX: no clouds' shade between the glass and the receiver; without TAA those
// shadows stay hard; the penumbra is round (the cone's ellipse on the plane is left out).
const RT_GLARE_FLAG: u32 = 524288u;
const GLARE_GAIN: f32 = 2.0;
// how far the rays start off the receiver and off the glass (m)
const GLARE_BIAS: f32 = 0.05;
// how far the traced hit may be from the mirror's plane and still be its glass (m: bowed panes, recessed frames)
const GLARE_SLACK: f32 = 0.3;
// how far outside its rectangle a mirror is still tried (m), on top of the penumbra and `GLARE_SPREAD`
const GLARE_EDGE: f32 = 0.1;
// (phase 2b) the sun's half angle for the glare against the traced shadows' (`RT_SUN_CONE` x the softness slider): the
// real sun is about a tenth of it, the rest the glass's own waviness (0.5 spread a thin strip window's patch to nothing)
const GLARE_SOFT: f32 = 0.2;
// how far outside the rectangle a mirror is still tried per metre the light travels (the panes' tilt and bulge move it)
const GLARE_SPREAD: f32 = 0.05;
// how far inside the rectangle's edge the ray aims at least (m: the glass face, not the frame's edge)
const GLARE_INSET: f32 = 0.02;
// how much of the coat's colour (the style's `Tint`, brightest channel 1) the thrown light takes
const GLARE_TINT: f32 = 0.4;
// every pane's own random tilt (rad) on top of the style's `Bow`: no two panes of a front lie quite in one plane
const GLARE_TILT: f32 = 0.006;
// every pane's random bulge (curvature, 1/m, either sign): a bulging pane throws a larger, dimmer patch, a hollow one a
// smaller, brighter one (sealed double glazing pillows with the weather)
const GLARE_PILLOW: f32 = 0.03;
// the roller waves of toughened glass: their curvature (1/m) and pitch (m) across the mirror's vertical axis, bright and
// dark streaks in the patch that wash out as the penumbra or the pixel grows past the pitch
const GLARE_RIPPLE: f32 = 0.03;
const GLARE_RIPPLE_PITCH: f32 = 0.6;
// the brightest a focusing pane may make its patch (times the flat pane's)
const GLARE_FOCUS_MAX: f32 = 4.0;
// the roughness at which a frameless style's blurred pane mask reaches 0 (its sharp mask: `GLASS_ROUGH_EDGE`)
const GLARE_ROUGH_SOFT: f32 = 0.35;
// (#798 phase 2c) how much the clouds' veil over the sun disc (`cloud_disc`) dims the glare and the panes' sun glint (0 = not
// at all, 1 = as the disc itself is veiled); a mirror whose sun share is below `GLARE_CLOUD_MIN` sends no rays
const GLARE_CLOUD: f32 = 1.0;
const GLARE_CLOUD_MIN: f32 = 0.01;

// REMASTER car window glare (#800 phase 2, 09-remaster 9.53.12) [design choice]: a mirror whose row 0 `.w` is negative is a
// car window (`procgen::glass::car_mirrors`, render.rs `pack_mirrors`' car share): -(the car's slot + 1), its bulge (1/m,
// convex) in row 1 `.w`. The traced hit must be that car's window glass (`CAR_GLASS_ENV`, the instance's id the slot) facing
// within `CAR_GLARE_COS` of the mirror's normal (a neighbouring mirror's glass does not pass its light twice) and within
// `CAR_GLARE_SLACK` of its plane; the bulge spreads the patch as a pane's in `glare_panes` (energy kept); F0 `CAR_GLASS_F0`,
// no tint; the sun ray passes the car itself (its roof does not shade its own glass). APPROX: the rectangle's outline and
// the traced window shape cut the patch (no pane grid), one curvature for both axes.
const CAR_GLARE_COS: f32 = 0.966;
const CAR_GLARE_SLACK: f32 = 0.05;
// [design choice] (user, 2026-12-04) the patch x3 over the glass's physical share (F0 0.04: at 1 a patch on a sunlit road
// was +9 levels of 255, nearly invisible), on top of `GLARE_GAIN`
const CAR_GLARE_GAIN: f32 = 3.0;

// REMASTER RT emissive lights (#842 phase 2, render.rs `RT_EMISSIVE_FLAG`): the emissive pass ran this frame (emissive.wgsl,
// rt.wgsl `rt_emissive_read`)
const RT_EMISSIVE_FLAG: u32 = 1048576u;
// (#842 phase 4) a glow map's texel at this brightness (gamma, its brightest channel) glows itself and takes no emissive
// light; half of it takes all (rust `emitters::EMIT_GLOW_MIN`'s default)
const EM_SELF_GLOW: f32 = 0.25;

fn emissive_on() -> bool {
    return EMISSIVE && flag(RT_EMISSIVE_FLAG) && rt_available();
}

fn glare_on() -> bool {
    return GLARE != 0u && flag(RT_GLARE_FLAG) && rt_available() && (g.mirror_n.x > 0.5 || g.mirror_n.y > 0.5);
}

// (#800 phase 3, render.rs `mirror_throw`, the same formula) How far a mirror throws the sun (m): `g.mirror_n.z`, or for a car
// window bulging by `curve` (1/m) only until its spread patch (brightness 1 / det, `rt_glare`'s car branch) has dimmed to
// `g.rt_tune.z` of a flat window's; `ln` the sun's cosine on the glass
fn glare_throw(car: bool, curve: f32, ln: f32) -> f32 {
    let fade = g.rt_tune.z;
    if (!car || curve <= 1e-4 || fade <= 0.0 || fade >= 1.0) {
        return g.mirror_n.z;
    }
    let c = clamp(ln, 1e-3, 1.0);
    let s = c + 1.0 / c;
    let k = 0.5 * (sqrt(s * s + 4.0 * (1.0 / fade - 1.0)) - s);
    return min(k / (2.0 * curve), g.mirror_n.z);
}

fn glare_inv2(m: mat2x2<f32>) -> mat2x2<f32> {
    let d = determinant(m);
    return mat2x2<f32>(vec2<f32>(m[1].y, -m[0].y), vec2<f32>(-m[1].x, m[0].x)) * (1.0 / select(d, 1e-12, abs(d) < 1e-12));
}

// (#798 phase 2b) How much sun the panes of a mirror pass to a receiver, the glass hit `sf` at `hp` (its style `gi`).
// Mirror frame: centre `m0`, axes `mu` / `mv` (m), half extents `hx`; `x0` the flat mirror's image of the sun (mirror
// coordinates), `t` the distance the light travels from it, `l` the sun, `ln` its cosine to the glass, `pen` the sun
// disc's radius on the glass (m), `foot` the ray cone's width there. Each pane (a grid cell; a frameless style: a repeat of
// its texture) has its own tilt `a` and bulge `k` (normal = the plane's + a + k (x - its centre), small angles). To first
// order the receiver sees the sun at the pane point x with (I + 2 t A K) x = x0 - 2 t A (a - K c), A = ln I + lt lt^T / ln
// (lt the sun along the plane): solved in closed form (an iteration diverges past a focus). The patch's brightness is
// 1 / det of that matrix (the light spread or gathered, at most `GLARE_FOCUS_MAX`), its edges blur by the penumbra seen
// through it. The pane the flat image falls on and its neighbours on the near sides are tried (the shifted patches overlap
// or leave gaps). APPROX: the ripple changes only the brightness (not where the image falls); one trace for all panes
// (their shadows are the flat image's).
fn glare_panes(sf: RtSurf, hp: vec3<f32>, m0: vec3<f32>, mu: vec3<f32>, mv: vec3<f32>, hx: vec2<f32>, x0: vec2<f32>, t: f32, l: vec3<f32>, ln: f32, pen: f32, foot: f32, gi: u32) -> f32 {
    let st0 = g.glass[3u * gi];
    let frameless = g.glass[3u * gi + 2u].y > 0.5;
    let grid = select(max(st0.xy, vec2<f32>(1.0)), vec2<f32>(1.0), frameless);
    // the hit triangle's edges in mirror coordinates (m) and in cells: plane <-> cell maps
    let e = mat2x2<f32>(vec2<f32>(dot(sf.dp1, mu), dot(sf.dp1, mv)), vec2<f32>(dot(sf.dp2, mu), dot(sf.dp2, mv)));
    let du = mat2x2<f32>(sf.duv1 * grid, sf.duv2 * grid);
    if (abs(determinant(e)) < 1e-8 || abs(determinant(du)) < 1e-10) {
        return 0.0;
    }
    let j = du * glare_inv2(e);
    let ji = e * glare_inv2(du);
    let xh = vec2<f32>(dot(hp - m0, mu), dot(hp - m0, mv));
    let qh = sf.uv * grid;
    // cells per metre along each cell axis, the pane's axes on the plane
    let cpm = vec2<f32>(length(vec2<f32>(j[0].x, j[1].x)), length(vec2<f32>(j[0].y, j[1].y)));
    let tu = normalize(ji[0]);
    let tv = normalize(ji[1]);
    let lt = vec2<f32>(dot(l, mu), dot(l, mv));
    let a_m = mat2x2<f32>(vec2<f32>(ln + lt.x * lt.x / ln, lt.x * lt.y / ln), vec2<f32>(lt.x * lt.y / ln, ln + lt.y * lt.y / ln));
    let q0 = qh + j * (x0 - xh);
    let cell0 = floor(q0);
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), q0 - cell0 >= vec2<f32>(0.5));
    let salt = f32(gi);
    var w = 0.0;
    for (var cn = 0u; cn < 4u; cn++) {
        let cell = cell0 + vec2<f32>(f32(cn & 1u), f32(cn >> 1u)) * side;
        let xc = xh + ji * (cell + vec2<f32>(0.5) - qh);
        // the tilt as the drawn pane's (`glass_pane`: same hashes, the style's `Bow`) plus the glare's own
        let tl = (vec2<f32>(glass_hash(cell, salt + 7.3), glass_hash(cell, salt + 13.1)) * 2.0 - 1.0) * (st0.w + GLARE_TILT);
        let a = tl.x * tu - tl.y * tv;
        let k = (glass_hash(cell, salt + 23.9) * 2.0 - 1.0) * GLARE_PILLOW;
        let mk = mat2x2<f32>(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0)) + a_m * (2.0 * t * k);
        let x = glare_inv2(mk) * (x0 - a_m * ((a - k * xc) * (2.0 * t)));
        // the light gathered or spread, the penumbra seen through it
        let dk = max(abs(determinant(mk)), 1.0 / GLARE_FOCUS_MAX);
        let pc = pen / sqrt(dk);
        let fq = (foot + pc) * cpm;
        let lc = qh + j * (x - xh) - cell;
        if (any(lc < -fq) || any(lc > vec2<f32>(1.0) + fq)) {
            continue;
        }
        // the roller waves: the bulge across the vertical axis rippled, only where the streaks stay wider than the blur
        var bright = 1.0 / dk;
        let fade = clamp(1.0 - 2.0 * (pc + foot) / GLARE_RIPPLE_PITCH, 0.0, 1.0);
        if (GLARE_RIPPLE * fade > 0.0) {
            // (a second, longer wave a third as strong: one sine alone read as a ruled pattern)
            let ph = (x.y - xc.y) / GLARE_RIPPLE_PITCH + glass_hash(cell, salt + 31.7);
            let kv = k + GLARE_RIPPLE * fade * (cos(6.2831853 * ph) + 0.33 * cos(6.2831853 * (0.382 * ph + glass_hash(cell, salt + 41.3))));
            let mr = mat2x2<f32>(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0)) + a_m * mat2x2<f32>(vec2<f32>(2.0 * t * k, 0.0), vec2<f32>(0.0, 2.0 * t * kv));
            bright = 1.0 / max(abs(determinant(mr)), 1.0 / GLARE_FOCUS_MAX);
        }
        // the mirror's outline, blurred by the penumbra (with the pane's own edge by `min`: where they coincide the product
        // blurred the edge twice)
        let ol = clamp((hx - abs(x)) / max(2.0 * pc, 1e-4) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
        var pane = 0.0;
        if (frameless) {
            // the cell's own part (its edge blurred), the pack's roughness at a mip as wide as the blur, read on a sliding
            // edge: the sharp mask's for a sharp patch, nearly linear (the share of pane) for a blurred one
            let cw = clamp(min(lc, vec2<f32>(1.0) - lc) / max(2.0 * fq, vec2<f32>(1e-4)) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
            let pack = pack_ids(sf.layer);
            if (flag(4096u) && pack.y >= 0) {
                let uv = (cell + clamp(lc, vec2<f32>(0.0), vec2<f32>(1.0))) / grid;
                let fuv = (foot + 2.0 * pc) * sf.uv_per_m;
                let lod = log2(max(fuv * f32(textureDimensions(tex_hi).x), 1.0));
                let r = level_sample(tex_hi, uv, pack.y, lod, layer_clamps(sf.layer)).a;
                let b = clamp(pc / max(pc + foot, 1e-5), 0.0, 1.0);
                pane = (1.0 - smoothstep(mix(GLASS_ROUGH_EDGE.x, 0.02, b), mix(GLASS_ROUGH_EDGE.y, GLARE_ROUGH_SOFT, b), r)) * min(min(cw.x, ol.x), min(cw.y, ol.y));
            }
        } else {
            pane = glass_grid_pane_w(lc, st0.z, GLASS_ATLAS_FRAME, fq) * ol.x * ol.y;
        }
        w += pane * bright;
    }
    return w;
}

// (#801) What `rt_glare` / `rt_bounce` return: `c` the light on the receiver (x its N.d, the normal passed), `u` the same
// without that cosine and `dir` the directions it comes from, each weighed by its luma (the glare pass stores `u` and the
// dominant direction; the main pass puts its own normal's cosine back)
struct GlareSum {
    c: vec3<f32>,
    u: vec3<f32>,
    dir: vec3<f32>,
}

// (#801) The glare pass's light at a main-pass fragment (rt.wgsl `rt_glare_read`): `u` without the receiver's cosine, `dir`
// its dominant direction (unit, or 0), `found` false where no texel of the pass matched the fragment's surface
struct GlareRead {
    u: vec3<f32>,
    dir: vec3<f32>,
    found: bool,
}

fn glare_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.3, 0.59, 0.11));
}

// The sun the glass throws onto `p` (linear light), `n` the shading normal, `face_n` the face's turned to the eye, `cone` the
// pixel's ray cone (`rt_trace`), `px` the pixel (the TAA jitter's noise); (#800 phase 3) `rx_car` the receiver's car slot
// (`RT_NO_CAR` for none): a car's own windows do not light it
const RT_NO_CAR: u32 = 0xffffffffu;
fn rt_glare(p: vec3<f32>, n: vec3<f32>, face_n: vec3<f32>, cone: vec2<f32>, px: vec2<f32>, rx_car: u32) -> GlareSum {
    let l = g.sun_dir.xyz;
    let o = p + face_n * GLARE_BIAS;
    // (phase 2b) the sun disc's half angle, and whether TAA averages jittered rays
    let theta = RT_SUN_CONE * g.rt_tune.x * GLARE_SOFT;
    let jit = g.fade.y > 0.0 && theta > 0.0;
    var c = vec3<f32>(0.0);
    var u = vec3<f32>(0.0);
    var dir = vec3<f32>(0.0);
    let k = u32(g.mirror_n.x + 0.5);
    for (var i = 0u; i < k; i++) {
        let m0 = g.mirrors[4u * i];
        let m1 = g.mirrors[4u * i + 1u];
        let mn = m1.xyz;
        let mu = g.mirrors[4u * i + 2u];
        let mv = g.mirrors[4u * i + 3u];
        // (#800 phase 2) a car window's mirror, its car's slot; (phase 3) none on its own car
        let car = m0.w < -0.5;
        let slot = u32(max(-m0.w - 1.0, 0.0) + 0.5);
        if (car && slot == rx_car) {
            continue;
        }
        // (the sun on the glass: the CPU kept only mirrors it strikes from the front)
        let ln = dot(l, mn);
        let h = dot(o - m0.xyz, mn);
        // the receiver looks along d = reflect(l, mn) back at the sun's image; it must be in front and face it
        let d = l - 2.0 * ln * mn;
        let nd = dot(n, d);
        if (h <= 0.0 || ln <= 0.0 || nd <= 0.0) {
            continue;
        }
        let t = h / ln;
        // (phase 3) the light thrown no farther than `g.mirror_n.z`, fading over its last fifth; (#800 phase 3) a bent car
        // window's until its patch has dimmed away (`glare_throw`)
        let reach = select(g.mirror_n.z, glare_throw(car, m1.w, ln), car);
        let thrown = 1.0 - smoothstep(0.8 * reach, reach, t);
        if (thrown <= 0.0) {
            continue;
        }
        let q = o + d * t - m0.xyz;
        let x0 = vec2<f32>(dot(q, mu.xyz), dot(q, mv.xyz));
        let hx = vec2<f32>(mu.w, mv.w);
        let pen = t * theta;
        // (#800 phase 2) a car window bulges: the receiver sees the sun at x, the light spread by 1 / det (as a pane's in
        // `glare_panes`, without the tilt), its penumbra seen through it
        var xs = x0;
        var bright = 1.0;
        var pc = pen;
        if (car) {
            let lt = vec2<f32>(dot(l, mu.xyz), dot(l, mv.xyz));
            let a_m = mat2x2<f32>(vec2<f32>(ln + lt.x * lt.x / ln, lt.x * lt.y / ln), vec2<f32>(lt.x * lt.y / ln, ln + lt.y * lt.y / ln));
            let mk = mat2x2<f32>(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0)) + a_m * (2.0 * t * m1.w);
            let dk = max(abs(determinant(mk)), 1.0 / GLARE_FOCUS_MAX);
            xs = glare_inv2(mk) * x0;
            bright = 1.0 / dk;
            pc = pen / sqrt(dk);
            if (any(abs(xs) > hx + vec2<f32>(GLARE_EDGE + pc))) {
                continue;
            }
        } else if (any(abs(x0) > hx + vec2<f32>(GLARE_EDGE + pen + GLARE_SPREAD * t))) {
            continue;
        }
        // the ray aims at the image (a point of the sun's disc round it with TAA), kept on the glass: a receiver in the
        // patch's outer blur still finds the pane it gets its light from
        var xt = xs;
        if (jit) {
            let jv = rt_jitter(px, mn, pen);
            xt += vec2<f32>(dot(jv, mu.xyz), dot(jv, mv.xyz));
        }
        let hi = max(hx - vec2<f32>(GLARE_INSET), vec2<f32>(0.0));
        xt = clamp(xt, -hi, hi);
        // (phase 2c) the sun disc as the clouds leave it where its light reaches the glass: a hidden sun throws nothing
        var veil = 1.0;
        if (cloud_on()) {
            veil = mix(1.0, cloud_disc(m0.xyz + mu.xyz * xt.x + mv.xyz * xt.y), GLARE_CLOUD);
            if (veil < GLARE_CLOUD_MIN) {
                continue;
            }
        }
        let dv = m0.xyz + mu.xyz * xt.x + mv.xyz * xt.y - o;
        let dist = length(dv);
        let dr = dv / max(dist, 1e-4);
        let slack = select(GLARE_SLACK, CAR_GLARE_SLACK, car);
        let ht = rt_trace(o, dr, 0.0, dist + slack, RT_ALL, RT_FLAG_NONE, cone);
        if (!ht.hit || ht.t < dist - slack) {
            continue;
        }
        let sf = rt_surface(ht, dr);
        if (car) {
            if (!(sf.kind == RT_CAR && sf.id == slot && abs(sf.env - CAR_GLASS_ENV) < 0.05 && dot(sf.normal, mn) > CAR_GLARE_COS)) {
                continue;
            }
        } else if (!((sf.kind == RT_WORLD || sf.kind == RT_FILL) && sf.env > 10.5 && sf.env < 11.5)) {
            continue;
        }
        let hp = o + dr * ht.t;
        let foot = cone.x + cone.y * ht.t;
        let gi = u32(clamp(round((sf.env - 11.0) * 64.0), 0.0, 15.0));
        var pane = 0.0;
        if (car) {
            // (the rectangle's outline blurred by the penumbra, as `glare_panes`' `ol`)
            let ol = clamp((hx - abs(xs)) / max(2.0 * pc, 1e-4) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
            pane = bright * ol.x * ol.y * thrown * CAR_GLARE_GAIN;
        } else {
            pane = glare_panes(sf, hp, m0.xyz, mu.xyz, mv.xyz, hx, x0, t, l, ln, pen, foot, gi) * thrown;
        }
        if (pane <= 0.0) {
            continue;
        }
        var ls = l;
        if (jit) {
            ls = normalize(l + rt_jitter_turn(px, l, theta, 0.5));
        }
        let skip = select(vec2<u32>(0u), vec2<u32>(RT_CAR, slot), car);
        if (rt_blocked(hp + mn * GLARE_BIAS, ls, RT_SHADOW_FAR, RT_ALL, vec2<f32>(foot, 0.0), skip, RT_FLAG_NONE)) {
            continue;
        }
        let st1 = g.glass[3u * gi + 1u];
        let f0 = select(st1.w, CAR_GLASS_F0, car);
        // (the coat's colour as `glass_pane` takes it; a car window none)
        let coat = select(st1.rgb / max(max(st1.r, max(st1.g, st1.b)), 1e-3), vec3<f32>(1.0), car);
        let k_sun = (f0 + (1.0 - f0) * pow(1.0 - ln, 5.0)) * pane * nd * veil;
        c += lin(g.sun.rgb) * mix(vec3<f32>(1.0), coat, GLARE_TINT) * k_sun;
        let ui = lin(g.sun.rgb) * mix(vec3<f32>(1.0), coat, GLARE_TINT) * ((f0 + (1.0 - f0) * pow(1.0 - ln, 5.0)) * pane * veil);
        u += ui;
        dir += d * glare_luma(ui);
    }
    return GlareSum(c * GLARE_GAIN, u * GLARE_GAIN, dir);
}

// REMASTER headlight bounce (#798 phase 3, 09-remaster 9.53.12) [design choice]: a car's headlight aimed at a glass front
// lights what the glass faces, the beam's shape cut by the panes. The CPU pairs each headlight with the mirrors its beam
// reaches (render.rs `pack_bounces`) and mirrors the light in the glass's plane: a receiver in front of the glass, within
// the light's range over the whole path (the virtual light's distance), sees it through the point x0 where the line to the
// virtual light crosses the plane. Near the rectangle, as `rt_glare`: one ray traced to that point (only glass there passes
// light), the panes' weight (`glare_panes`; a point light moves a tilted pane's image by t s / (t + s), t the receiver's and
// s the light's distance to the glass, the sun's limit being t; the penumbra is the lens, `RT_HEAD_R`, seen over the whole
// path), then one ray from the glass to the real headlight (its own car skipped). Light = the spot's own term (`spot_term`:
// the cookie in the mirrored frame, (1 - d / range)^2, linear and weighed by `g.wlight.w` as `dynamic_light_lin` does) x
// Schlick (`Reflect`, at the light's angle to the glass) x the panes x the receiver's N.l x the coat's tint x
// `BOUNCE_GAIN`. APPROX: the cars receive it only where the glare pass runs (#800 phase 3, mode 2); no fog's scatter of the
// bounced beam.
const BOUNCE_GAIN: f32 = 1.0;

fn rt_bounce(p: vec3<f32>, n: vec3<f32>, face_n: vec3<f32>, cone: vec2<f32>, px: vec2<f32>) -> GlareSum {
    let o = p + face_n * GLARE_BIAS;
    let jit = g.fade.y > 0.0;
    var c = vec3<f32>(0.0);
    var u = vec3<f32>(0.0);
    var dir = vec3<f32>(0.0);
    let k = u32(g.mirror_n.y + 0.5);
    for (var i = 0u; i < k; i++) {
        let a = g.bounces[8u * i];
        let col = g.bounces[8u * i + 1u];
        let m0 = g.bounces[8u * i + 4u];
        let mn = g.bounces[8u * i + 5u].xyz;
        // the receiver in front of the glass, the virtual light behind it
        let h = dot(o - m0.xyz, mn);
        let hv = dot(m0.xyz - a.xyz, mn);
        let d = o - a.xyz;
        let dist = length(d);
        if (h <= 0.0 || hv <= 0.0 || dist >= a.w) {
            continue;
        }
        let l = d / dist;
        let nl = dot(n, -l);
        let axis = g.bounces[8u * i + 2u].xyz;
        let z = dot(l, axis);
        if (nl <= 0.0 || z <= 0.1) {
            continue;
        }
        let up = g.bounces[8u * i + 3u].xyz;
        let f = 1.0 - dist / a.w;
        let term = lin(col.rgb * headlight(dot(l, cross(axis, up)) / z, dot(l, up) / z) * f * f);
        if (max(term.r, max(term.g, term.b)) <= 0.0) {
            continue;
        }
        // where the path crosses the glass, the receiver's (t) and the light's (s) distance to it
        let sv = hv / (hv + h);
        let mu = g.bounces[8u * i + 6u];
        let mv = g.bounces[8u * i + 7u];
        let q = a.xyz + d * sv - m0.xyz;
        let x0 = vec2<f32>(dot(q, mu.xyz), dot(q, mv.xyz));
        let hx = vec2<f32>(mu.w, mv.w);
        let t = dist * (1.0 - sv);
        let te = t * sv;
        let pen = t * RT_HEAD_R / dist;
        if (any(abs(x0) > hx + vec2<f32>(GLARE_EDGE + pen + GLARE_SPREAD * te))) {
            continue;
        }
        var xt = x0;
        if (jit) {
            let jv = rt_jitter(px, mn, pen);
            xt += vec2<f32>(dot(jv, mu.xyz), dot(jv, mv.xyz));
        }
        let hi = max(hx - vec2<f32>(GLARE_INSET), vec2<f32>(0.0));
        xt = clamp(xt, -hi, hi);
        let dv = m0.xyz + mu.xyz * xt.x + mv.xyz * xt.y - o;
        let dg = length(dv);
        let dr = dv / max(dg, 1e-4);
        let ht = rt_trace(o, dr, 0.0, dg + GLARE_SLACK, RT_ALL, RT_FLAG_NONE, cone);
        if (!ht.hit || ht.t < dg - GLARE_SLACK) {
            continue;
        }
        let sf = rt_surface(ht, dr);
        if (!((sf.kind == RT_WORLD || sf.kind == RT_FILL) && sf.env > 10.5 && sf.env < 11.5)) {
            continue;
        }
        let hp = o + dr * ht.t;
        let foot = cone.x + cone.y * ht.t;
        // the real headlight, the virtual one mirrored back, seen from the glass
        let lp = a.xyz + mn * (2.0 * hv);
        let ll = normalize(lp - hp);
        let ln = dot(ll, mn);
        if (ln <= 0.0) {
            continue;
        }
        let gi = u32(clamp(round((sf.env - 11.0) * 64.0), 0.0, 15.0));
        let pane = glare_panes(sf, hp, m0.xyz, mu.xyz, mv.xyz, hx, x0, te, ll, ln, pen, foot, gi);
        if (pane <= 0.0) {
            continue;
        }
        var lt = lp;
        if (jit) {
            lt += rt_jitter_turn(px, ll, RT_HEAD_R, 0.5);
        }
        let so = hp + mn * GLARE_BIAS;
        let sd = lt - so;
        let sl = length(sd);
        if (rt_blocked(so, sd / max(sl, 1e-4), max(sl - RT_HEAD_R, 0.0), RT_ALL, vec2<f32>(foot, 0.0), owner_of(col.w), RT_FLAG_NONE)) {
            continue;
        }
        let st1 = g.glass[3u * gi + 1u];
        let f0 = st1.w;
        let coat = st1.rgb / max(max(st1.r, max(st1.g, st1.b)), 1e-3);
        c += term * mix(vec3<f32>(1.0), coat, GLARE_TINT) * ((f0 + (1.0 - f0) * pow(1.0 - ln, 5.0)) * pane * nl);
        let ui = term * mix(vec3<f32>(1.0), coat, GLARE_TINT) * ((f0 + (1.0 - f0) * pow(1.0 - ln, 5.0)) * pane);
        u += ui;
        dir -= l * glare_luma(ui);
    }
    let gain = g.wlight.w * BOUNCE_GAIN;
    return GlareSum(c * gain, u * gain, dir);
}

// REMASTER ray tracing (#625 phase 5, 09-remaster 9.53.4) [design choice]: the shadows of the lamps and car lights
// traced, with no limit on their number (the atlas has 4 lamp and 2 headlight layers and only the cars cast into it). The
// main view (render.rs `rt_bind`) sets `RT_LIGHT_FLAG` for the car lights and the scene objects' lamps (Light shadows:
// Headlights or All) and `RT_LAMP_FLAG` for the street lamps (All); `remaster` then passes a live `RtRx` to the light
// functions, whose `light_vis` sends one ray per light that reaches the pixel. The ray stops `RT_LIGHT_END` short of the
// light, so the lamp head or the bumper around a car light does not block it; with TAA its end is jittered over the
// light's ball (the halo radii of `rt_lamps`: soft edges by the lamp's size), without TAA it goes to fixed points of the
// ball (#761 phase 4: a mask like the sun's cannot hold an unbounded number of lights).
const RT_LIGHT_FLAG: u32 = 131072u;
const RT_LAMP_FLAG: u32 = 262144u;
const RT_LIGHT_END: f32 = 0.3;
// a light that adds less than this to the pixel (luma, gamma 0..1: half a step of 8 bits) sends no ray (counts as unblocked)
const RT_LIGHT_MIN: f32 = 0.002;
// the size of a light's ball for its shadow ray (a factor on `rad`: the halo radii also size the reflected light balls, so the
// shadows' softness is tuned here alone; 1 = the ball as drawn). With TAA the jittered rays (#743), without it the fixed ones
const RT_LIGHT_SOFT: f32 = 3.0;
// how many rays a light's shadow takes per pixel and frame with TAA, to the points of its ball evenly turned round its axis
const RT_LIGHT_RAYS: u32 = 2u;
// REMASTER (#761 phase 4) [design choice]: how many rays a light's shadow takes per pixel without TAA, to fixed points of
// its ball (`rt_disk_point`, the same for every pixel and frame: no grain to average, the penumbra is this many hard
// copies laid over each other)
const RT_LIGHT_RAYS_FIXED: u32 = 4u;
// REMASTER (#782) [design choice]: of the fixed rays, the outermost points of the ball go first as probes; when these
// many all get through (or all are blocked) the pixel is outside the penumbra and the rest are not sent. A soft edge
// exists only in thin bands, so most lit pixels near a car pay for the probes alone. >= `RT_LIGHT_RAYS_FIXED`: off
const RT_LIGHT_PROBES: u32 = 2u;
// REMASTER (#782) [design choice]: without TAA, a light that adds less than this to the pixel (luma, gamma 0..1) takes one
// ray to its centre, as softness 0 %: one step of its penumbra would be under a step of 8 bits. 0: off
const RT_LIGHT_SOFT_MIN: f32 = 0.05;

// Point `k` of `n` on the disk of radius `r` across the unit direction `l`: a golden-angle spiral of equal-area rings
// (as sunmask.wgsl `sm_disk` with 16), the same for every pixel and frame
fn rt_disk_point(k: u32, n: u32, l: vec3<f32>, r: f32) -> vec3<f32> {
    let t = normalize(cross(l, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(l.y) > 0.9)));
    let b = cross(l, t);
    let a = f32(k) * 2.39996323;
    return (t * cos(a) + b * sin(a)) * (r * sqrt((f32(k) + 0.5) / f32(n)));
}

fn rt_light_on() -> bool {
    return flag(RT_LIGHT_FLAG) && rt_available();
}
fn rt_lamp_on() -> bool {
    return flag(RT_LAMP_FLAG) && rt_available();
}

// A ball around each car body (m from its origin, as render.rs `CASTER_RADIUS` with a margin): a shadow ray that only the
// cars can block (the world's, `RT_CAR`) is sent only when it passes one
const RT_CAR_BOUND: f32 = 3.0;
// REMASTER (#813) [design choice]: the casters a headlight's traced shadow adds to the receiver's (`rx.mask`, the cars): the
// world, the fill and the scene objects, so a barrier or a wall stops the beam (as the fog beams' `FOG_RT_MASK`); the
// tail lights (4 m) and the lamps keep the cars only. Such a ray is sent wherever the beam lights the pixel, car or not
// (`rt_light_ray` skips only a cars-only ray). RT_WORLD | RT_FILL | RT_PROP
const RT_HEAD_CAST: u32 = 11u;
// REMASTER (#813) [design choice]: how many headlights take the world as a caster: the nearest to the camera (render.rs
// `dynamic_lights` sorts the car lights by the beam's middle to the eye, so the followed car's own come first); the others
// keep the cars only (every beam on NeoCity's night grid against the world: +1.35 ms at 1440p)
const RT_HEAD_WORLD_N: u32 = 2u;
// The headlights before car light `i` in the list (the tail lights not counted)
fn head_rank(i: u32) -> u32 {
    var k = 0u;
    for (var j = 0u; j < i; j++) {
        k += select(0u, 1u, g.spots[4u * j + 1u].w < 0.5);
    }
    return k;
}

// Does the segment `p` .. `q` pass a car body's ball (`g.rt_cars`), other than the car `skip` (kind RT_CAR, its slot)?
fn rt_cars_on(p: vec3<f32>, q: vec3<f32>, skip: vec2<u32>) -> bool {
    let d = q - p;
    let dd = max(dot(d, d), 1e-6);
    let n = u32(g.rt_car_n.x + 0.5);
    for (var k = 0u; k < n; k++) {
        let c = g.rt_cars[k];
        if (skip.x == RT_CAR && u32(c.w + 0.5) == skip.y) {
            continue;
        }
        let t = clamp(dot(c.xyz - p, d) / dd, 0.0, 1.0);
        let e = p + d * t - c.xyz;
        if (dot(e, e) < RT_CAR_BOUND * RT_CAR_BOUND) {
            return true;
        }
    }
    return false;
}

// What reaches `p` of the light at `lp` (ball radius `rad`): 1 = all, 0 = a caster in `mask` other than the instance
// `skip` is in the way. With TAA two rays go to opposite points of the light's ball and their results are averaged: one
// hit-or-miss ray a frame leaves visible noise in a soft edge after TAA's history, two halve it (#743); without TAA
// `RT_LIGHT_RAYS_FIXED` rays go to fixed points of the ball (#761 phase 4), the first `RT_LIGHT_PROBES` deciding whether
// the others are needed (#782); `wide` false (a faint light, `RT_LIGHT_SOFT_MIN`): one ray to the centre without TAA
fn rt_light_vis(rx: RtRx, p: vec3<f32>, lp: vec3<f32>, rad: f32, mask: u32, skip: vec2<u32>, wide: bool) -> f32 {
    // (one call site of the ray in a loop: two inlined copies cost ~1 ms of the whole shader even without TAA)
    // (#760 phase 2: the softness slider scales the ball; at 0 % one ray to its centre, a hard edge)
    let taa = g.fade.y > 0.0;
    let soft = g.rt_tune.x > 0.0 && (wide || taa);
    var n = 1u;
    var l0 = vec3<f32>(0.0);
    if (soft) {
        n = select(RT_LIGHT_RAYS_FIXED, RT_LIGHT_RAYS, taa);
        l0 = normalize(lp - p);
    }
    let r = rad * RT_LIGHT_SOFT * g.rt_tune.x;
    // REMASTER (#813) [design choice]: the casters other than the cars (a headlight's `RT_HEAD_CAST`) take one more ray, to
    // the light's centre (a hard edge): the soft rays against the world too cost 3.4 ms on NeoCity's night grid at 1440p (2.2
    // with one ray where no car is near), and the ball's top (0.6 m at 100 %) saw over a barrier beside the car
    let world = mask & ~RT_CAR;
    let total = n + select(0u, 1u, world != 0u);
    var sum = 0.0;
    var keep = 1.0;
    let fixed = soft && !taa;
    var k = 0u;
    loop {
        if (k >= total) {
            break;
        }
        var q = lp;
        var m = mask & RT_CAR;
        if (k == n) {
            m = world;
        } else if (soft) {
            if (taa) {
                q = lp + rt_jitter_turn(rx.px, l0, r, f32(k) / f32(n));
            } else {
                // (outermost first: the probes span the ball)
                q = lp + rt_disk_point(n - 1u - k, n, l0, r);
            }
        }
        let v = rt_light_ray(rx, p, q, m, skip);
        if (k == n) {
            keep = v;
        } else {
            sum += v;
        }
        k++;
        // (#782: the probes agree, so the rest would too: count them as the probes' result and go on to the world ray)
        if (fixed && k == RT_LIGHT_PROBES && k < n && (sum == 0.0 || sum == f32(k))) {
            sum = select(0.0, f32(n), sum > 0.0);
            k = n;
        }
    }
    return sum / f32(n) * keep;
}

// One shadow ray from `p` to the point `q` of a light: 1 = it gets there, 0 = blocked
fn rt_light_ray(rx: RtRx, p: vec3<f32>, q: vec3<f32>, mask: u32, skip: vec2<u32>) -> f32 {
    // (only the cars cast: no ray unless one is near the way, `rt_cars_on`)
    if (mask == RT_CAR && !rt_cars_on(p, q, skip)) {
        return 1.0;
    }
    let d = q - p;
    let dist = length(d);
    if (dist <= RT_LIGHT_END + RT_SHADOW_BIAS + RT_SHADOW_SLOPE) {
        return 1.0;
    }
    let l = d / dist;
    let ndl = clamp(dot(rx.n, l), 0.0, 1.0);
    let o = p + rx.n * (RT_SHADOW_BIAS + RT_SHADOW_SLOPE * (1.0 - ndl));
    return select(1.0, 0.0, rt_blocked(o, l, dist - RT_LIGHT_END, mask, vec2<f32>(rx.foot, 0.0), skip, RT_FLAG_NONE));
}

fn remaster(i_in: VsOut) -> vec4<f32> {
    // (a copy: the unshade step below rewrites the baked colour and its shares for everything after it)
    var i = i_in;
    // REMASTER cliff material (#725): the tag is the share of gravel (`cliff_w`, -1 on every other face); with it taken,
    // the face is a plain world face (env 0) to everything below: the lights, the storm, the sun's highlight
    var cliff_w = -1.0;
    if (i.env > CLIFF_ENV - 0.5 && i.env < CLIFF_ENV + 1.5) {
        cliff_w = clamp(i.env - CLIFF_ENV, 0.0, 1.0);
        i.env = 0.0;
    }
    let lit = g.ambient.w > 0.5 && dot(i.wnormal, i.wnormal) > 1e-6;
    let vd = normalize(g.cam_pos.xyz - i.wpos);
    let n0 = i.wnormal * inverseSqrt(max(dot(i.wnormal, i.wnormal), 1e-12));
    // REMASTER unshade (#691): the world's cover gate (`world_gate`, used by the cascades' step below) and, where the
    // corners carry a lift, the baked colour and shares without the 1998 authored shade (`unshade`)
    var gate = vec3<f32>(1.0);
    var un_wv = vec3<f32>(0.0);
    if (!lit && cascade_on()) {
        // (the world is two-sided: the side the eye is on)
        gate = world_gate(i.wpos, select(n0, -n0, dot(n0, vd) < 0.0));
        if (unshade_on(i.lift)) {
            let un = unshade(i.color.rgb, i.split_sun, i.split_lamp, i.lift, unshade_w(i.wpos, gate));
            i.color = vec4<f32>(un.color, i.color.a);
            i.split_sun = un.sun;
            i.split_lamp = un.lamp;
            un_wv = un.wv;
        }
    }
    // interpolated normals can turn away from the eye at silhouettes
    let n = normalize(n0 + vd * max(0.0, 0.05 - dot(n0, vd)));
    let pixel_light = flag(1u);
    // REMASTER sky ambient: the sky's irradiance towards the normal for lit objects
    var amb = g.ambient.rgb;
    if (lit) {
        amb = local_ambient(n, i.wpos, sky_ambient(n));
    }
    // the Reflection sphere map, per pixel or from the vertices
    let env_uv = select(i.env_uv, sphere_uv(n, i.wpos), pixel_light && i.env < 8.5);
    // sample in uniform control flow, then decide
    // (the tangent frame of the normal maps, from the screen derivatives)
    let dp = surf_dp(i);
    let dp_x = dp.x;
    let dp_y = dp.y;
    // REMASTER ray tracing (#625 phases 2-3): the pixel's ray cone after the mirror (`rt_env`), here in uniform control
    // flow
    let rt_cone = vec2<f32>(length(fwidth(i.wpos)), length(fwidth(fin_reflect_dir(n, vd))));
    // REMASTER World mapping (#521): a pack texture set to it ignores its UVs; the face normal from the
    // screen derivatives (flat per triangle), turned to the eye
    let wscale = pack_world(i.layer);
    let fn_raw = cross(dp_x, dp_y);
    let fn_w = fn_raw * inverseSqrt(max(dot(fn_raw, fn_raw), 1e-20));
    let face_n = select(-fn_w, fn_w, dot(fn_w, vd) >= 0.0);
    let uv = select(i.uv, world_uv(i.wpos, face_n, wscale), flag(4096u) && wscale.x > 0.0);
    let duv_x = dpdx(uv);
    let duv_y = dpdy(uv);
    // #528 a layer within one tile is sampled clamped (not under World mapping, which tiles it)
    let clamps = layer_clamps(i.layer) && !(flag(4096u) && wscale.x > 0.0);
    // (#806 measured: one sample in a branch taken only where it is used, under `@diagnostic(off, derivative_uniformity)`,
    // was byte-identical but saved nothing measurable, 09-remaster; both stay in uniform flow)
    let t_wrap = textureSample(tex, samp_hq, uv, max(i32(i.layer + 0.5), 0));
    let t_clamp = textureSample(tex, samp_hq_clamp, uv, max(i32(i.layer + 0.5), 0));
    var t = select(t_wrap, t_clamp, clamps);
    let e = textureSample(tex, samp_hq, env_uv, max(i32(g.env.y + 0.5), 0));
    // CHEAT tribute to tron: the Neon grid's pixel scale of the corner weights
    let bary_w = fwidth(i.bary);
    // REMASTER texture pack: the user's colour replaces the texel (its alpha is the cut-out),
    // the normal + roughness map bends the shading normal [design choice]
    var pr = vec4<f32>(0.5, 0.5, 1.0, 1.0);
    var nn = n;
    var packed_n = false;
    var glow = vec3<f32>(0.0);
    if (cliff_w >= 0.0) {
        // REMASTER cliff material (#725): the embedded rock and gravel in the place of the layer's 256² texel and of a
        // pack's maps, whatever the Texture pack setting; its normal and roughness then go the pack maps' way (the
        // relight of the baked light, the sun's highlight)
        let m = cliff_texel(uv, duv_x, duv_y, cliff_w);
        t = vec4<f32>(m.colour, 1.0);
        pr = m.nr;
        nn = map_normal(pr, n, dp_x, dp_y, duv_x, duv_y);
        packed_n = true;
    } else if (flag(4096u)) {
        let pack = pack_ids(i.layer);
        if (pack.x >= 0) {
            if (clamps) {
                t = textureSampleGrad(tex_hi, samp_hq_clamp, uv, pack.x, duv_x, duv_y);
            } else {
                t = textureSampleGrad(tex_hi, samp_hq, uv, pack.x, duv_x, duv_y);
            }
        }
        if (pack.y >= 0 && dot(i.wnormal, i.wnormal) > 1e-6) {
            if (clamps) {
                pr = textureSampleGrad(tex_hi, samp_hq_clamp, uv, pack.y, duv_x, duv_y);
            } else {
                pr = textureSampleGrad(tex_hi, samp_hq, uv, pack.y, duv_x, duv_y);
            }
            nn = map_normal(pr, n, dp_x, dp_y, duv_x, duv_y);
            packed_n = true;
        }
        // REMASTER #663 the night glow map, on the world at a night version (or in the `night` debug view)
        let em = pack_emit(i.layer);
        if (em >= 0 && !lit && (g.glow.x > 0.0 || u32(g.spot_n.y + 0.5) == 13u)) {
            if (clamps) {
                glow = textureSampleGrad(tex_glow, samp_hq_clamp, uv, em, duv_x, duv_y).rgb;
            } else {
                glow = textureSampleGrad(tex_glow, samp_hq, uv, em, duv_x, duv_y).rgb;
            }
        }
    }
    // colour key: sharpened to about one pixel of coverage ramp
    let key = clamp((t.a - 0.5) / max(fwidth(t.a), 1e-4) + 0.5, 0.0, 1.0);
    let textured = i.layer >= 0.0;
    if (textured && (select(t.a < 0.5, key <= 0.0, ALPHA_TO_COVERAGE))) {
        discard;
    }
    // REMASTER see-through glass (#694 phase 2): the opaque pass leaves the hole texels out (what lies behind them stays in
    // the colour, for the scene copy); the see-through pass (`glass_see_pass`) draws those alone
    if (glass_hole(i.env, select(0.0, glass_pane_w(pr.a), packed_n)) != glass_see_pass) {
        discard;
    }
    var c = i.color.rgb;
    // REMASTER light split (#444 phase 2, lightsplit.rs, 09-remaster 9.48) [design choice]: the baked world light by source, each
    // share times its gain, before the dynamic terms (`split_on` / `split_k`); in a storm (#444 phase 3 stage B) the clouds
    // on the sun share and the lightning on the ambient share too (`storm_on`, `split_storm_k`)
    let storm = !lit && storm_on(i.split_sun);
    var storm_sun = 1.0;
    if (storm) {
        storm_sun = storm_cloud(i.wpos);
        var flash = vec3<f32>(0.0);
        if (g.gain.w > 0.0 && (i.env < 1.5 || (i.env > 7.5 && i.env < 8.5) || (i.env > 10.5 && i.env < 11.5))) {
            // REMASTER shelter (#641): as much as the face sees of the sky, so a tunnel does not flash
            flash = storm_flash(n0, local_sky(i.wpos + n0 * 0.5, n0));
        }
        c = c * split_storm_k(i.split_sun.rgb, i.split_lamp.rgb, i.wpos, storm_sun, flash);
    } else if (!lit && split_on(i.split_sun)) {
        c = c * split_k(i.split_sun.rgb, i.split_lamp.rgb);
    }
    // REMASTER street-lamp pools (#444 phase 4 stage C): near the camera the lamps' share of the baked light per pixel
    // (`pool_share`), at the lamps' gain as the split step left it; the car's lamp shadow below takes this share
    var flp = i.split_lamp.rgb;
    if (!lit && i.split_sun.a > 0.0 && g.pool_n.x > 0.5) {
        flp = pool_share(i.split_sun, i.split_lamp, i.wpos, world_light_normal(i.snormal.xyz, n0, nn, packed_n));
        c = max(c + i.color.rgb * ((flp - i.split_lamp.rgb) * g.split.z), vec3<f32>(0.0));
    }
    // REMASTER night versions (#444 phase 5): the night's tint on what is not lamp light, and the glow of textures painted lit
    if (!lit && night_on()) {
        if (i.split_sun.a > 0.0) {
            c = night_tint(c, i.color.rgb * flp * g.split.z, i.split_sun.a);
        }
        if (i.snormal.w > 0.1) {
            c = mix(c, vec3<f32>(NIGHT_LIT), g.night.w);
        }
    }
    // REMASTER car shadows: lit objects and the world look up the sun's depth map (flag 128)
    var vis = 1.0;
    // REMASTER ray tracing (#625 phase 4): or trace the sun (`rt_sun_vis`; set only with flag 128 in its sun mode)
    let rt_sh = rt_shadow_on();
    if (rt_sh) {
        // (#761 phase 2, 9.53.11: without TAA the sun mask's filtered visibility where this fragment finds its texel in the
        // prepass, `rt_sun_mask`; elsewhere, with TAA and in every view without the mask, the fragment's own rays)
        vis = rt_sun_mask(i.clip.xy, i.rel.xyz, dp_x, dp_y, face_n);
        if (vis < 0.0) {
            vis = rt_sun_vis(i.wpos, face_n, select(select(RT_CAR | RT_PROP, RT_CAR, cascade_on()), RT_ALL, lit), i.clip.xy, rt_cone.x, select(RT_SUN_RAYS_WORLD, select(1u, RT_SUN_RAYS, g.car_fx.z > 0.5), lit));
        }
    } else if (flag(128u)) {
        // REMASTER world sun shadows (#444 phase 6 stage B): near the camera the cars' cascade layers, the map only for
        // the weight left past them
        var cc = vec2<f32>(0.0, 1.0);
        if (cascade_cars()) {
            cc = car_cascade(i.wpos, n0, lit);
        }
        if (cc.y > 0.0) {
            if (lit) {
                // the map's texel in metres: `shadow_matrix` sets depth = 2 r + 16, p.y = 1 / size
                let texel = (sh_u.p.x - 16.0) * sh_u.p.y;
                let ndl = clamp(dot(n0, g.sun_dir.xyz), 0.0, 1.0);
                let lift = max(texel * SHADOW_NORMAL_TEXELS * (1.0 - ndl), SHADOW_LIFT_MIN);
                let bias = max(texel * SHADOW_DEPTH_TEXELS, SHADOW_LIFT_MIN) / sh_u.p.x;
                vis = shadow_vis(i.wpos + n0 * lift, bias);
            } else {
                vis = shadow_vis(i.wpos, sh_u.p.z);
            }
        }
        if (cascade_cars()) {
            vis = cc.x + cc.y * vis;
        }
        if (lit && sh_u.p.w > 0.0) {
            vis = 1.0;
        }
    }
    // REMASTER world sun shadows (#444 phase 6): the world's shade from the cascades (the world: with its facing term);
    // `cover` 0 = past them
    var vis_w = 1.0;
    var cover = 0.0;
    // (#444 phase 7 stage D: the cascades' shade as it is, under cover too, for the scenery's day sun)
    var sun_w = 1.0;
    if (cascade_on()) {
        // (the world is two-sided: a face seen from its back is lit on the side the eye is on)
        let back = !lit && dot(n0, vd) < 0.0;
        let nv = select(n0, -n0, back);
        let ns = select(select(world_light_normal(i.snormal.xyz, n0, nn, packed_n), n0, lit), -world_light_normal(i.snormal.xyz, n0, nn, packed_n), back);
        let cv = cascade_vis(i.wpos, nv, select(cascade_facing(ns), 1.0, lit), !lit);
        vis_w = cv.x;
        cover = cv.y;
        sun_w = cv.x;
        // under cover (a tunnel, a roof: the probes' open sky above) the baked world keeps its light, as the shelter
        // keeps the car shadow off it (#641, #652): the 1998 light lit a tunnel as if it were open. Looked up one probe
        // step off the face, so a ceiling or a wall does not read the open probes beyond it
        if (!lit) {
            vis_w = mix(1.0, vis_w, gate.x);
        }
    }
    // REMASTER local light: the world's shade on lit objects (#192); within the cascades theirs (with the RT shadows the ray
    // above holds the world)
    if (lit && !rt_sh) {
        if (cascade_on()) {
            vis = vis * vis_w * mix(local_sun(i.wpos), 1.0, cover);
        } else {
            vis = vis * local_sun(i.wpos);
        }
    }
    // REMASTER shelter (#641, #652): no car shadow on the baked world where the world hides the sun (a tunnel, under a
    // bridge, a cliff's or a building's shade) [design choice]: the baked road keeps its light, but a car's shadow
    // laid over a shaded stretch (sun share 0) would be the only shadow there, so the probes' sun share scales it. #641
    // kept it in open-sky shade (a cliff, a grandstand), which made it vanish at one spot and stay at the next; not in
    // the overhead mode of the dark tracks, whose map is the lamps'
    if (!lit && flag(128u) && sh_u.p.w <= 0.0 && probe_on()) {
        let keep = local_sun_raw(i.wpos + n0 * 0.5);
        if (keep < 1.0) {
            vis = mix(1.0, vis, keep);
        }
    }
    // REMASTER Dynamic sky (#439 phase 3): the clouds' shadow, on lit objects and (gently) on the baked world, there
    // as a sun shadow (not in the overhead mode of the dark tracks: its map and darkness are the lamps', below)
    // (#690: `cloud_v` the clouds' part of the world's `vis`, which the blur keeps)
    var cloud_v = 1.0;
    // (#798 phase 2c: the share of `vis` that is the clouds', which a pane's sun glint swaps for the sun disc's own)
    var cloud_k = 1.0;
    if (cloud_on()) {
        if (lit) {
            cloud_k = cloud_lit(i.wpos);
            vis = vis * cloud_k;
        } else if (!storm && cascade_on()) {
            // (#444 phase 6 stage B: within the cascades a sun shadow like any other)
            cloud_v = cloud_cascade(i.wpos);
            cloud_k = cloud_v;
            vis = vis * cloud_v;
        } else if (!storm && (!flag(128u) || sh_u.p.w <= 0.0)) {
            cloud_v = cloud_world(i.wpos);
            cloud_k = cloud_v;
            vis = vis * cloud_v;
        }
    }
    // REMASTER: the MYW point lights per pixel
    var ml = vec3<f32>(0.0);
    if (lit) {
        ml = myw_light_pp(nn, i.wpos, vd);
    }
    let sign = i.env > 7.5 && i.env < 8.5;
    // REMASTER glass curtain walls (#626): lit as the world (the dynamic lights reach their frames), drawn below
    let glass = i.env > 10.5 && i.env < 11.5;
    if (lit && (i.env < 1.5 || sign || glass) && pixel_light) {
        c = cap(i.albedo * object_light_pp(nn, vd, vis, ml, amb));
    }
    // (#444 phase 7 stage D: the car shadows and the clouds, for the scenery's day sun; not the overhead mode's lamp shadow)
    let car_vis = select(vis, 1.0, flag(128u) && sh_u.p.w > 0.0);
    // REMASTER velocity blur (#690): the colour as it would be without the car shadows, through the steps below that are not a
    // plain multiply (the night tracks' day light)
    var c_free = c;
    if (!lit && (flag(128u) || cascade_on())) {
        // baked world: darken by the sun's strength (before the dynamic lights are added:
        // the sun's shadow does not dim a headlight pool)
        let luma = vec3<f32>(0.3, 0.59, 0.11);
        let sun = dot(g.sun.rgb, luma);
        let share = sun / (sun + dot(g.ambient.rgb, luma) + 1e-3);
        let overhead = flag(128u) && sh_u.p.w > 0.0;
        var dark = select(min(share * SHADOW_SHARE_GAIN, SHADOW_WORLD), OVERHEAD_WORLD * (1.0 - g.day.w), overhead);
        // REMASTER storm light (#444 phase 3 stage B): the sun mode's car shadow fades with the overcast and where the
        // clouds already take the sun
        if (storm && !overhead) {
            dark = dark * (g.storm.y * storm_sun);
        }
        // REMASTER world sun shadows (#444 phase 6): the world's shade joins the car shadow, one strength for both
        if (cascade_on()) {
            dark = sun_shadow_dark(dark, i.split_sun);
            vis = vis * vis_w;
        }
        // REMASTER time of day, night tracks by day (#444 phase 7 stage D): the city's light from above goes out by day, its
        // shadows with it; the day's sun brings its own (`day_light`)
        if (day_world_on()) {
            dark = dark * (1.0 - g.day_sun.w);
        }
        // REMASTER velocity blur (#690): the same darkening without the cars' part (the clouds and the world's shade stay)
        let free = 1.0 - (1.0 - cloud_v * vis_w) * dark;
        if (g.glow.y > 0.0 && i.split_sun.a > 0.5) {
            // REMASTER #856: the sun's part (`dark` of the light) in the sun's hue, the shade's part as baked
            let sp = sun_hue_k(c * dark);
            let rest = c * (1.0 - dark);
            c_free = rest + sp * (cloud_v * vis_w);
            c = rest + sp * vis;
            px_shade = shade_ratio(c, c_free);
        } else {
            c_free = c * free;
            c = c * (1.0 - (1.0 - vis) * dark);
            px_shade = (1.0 - (1.0 - vis) * dark) / max(free, 1e-3);
        }
    }
    if (!lit && !storm && cloud_on() && select(!cascade_on(), sh_u.p.w > 0.0, flag(128u))) {
        // the clouds' shadow alone: the car shadows off, or in the overhead mode
        let k = cloud_world_dark(cloud_world(i.wpos));
        c = c * k;
        c_free = c_free * k;
    }
    // REMASTER time of day, night tracks by day (#444 phase 7 stage D, `day_world_on`): the scenery's day sun and sky, on the
    // smoothed normal turned to the eye's side (the world is two-sided); the sun past the car shadows, the cascades and,
    // past them, the probes; then a lit window dims to glass (`day_glass`: a texture painted lit, a self-lit corner)
    if (!lit && day_world_on()) {
        if (i.split_sun.a > 0.0) {
            let dn = select(world_light_normal(i.snormal.xyz, n0, nn, packed_n), -world_light_normal(i.snormal.xyz, n0, nn, packed_n), dot(n0, vd) < 0.0);
            // (`car_vis` holds the clouds' shadow too)
            let probe = mix(local_sun_raw(i.wpos + dn * 0.5), 1.0, cover);
            let shade = car_vis * sun_w * probe;
            let k = 1.0 / i.split_sun.a;
            let light = day_light(i.wpos, dn, shade) * min(i.split_sun.a, 1.0);
            var tint = day_tint(i.color.rgb, i.split_sun.rgb * k, i.split_lamp.rgb * k);
            // (#444 phase 8: the baked hue out, `day_neutral`; 0 on every track but the tuned ones)
            if (g.day_sky.z > 0.0) {
                let cn = day_neutral(c);
                c_free = c_free * (cn / max(c, vec3<f32>(1e-5)));
                c = cn;
                tint = mix(tint, vec3<f32>(1.0), g.day_sky.z);
            }
            c = cap(world_lit(c, tint, light));
            // REMASTER velocity blur (#690): the same without the car shadows (`day_light` is linear in its shade: the sun's
            // part at the car-free shade, the clouds kept)
            let shade_free = select(cloud_v, 1.0, flag(128u) && sh_u.p.w > 0.0) * sun_w * probe;
            let light_free = light + g.day_sun.rgb * (max(dot(dn, g.sun_dir.xyz), 0.0) * (shade_free - shade) * min(i.split_sun.a, 1.0));
            c_free = cap(world_lit(c_free, tint, light_free));
            px_shade = shade_ratio(c, c_free);
        }
        // (a self-lit corner: no shares and its colour at 250 or more, lightsplit.rs `selflit`; a world draw has its normal)
        if (dot(i.snormal.xyz, i.snormal.xyz) > 0.25) {
            let self_lit = (1.0 - clamp(i.split_sun.a, 0.0, 1.0)) * step(0.5, min(i.color.r, min(i.color.g, i.color.b)));
            // (#745: the spare byte is 127 on a window, 32 on a lamp head, which goes dark by day: `g.day_sky.w`)
            let lamp = select(0.0, 1.0, i.snormal.w > 0.1 && i.snormal.w < 0.6);
            c = c * day_glass(max(select(0.0, 1.0, i.snormal.w > 0.1), self_lit), lamp);
        }
    }
    // REMASTER local lights (#444 phase 4): a world fragment with shares takes the dynamic lights in linear light (`world_lit`)
    let wl = !lit && wl_on(i.split_sun);
    // REMASTER ray tracing (#625 phase 5): the lamps' and car lights' shadows on the world and the scene objects traced
    // (`RtRx`), against the cars (each ray only near one, `rt_cars_on`). The car bodies keep the atlas: traced against
    // everything they cost 2.4-6.4 ms at 1440p in a NeoCity night pack [O], the world's rays 1.4-2 ms; a scene object
    // against everything cost 8 ms there (the fronts fill the screen).
    var rx = rt_rx_off();
    let rt_spots = rt_light_on();
    let rt_lamps_on = rt_lamp_on();
    // (a car or wheel draw: `myw_n.y` 1; the scene objects' batch is 2)
    let car_draw = lit && g.myw_n.y > 0.5 && g.myw_n.y < 1.5;
    if ((rt_spots || rt_lamps_on) && !car_draw) {
        rx = RtRx(face_n, rt_cone.x, i.clip.xy, RT_CAR, select(0u, RX_SPOT, rt_spots) | select(0u, RX_LAMP, rt_lamps_on));
    }
    if (!lit && (flag(512u) || rt_lamps_on) && g.lamp_n.x > 0.5 && dot(i.wnormal, i.wnormal) > 1e-6) {
        if (wl) {
            // a car's shadow takes the lamps' part of the light, as the gains left it (the bake's lamp share; its luma, so
            // the shadow keeps the hue: RedRock's red lamp share left a green shadow, stage B)
            c = max(c - i.color.rgb * (lamp_luma(flp) * g.split.z * g.wlight.z * lamp_world_block(i.wpos, n0, rx)), vec3<f32>(0.0));
        } else {
            c = c * lamp_world_shadow(i.wpos, n0, rx);
        }
    }
    // REMASTER texture pack: the baked world light stays; the normal map moves it by the ratio of
    // the sun on the mapped normal to the sun on the face (ambient kept), within a clamp
    if (packed_n && !lit) {
        let luma = vec3<f32>(0.3, 0.59, 0.11);
        let sl = dot(g.sun.rgb, luma) * vis;
        let al = dot(g.ambient.rgb, luma) + 1e-3;
        let ratio = (al + sl * max(dot(nn, g.sun_dir.xyz), 0.0)) / (al + sl * max(dot(n0, g.sun_dir.xyz), 0.0));
        c = c * clamp(ratio, PACK_RELIGHT_MIN, PACK_RELIGHT_MAX);
    }
    var dl = vec3<f32>(0.0);
    // REMASTER local lights (#444 phase 4): with `wl` the lights in linear light on the smoothed normal (`wlin`)
    var wlin = vec3<f32>(0.0);
    var nw = n0;
    if (wl) {
        nw = world_light_normal(i.snormal.xyz, n0, nn, packed_n);
    }
    // shadows and skid marks have no normal and stay as they are
    if (g.env.z + g.spot_n.x + g.lamp_n.x > 0.5 && dot(i.wnormal, i.wnormal) > 1e-6) {
        if (wl) {
            wlin = dynamic_light_lin(i.wpos, nw, rx);
        } else {
            let nd = select(n0, nn, packed_n);
            dl = dynamic_light(i.wpos, nd, rx);
            if (lit) {
                dl += lamp_light(i.wpos, nd, rx);
            } else {
                // REMASTER planted lamp posts (#673)
                dl += lamp_world_light(i.wpos, nd, rx);
            }
            if (i.env < 1.5 || sign || glass) {
                c = cap(c + dl * i.albedo);
            }
        }
    }
    // (#798 phase 2: the glass glare's light, kept for its debug view; #801: whether no glare pass texel matched)
    var glare_px = vec3<f32>(0.0);
    var glare_miss = false;
    // REMASTER + flashlight (motorview only): the torch cone, before the texture multiplies
    if (g.flash_col.w > 0.0) {
        if (wl) {
            wlin += lin(flashlight(i.wpos, nw));
        } else {
            let fl = flashlight(i.wpos, select(n0, nn, packed_n));
            dl += fl;
            if (i.env < 1.5 || sign || glass) {
                c = cap(c + fl * i.albedo);
            }
        }
    }
    // REMASTER glass glare (#798 phase 2, `rt_glare`): the sun the glass throws, on the world and the scene objects (not the
    // glass itself), as the flashlight is added. (#801) Mode 2: the glare pass's light at this fragment
    // (`rt_glare_read`, half size, depth-aware), its dominant direction's cosine on this normal; mode 1: traced here.
    // (#800 phase 3) The cars too in mode 2 (the glare pass traced their texels; not their windows): into `dl`, which every
    // finish takes; mode 1 (a view without the pass) leaves them out
    if (glare_on() && (!car_draw || GLARE == 2u) && !glass && !(car_draw && car_glass(i.env))) {
        let ng = select(select(n0, nn, packed_n), nw, wl);
        var gl = vec3<f32>(0.0);
        if (GLARE == 2u) {
            let r = rt_glare_read(i.clip.xy, i.rel.xyz, dp_x, dp_y, face_n);
            gl = r.u * max(dot(ng, r.dir), 0.0);
            glare_miss = !r.found;
        } else {
            let a = rt_glare(i.wpos, ng, face_n, rt_cone, i.clip.xy, RT_NO_CAR);
            let b = rt_bounce(i.wpos, ng, face_n, rt_cone, i.clip.xy);
            gl = a.c + b.c;
        }
        if (wl) {
            wlin += gl;
            glare_px = pow(gl, vec3<f32>(1.0 / GAMMA));
        } else {
            // (in gamma space, as the other lights there)
            glare_px = pow(gl, vec3<f32>(1.0 / GAMMA));
            dl += glare_px;
            if (i.env < 1.5 || sign) {
                c = cap(c + glare_px * i.albedo);
            }
        }
    }
    // REMASTER RT emissive lights (#842 phase 2): the signs' and lit windows' light (rt.wgsl `rt_emissive_read`, the face
    // cosine in), on the receivers the glare lights, the cars' bodies too (not their glass), added as the glare is
    // (phase 4) none on a surface that glows itself (it is drawn lit; the light of its own patch and its neighbours' on it
    // washed signs and facades out): a texture painted lit or a lamp head (`snormal.w`), a self-lit corner (as `day_glass`
    // takes it), a glowing texel of a glow map (`EM_SELF_GLOW`)
    var emis_px = vec3<f32>(0.0);
    if (emissive_on() && !glass && !(car_draw && car_glass(i.env))) {
        var em = rt_emissive_read(i.clip.xy, i.rel.xyz, dp_x, dp_y, face_n).u;
        if (!lit && dot(i.snormal.xyz, i.snormal.xyz) > 0.25) {
            let self_lit = (1.0 - clamp(i.split_sun.a, 0.0, 1.0)) * step(0.5, min(i.color.r, min(i.color.g, i.color.b)));
            let glowing = smoothstep(0.5 * EM_SELF_GLOW, EM_SELF_GLOW, max(glow.r, max(glow.g, glow.b)));
            em = em * (1.0 - max(max(select(0.0, 1.0, i.snormal.w > 0.1), self_lit), glowing));
        }
        emis_px = pow(em, vec3<f32>(1.0 / GAMMA));
        if (wl) {
            wlin += em;
        } else {
            dl += emis_px;
            if (i.env < 1.5 || sign) {
                c = cap(c + emis_px * i.albedo);
            }
        }
    }
    if (wl && (i.env < 1.5 || sign || glass) && any(wlin > vec3<f32>(0.0))) {
        c = cap(world_lit(c, world_tint(i.color.rgb), wlin));
    }
    // REMASTER rain lightning (#201 phase 7): the flash lights the baked world from above (cars and props have it in their
    // ambient, `sky_ambient`)
    // (a world fragment with shares has it in its ambient share: `split_storm_k`)
    if (!lit && !storm && g.gain.w > 0.0 && (i.env < 1.5 || sign || glass)) {
        // REMASTER shelter (#641): as much as the face sees of the sky, so a tunnel does not flash
        c = cap(c + STORM_TINT * (STORM_WORLD * g.gain.w * (0.5 + 0.5 * n0.y) * local_sky(i.wpos + n0 * 0.5, n0)) * i.albedo);
    }
    // the paint models below add the point lights to their dynamic light
    dl += ml;
    // CHEAT tribute to tron (#320): the Neon grid from the lit, untextured colour
    if (flag(TRON_FLAG)) {
        px_shade = 1.0;
        return vec4<f32>(out_rgb(neon_shade(i, c, bary_w, n, vd)), select(1.0, key, ALPHA_TO_COVERAGE && textured));
    }
    if (debug_on(i)) {
        px_shade = 1.0;
        var dbg = debug_view(i, t.rgb, c);
        if (u32(g.spot_n.y + 0.5) == 6u) {
            dbg = lamp_shadow_debug(i);
        }
        if (u32(g.spot_n.y + 0.5) == 14u) {
            dbg = cascade_debug(i);
        }
        if (u32(g.spot_n.y + 0.5) == 15u) {
            dbg = gate_debug(i, t.rgb);
        }
        // (#691, case 16) the lift a world pixel takes, per channel; blue where the unshade step opened the cover gate;
        // grey without the cascades or on lit objects
        if (u32(g.spot_n.y + 0.5) == 16u) {
            dbg = select(un_wv + vec3<f32>(0.0, 0.0, 0.5 * (gate.x - gate.y)), vec3<f32>(0.25), lit || !cascade_on());
        }
        // (#691 round 3, case 17) the world after the unshade step: its corner colour times the texel, without the gains and
        // the sun's shade; what is dark here is 1998 shade still in the bake. Lit objects grey
        if (u32(g.spot_n.y + 0.5) == 17u) {
            dbg = select(i.color.rgb * select(vec3<f32>(1.0), t.rgb, textured), vec3<f32>(0.25), lit);
        }
        // #663 the night glow maps over what glows as a whole
        if (u32(g.spot_n.y + 0.5) == 13u) {
            dbg = max(dbg, glow);
        }
        // REMASTER ray tracing (#625, cases 18 rt-match, 19 rt-dist, 20 rt-inst): the traced scene along the eye's ray
        // through this pixel (rt.wgsl `rt_debug`; rt_stub.wgsl's flat colour in a pipeline that does not trace)
        if (u32(g.spot_n.y + 0.5) >= 18u && u32(g.spot_n.y + 0.5) <= 20u) {
            dbg = rt_debug(i, u32(g.spot_n.y + 0.5) - 18u);
        }
        // REMASTER sun mask (#761, case 21 sun-mask): does this fragment find its texel in the prepass's image (rt.wgsl
        // `rt_sun_mask_debug`)
        if (u32(g.spot_n.y + 0.5) == 21u) {
            dbg = rt_sun_mask_debug(i.clip.xy, i.rel.xyz, dp_x, dp_y, face_n);
        }
        // (#761 phases 2-3, cases 22 sun-vis, 23 sun-vis-raw, 24 sun-blur): the sun mask's visibility at this fragment's
        // texel, filtered or as traced, or the filter's radius (render.rs sets the filter's mode; rt.wgsl `rt_sun_vis_debug`)
        if (u32(g.spot_n.y + 0.5) >= 22u && u32(g.spot_n.y + 0.5) <= 24u) {
            dbg = rt_sun_vis_debug(i.clip.xy, i.rel.xyz, dp_x, dp_y, face_n);
        }
        // REMASTER glass glare (#798 phase 2, case 27 rt-glare): the glare's light alone over the dimmed lighting; (#801)
        // magenta where no texel of the glare pass matched the fragment
        if (u32(g.spot_n.y + 0.5) == 27u) {
            dbg = select(min(0.2 * c + glare_px, vec3<f32>(1.0)), vec3<f32>(1.0, 0.0, 1.0), glare_miss);
        }
        // REMASTER RT emissive lights (#842 phase 2, case 28 rt-emissive): their light alone over the dimmed lighting
        if (u32(g.spot_n.y + 0.5) == 28u) {
            dbg = min(0.2 * c + emis_px, vec3<f32>(1.0));
        }
        return vec4<f32>(out_rgb(dbg), select(1.0, key, ALPHA_TO_COVERAGE && textured));
    }
    // REMASTER rain (#201 phase 5, #770 phase 2): wet paint and mud on a car's body and rims; lamps (4), carbon (6) and tyres
    // (7) stay as they are. The water's shape first (`car_wet_pre`): the finishes and polished metal mirror along its normal
    let car_wet_on = lit && g.car_fx.z > 0.5 && g.car_fx.x + g.car_fx.y > 0.0 && i.env < 5.5 && (i.env < 3.5 || i.env > 4.5);
    var wet = car_wet_none(n);
    if (car_wet_on) {
        wet = car_wet_pre(n, i.wpos, dp_x, dp_y, car_glass(i.env));
    }
    // (the baked light before the texel, for the glass's frames and panes)
    let c_lit = c;
    if (textured) {
        c = c * t.rgb;
    }
    let ndv = clamp(dot(n, vd), 0.0, 1.0);
    // REMASTER reflective signs (09-remaster 9.14): retro-reflection of the headlights plus a
    // faint sheen of the surroundings, added after the surface limit so it reaches the bloom
    var retro = vec3<f32>(0.0);
    // the pack's sun highlight below: the plain world (env 0), the frames of frameless glass (#694)
    var spec_k = select(0.0, 1.0, i.env < 0.5);
    if (glass) {
        // REMASTER glass curtain walls (#626, procgen/glass.rs) [design choice]: each cell of the style's grid takes one
        // pane of the atlas (a hash per cell) for its tint; the frame band, `Frame` times the atlas's, is drawn (#747:
        // straight, flat, one pixel of edge). Frames: the atlas's mean frame colour under the baked light. Panes: the
        // original's colour at the pane's centre, darkened and tinted, with the atlas's pane-to-pane variation, under
        // a Schlick reflection (F0 = `Reflect`) of this frame's env cube (Enhanced car shading), else the dome, else
        // the sky colours, on a normal tilted per pane by `Bow`; a sharp sun glint added after the surface limit
        var gp = glass_pane(i.wpos, i.env, i.layer, uv, duv_x, duv_y, dp_x, dp_y, face_n, clamps, vd);
        // REMASTER ray tracing (#625 phase 3): the pane mirrors the traced scene along its bowed normal; where the ray
        // misses, `glass_env` (the cube within the style's reach, the sky past it). The screen-space pass is not drawn
        // then (render.rs `rt_reflects`); the see-through panes trace here too, in their pass (#739, `rt_see_pipes`)
        let gi = u32(clamp(round((i.env - 11.0) * 64.0), 0.0, 15.0));
        if (flag(RT_REFL_FLAG)) {
            gp.sky = rt_env(i.wpos, face_n, reflect(-vd, gp.gn), rt_cone, gp.sky);
        } else {
            // REMASTER glass glints (#798 phase 1) [design choice]: without RT reflections the car lights and street
            // lamps still show in the pane, as the traced reflection shows them (`rt_lamps`, the same balls, gain and
            // facing), within the style's `Reach`. APPROX: no occlusion (a lamp behind a wall glints too: that needs a ray)
            gp.sky += rt_lamps(i.wpos, reflect(-vd, gp.gn), min(g.glass[3u * gi + 2u].x, RT_REFL_FAR)) * GLASS_GLINT_GAIN;
        }
        let gn = gp.gn;
        let pane_w = gp.pane_w;
        // REMASTER (#798 phase 2c) [design choice]: the sharp glint is the sun disc's image, so the clouds dim it by the disc's
        // own visibility (`cloud_disc`) in place of the soft share they take from diffuse light (`cloud_k`)
        var glint_vis = vis;
        if (cloud_on()) {
            glint_vis = vis / max(cloud_k, 1e-3) * mix(1.0, cloud_disc(i.wpos), GLARE_CLOUD);
        }
        // REMASTER frameless glass (#694): the frames are the textured world as drawn without glass (exactly so where
        // pane_w is 0, the pack's highlight too); the panes the darkened, tinted texel under the reflection
        if (g.glass[3u * gi + 2u].y > 0.5) {
            spec_k = 1.0 - pane_w;
            if (pane_w > 0.0) {
                // REMASTER see-through (#694 phase 2, `fs_glass_see`): the pane's body gives way to the scene behind it by
                // `GlassSee`, under the same reflection; nothing at the hole's rim (pane_w 0.5), so the pane meets the
                // opaque band around it without a step
                var see_w = 0.0;
                if (glass_see_pass) {
                    see_w = g.glass[3u * gi + 2u].z * clamp(pane_w * 2.0 - 1.0, 0.0, 1.0);
                    px_see = gp.tint * (see_w * (1.0 - gp.fr) * pane_w);
                    px_pane = gp;
                }
                c = glass_colour(c, c_lit, gp, true, see_w);
                let hv = normalize(g.sun_dir.xyz + vd);
                let glint = select(0.0, pow(max(dot(gn, hv), 0.0), GLASS_SHINE) * g.sun.w * GLASS_SPEC * glint_vis * pane_w, dot(gn, g.sun_dir.xyz) > 0.0);
                retro = glint * g.sun.rgb;
            }
        } else {
        c = glass_colour(c, c_lit, gp, false, 0.0);
        let hv = normalize(g.sun_dir.xyz + vd);
        let glint = select(0.0, pow(max(dot(gn, hv), 0.0), GLASS_SHINE) * g.sun.w * GLASS_SPEC * glint_vis * pane_w, dot(gn, g.sun_dir.xyz) > 0.0);
        retro = glint * g.sun.rgb;
        }
    } else if (sign) {
        if (flag(256u)) {
            let r = reflect(-vd, n);
            var sheen = mix(g.sky_bottom.rgb, g.sky_top.rgb, clamp(r.y * 2.0, 0.0, 1.0));
            if (g.env.x > 1.5) {
                sheen = env_gamma(textureSampleLevel(env_cube, samp, r, 0.0).rgb);
            }
            // REMASTER ray tracing (#625 phase 3): the traced scene and the lamps in the sheen
            if (flag(RT_REFL_FLAG)) {
                sheen = rt_env(i.wpos, face_n, r, rt_cone, sheen);
            }
            let fr = RETRO_F0 + (1.0 - RETRO_F0) * pow(1.0 - ndv, 5.0);
            retro = sheen * fr * RETRO_SHEEN + retro_light(i.wpos, n, vd, rx) * t.rgb;
        }
    } else if (i.env > 8.5) {
        // env-mapped scene object (scene.rs `PROP_ENV`): the Classic picture's role (the surface is
        // the face colour times a reflection) is filled by the real surroundings, this frame's
        // env cube; the picture stays as a floor so a dark night does not blank them
        var refl = e.rgb;
        if (g.env.x > 1.5) {
            var around = env_gamma(cube_soft(reflect(-vd, n), PROP_ENV_SPREAD));
            // REMASTER ray tracing (#625 phase 3): the traced scene in the cube's place (one sharp ray)
            if (flag(RT_REFL_FLAG)) {
                around = rt_env(i.wpos, face_n, reflect(-vd, n), rt_cone, around);
            }
            refl = PROP_ENV_BASE * e.rgb + PROP_ENV_GAIN * around;
            // the sun's glint and the point lights on the face
            let nl = dot(n, g.sun_dir.xyz);
            let hv = normalize(g.sun_dir.xyz + vd);
            let spec = select(0.0, pow(max(dot(n, hv), 0.0), PROP_ENV_SHINE) * g.sun.w * PROP_ENV_SPEC * vis, nl > 0.0);
            c = cap(c * refl + spec * g.sun.rgb + dl * i.albedo);
        } else {
            c = cap(c * refl);
        }
    } else if (i.env > 6.5) {
        // tyre rubber (procgen.rs `TYRE_ENV`): the tread lit per pixel through its normal map,
        // matte with a faint highlight from the roughness map
        let nr = textureSampleGrad(tex, samp_hq, i.uv, max(i32(i.layer + 1.5), 0), duv_x, duv_y);
        let nm = map_normal(nr, n, dp_x, dp_y, duv_x, duv_y);
        let nl = max(dot(nm, g.sun_dir.xyz), 0.0) * vis;
        let base = i.albedo * t.rgb * cap(max(amb + nl * g.sun.rgb + dl, vec3<f32>(0.0)));
        let rough = max(nr.a, 0.05);
        let shine = 2.0 / (rough * rough) - 2.0;
        let hv = normalize(g.sun_dir.xyz + vd);
        let spec = select(0.0, pow(max(dot(nm, hv), 0.0), shine) * (shine + 8.0) / 64.0 * g.sun.w * TYRE_SPEC * vis, nl > 0.0);
        c = cap(base + spec * g.sun.rgb);
    } else if (i.env > 5.5) {
        // carbon fibre: the weave lit per pixel through its normal map (OpenGL convention: green
        // up, our v runs down), its own highlight from the roughness map, a thin lacquer on top
        let nr = textureSampleGrad(tex, samp_hq, i.uv, max(i32(i.layer + 1.5), 0), duv_x, duv_y);
        let nm = map_normal(nr, n, dp_x, dp_y, duv_x, duv_y);
        let nl = max(dot(nm, g.sun_dir.xyz), 0.0) * vis;
        let base = i.albedo * t.rgb * cap(max(amb + nl * g.sun.rgb + dl, vec3<f32>(0.0)));
        let rough = max(nr.a, 0.05);
        let shine = 2.0 / (rough * rough) - 2.0;
        let hv = normalize(g.sun_dir.xyz + vd);
        let fibre = select(0.0, pow(max(dot(nm, hv), 0.0), shine) * (shine + 8.0) / 64.0 * g.sun.w * CARBON_SPEC * vis, nl > 0.0);
        var env = g.ambient.rgb + 0.5 * g.sun.rgb;
        if (g.env.x > 1.5) {
            env = env_gamma(textureSampleLevel(env_cube, samp, reflect(-vd, n), 0.0).rgb);
        } else if (g.env.x > 0.5) {
            env = e.rgb;
        }
        // REMASTER ray tracing (#625 phase 3): the lacquer mirrors the traced scene
        if (flag(RT_REFL_FLAG)) {
            env = rt_env(i.wpos, face_n, reflect(-vd, n), rt_cone, env);
        }
        let fr = CARBON_F0 + (1.0 - CARBON_F0) * pow(1.0 - ndv, 5.0);
        let coat = select(0.0, pow(max(dot(n, hv), 0.0), CARBON_COAT_SHINE) * g.sun.w * CARBON_COAT_SPEC * vis, dot(n, g.sun_dir.xyz) > 0.0);
        c = cap(mix(base + fibre * g.sun.rgb * t.rgb * 2.0, env, fr) + coat * g.sun.rgb);
    } else if (i.env > 4.5) {
        // REMASTER car paint finishes (#136, #351, 09-remaster 9.41): gloss (4.75, Enhanced paint), metallic (5) and
        // pearl (5.25) by paint.wgsl's angle model. The surroundings along the mirrored eye ray: this frame's env
        // cube (the metallic flakes mirror a softened copy), else the env layer's sphere map, else a dim grey from
        // the track's light. The finish's reflection is the clear coat; the sun glint and flakes come from the model.
        let metallic = i.env > 4.9 && i.env < 5.15;
        var finish = fin_metallic();
        if (i.env < 4.9) {
            finish = fin_gloss();
        } else if (i.env > 5.15) {
            finish = fin_pearl();
        }
        // (#770 phase 2: along the water's normal, `wet.n`; `n` on a dry car)
        let r = car_wet_reflect(wet, n, vd);
        var env = (g.ambient.rgb + 0.5 * g.sun.rgb) * PAINT_PLAIN_ENV;
        var env_soft = env;
        if (g.env.x > 1.5) {
            env = env_gamma(textureSampleLevel(env_cube, samp, r, 0.0).rgb);
            env_soft = select(env, env_gamma(cube_soft(r, METALLIC_SPREAD)), metallic);
        } else if (g.env.x > 0.5) {
            env = e.rgb;
            env_soft = env;
        }
        // REMASTER ray tracing (#625 phase 2): the traced scene where the mirrored ray hits it (`rt_env`); the
        // flakes' softened picture stays the cube's. (#770 phase 2: not under a water bead, whose dome scatters the
        // rays: the cube there)
        if (flag(RT_REFL_FLAG) && wet.mask <= 0.5) {
            env = rt_env(i.wpos, face_n, r, rt_cone, env);
        }
        let nl = max(dot(n, g.sun_dir.xyz), 0.0) * vis;
        let light = cap(max(amb + nl * g.sun.rgb + dl, vec3<f32>(0.0)));
        let sunlit = nl > 0.0;
        let sun = select(vec3<f32>(0.0), g.sun.rgb * g.sun.w * vis, sunlit);
        let zone = c * g.gain.rgb;
        // the flake glints (metallic and pearl): a tilted normal per cell of the body in car space
        var flakes = vec3<f32>(0.0);
        if (i.env > 4.9 && sunlit) {
            let pearl = i.env > 5.15;
            let h = normalize(g.sun_dir.xyz + vd);
            let fl = paint_flake(car_space(i.wpos), n, h, dp_x, dp_y, select(METALLIC_FLAKE_CELL, PEARL_FLAKE_CELL, pearl), select(METALLIC_FLAKE_TILT, PEARL_FLAKE_TILT, pearl), select(METALLIC_FLAKE_SHINE, PEARL_FLAKE_SHINE, pearl));
            flakes = fl * select(METALLIC_FLAKE_GAIN, PEARL_FLAKE_GAIN, pearl) * sun * mix(vec3<f32>(1.0), fin_hue(zone), PAINT_FLAKE_SUN_TINT);
        }
        c = cap(fin_shade(finish, FinishIn(zone, wet.n, vd, g.sun_dir.xyz, light, sun, env, env_soft, flakes, vis)));
    } else if (i.env > 3.5) {
        // self-lit lamp parts keep their colour
    } else if (i.env > 2.5) {
        // polished metal: the surroundings mirrored with a metal's Fresnel (this frame's cube,
        // else the sphere-mapped env layer, else a grey from the track's light), a sharp sun
        // highlight and a little diffuse
        // (#770 phase 2: along the water's normal, `wet.n`; `n` on a dry car; the cube under a bead, as the paint)
        var env = g.ambient.rgb + 0.5 * g.sun.rgb;
        if (g.env.x > 1.5) {
            env = env_gamma(cube_soft(car_wet_reflect(wet, n, vd), METAL_SPREAD));
        } else if (g.env.x > 0.5) {
            env = e.rgb;
        }
        // REMASTER ray tracing (#625 phase 3): the traced scene in the cube's place (one sharp ray)
        if (flag(RT_REFL_FLAG) && wet.mask <= 0.5) {
            env = rt_env(i.wpos, face_n, car_wet_reflect(wet, n, vd), rt_cone, env);
        }
        env = mix(env, vec3<f32>(dot(env, vec3<f32>(0.3, 0.59, 0.11))), METAL_GREY);
        let hue = i.albedo / max(max(i.albedo.r, max(i.albedo.g, i.albedo.b)), 1e-3);
        let f0 = METAL_F0 * hue;
        let fr = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - clamp(dot(wet.n, vd), 0.0, 1.0), 5.0);
        let nl = max(dot(n, g.sun_dir.xyz), 0.0) * vis;
        let diffuse = METAL_BASE * hue * cap(max(amb + nl * g.sun.rgb + dl, vec3<f32>(0.0))) * METAL_DIFFUSE;
        let h = normalize(g.sun_dir.xyz + vd);
        let spec = select(0.0, pow(max(dot(n, h), 0.0), METAL_SHINE) * g.sun.w * METAL_SPEC * vis, nl > 0.0);
        c = cap(diffuse + env * fr * mix(0.6, 1.0, vis) + spec * g.sun.rgb * f0);
    } else if (i.env > 0.5) {
        // the Classic blend (0x43fcc9), under a lacquer that mirrors the env layer untinted
        let fr = select(0.0, GLOSS_F0 + (1.0 - GLOSS_F0) * pow(1.0 - ndv, 5.0), flag(4u));
        c = cap(mix(c * (0.4 + 1.1 * e.rgb), e.rgb, fr));
    }
    // REMASTER rain (#201 phase 5, #770 phase 2): the mud, the film and the beads over the shaded colour (`car_weather`);
    // the finishes (4.5..5.5) and polished metal (3) mirrored along the water's normal already
    if (car_wet_on) {
        let wnl = max(dot(n, g.sun_dir.xyz), 0.0) * vis;
        let bent = i.env > 4.5 || (i.env > 2.5 && i.env < 3.5);
        c = cap(car_weather(c, wet, bent, n, vd, i.wpos, cap(max(amb + wnl * g.sun.rgb + dl, vec3<f32>(0.0))), e.rgb, vis));
    }
    // REMASTER car window glints (#800 phase 1) [design choice]: the sun's sharp glint and the car lights' and street lamps'
    // glints on a car's glass (Reflection and Enhanced shading), added after the surface limit like the building glass's
    // (`retro`: reaches the bloom). The sun disc's own visibility replaces the clouds' soft share (#798 phase 2c). The lamps
    // are `rt_lamps` (no ray) under a Schlick reflection, unless the traced reflection of Enhanced already shows them
    // (`rt_env`). APPROX: no occlusion for the lamps; a car's own lights face away from its windows' mirror rays
    if (lit && car_glass(i.env)) {
        var gvis = vis;
        if (cloud_on()) {
            gvis = vis / max(cloud_k, 1e-3) * mix(1.0, cloud_disc(i.wpos), GLARE_CLOUD);
        }
        let gr = car_wet_reflect(wet, n, vd);
        let gh = normalize(g.sun_dir.xyz + vd);
        if (dot(wet.n, g.sun_dir.xyz) > 0.0) {
            retro += g.sun.rgb * (pow(max(dot(wet.n, gh), 0.0), CAR_GLASS_SHINE) * g.sun.w * CAR_GLASS_SPEC * gvis);
        }
        if (!(i.env > 4.5 && flag(RT_REFL_FLAG) && wet.mask <= 0.5)) {
            let gf = CAR_GLASS_F0 + (1.0 - CAR_GLASS_F0) * pow(1.0 - ndv, 5.0);
            retro += rt_lamps(i.wpos, gr, min(CAR_GLASS_REACH, RT_REFL_FAR)) * (gf * CAR_GLASS_GLINT_GAIN);
        }
    }
    // REMASTER texture pack: the sun's highlight on the smoother patches of a roughness map (plain
    // asphalt, r about 1, gets none)
    if (packed_n && spec_k > 0.0 && pr.a < 0.95 && dot(nn, g.sun_dir.xyz) > 0.0) {
        let rough = max(pr.a, 0.05);
        let shine = 2.0 / (rough * rough) - 2.0;
        let hv = normalize(g.sun_dir.xyz + vd);
        let fade = 1.0 - smoothstep(0.6, 0.95, rough);
        let sp = pow(max(dot(nn, hv), 0.0), shine) * (shine + 8.0) / 64.0 * g.sun.w * PACK_SPEC * vis * fade * spec_k;
        c = cap(c + sp * g.sun.rgb);
    }
    var a = select(i.color.a, select(1.0, key, textured), ALPHA_TO_COVERAGE);
    if (linear() && !ALPHA_TO_COVERAGE && !WHEEL_DISC) {
        // blended (shadows, skid marks): 1 - (1 - a)^2.2 darkens in linear light as much as
        // a darkens a black blend in gamma space
        a = 1.0 - pow(1.0 - a, GAMMA);
    }
    // REMASTER #663 night versions (#852: and a night track's own night, `Globals::glow`): a pack texture's night glow map, the window's own light (after the
    // shading, so no shadow or reflection dims it; under the fog)
    if (g.glow.x > 0.0) {
        c = c + glow * (g.glow.x * NIGHT_EMIT * pack_emit_gain(i.layer));
    }
    let fog = select(i.rel.w, fog_at(i.wpos), flag(2u));
    // the fog is mixed in gamma space, like the original, so the tracks keep their haze
    return vec4<f32>(out_rgb(fog_mix(surface_limit(c) + retro, i.wpos, fog)), a);
}

// REMASTER HDR: a lit surface rolls off above 1 towards SURFACE_MAX (gamma space) instead of
// growing without bound. A sun glint over a car roof reached several times the bloom
// threshold and bloomed into a blob driving towards the sun (Atlantika); lights (halos,
// flares) are drawn by their own shaders and keep their range [design choice].
const SURFACE_MAX: f32 = 1.2;
fn surface_limit(c: vec3<f32>) -> vec3<f32> {
    if (!linear()) {
        return c;
    }
    let k = SURFACE_MAX - 1.0;
    let over = max(c - vec3<f32>(1.0), vec3<f32>(0.0));
    return min(c, vec3<f32>(1.0)) + over / (vec3<f32>(1.0) + over / k);
}

// REMASTER detailed skid marks (`Pass::Skid`, drive.rs `Session::skid_marks(true)`) [design choice].
// A vertex carries the tread texture's uv (u across in tiles, v the metres along the strip in tiles),
// the strength 0..1 in colour.a (fades in and out at the ends, darker for a harder slide), the surface
// kind in env (1 asphalt, 2 concrete, 3 grass, 4 gravel; colour.rgb is its mark colour) and the
// distance across the strip (-1..1) in normal.x. Hard surfaces take rubber: a soft smear with the
// tread's lengthwise grooves as lighter streaks (the texture averaged along one pitch); soft ground
// takes the tread imprint itself.
const SKID_ALPHA: f32 = 0.75;
const SKID_EDGE: f32 = 0.4;
// rubber smears further: a wider soft edge, fainter grooves, the tread blurred across as well
const SKID_EDGE_RUBBER: f32 = 0.8;
const SKID_SMEAR_LOD: f32 = 2.0;
const SKID_TAPS: i32 = 6;
const SKID_GROOVE: f32 = 0.3;
const SKID_NOISE: f32 = 0.35;
// the tread texture's green (assets/textures/tyre/tread.png, the groove shading of tools/tyre-bake/pack.py,
// #529): the lands at 0.75, the groove bottoms at 0.34 (the smear at SKID_SMEAR_LOD: 0.34 in the
// circumferential grooves .. 0.74 on the lands)
const TREAD_LAND: f32 = 0.74;
const TREAD_DEPTH: f32 = 0.4;

// REMASTER: the skid pass's own varyings, centroid-sampled. With MSAA a plain varying is evaluated
// at the pixel centre even when only an edge sample is covered; a distant segment is a fraction of
// a pixel long, so the centre lies far outside it and the strength `color.a` extrapolates to
// values like -10 or 11, which blend as a huge boost or NaN (`pow` of a negative) and bloom as a
// white dot (#180). Centroid keeps the point inside the triangle.
struct SkidOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(perspective, centroid) uv: vec2<f32>,
    @location(1) @interpolate(perspective, centroid) color: vec4<f32>,
    @location(2) layer: f32,
    @location(3) @interpolate(perspective, centroid) fog: f32,
    @location(4) env: f32,
    @location(5) @interpolate(perspective, centroid) wpos: vec3<f32>,
    @location(6) @interpolate(perspective, centroid) across: f32,
};

@vertex
fn vs_skid(v: VsIn) -> SkidOut {
    var o: SkidOut;
    let world = g.model * vec4<f32>(v.pos, 1.0);
    o.clip = g.view_proj * world;
    o.uv = v.uv;
    o.color = v.color;
    o.layer = v.layer;
    o.fog = fog_at(world.xyz);
    o.env = v.env;
    o.wpos = world.xyz;
    o.across = v.normal.x;
    return o;
}

// PCG hash of a lattice point (a sine hash degrades far from the origin)
fn skid_hash(c: vec2<i32>) -> f32 {
    var h = u32(c.x) * 747796405u + u32(c.y) * 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h) / 4294967295.0;
}

fn skid_noise(p: vec2<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * (3.0 - 2.0 * f);
    let ci = vec2<i32>(c);
    let a = skid_hash(ci);
    let b = skid_hash(ci + vec2<i32>(1, 0));
    let d = skid_hash(ci + vec2<i32>(0, 1));
    let e = skid_hash(ci + vec2<i32>(1, 1));
    return mix(mix(a, b, u.x), mix(d, e, u.x), u.y);
}

@fragment
fn fs_skid(i: SkidOut) -> @location(0) vec4<f32> {
    let layer = max(i32(i.layer + 0.5), 0);
    // the imprint: the tread as is (uniform control flow for the derivatives)
    let print = textureSample(tex, samp_hq, i.uv, layer);
    let rubber = i.env < 2.5;
    // the smear: the tread averaged along one pitch leaves only its lengthwise grooves
    var avg = 0.0;
    for (var k = 0; k < SKID_TAPS; k++) {
        let uv = vec2<f32>(i.uv.x, i.uv.y + f32(k) / f32(SKID_TAPS));
        avg += textureSampleLevel(tex, samp_hq, uv, layer, SKID_SMEAR_LOD).g;
    }
    avg /= f32(SKID_TAPS);
    let groove = clamp((TREAD_LAND - avg) / TREAD_DEPTH, 0.0, 1.0);
    let contact = smoothstep(TREAD_LAND - 0.6 * TREAD_DEPTH, TREAD_LAND - 0.2 * TREAD_DEPTH, print.g);
    let pattern = select(contact, 1.0 - SKID_GROOVE * groove, rubber);
    let soft = select(SKID_EDGE, SKID_EDGE_RUBBER, rubber);
    let edge = 1.0 - smoothstep(1.0 - soft, 1.0, abs(i.across));
    // low-frequency unevenness over the ground
    let uneven = mix(1.0 - SKID_NOISE, 1.0, skid_noise(i.wpos.xz * 1.3));
    var a = saturate(i.color.a) * edge * pattern * uneven * SKID_ALPHA;
    // earth colours take the ground's light [APPROX: ambient plus the sun on level ground]
    var light = clamp(g.ambient.rgb + g.sun.rgb * max(g.sun_dir.y, 0.0), vec3<f32>(0.0), vec3<f32>(1.0));
    if (cascade_on()) {
        // REMASTER world sun shadows (#444 phase 6 stage B): the world's shade and the clouds as on the road under the mark
        // (level ground, no facing term; no light lost under cover, `cascade_open`)
        let up = vec3<f32>(0.0, 1.0, 0.0);
        var sun_k = mix(1.0, cascade_vis(i.wpos, up, 1.0, false).x, cascade_open(i.wpos, up));
        if (cloud_on()) {
            sun_k = sun_k * cloud_cascade(i.wpos);
        }
        light = clamp(g.ambient.rgb + g.sun.rgb * (max(g.sun_dir.y, 0.0) * sun_k), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (cloud_on()) {
        light = clamp(g.ambient.rgb + g.sun.rgb * (max(g.sun_dir.y, 0.0) * cloud_world(i.wpos)), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let c = select(min(i.color.rgb * light * g.gain.rgb, vec3<f32>(1.0)), i.color.rgb, rubber);
    if (linear()) {
        // as fs_remaster's blended draws: 1 - (1 - a)^2.2 darkens in linear light as much as a
        // darkens a black blend in gamma space
        a = 1.0 - pow(1.0 - saturate(a), GAMMA);
    }
    let fog = select(i.fog, fog_at(i.wpos), flag(2u));
    return vec4<f32>(out_rgb(fog_mix(c, i.wpos, fog)), a);
}

// CLASSIC skid marks (0x442911: untextured, no fog; the blend multiplies the frame by this colour,
// as a light-space multiplier in the linear Remaster target).
@fragment
fn fs_skid_flat(i: SkidOut) -> @location(0) vec4<f32> {
    return vec4<f32>(out_rgb(i.color.rgb), 1.0);
}

// CHEAT tribute to tron, REMASTER Neon grid (#320 phase 3, design choice): a car's light wall (drive.rs
// `Session::light_walls`; uv.x = age 0 at the car .. 1, uv.y = height 0 on the ground .. 1 at the top, rgb = the
// car's colour). A bright band along the top over a faint body, fading with age and into the black fog. Added to the
// frame (ONE / ONE); the strengths are linear light, the top band over the bloom threshold.
const WALL_EDGE: f32 = 2.5;
const WALL_EDGE_BAND: f32 = 0.14;
const WALL_BODY: f32 = 0.12;
@fragment
fn fs_light_wall(i: SkidOut) -> @location(0) vec4<f32> {
    let h = clamp(i.uv.y, 0.0, 1.0);
    let edge = smoothstep(1.0 - WALL_EDGE_BAND, 1.0 - 0.25 * WALL_EDGE_BAND, h);
    let body = WALL_BODY * mix(0.3, 1.0, h);
    let life = 1.0 - clamp(i.uv.x, 0.0, 1.0);
    let k = (WALL_EDGE * edge + body) * life * life * (1.0 - i.fog);
    let c = lin(i.color.rgb) * k;
    // a gamma target takes it back to gamma space (and clips at 1)
    return vec4<f32>(select(pow(min(c, vec3<f32>(1.0)), vec3<f32>(1.0 / GAMMA)), c, linear()), 0.0);
}

// Halos: texture * colour, added to the frame; no fog (the halo fades itself).
@fragment
fn fs_halo(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, samp, i.uv, max(i32(i.layer + 0.5), 0));
    let c = t.rgb * i.color.rgb;
    // REMASTER HDR: a halo is light, not a surface colour: added as linear light as it is
    // (decoding would crush its soft edge), its core lifted over 1 for the bloom; lens flares
    // (colour alpha 0) are lens ghosts and get no gain [design choice]
    return vec4<f32>(select(c, c * mix(1.0, HALO_HDR_GAIN, i.color.a), linear()), 1.0);
}

fn hash1(x: f32) -> f32 {
    return fract(sin(x * 12.9898) * 43758.5453);
}

// One set of n rays around the centre of q (quad space, r = 1 at the edge): each ray is a
// thin line of linear half-width w, tapering and fading out at a length (and with a
// strength) varied per ray.
fn rays(q: vec2<f32>, n: f32, w: f32, seed: f32, len_var: f32, amp_var: f32) -> f32 {
    let r = length(q);
    let s = (atan2(q.y, q.x) - BURST_ANGLE) * n / 6.2831853;
    let k = floor(s + 0.5);
    let idx = k - n * floor(k / n);
    let h = hash1(idx + seed);
    let len = 1.0 - len_var * h;
    let d = r * abs(s - k) * 6.2831853 / n;
    let u = clamp(r / len, 0.0, 1.0);
    let taper = w * (1.0 - 0.7 * u);
    let fall = (1.0 - u) * (1.0 - u) / (1.0 + 6.0 * r);
    let amp = mix(1.0, hash1(idx + seed + 0.5), amp_var);
    return exp(-(d * d) / (taper * taper)) * fall * amp;
}

fn lens_burst(q: vec2<f32>) -> vec3<f32> {
    let r = length(q);
    let spikes = rays(q, BURST_RAYS, BURST_WIDTH, 1.0, 0.45, 0.3) * BURST_GAIN;
    let streaks = rays(q, STREAKS, STREAK_WIDTH, 7.0, 0.6, 1.0) * STREAK_GAIN;
    let edge = 1.0 - smoothstep(0.85, 1.0, r);
    let rr = (r - RING_R - vec3<f32>(RING_CHROMA, 0.0, -RING_CHROMA)) / RING_W;
    let ring = exp(-rr * rr) * RING_GAIN;
    return (vec3<f32>(spikes + streaks) + ring) * edge;
}

// REMASTER computed lens flare elements (render.rs FLARES_PROC) [design choice], quad space
// q (r = 1 at the edge), peak about 1: 0 soft disc, 1 hexagonal aperture ghost (a filled
// hexagon, brighter at its rim), 2 ring, 3 veil, 4 anamorphic streak (a quad much wider
// than high). Ghosts split red and blue a little at the rim like a lens does.
const FLARE_CHROMA: f32 = 0.04;
fn hex_dist(q: vec2<f32>) -> f32 {
    let a = abs(q);
    return max(a.x * 0.8660254 + a.y * 0.5, a.y);
}
fn flare_shape(q: vec2<f32>, kind: i32) -> vec3<f32> {
    let r = length(q);
    let ch = vec3<f32>(1.0 + FLARE_CHROMA, 1.0, 1.0 - FLARE_CHROMA);
    switch kind {
        case 0: {
            return (1.0 - smoothstep(vec3<f32>(0.0), vec3<f32>(1.0), r * ch)) * (0.5 + 0.5 * r);
        }
        case 1: {
            let d = hex_dist(q);
            let body = 1.0 - smoothstep(vec3<f32>(0.85), vec3<f32>(1.0), d * ch);
            return body * (0.35 + 0.65 * smoothstep(0.4, 0.9, d));
        }
        case 2: {
            let x = (r * ch - 0.8) / 0.08;
            return exp(-x * x);
        }
        case 3: {
            return vec3<f32>(exp(-r * r * 3.0) * (1.0 - smoothstep(0.7, 1.0, r)));
        }
        default: {
            // streak: bright thin core along x, fading to both ends
            let along = 1.0 - abs(q.x);
            return vec3<f32>(exp(-q.y * q.y * 40.0) * along * along);
        }
    }
}

// REMASTER: halos with a computed shape (flag 16) instead of the 32-colour sprites; the
// texture's tint comes in the normal (render.rs halo_quads). Lens flares and additive
// particles share the pass and have no tint: they keep their textures, as in fs_halo.
// the bolt's profile across its ribbons (-1..1): the core ribbon (uv.x 0, three core widths to each side) a white
// gaussian; the glow ribbon (uv.x 1, render.rs BOLT_GLOW_REACH core widths, #810) a power law
// BOLT_GLOW * (BOLT_GLOW_R / (|q| + BOLT_GLOW_R))^BOLT_GLOW_POW (a long soft tail, faded out over the ribbon's outer part
// from BOLT_GLOW_FADE on) in a cold tint
const BOLT_CORE: f32 = 30.0;
const BOLT_GLOW: f32 = 0.7;
const BOLT_GLOW_R: f32 = 0.1;
const BOLT_GLOW_POW: f32 = 1.5;
const BOLT_GLOW_FADE: f32 = 0.6;
const BOLT_GLOW_TINT: vec3<f32> = vec3<f32>(0.35, 0.55, 1.0);

@fragment
fn fs_halo_remaster(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, samp, i.uv, max(i32(i.layer + 0.5), 0));
    let sprite = t.rgb * i.color.rgb;
    var c = select(sprite, sprite * mix(1.0, HALO_HDR_GAIN, i.color.a), linear());
    if (flag(64u) && i.color.a < -0.5) {
        // REMASTER computed lens flare element, kind = -alpha - 1 (render.rs FLARES_PROC)
        let tint = i.wnormal * i.color.rgb;
        return vec4<f32>(tint * flare_shape(i.uv * 2.0 - 1.0, i32(-i.color.a - 0.5)), 1.0);
    }
    if (i.color.a > 4.5 && i.color.a < 5.5) {
        // REMASTER lightning bolt (#201 phase 7, render.rs `bolt_quads`, alpha 5): a white-hot core across the channel in a
        // soft bluish glow (#810: power-law falloff, after the distance glow of Shadertoy WscyWB, idea only); the colour
        // carries the bolt's brightness (hot over the bloom threshold in HDR)
        let q = abs(i.uv.y * 2.0 - 1.0);
        if (i.uv.x > 0.5) {
            let glow = BOLT_GLOW * pow(BOLT_GLOW_R / (q + BOLT_GLOW_R), BOLT_GLOW_POW) * (1.0 - smoothstep(BOLT_GLOW_FADE, 1.0, q));
            return vec4<f32>(i.color.rgb * BOLT_GLOW_TINT * glow, 1.0);
        }
        return vec4<f32>(i.color.rgb * exp(-q * q * BOLT_CORE), 1.0);
    }
    if (flag(16u) && i.color.a > 1.5 && i.color.a < 3.5) {
        let q = i.uv * 2.0 - 1.0;
        let tint = i.wnormal * i.color.rgb;
        // gamma space has no bloom to lift the rays: a bit more there
        let gain = select(BURST_LDR_GAIN, 1.0, linear());
        return vec4<f32>(tint * lens_burst(q) * gain, 1.0);
    }
    if (flag(16u) && dot(i.wnormal, i.wnormal) > 0.0) {
        var q = i.uv * 2.0 - 1.0;
        if (i.color.a > 3.5) {
            // REMASTER lamp strip (render.rs halo_quads, alpha 4): the profile below across the
            // bar, flat along it, so strips end to end add up to one even line
            q = vec2<f32>(0.0, q.y);
        }
        let r2 = dot(q, q);
        let core = exp(-r2 / (HALO_SIGMA * HALO_SIGMA));
        let tail = (1.0 - smoothstep(0.0, HALO_TAIL_R, sqrt(r2))) / (1.0 + HALO_TAIL_K * r2);
        let tint = i.wnormal * i.color.rgb;
        if (flag(32u)) {
            c = tint * (core * HALO_CORE_GAIN + tail * HALO_TAIL_GAIN);
        } else {
            c = tint * (core * HALO_CORE_W + tail * HALO_TAIL_W) * select(1.0, HALO_HDR_GAIN, linear());
        }
    }
    return vec4<f32>(c, 1.0);
}

// REMASTER: the world normal of a normal map texel `nr` (OpenGL convention: green up, our v runs
// down) on the surface with normal `n`, its tangent frame from the screen derivatives.
fn map_normal(nr: vec4<f32>, n: vec3<f32>, dp_x: vec3<f32>, dp_y: vec3<f32>, duv_x: vec2<f32>, duv_y: vec2<f32>) -> vec3<f32> {
    let p2 = cross(dp_y, n);
    let p1 = cross(n, dp_x);
    let tg = p2 * duv_x.x + p1 * duv_y.x;
    let bt = p2 * duv_x.y + p1 * duv_y.y;
    let k = inverseSqrt(max(max(dot(tg, tg), dot(bt, bt)), 1e-20));
    let tn = nr.rgb * 2.0 - vec3<f32>(1.0);
    return normalize(tg * k * tn.x - bt * k * tn.y + n * max(tn.z, 0.2));
}

// REMASTER sparks (09-remaster 9.16) [design choice]: thin hot streaks, head at uv.x = 1, fading
// to the tail (vblur.wgsl `fs_spark` is the same shape, drawn after the velocity blur).
const SPARK_HDR_GAIN: f32 = 4.0;
// The quad is SPARK_WIDEN times wider than the hot core (fx.rs `SPARK_WIDEN`, keep the same), so a soft glow of
// SPARK_HALO (its brightness against the core's) fits round it: the Shadertoy spark fountain's wide falloff
// [design choice]. The core keeps the width it had before (6 * SPARK_WIDEN^2 below). The twin is in vblur.wgsl.
const SPARK_WIDEN: f32 = 3.0;
const SPARK_HALO: f32 = 0.3;

// brightness of a spark fragment: `across` -1..1 over the quad's width, `along` 0 tail .. 1 head
fn spark_shape(across: f32, along: f32) -> f32 {
    // (#823) a sub-pixel streak under MSAA is shaded at a pixel centre outside its triangle, where uv runs past 0..1:
    // pow(negative, 1.5) is NaN, which the post pass drew black and the bloom as 60000 (a white glow round black cores)
    let al = clamp(along, 0.0, 1.0);
    let ac = clamp(across, -1.0, 1.0);
    let fade = pow(al, 1.5) * smoothstep(1.0, 0.9, al);
    let core = exp(-ac * ac * 6.0 * SPARK_WIDEN * SPARK_WIDEN);
    let halo = SPARK_HALO * exp(-ac * ac * 3.0) * smoothstep(1.0, 0.6, abs(ac));
    return (core + halo) * fade;
}

// REMASTER (#757 phase 3) the Olympos VTOL's jets, drawn with the sparks [design choice: the look of the user's reference
// GIF, a pale blue-white column of even width with white shock diamonds, fading through lavender to a pink tail]. The
// quads come from render.rs `jet_quad`: normal x = kind + thrust / 2 (kind 1 plume, 2 nozzle glow), y = the flicker
// phase, z = the plume's length (m); a plume's uv.x runs nozzle 0 .. tail 1, uv.y across. The twin of this code is in
// vblur.wgsl `jet_shape` (keep both the same).
const JET_CORE: vec3<f32> = vec3<f32>(0.86, 0.94, 1.0);
const JET_MID: vec3<f32> = vec3<f32>(0.80, 0.80, 1.0);
const JET_TAIL: vec3<f32> = vec3<f32>(0.92, 0.66, 0.90);
const JET_DIAMOND_RGB: vec3<f32> = vec3<f32>(1.0, 1.0, 1.0);
// the plume's brightness at full thrust, and its core's share
const JET_BRIGHT: f32 = 0.55;
const JET_CORE_SHARE: f32 = 0.6;
// shock diamonds, arrowheads as in the reference: spacing (m), the tip's length towards the nozzle and the fade's down
// the plume (m), width (a share of the plume's half width), first one's distance from the nozzle (m), how fast they fade
// along the plume (m), brightness, the thrust share from which they show
const JET_DIAMOND_GAP: f32 = 1.3;
const JET_DIAMOND_TIP: f32 = 0.35;
const JET_DIAMOND_TAIL: f32 = 0.3;
const JET_DIAMOND_WIDTH: f32 = 0.5;
const JET_DIAMOND_START: f32 = 0.6;
const JET_DIAMOND_DECAY: f32 = 3.0;
const JET_DIAMOND: f32 = 1.4;
const JET_DIAMOND_FROM: f32 = 0.5;
// the edge's ripple (share of the width) and the tail's fade (share of the length)
const JET_RIPPLE: f32 = 0.12;
const JET_FADE: f32 = 0.55;
// the nozzle glow's brightness at idle and at full thrust
const JET_GLOW_IDLE: f32 = 0.3;
const JET_GLOW_FULL: f32 = 0.9;

// (gamma colour, intensity) of a jet fragment
fn jet_shape(uv: vec2<f32>, n: vec3<f32>) -> vec4<f32> {
    let kind = floor(n.x + 0.01);
    let thrust = clamp((n.x - kind) * 2.0, 0.0, 1.0);
    let ph = n.y * 6.2831853;
    if (kind > 1.5) {
        let q = uv * 2.0 - 1.0;
        let r2 = dot(q, q);
        let glow = exp(-r2 * 6.0) * (1.0 - smoothstep(0.7, 1.0, sqrt(r2)));
        return vec4<f32>(JET_CORE, glow * mix(JET_GLOW_IDLE, JET_GLOW_FULL, thrust));
    }
    let len = max(n.z, 1e-3);
    let d = uv.x * len;
    // a wavy edge travelling down the plume
    let wave = 1.0 + JET_RIPPLE * (sin(d * 2.3 - ph) + 0.6 * sin(d * 5.3 - ph * 1.7 + 1.1));
    let a = (uv.y * 2.0 - 1.0) / max(wave, 0.3);
    let body = mix(exp(-a * a * 1.2), exp(-a * a * 5.0), JET_CORE_SHARE) * (1.0 - smoothstep(0.8, 1.0, abs(a)));
    // shock diamonds: a point towards the nozzle widening over the tip, fading down the plume after its widest
    let cell = (d - JET_DIAMOND_START) / JET_DIAMOND_GAP;
    let o = (fract(cell + 0.5) - 0.5) * JET_DIAMOND_GAP;
    let w = JET_DIAMOND_WIDTH * clamp((o + JET_DIAMOND_TIP) / JET_DIAMOND_TIP, 0.0, 1.0);
    let rhomb = (1.0 - smoothstep(0.5, 1.0, abs(a) / max(w, 1e-3))) * select(1.0, exp(-o / JET_DIAMOND_TAIL), o > 0.0) * step(-JET_DIAMOND_TIP, o);
    let diamonds = select(0.0, rhomb, cell > -0.5) * exp(-max(d - JET_DIAMOND_START, 0.0) / JET_DIAMOND_DECAY) * smoothstep(JET_DIAMOND_FROM, 1.0, thrust) * (0.85 + 0.15 * sin(ph * 1.3));
    let along = smoothstep(0.0, 0.03, uv.x) * (1.0 - smoothstep(1.0 - JET_FADE, 1.0, uv.x));
    var c = mix(JET_CORE, JET_MID, smoothstep(0.0, 0.5, uv.x));
    c = mix(c, JET_TAIL, smoothstep(0.45, 1.0, uv.x));
    let k = body * along * JET_BRIGHT * (0.5 + 0.5 * thrust) * (0.92 + 0.08 * sin(ph * 2.1));
    let dk = diamonds * JET_DIAMOND * along;
    let total = k + dk;
    return vec4<f32>(mix(c, JET_DIAMOND_RGB, dk / max(total, 1e-4)), total);
}

@fragment
fn fs_spark(i: VsOut) -> @location(0) vec4<f32> {
    if (i.wnormal.x > 0.5) {
        let j = jet_shape(i.uv, i.wnormal);
        return vec4<f32>(out_rgb(j.rgb) * j.a * i.color.a * select(1.0, SPARK_HDR_GAIN, linear()), 1.0);
    }
    let across = i.uv.y * 2.0 - 1.0;
    let shape = spark_shape(across, i.uv.x);
    return vec4<f32>(out_rgb(i.color.rgb) * shape * i.color.a * select(1.0, SPARK_HDR_GAIN, linear()), 1.0);
}

// REMASTER smoke and dust (09-remaster 9.16) [design choice]: the smoke frames are dark
// density maps on a colour key, so the brightest channel is the opacity. The puff is lit by
// the track's sun and ambient, fogged, alpha-blended, and fades out under the ground height in
// the vertex normal's x (a soft contact with the road).
const SMOKE_DENSITY: f32 = 3.0;
const SMOKE_SOFT: f32 = 0.45;
const SMOKE_SUN: f32 = 0.6;
const SMOKE_FLOOR: f32 = 0.05;
const SMOKE_BLUR: f32 = 0.012;

// the puff's opacity before its contact fade
fn smoke_density(i: VsOut) -> f32 {
    // the frames are small and were resampled nearest to 256^2: a 5-tap blur and a round
    // window hide the texel blocks and the square edge
    let layer = max(i32(i.layer + 0.5), 0);
    var dens = 0.0;
    for (var k = 0; k < 5; k++) {
        let o = select(vec2<f32>(0.0), vec2<f32>(select(-1.0, 1.0, (k & 1) == 1), select(-1.0, 1.0, k > 2)) * SMOKE_BLUR, k > 0);
        let t = textureSample(tex, samp, i.uv + o, layer);
        dens += max(t.r, max(t.g, t.b)) * t.a * 0.2;
    }
    let q = i.uv * 2.0 - 1.0;
    return clamp(dens * SMOKE_DENSITY, 0.0, 1.0) * (1.0 - smoothstep(0.6, 1.0, length(q)));
}

// the light on the puff: the ambient and part of the sun (under the clouds' shadow)
fn smoke_light(i: VsOut) -> vec3<f32> {
    if (probe_on()) {
        // REMASTER shelter (#641): lit as where it is, a tunnel's puff takes no sun and little sky
        let sh = particle_shelter(i.wpos);
        var sun = sh.x;
        if (cloud_on()) {
            sun = sun * cloud_lit(i.wpos);
        }
        return min(g.ambient.rgb * sh.y + g.sun.rgb * (SMOKE_SUN * sun), vec3<f32>(1.2)) + vec3<f32>(SMOKE_FLOOR);
    }
    var light = min(g.ambient.rgb + g.sun.rgb * SMOKE_SUN, vec3<f32>(1.2)) + vec3<f32>(SMOKE_FLOOR);
    if (cloud_on()) {
        light = min(g.ambient.rgb + g.sun.rgb * (SMOKE_SUN * cloud_lit(i.wpos)), vec3<f32>(1.2)) + vec3<f32>(SMOKE_FLOOR);
    }
    return light;
}

// REMASTER rain (#767 phase 2) [design choice; the footage in reference_materials/rain-road/ref_far_haze_t7.4.png]: the mist of
// the wheels' spray (fx.rs `Kind::Spray`) is computed, not the smoke frames (round cotton puffs). render.rs `sprite_quads`
// sends in the vertex normal: y = 1 (the spray's mark) + the puff's number (whole part: its pattern) + its noise time
// (fraction x MIST_TIME), z = its half width in metres. The wisps are value noise scaled by the square root of that width: a
// young puff (1.0 m, #768) already has four wisps across it (a single one is a ball), an old one (3.2 m) eight (a
// blown-up texture would grow blobs); two octaves drift apart with the puff's age; the noise breaks up a soft round
// falloff. The quad is flatter than wide, so the wisps lie along the road.
// wisps across a puff of 1 m half width (the coarsest octave; x the square root of the half width)
const MIST_FREQ: f32 = 2.2;
// the wisps' shape: the noise's scale across and up the quad (wider than high: streaks along the road, not balls)
const MIST_FLAT: vec2<f32> = vec2<f32>(0.7, 1.4);
// how much the noise breaks the puff up (0 = a smooth round puff, 1 = down to nothing between the wisps)
const MIST_BREAK: f32 = 0.45;
// the share of the puff's radius that is its full core (the falloff runs from here to the rim)
const MIST_CORE: f32 = 0.05;
// the range of the noise time the vertex sends in the fraction (render.rs `MIST_TIME`)
const MIST_TIME: f32 = 4.0;
// under this opacity (1 / 255) a mist pixel is dropped (`mist_thin`)
const MIST_CUT: f32 = 0.004;
// the light of the mist: its share of the sun from every side, and more of it looking towards the sun through the mist
// (water drops scatter light forwards: Henyey-Greenstein lobe `hg_phase`, MIST_G its sharpness), and its brightness as a
// whole (a grey haze under the sky's light, not a white cloud)
const MIST_SUN_BACK: f32 = 0.5;
const MIST_SUN_FWD: f32 = 2.5;
const MIST_G: f32 = 0.6;
const MIST_BRIGHT: f32 = 0.7;

// the mist puff's round falloff, before the noise: 1 in its core, 0 at the rim (squared: no rim to see, the puff melts into its
// neighbours)
fn mist_fall(i: VsOut) -> f32 {
    let edge = 1.0 - smoothstep(MIST_CORE, 1.0, length(i.uv * 2.0 - 1.0));
    return edge * edge;
}

// whether a mist pixel is too thin to show whatever its noise: dropped before the noise and the light are computed (more than
// half of a quad: its corners and thin rim; an old, faint puff almost whole. [O] #767 phase 2: without it the noise alone cost
// 0.4 ms at 2560x1440 behind a pack of seven)
fn mist_thin(fall: f32, alpha: f32) -> bool {
    return fall * alpha * (1.0 + MIST_BREAK) < MIST_CUT;
}

// the mist puff's opacity before its contact fade, `fall` its `mist_fall`
fn mist_density(i: VsOut, fall: f32) -> f32 {
    let q = i.uv * 2.0 - 1.0;
    let phase = max(i.wnormal.y - 1.0, 0.0);
    let id = i32(floor(phase));
    let t = fract(phase) * MIST_TIME;
    let p = q * MIST_FLAT * (sqrt(max(i.wnormal.z, 0.0)) * MIST_FREQ) + vec2<f32>(skid_hash(vec2<i32>(id, 7)), skid_hash(vec2<i32>(id, 13))) * 97.0;
    // (two octaves: a third, finer one cost 0.2 ms more behind a pack and showed only in close-ups)
    let n = skid_noise(p + t * vec2<f32>(0.9, 0.35)) * 0.6 + skid_noise(p * 2.6 + vec2<f32>(17.0, 3.0) - t * vec2<f32>(0.5, 1.1)) * 0.4;
    return clamp(fall * mix(1.0, 2.0 * n, MIST_BREAK), 0.0, 1.0);
}

// the light on the mist: the sky's ambient and the sun, most of it scattered forwards (`MIST_SUN_*`), where it is (#641)
fn mist_light(i: VsOut) -> vec3<f32> {
    var sh = vec2<f32>(1.0);
    if (probe_on()) {
        sh = particle_shelter(i.wpos);
    }
    var sun = sh.x;
    if (cloud_on()) {
        sun = sun * cloud_lit(i.wpos);
    }
    let ray = normalize(i.wpos - g.cam_pos.xyz);
    let lobe = MIST_SUN_BACK + MIST_SUN_FWD * hg_phase(dot(ray, g.sun_dir.xyz), MIST_G);
    return (min(g.ambient.rgb * sh.y + g.sun.rgb * (SMOKE_SUN * sun * lobe), vec3<f32>(1.6)) + vec3<f32>(SMOKE_FLOOR)) * MIST_BRIGHT;
}

// REMASTER shelter (#641): the light share of a particle at `p` (smoke, spray): x of the sun, y of the sky ambient
// (towards up, so the open road stays as it was).
fn particle_shelter(p: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(local_sun_raw(p), local_sky(p, vec3<f32>(0.0, 1.0, 0.0)));
}

// the lit puff in the fog: drawn after the volume pass, so it keeps the Remaster fog of its own
fn smoke_colour(i: VsOut, light: vec3<f32>) -> vec3<f32> {
    return select(mix(i.color.rgb * light, g.fog.rgb, fog_at(i.wpos)), fog_remaster(i.color.rgb * light, i.wpos), flag(1024u));
}

// (the mirror, the viewports and a frame without a depth to read; soft.wgsl `fs_smoke_soft` in the main view)
@fragment
fn fs_smoke(i: VsOut) -> @location(0) vec4<f32> {
    var dens = 0.0;
    var light = vec3<f32>(0.0);
    if (i.wnormal.y > 0.5) {
        // REMASTER rain (#767 phase 2): the wheels' mist is computed (`mist_density`), lit forwards (`mist_light`)
        let fall = mist_fall(i);
        if (mist_thin(fall, i.color.a)) {
            discard;
        }
        dens = mist_density(i, fall);
        light = mist_light(i);
    } else {
        dens = smoke_density(i);
        light = smoke_light(i);
    }
    let ground = smoothstep(0.0, SMOKE_SOFT, i.wpos.y - i.wnormal.x);
    let c = smoke_colour(i, light);
    return vec4<f32>(out_rgb(c), dens * ground * i.color.a);
}

// The sky in an env-probe face: the band by direction, placed for a level camera on a
// 4:3 screen (sky_geom = band top, band height, repeats around 360, tan of half the vertical
// fov) [design choice].
@fragment
fn fs_sky_cube(i: SkyOut) -> @location(0) vec4<f32> {
    let p = g.sky_inv * vec4<f32>(i.screen.x * 2.0 - 1.0, 1.0 - i.screen.y * 2.0, 1.0, 1.0);
    let d = normalize(p.xyz / p.w - g.cam_pos.xyz);
    let sy = 0.5 - d.y / max(length(d.xz), 1e-4) / (2.0 * g.sky_geom.w);
    let v = (sy - g.sky_geom.x) / max(g.sky_geom.y, 1e-6);
    let u = atan2(d.x, -d.z) * g.sky_geom.z / 6.2831853;
    let half = 0.5 / f32(textureDimensions(sky_tex).y);
    let t = textureSampleLevel(sky_tex, samp, vec2<f32>(u, clamp(v, half, 1.0 - half)), 0.0);
    var c = t.rgb;
    if (v < 0.0) {
        c = g.sky_top.rgb;
    } else if (v > 1.0) {
        c = g.sky_bottom.rgb;
    }
    return vec4<f32>(out_rgb(fog_sky(c, d)), 1.0);
}

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) screen: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var o: SkyOut;
    o.clip = vec4<f32>(p, 1.0, 1.0);
    o.screen = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return o;
}

// REMASTER sky dome (09-remaster 9.32) [design choice]: the track's HDRI by view direction.
// fog3.y = turn that puts the HDRI's sun under the track's sun, fog3.z = exposure.
const DOME_MAX: f32 = 64.0;

// The dome's linear radiance (exposed, clamped) towards the world direction `d`; `lod` blurs it for
// reflections. fog3.z > 0 means this view has a dome (render.rs `dome_sun`).
fn dome_radiance(d: vec3<f32>, lod: f32) -> vec3<f32> {
    let u = (atan2(d.x, -d.z) - g.fog3.y) / 6.2831853 + 0.5;
    let half = 0.5 / f32(textureDimensions(sky_hdri).y);
    let v = clamp(acos(clamp(d.y, -1.0, 1.0)) / 3.1415927, half, 1.0 - half);
    var c = min(textureSampleLevel(sky_hdri, samp, vec2<f32>(u, v), lod).rgb * g.fog3.z * (1.0 + STORM_DOME * g.gain.w), vec3<f32>(DOME_MAX));
    // REMASTER rain lightning (#810 phase 2): the glow in the clouds round the bolt's top
    if (g.storm_glow.w > 0.0) {
        c += c * storm_glow_at(d) * STORM_GLOW_HDRI;
    }
    if (g.night_sky.w > 0.0) {
        return c + night_floor(d);
    }
    return c;
}

// REMASTER night sky (#444 phase 5 stage B, render.rs `night_sky`) [design choice]: the floor a night version adds to the
// Dynamic sky (the atmosphere with the sun under the horizon is black): navy at the zenith, `g.night_sky.w` times brighter at
// the horizon (cubic in the angle's cosine), the horizon's below it. Through the dome it reaches the drawn sky, its
// reflections and the probes; under the clouds it is NIGHT_SKY_CLOUD of it where they are thick (`fs_sky_dynamic`).
const NIGHT_SKY_CLOUD: f32 = 0.6;
fn night_floor(d: vec3<f32>) -> vec3<f32> {
    let h = 1.0 - clamp(d.y, 0.0, 1.0);
    return g.night_sky.rgb * (1.0 + (g.night_sky.w - 1.0) * h * h * h);
}

// CHEAT tribute to tron, REMASTER Neon grid (#320, design choice): the dome (Goldbridge's, scene.rs `TRON_SKY_TRACK`)
// as its luminance in a dark cyan, unfogged, like the Tron Legacy night sky
// (contrast: the luminance to `TRON_SKY_CURVE`, so the cloud edges carry the colour and the gaps go near black)
const TRON_SKY_TINT: vec3<f32> = vec3<f32>(0.1, 0.6, 0.85);
const TRON_SKY_GAIN: f32 = 0.7;
const TRON_SKY_CURVE: f32 = 1.3;
fn tron_dome(c: vec3<f32>) -> vec4<f32> {
    let t = TRON_SKY_TINT * pow(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)), TRON_SKY_CURVE) * TRON_SKY_GAIN;
    return vec4<f32>(select(dome_gamma(t), t, linear()), 1.0);
}

// Radiance into a gamma-space colour: a soft shoulder (extended Reinhard, white point 4), then encode.
fn dome_gamma(c: vec3<f32>) -> vec3<f32> {
    return pow(c * (1.0 + c / 16.0) / (1.0 + c), vec3<f32>(1.0 / GAMMA));
}

// REMASTER fog on the dome (17-fog-rework.md): in linear light the radiance is mixed as it is
// (`lod` blurs it for reflections), in gamma space it goes through the soft shoulder first.
fn dome_out(d: vec3<f32>, lod: f32) -> vec4<f32> {
    return dome_finish(dome_radiance(d, lod), d);
}

// The dome's radiance `c` towards `d` as drawn: the Neon grid's grade, the fog, the gamma-space shoulder (`dome_out`,
// `fs_sky_dynamic`).
fn dome_finish(c: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    if (flag(TRON_FLAG)) {
        return tron_dome(c);
    }
    if (linear()) {
        if (g.params.w < 0.5 || !flag(1024u) || flag(2048u)) {
            return vec4<f32>(c, 1.0);
        }
        return vec4<f32>(mix(c, fog_colour(d), fog_sky_amount(d)), 1.0);
    }
    return vec4<f32>(fog_sky(dome_gamma(c), d), 1.0);
}

@fragment
fn fs_sky_dome(i: SkyOut) -> @location(0) vec4<f32> {
    return dome_out(sky_dir(i.screen), 0.0);
}

// REMASTER Dynamic sky (#439) [design choice]: the atmosphere's capture (bound where the HDRI is, no turn) and the sun
// disc, which the capture leaves out: the track's sun direction, limb-darkened (1 - SUN_LIMB (1 - mu)), a soft edge of
// SUN_EDGE of the radius, its radiance scaled down to DOME_MAX with its hue kept. Reflections take the capture alone.
const SUN_LIMB: f32 = 0.6;
const SUN_EDGE: f32 = 0.08;

fn sun_disc(d: vec3<f32>) -> vec3<f32> {
    if (g.sky_sun.w <= 0.0 || g.sky_sun.w >= 1.0) {
        return vec3<f32>(0.0);
    }
    let radius = acos(g.sky_sun.w);
    let r = acos(clamp(dot(d, normalize(g.sun_dir.xyz)), -1.0, 1.0)) / radius;
    if (r >= 1.0) {
        return vec3<f32>(0.0);
    }
    let mu = sqrt(max(1.0 - r * r, 0.0));
    let peak = max(g.sky_sun.r, max(g.sky_sun.g, g.sky_sun.b));
    let c = g.sky_sun.rgb * min(1.0, DOME_MAX / max(peak, 1e-6));
    return c * (1.0 - SUN_LIMB * (1.0 - mu)) * smoothstep(1.0, 1.0 - SUN_EDGE, r);
}

// REMASTER Dynamic sky moon (#630) [design choice]: the near side's albedo (assets/sky/moon, NASA LRO) as an orthographic
// disc, lit as a sphere. The view direction is projected on the moon's tangent plane and divided by its angular radius, so
// the disc is round at any field of view. Lommel-Seeliger (mu0 / (mu0 + mu), the law of a dusty regolith: a flat full moon
// and a crisp terminator), doubled so the middle of a full moon is its albedo; a trace of earthshine on the dark part; a
// faint blue-white halo for the bloom. The result is kept under DOME_MAX with its hue, like the sun disc. Group 3 binding 10
// of the Dynamic sky's pipeline; the capture has no moon, so reflections do not either.
const MOON_EARTHSHINE: f32 = 0.012;
const MOON_HALO: f32 = 0.025;
const MOON_HALO_WIDTH: f32 = 0.7;
const MOON_HALO_TINT: vec3<f32> = vec3<f32>(0.75, 0.85, 1.0);
const MOON_HALO_REACH: f32 = 6.0;
@group(3) @binding(10) var moon_tex: texture_2d<f32>;
// REMASTER moon relief (#630 phase 2) [design choice]: `moon_relief.png` (re-notes/tools/moon_disc.py --relief, NASA LOLA heights)
// holds the tangent-space normal (east, north, up) with the slopes times MOON_RELIEF_BAKE (8-bit precision only) and the height
// in A as (km + MOON_H_OFFSET) / MOON_H_SPAN. The recipe's MoonRelief scales the heights (1 = the real moon). Shading uses the
// normal; near the terminator (the sun's elevation on the smooth sphere within MOON_SHADOW_BAND, as a sine) a march of
// MOON_SHADOW_STEPS towards the sun over MOON_SHADOW_REACH radii (quadratic steps: fine near the point) casts the shadows:
// the ray rises with the sun's elevation and the sphere falls away under it (s^2 / 2), so peaks just past the terminator are
// lit and the smooth sphere shades itself. MOON_SHADOW_SOFT (km) softens the shadow's edge. The shadows fade out as the phase
// angle closes (its sine under MOON_SHADOW_PHASE): towards a full moon the sun is behind the viewer, so a shadow hides behind
// the hill that casts it.
const MOON_RELIEF_BAKE: f32 = 4.0;
const MOON_RADIUS_KM: f32 = 1737.4;
const MOON_H_OFFSET: f32 = 10.0;
const MOON_H_SPAN: f32 = 21.0;
const MOON_SHADOW_BAND: vec2<f32> = vec2<f32>(-0.15, 0.35);
const MOON_SHADOW_STEPS: i32 = 16;
const MOON_SHADOW_REACH: f32 = 0.25;
const MOON_SHADOW_SOFT: f32 = 0.6;
const MOON_SHADOW_PHASE: f32 = 0.3;
@group(3) @binding(11) var moon_relief: texture_2d<f32>;

// the relief's height (km, scaled by the recipe) at a disc point (x right, y up, in radii)
fn moon_height(q: vec2<f32>, lod: f32, relief: f32) -> f32 {
    return (textureSampleLevel(moon_relief, cu_samp, vec2<f32>(q.x, -q.y) * 0.5 + 0.5, lod).a * MOON_H_SPAN - MOON_H_OFFSET) * relief;
}

// the relief's normal at the sphere point `ns` (disc frame) and how much of the sun reaches it (0 in a shadow)
fn moon_surface(ns: vec3<f32>, light: vec3<f32>, lod: f32, relief: f32) -> vec4<f32> {
    let rh = textureSampleLevel(moon_relief, cu_samp, vec2<f32>(ns.x, -ns.y) * 0.5 + 0.5, lod);
    let t = rh.xy * 2.0 - 1.0;
    let slope = -t / sqrt(max(1.0 - dot(t, t), 1e-4)) / MOON_RELIEF_BAKE * relief;
    // the tangent frame: east along the longitude (z, 0, -x), north = cross(up, east)
    let el = length(ns.xz);
    let east = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(ns.z, 0.0, -ns.x) / el, el > 1e-4);
    let north = cross(ns, east);
    let n = normalize(ns - slope.x * east - slope.y * north);
    let sin_e = dot(ns, light);
    var sunlit = select(0.0, 1.0, sin_e > MOON_SHADOW_BAND.x);
    let along = light - ns * sin_e;
    let cos_e = length(along);
    if (sin_e > MOON_SHADOW_BAND.x && sin_e < MOON_SHADOW_BAND.y && cos_e > 1e-3) {
        let tl = along / cos_e;
        let tan_e = sin_e / cos_e;
        let h0 = (rh.a * MOON_H_SPAN - MOON_H_OFFSET) * relief;
        var margin = 1e9;
        for (var k = 1; k <= MOON_SHADOW_STEPS; k++) {
            let f = f32(k) / f32(MOON_SHADOW_STEPS);
            let s = MOON_SHADOW_REACH * f * f;
            let q = normalize(ns + tl * s);
            if (q.z <= 0.0) {
                break;
            }
            let ray = h0 + MOON_RADIUS_KM * s * (tan_e + 0.5 * s);
            margin = min(margin, ray - moon_height(q.xy, lod, relief));
        }
        let seen = smoothstep(0.0, MOON_SHADOW_PHASE, length(light.xy));
        sunlit = mix(1.0, smoothstep(-MOON_SHADOW_SOFT, MOON_SHADOW_SOFT, margin), seen * (1.0 - smoothstep(MOON_SHADOW_BAND.y - 0.1, MOON_SHADOW_BAND.y, sin_e)));
    }
    return vec4<f32>(n, sunlit);
}

fn moon_disc(d: vec3<f32>) -> vec3<f32> {
    let m = g.sky_moon[0].xyz;
    let sin_r = g.sky_moon[0].w;
    let toward = dot(d, m);
    if (sin_r <= 0.0 || toward <= 0.0) {
        return vec3<f32>(0.0);
    }
    // the disc's axes: up on the tangent plane, right = cross(forward, up) (the renderer's frame is right-handed)
    let e2 = g.sky_moon[1].xyz;
    let e1 = cross(m, e2);
    let p = vec2<f32>(dot(d, e1), dot(d, e2)) / sin_r;
    let r = length(p);
    let gain = g.sky_moon[2].w;
    let light = g.sky_moon[2].xyz;
    let lit = 0.5 * (1.0 + light.z);
    // a pixel in units of the radius
    let pix = 2.0 / max(g.sky_moon[1].w, 1.0);
    var c = vec3<f32>(0.0);
    if (r < 1.0 + pix) {
        let lod = max(log2(1024.0 / max(g.sky_moon[1].w, 1.0)), 0.0);
        let albedo = pow(textureSampleLevel(moon_tex, cu_samp, vec2<f32>(p.x, -p.y) * 0.5 + 0.5, lod).rgb, vec3<f32>(GAMMA));
        let n = vec3<f32>(p, sqrt(max(1.0 - r * r, 0.0)));
        let relief = g.sky_moon[3].x;
        var shade: f32;
        if (relief > 0.0) {
            // phase 2: the relief's normal and shadows
            let surf = moon_surface(n, light, lod, relief);
            let mu0 = max(dot(surf.xyz, light), 0.0);
            let mu = max(surf.z, 0.05);
            shade = 2.0 * mu0 / (mu0 + mu) * surf.w + MOON_EARTHSHINE;
        } else {
            let mu0 = max(dot(n, light), 0.0);
            let mu = max(n.z, 0.05);
            shade = 2.0 * mu0 / (mu0 + mu) + MOON_EARTHSHINE;
        }
        c = albedo * shade * gain * smoothstep(1.0 + pix, 1.0 - pix, r);
    }
    if (r > 1.0 - pix && r < MOON_HALO_REACH) {
        let halo = MOON_HALO * lit * exp(-max(r - 1.0, 0.0) / MOON_HALO_WIDTH) * smoothstep(MOON_HALO_REACH, 0.5 * MOON_HALO_REACH, r);
        c += MOON_HALO_TINT * gain * halo * smoothstep(1.0 - pix, 1.0 + pix, r);
    }
    let peak = max(c.r, max(c.g, c.b));
    return c * min(1.0, DOME_MAX / max(peak, 1e-6));
}

// REMASTER Dynamic sky stars (#630 phase 3) [design choice]: the Yale Bright Star Catalogue as sharp points
// (stars.rs: a cube grid in the equatorial frame, each cell holding the brightest stars within the margin of it, so a pixel
// reads its own cell only). Every star is a Gaussian of STAR_PSF pixels (wider by STAR_PSF_BRIGHT per magnitude above
// magnitude 2), its colour from B-V (desaturated by STAR_SATURATION: the eye sees little colour in starlight), its peak a
// magnitude 0 star's (the recipe's StarGain) x 10^(-0.4 m). A star loses magnitudes to: the air (STAR_EXTINCTION per airmass
// above 1, Kasten-Young airmass), the moon's glare (StarMoonDim x its lit part x exp(-angle / StarMoonReach)) and the sky's
// own brightness (STAR_SKY_FADE per doubling of the sky behind it over STAR_DARK_SKY, so a day sky hides them all); it fades
// out over STAR_FADE magnitudes at the recipe's StarLimit. Twinkle: two octaves of value noise in time per star (its
// catalogue index the seed), the recipe's StarTwinkle x (airmass, at most STAR_AIRMASS_MAX)^0.75 normalised, so stars low in
// the haze twinkle more; near the horizon the channels drift apart (STAR_CHROMA). The moon's disc hides the stars behind it.
// Group 3 binding 12 of the Dynamic sky; like the moon, the capture (and so every reflection) has no stars.
const STAR_PSF: f32 = 0.8;
const STAR_PSF_BRIGHT: f32 = 0.2;
const STAR_EXTINCTION: f32 = 0.3;
const STAR_DARK_SKY: f32 = 0.02;
const STAR_SKY_FADE: f32 = 1.5;
const STAR_FADE: f32 = 0.4;
const STAR_AIRMASS_MAX: f32 = 8.0;
const STAR_CHROMA: f32 = 0.35;
const STAR_SATURATION: f32 = 0.6;
const STAR_GRID: i32 = 128;
@group(3) @binding(12) var star_grid: texture_2d_array<u32>;

fn star_hash(x: u32) -> f32 {
    var h = x * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    return f32((h >> 22u) ^ h) / 4294967295.0;
}

// smooth value noise in time, -1 .. 1, a new value every unit of `t`
fn star_noise(t: f32, seed: u32) -> f32 {
    let i = floor(t);
    let f = t - i;
    let k = seed * 0x9E3779B9u + u32(i32(i));
    return mix(star_hash(k), star_hash(k + 1u), f * f * (3.0 - 2.0 * f)) * 2.0 - 1.0;
}

fn star_twinkle(t: f32, seed: u32) -> f32 {
    return 0.65 * star_noise(t, seed) + 0.35 * star_noise(t * 2.7 + 17.0, seed ^ 0x5bd1e995u);
}

// B-V to a colour of luminance 1: blue-white (-0.3) .. white .. orange-red (2.0)
fn star_colour(bv: f32) -> vec3<f32> {
    var c = mix(vec3<f32>(0.63, 0.73, 1.0), vec3<f32>(0.8, 0.86, 1.0), smoothstep(-0.3, 0.0, bv));
    c = mix(c, vec3<f32>(1.0, 0.95, 0.88), smoothstep(0.0, 0.6, bv));
    c = mix(c, vec3<f32>(1.0, 0.82, 0.62), smoothstep(0.6, 1.2, bv));
    c = mix(c, vec3<f32>(1.0, 0.66, 0.42), smoothstep(1.2, 2.0, bv));
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return mix(vec3<f32>(1.0), c / y, STAR_SATURATION);
}

// the direction of face coordinates `q` (-1..1) on the face with major `axis` and sign `s` (stars.rs `face_of`)
fn star_face_dir(axis: i32, s: f32, q: vec2<f32>) -> vec3<f32> {
    if (axis == 0) {
        return vec3<f32>(s, q.x, q.y);
    }
    if (axis == 1) {
        return vec3<f32>(q.y, s, q.x);
    }
    return vec3<f32>(q.x, q.y, s);
}

// The stars towards the world direction `d` in front of the sky `behind` (exposed linear radiance).
fn star_field(d: vec3<f32>, behind: vec3<f32>) -> vec3<f32> {
    let gain = g.sky_star[0].w;
    if (gain <= 0.0 || d.y <= 0.0) {
        return vec3<f32>(0.0);
    }
    // the magnitudes every star here loses: the air, the sky's brightness, the moon's glare
    let h = asin(clamp(d.y, 0.0, 1.0));
    let airmass = 1.0 / (d.y + 0.50572 * pow(degrees(h) + 6.07995, -1.6364));
    var dm = STAR_EXTINCTION * (airmass - 1.0);
    let sky = max(dot(behind, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-6);
    dm += STAR_SKY_FADE * log2(max(sky / STAR_DARK_SKY, 1.0));
    var hidden = 1.0;
    let sin_r = g.sky_moon[0].w;
    if (sin_r > 0.0) {
        let toward = dot(d, g.sky_moon[0].xyz);
        let lit = 0.5 * (1.0 + g.sky_moon[2].z);
        dm += g.sky_star[3].z * lit * exp(-acos(clamp(toward, -1.0, 1.0)) / g.sky_star[3].w);
        if (toward > 0.0) {
            hidden = smoothstep(0.98, 1.02, sqrt(max(1.0 - toward * toward, 0.0)) / sin_r);
        }
    }
    let limit = g.sky_star[1].w;
    if (limit - dm < -2.0 - STAR_FADE || hidden <= 0.0) {
        return vec3<f32>(0.0);
    }
    // the cell under the pixel
    let e = normalize(vec3<f32>(dot(g.sky_star[0].xyz, d), dot(g.sky_star[1].xyz, d), dot(g.sky_star[2].xyz, d)));
    let a = abs(e);
    var axis = 2;
    if (a.x >= a.y && a.x >= a.z) {
        axis = 0;
    } else if (a.y >= a.z) {
        axis = 1;
    }
    let major = e[axis];
    let s = select(1.0, -1.0, major < 0.0);
    let q = vec2<f32>(e[(axis + 1) % 3], e[(axis + 2) % 3]) / abs(major);
    let face = axis * 2 + select(0, 1, major < 0.0);
    let n = f32(STAR_GRID);
    let cell = min(vec2<i32>((q + 1.0) * 0.5 * n), vec2<i32>(STAR_GRID - 1));
    // the pixel on the screen: a star's point is measured there, so it stays round towards the frame's edges
    let pc = g.view_proj * vec4<f32>(g.cam_pos.xyz + d, 1.0);
    let half = g.sky_star[4].zw;
    let margin = g.sky_star[4].y;
    let t = g.sky_star[4].x * g.sky_star[3].y;
    let amp = g.sky_star[3].x * pow(min(airmass, STAR_AIRMASS_MAX), 0.75) / pow(STAR_AIRMASS_MAX, 0.75);
    let chroma = STAR_CHROMA * smoothstep(2.0, STAR_AIRMASS_MAX, airmass);
    var c = vec3<f32>(0.0);
    for (var layer = 0; layer < 2; layer++) {
        let w = textureLoad(star_grid, cell, face * 2 + layer, 0);
        for (var k = 0; k < 2; k++) {
            let w0 = select(w.x, w.z, k == 1);
            let w1 = select(w.y, w.w, k == 1);
            if ((w1 >> 31u) == 0u) {
                continue;
            }
            let o = vec2<f32>(f32(w0 & 0xfffu), f32((w0 >> 12u) & 0xfffu)) / 4095.0 * 3.0 - 1.0;
            let es = normalize(star_face_dir(axis, s, (vec2<f32>(cell) + o) / n * 2.0 - 1.0));
            let ang = length(e - es);
            if (ang >= margin) {
                continue;
            }
            let m = f32(w1 & 0x3ffu) / 80.0 - 2.0 + dm;
            let vis = smoothstep(limit + STAR_FADE, limit - STAR_FADE, m);
            if (vis <= 0.0) {
                continue;
            }
            let sigma = STAR_PSF * (1.0 + STAR_PSF_BRIGHT * max(2.0 - m, 0.0));
            let sw = g.sky_star[0].xyz * es.x + g.sky_star[1].xyz * es.y + g.sky_star[2].xyz * es.z;
            let sc = g.view_proj * vec4<f32>(g.cam_pos.xyz + sw, 1.0);
            if (sc.w <= 0.0) {
                continue;
            }
            let rp = length((sc.xy / sc.w - pc.xy / pc.w) * half) / sigma;
            let psf = exp(-0.5 * rp * rp) * smoothstep(margin, 0.8 * margin, ang);
            let id = (w1 >> 10u) & 0x3fffu;
            let base = star_twinkle(t, id);
            let shift = vec3<f32>(star_twinkle(t, id + 16384u), star_twinkle(t, id + 32768u), star_twinkle(t, id + 49152u));
            let tw = max(vec3<f32>(1.0) + amp * mix(vec3<f32>(base), shift, chroma), vec3<f32>(0.0));
            let bv = f32(w0 >> 24u) / 255.0 * 3.0 - 0.5;
            c += star_colour(bv) * tw * (pow(10.0, -0.4 * m) * psf * vis);
        }
    }
    c *= gain * hidden;
    let peak = max(c.r, max(c.g, c.b));
    return c * min(1.0, DOME_MAX / max(peak, 1e-6));
}

// REMASTER Dynamic sky clouds (#439 phase 2, cumulus.rs / cumulus.wgsl) [design choice]: the cloud map by direction,
// stereographic (zenith in the middle), three layers; a texel is the finished sky towards it (clear sky x
// transmittance + cloud light, before the exposure) with the clouds' transmittance in alpha. Group 3 of the Dynamic
// sky's pipeline alone (bindings 8 and 9: the grass and the water have 0..5 of their own group 3).
@group(3) @binding(8) var cu_maps: texture_2d_array<f32>;
@group(3) @binding(9) var cu_samp: sampler;
// the planet's radius (m, cumulus.wgsl PLANET) and the farthest the reference height is looked for
const CU_PLANET: f32 = 6360000.0;
const CU_FAR: f32 = 150000.0;
// the map hands over to the capture below the horizon between these heights of the direction (cumulus.wgsl LOW)
const CU_LOW: vec2<f32> = vec2<f32>(-0.04, -0.02);

// One layer of the map towards `d`: the layer was marched for another camera position and an earlier cloud time, so
// the direction is the one its camera saw the same point of the reference height in (`tau` m along `d`).
fn cu_layer(d: vec3<f32>, tau: f32, offset: vec3<f32>, layer: f32) -> vec4<f32> {
    let q = normalize(d * tau + offset);
    let p = q.xz / max(1.0 + q.y, 1e-3);
    return textureSampleLevel(cu_maps, cu_samp, p * g.sky_cu[2].z + 0.5, i32(layer + 0.5), 0.0);
}

// The sky with its clouds towards `d` (rgb, before the exposure; a: what the clouds let through of what is behind
// them): the two finished layers, the newer one fading in while the next is marched.
fn cumulus_sky(d: vec3<f32>) -> vec4<f32> {
    let h = g.sky_cu[1].w;
    // the distance to the reference height on the flat world with the planet's fall (cumulus.wgsl `reach`)
    let tau = min(2.0 * h / (d.y + sqrt(max(d.y * d.y + 2.0 * (1.0 - d.y * d.y) * h / CU_PLANET, 1e-12))), CU_FAR);
    let a = cu_layer(d, tau, g.sky_cu[0].xyz, g.sky_cu[2].x);
    let b = cu_layer(d, tau, g.sky_cu[1].xyz, g.sky_cu[2].y);
    return mix(a, b, g.sky_cu[0].w);
}

@fragment
fn fs_sky_dynamic(i: SkyOut) -> @location(0) vec4<f32> {
    let d = sky_dir(i.screen);
    let dome = dome_radiance(d, 0.0);
    var c = dome + sun_disc(d) + moon_disc(d);
    if (g.sky_cu[2].w > 0.5 && d.y > CU_LOW.x) {
        // the clouds hide the discs and the stars (#630 phase 3); under the horizon the capture (which has the clouds too,
        // coarser) takes over
        let m = cumulus_sky(d);
        // REMASTER rain lightning (#201 phase 7): the flash lights the cloud bases from below (the cloud map is marched over
        // several frames, a flash must not lag: it is added here, where the sky is drawn)
        let lit = m.rgb * g.fog3.z * (1.0 + STORM_DOME * g.gain.w) + STORM_TINT * (STORM_CLOUD * g.gain.w * (1.0 - m.a)) * g.fog3.z;
        var behind = min(lit, vec3<f32>(DOME_MAX));
        // #810 phase 2: the glow lit inside the clouds round the bolt's top, a little of it in clear air
        if (g.storm_glow.w > 0.0) {
            behind += storm_glow_at(d) * (storm_glow_lumps(d) * mix(STORM_GLOW_CLOUD, STORM_GLOW_AIR, m.a) * g.fog3.z);
        }
        if (g.night_sky.w > 0.0) {
            behind += night_floor(d) * mix(NIGHT_SKY_CLOUD, 1.0, m.a);
        }
        let sky = behind + (sun_disc(d) + moon_disc(d) + star_field(d, behind)) * m.a;
        c = mix(c, sky, smoothstep(CU_LOW.x, CU_LOW.y, d.y));
    } else {
        c += star_field(d, dome);
    }
    return dome_finish(c, d);
}

// The dome in an env-probe face (Enhanced paint reflections): linear HDR like the rest of the
// cube, blurred to the face's resolution (128 px over 90 degrees against the image's 0.18
// degrees per texel).
@fragment
fn fs_sky_cube_dome(i: SkyOut) -> @location(0) vec4<f32> {
    return dome_out(sky_dir(i.screen), 2.0);
}

// Background (0x443a68): a band of the BackgroundName image across the screen, TopColour
// above it and BottomColour below.
@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let v = (i.screen.y - g.sky_geom.x) / max(g.sky_geom.y, 1e-6);
    let u = g.sky_geom.z + (i.screen.x - 0.5) * g.sky_geom.w;
    // keep V on texel centres so the repeating sampler doesn't blend the top and bottom rows
    let half = 0.5 / f32(textureDimensions(sky_tex).y);
    let t = textureSampleLevel(sky_tex, samp, vec2<f32>(u, clamp(v, half, 1.0 - half)), 0.0);
    var c = t.rgb;
    if (v < 0.0) {
        c = g.sky_top.rgb;
    } else if (v > 1.0) {
        c = g.sky_bottom.rgb;
    }
    // REMASTER rain lightning (#201 phase 7): the flash brightens the band
    c = c * (1.0 + STORM_BAND * g.gain.w);
    // REMASTER: fogged by direction like the dome (the Classic band keeps its colours)
    return vec4<f32>(out_rgb(fog_sky(c, sky_dir(i.screen))), 1.0);
}

// CHEAT lemmy / ace "Hell mode" (#316) and ramlosa / h2o "Underwater" (#317) (0x443570): the sky is two screen quads. The upper (0..0.6 of the height) is the
// track's EnvMapName texture over the cheat's gradient (red to purple, blue to teal), with the original's rhw 10 at the top and 1.11 at the
// bottom: the texture coordinates are perspective-correct (a ceiling plane), the colour is linear in screen space like
// D3D's Gouraud. The lower quad is plain, the bottom colour. Eight vertices in `g.hell`, two triangles each.
struct HellOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(linear) mixv: f32,
    @location(2) @interpolate(flat) textured: f32,
};

var<private> HELL_IDX: array<u32, 12> = array<u32, 12>(0u, 1u, 2u, 0u, 2u, 3u, 4u, 5u, 6u, 4u, 6u, 7u);

@vertex
fn vs_hell_sky(@builtin(vertex_index) i: u32) -> HellOut {
    let k = HELL_IDX[i];
    let a = g.hell[2u * k];
    let b = g.hell[2u * k + 1u];
    var o: HellOut;
    o.clip = vec4<f32>(a.x * a.z, a.y * a.z, 0.999 * a.z, a.z);
    o.uv = b.xy;
    o.mixv = b.z;
    o.textured = a.w;
    return o;
}

@fragment
fn fs_hell_sky(i: HellOut) -> @location(0) vec4<f32> {
    // sample in uniform control flow, then decide (the plain quad has no texture)
    let t = textureSample(tex, samp, i.uv, max(i32(g.env.y + 0.5), 0));
    var c = mix(g.sky_top.rgb, g.sky_bottom.rgb, i.mixv);
    if (i.textured > 0.5) {
        c = c * t.rgb;
    }
    return vec4<f32>(out_rgb(c), 1.0);
}
