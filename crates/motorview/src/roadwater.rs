//! REMASTER rain (#744 phase 2) [design choice, not in the original]: the water map of the sim (`motor_sim::water`) as
//! the wet road draws it. A window of `WIN` x `WIN` map cells round the camera goes to the GPU as a storage buffer
//! (render.rs `Gpu::road_water_pass`, wet.wgsl `wet_pool`), and the water level of each basin as a second one. The
//! window holds per cell its bed, its basin and its flow, so only the levels change as a basin fills; the window is
//! rebuilt when the camera has moved on.
//!
//! A dry road cell beside a basin cell (a "rim" cell) carries that basin too, flagged: its depth `level - bed` is
//! negative, so the shader's bilinear zero line falls between the cells, a shoreline finer than the grid.
//!
//! The front wheels' spray reads the sim's depth (`Race::water_depth_at`) through `puddle_of`, the ramp the shader
//! draws puddles with, so a wheel throws its puddle sheet where a puddle is drawn.

use glam::Vec2;
use motor_sim::water::WaterMap;
use std::sync::Arc;

/// The window's side in map cells (256 m at the 0.5 m `WATER_CELL`).
pub const WIN: u32 = 512;
/// u32 words per window cell: the bed's height (f32 bits), the basin word, the flow word.
pub const WORDS: usize = 3;
/// The most basins the levels buffer holds (the tracks have at most 1 229); a basin past it is drawn dry.
pub const MAX_BASINS: usize = 16384;
/// Basin word: no road in this column of the window (wet.wgsl `ROADWATER_EMPTY`).
pub const EMPTY: u32 = u32::MAX;
/// Basin word: road without standing water nearby (wet.wgsl `ROADWATER_DRY`).
pub const DRY: u32 = u32::MAX - 1;
/// Basin word flag: a dry cell beside a basin (its depth is clamped to at most 0; wet.wgsl `ROADWATER_RIM`).
pub const RIM: u32 = 1 << 31;

/// What a frame hands the renderer of the race's water (`drive::FrameParts::road_water`): the map, the water level of
/// each basin now (m, game y; `levels`) and the rain falling (mm per hour).
#[derive(Clone)]
pub struct RoadWaterFrame {
    pub map: Arc<WaterMap>,
    pub levels: Vec<f32>,
    pub rain_mm_h: f32,
}

impl RoadWaterFrame {
    /// The race's water now; None while the race has no map (never wet).
    pub fn of(race: &motor_sim::session::Race) -> Option<RoadWaterFrame> {
        let map = race.world.water.clone()?;
        let (_, state) = race.water()?;
        Some(RoadWaterFrame { levels: levels(&map, state.drops()), rain_mm_h: state.rate() * 3_600_000.0, map })
    }
}

/// Per basin the height its water stands at (game y, m): its full level less its drop. A state that does not match the
/// map (no step yet) stands every basin far under its bed. At most `MAX_BASINS`.
pub fn levels(map: &WaterMap, drops: &[f32]) -> Vec<f32> {
    let n = map.basins.len().min(MAX_BASINS);
    if drops.len() != map.basins.len() {
        return vec![-1.0e9; n];
    }
    map.basins[..n].iter().zip(drops).map(|(b, d)| b.level - d).collect()
}

/// A window of the map: its first cell (grid indices, game x and z), the cell size and `WIN` x `WIN` x `WORDS` words,
/// row by row along game z.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub ix0: i32,
    pub iz0: i32,
    pub cell: f32,
    pub words: Vec<u32>,
}

impl Window {
    /// The window centred on `centre` (game x, z), each column's layer the one nearest `y` (the camera's height).
    pub fn build(map: &WaterMap, centre: Vec2, y: f32) -> Window {
        let cell = map.cell_size();
        let half = (WIN / 2) as i32;
        let (ix0, iz0) = ((centre.x / cell).floor() as i32 - half, (centre.y / cell).floor() as i32 - half);
        let n = WIN as usize;
        let mut words = [f32::NAN.to_bits(), EMPTY, 0].repeat(n * n);
        let mut wet = vec![false; n * n];
        map.window(ix0, iz0, WIN, y, |x, z, bed, basin, dir, acc| {
            let k = z as usize * n + x as usize;
            let basin = basin.filter(|&b| (b as usize) < MAX_BASINS);
            wet[k] = basin.is_some();
            // the flow: its (x, z) direction in game space, two i8, then the draining area in quarter m² (u16)
            let flow = (dir[0] as u8 as u32) | ((dir[1] as u8 as u32) << 8) | (((acc * 4.0).round().clamp(0.0, 65535.0) as u32) << 16);
            words[k * WORDS..(k + 1) * WORDS].copy_from_slice(&[bed.to_bits(), basin.unwrap_or(DRY), flow]);
        });
        // rim cells: a dry road cell beside a basin cell takes that basin (the highest full level of its neighbours)
        for z in 0..n {
            for x in 0..n {
                let k = z * n + x;
                if words[k * WORDS + 1] != DRY {
                    continue;
                }
                let mut best: Option<(f32, u32)> = None;
                for (dx, dz) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, nz) = (x as i32 + dx, z as i32 + dz);
                    if nx < 0 || nz < 0 || nx >= n as i32 || nz >= n as i32 {
                        continue;
                    }
                    let j = nz as usize * n + nx as usize;
                    if wet[j] {
                        let b = words[j * WORDS + 1];
                        let level = map.basins[b as usize].level;
                        if best.is_none_or(|(l, bb)| level > l || (level == l && b < bb)) {
                            best = Some((level, b));
                        }
                    }
                }
                if let Some((_, b)) = best {
                    words[k * WORDS + 1] = b | RIM;
                }
            }
        }
        Window { ix0, iz0, cell, words }
    }

    /// `Globals::road_water`: the window's corner (game x, z, m), 1 / the cell size, `WIN`.
    pub fn globals(&self) -> [f32; 4] {
        [self.ix0 as f32 * self.cell, self.iz0 as f32 * self.cell, 1.0 / self.cell, WIN as f32]
    }

    /// The words of the cell at (x, z) in the window.
    pub fn at(&self, x: u32, z: u32) -> &[u32] {
        let k = (z * WIN + x) as usize * WORDS;
        &self.words[k..k + WORDS]
    }
}

/// wet.wgsl's `WET_POOL_LO` / `WET_POOL_HI` (the Constants page's overrides included; the GPU takes those at "Rebuild
/// shaders"): from what depth the wet road draws a puddle, and from what depth a full one (m).
pub fn pool_ramp() -> (f32, f32) {
    const NAMES: [&str; 2] = ["WET_POOL_LO", "WET_POOL_HI"];
    static SOURCE: std::sync::OnceLock<[f32; 2]> = std::sync::OnceLock::new();
    let source = SOURCE.get_or_init(|| NAMES.map(|n| wgsl_const(include_str!("wet.wgsl"), n).unwrap_or_else(|| panic!("wet.wgsl: no const {n}"))));
    let v: [f32; 2] = std::array::from_fn(|k| motor_tune::wgsl::get("wet.wgsl", NAMES[k]).and_then(|s| motor_tune::catalog::parse_num(&s)).map_or(source[k], |x| x as f32));
    (v[0], v[1])
}

/// How much water `depth` (m) is as a drawn puddle, 0..1 (wet.wgsl's ramp: a smoothstep over `pool_ramp`).
pub fn puddle_of(depth: f32) -> f32 {
    let (lo, hi) = pool_ramp();
    let t = ((depth - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The number of `const NAME: f32 = V;` in the WGSL `src`.
fn wgsl_const(src: &str, name: &str) -> Option<f32> {
    src.lines().find_map(|l| {
        let r = l.trim_start().strip_prefix("const ")?.strip_prefix(name)?;
        let v = r.strip_prefix(':')?.split_once('=')?.1.split(';').next()?;
        motor_tune::catalog::parse_num(v).map(|x| x as f32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    const C: f32 = 0.5;

    /// A bowl 0.1 m deep, radius 3 m at (5, 5) on a 20 x 20 cell patch at the origin, open on every side.
    fn bowl_map() -> WaterMap {
        let s = (0..20).flat_map(|z| (0..20).map(move |x| (x, z))).map(|(x, z)| {
            let p = Vec2::new((x as f32 + 0.5) * C, (z as f32 + 0.5) * C);
            (x, z, -0.1 * (1.0 - (p - Vec2::splat(5.0)).length_squared() / 9.0).max(0.0))
        });
        WaterMap::from_samples(C, s.collect(), |_, _| false, |_| 1.0)
    }

    #[test]
    fn the_window_holds_the_map_round_its_centre() {
        let m = bowl_map();
        let w = Window::build(&m, Vec2::new(5.0, 5.0), 0.0);
        // the centre's cell sits at the middle of the window
        assert_eq!((w.ix0, w.iz0), (10 - WIN as i32 / 2, 10 - WIN as i32 / 2));
        assert_eq!(w.globals(), [w.ix0 as f32 * C, w.iz0 as f32 * C, 1.0 / C, WIN as f32]);
        let off = |gx: i32, gz: i32| ((gx - w.ix0) as u32, (gz - w.iz0) as u32);
        // a cell of the map: its bed and its basin; outside the patch nothing
        let (x, z) = off(10, 10);
        let c = w.at(x, z);
        assert!(f32::from_bits(c[0]) < -0.09 && c[1] == 0, "{c:?}");
        let (x, z) = off(25, 10);
        assert!(f32::from_bits(w.at(x, z)[0]).is_nan() && w.at(x, z)[1] == EMPTY);
        // the corner of the patch is dry road, not beside the bowl
        let (x, z) = off(0, 0);
        assert_eq!(w.at(x, z)[1], DRY);
    }

    #[test]
    fn rim_cells_carry_the_basin_and_lie_above_its_level() {
        let m = bowl_map();
        let mut s = m.empty_state(0);
        m.step(&mut s, 1e-3, 1e5);
        let lv = levels(&m, s.drops());
        assert_eq!(lv.len(), 1);
        let w = Window::build(&m, Vec2::new(5.0, 5.0), 0.0);
        let mut rims = 0;
        for z in 0..WIN {
            for x in 0..WIN {
                let c = w.at(x, z);
                if c[1] != EMPTY && c[1] != DRY && c[1] & RIM != 0 {
                    rims += 1;
                    assert_eq!(c[1] & !RIM, 0);
                    assert!(lv[0] - f32::from_bits(c[0]) <= 1e-6, "a rim cell under the water");
                }
            }
        }
        assert!(rims > 8, "{rims} rim cells");
        // a basin cell's depth is the sim's
        let (x, z) = ((10 - w.ix0) as u32, (10 - w.iz0) as u32);
        let d = lv[0] - f32::from_bits(w.at(x, z)[0]);
        assert!((d - m.depth_at(&s, Vec3::new(5.25, 0.0, 5.25))).abs() < 1e-5);
    }

    #[test]
    fn the_flow_word_packs_direction_and_area() {
        let m = bowl_map();
        let w = Window::build(&m, Vec2::new(5.0, 5.0), 0.0);
        let s = m.empty_state(0);
        let (x, z) = ((2 - w.ix0) as u32, (3 - w.iz0) as u32);
        let f = w.at(x, z)[2];
        let dir = Vec2::new((f as u8 as i8) as f32, ((f >> 8) as u8 as i8) as f32) / 127.0;
        let (want, _) = m.flow_at(&s, Vec3::new(1.25, 0.0, 1.75));
        assert!((dir - want).length() < 1e-6, "{dir} {want}");
        assert!((f >> 16) > 0);
    }

    #[test]
    fn levels_without_a_step_are_dry() {
        let m = bowl_map();
        assert!(levels(&m, &[]).iter().all(|&l| l < -1.0e8));
    }

    #[test]
    fn the_puddle_ramp_is_the_shaders() {
        let (lo, hi) = pool_ramp();
        assert!(0.0 < lo && lo < hi && hi < 0.1);
        assert_eq!(puddle_of(lo), 0.0);
        assert_eq!(puddle_of(hi), 1.0);
        assert_eq!(puddle_of(0.0), 0.0);
    }
}

