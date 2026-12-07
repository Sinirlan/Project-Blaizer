//! REMASTER rain (#201 phase 5) [design choice]: wet and dirty cars. Per racer how wet its paint is (water beads and
//! sheen) and how much mud it carries (low on the body, round the arches, at the rear and on the rims), stepped with the
//! drive session beside the grass trail and the water film. Render-side only: the sim, recordings and rewind snapshots
//! never see it, so a race drives the same with or without it. A dry race keeps every car at 0 (dry shots unchanged).
//! The shading is shader.wgsl `car_weather`; the values reach the car's uniforms through `Frame::car_grime`.
//! #770 phase 1: the water beads are pinned. A bead lives until the rain has put a dose on its face (`CarGrime::dose`,
//! per face direction: the rain's speed against the face, so the nose fills faster at speed and nothing lands under cover),
//! then a new one takes a new place in its cell.

use glam::Vec3;
use motor_sim::session::{Race, Weather};
use std::collections::VecDeque;

motor_tune::tunable! {
    /// Remaster rain: how wet the paint gets in light rain (heavy rain is 1): fewer water beads, less sheen.
    /// range: 0..1
    /// area: Graphics/Rain
    CAR_WET_LIGHT: f32 = 0.6;
    /// Remaster rain: how fast the paint gets wet (after the weather turns wet in motorview's F11 switch; a wet race starts wet).
    /// range: 0..5
    /// unit: 1/s
    /// area: Graphics/Rain
    CAR_WET_RATE: f32 = 0.5;
    /// Remaster rain: how fast the paint dries once the weather is dry (motorview's F11 switch).
    /// range: 0..5
    /// unit: 1/s
    /// area: Graphics/Rain
    CAR_DRY_RATE: f32 = 0.2;
    /// Remaster rain, water beads on the cars (#201 phase 5b): the size of the medium beads' cell (a bead is 0.36 to 0.8 of it
    /// across; small beads' cells are 0.6 of it, big ones' 1.6, #655), so smaller makes finer water.
    /// range: 0.005..0.08
    /// unit: m
    /// area: Graphics/Rain
    pub CAR_BEAD_SIZE: f32 = 0.005;
    /// Remaster rain, water beads on the cars: the share of the cells holding a bead on fully wet paint (the sides and the
    /// glass keep 0.6 of it; light rain scales it by the paint's wetness).
    /// range: 0..1
    /// area: Graphics/Rain
    pub CAR_BEAD_AMOUNT: f32 = 0.2;
    /// Remaster rain, water beads on the cars (#770): how long a bead sits on a face the rain falls straight onto at its own
    /// speed (a standing car's roof) before a new one takes its place; a face the rain hits harder turns its beads over faster.
    /// range: 2..300
    /// unit: s
    /// area: Graphics/Rain
    pub CAR_BEAD_LIFE: f32 = 15.0;
    /// Remaster rain, water beads on the cars (#770): the slowest a face's beads turn over, as a share of the standing roof's
    /// rate (the sides of a standing car, which the rain only reaches as splashes).
    /// range: 0..1
    /// area: Graphics/Rain
    CAR_BEAD_RATE_MIN: f32 = 0.25;
    /// Remaster rain, water beads on the cars (#770): the fastest a face's beads turn over, in standing-roof rates (the nose
    /// at speed takes many times the roof's rain; more than this only flickers).
    /// range: 1..20
    /// area: Graphics/Rain
    CAR_BEAD_RATE_MAX: f32 = 4.0;
    /// Remaster rain, water beads on the cars (#770): the share of the rain that hits the nose which the top faces take as
    /// well (the bonnet and the windscreen lean into the wind).
    /// range: 0..1
    /// area: Graphics/Rain
    CAR_BEAD_TOP_FRONT: f32 = 0.25;
    /// Remaster rain, water beads on the cars (#770): how fast the rain falls, for what it puts on each face of a moving car.
    /// range: 1..20
    /// unit: m/s
    /// area: Graphics/Rain
    CAR_RAIN_FALL: f32 = 9.0;
    /// Remaster rain: mud a car gathers per second with all four wheels on grass or gravel at `CAR_DIRT_SPEED` or faster.
    /// range: 0..1
    /// unit: 1/s
    /// area: Graphics/Rain
    CAR_DIRT_SOFT: f32 = 0.08;
    /// Remaster rain: from this speed the mud off grass and gravel builds at its full rate (slower, less).
    /// range: 1..60
    /// unit: m/s
    /// area: Graphics/Rain
    CAR_DIRT_SPEED: f32 = 20.0;
    /// Remaster rain: mud a car gathers per second inside the middle of another car's full spray (`SPRAY_CONE_*`).
    /// range: 0..0.5
    /// unit: 1/s
    /// area: Graphics/Rain
    CAR_DIRT_SPRAY: f32 = 0.025;
    /// Remaster rain: share of its mud the rain washes off a car per second, so the mud settles where gathering and washing
    /// meet (a car that follows another all the time ends up at about its spray gain / this).
    /// range: 0..0.2
    /// unit: 1/s
    /// area: Graphics/Rain
    CAR_DIRT_WASH: f32 = 0.02;
    /// Remaster rain: a car's spray reaches as far behind it as it travels in this time (dirt on the cars behind; phase 6's
    /// camera droplets).
    /// range: 0..4
    /// unit: s
    /// area: Graphics/Rain
    SPRAY_CONE_TIME: f32 = 4.0;
    /// Remaster rain: the spray cone's radius at the car's rear.
    /// range: 0..5
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_CONE_R0: f32 = 3.2;
    /// Remaster rain: the spray cone's radius at its far end.
    /// range: 0..8
    /// unit: m
    /// area: Graphics/Rain
    SPRAY_CONE_R1: f32 = 3.0;
    /// Remaster rain, camera droplets (#201 phase 6): how fast the lens wets per second inside the middle of another
    /// car's full spray.
    /// range: 0..5
    /// unit: 1/s
    /// area: Graphics/Rain
    LENS_SPRAY_GAIN: f32 = 1.07;
    /// Remaster rain, camera droplets: how fast the lens dries per second (the drops slide off and the wind takes them).
    /// range: 0..2
    /// unit: 1/s
    /// area: Graphics/Rain
    LENS_DRY_RATE: f32 = 0.15;
    /// Remaster rain, camera droplets: the least wet the lens is in heavy rain from the chase and far chase cameras: the
    /// drops the rain itself always keeps on the lens (#201 phase 6c: new drops come at this share of the `LENS_RATE_*`, so
    /// about 140 small, 14 medium and 6 big drops are on a 16:9 screen at speed, as in the reference clip with 0.45; the default
    /// is tuned by eye to a wetter lens; 1 = a full spray).
    /// range: 0..1
    /// area: Graphics/Rain
    LENS_BASE_CHASE: f32 = 0.802;
    /// Remaster rain, camera droplets: the same for the bumper and in-car cameras, which sit in the weather.
    /// range: 0..1
    /// area: Graphics/Rain
    LENS_BASE_INCAR: f32 = 0.55;
    /// Remaster rain, camera droplets: light rain's share of the least wetness (heavy rain is 1).
    /// range: 0..1
    /// area: Graphics/Rain
    LENS_LIGHT: f32 = 0.5;
    /// Remaster rain, camera droplets: how high the mist rises over the road. A camera under this height over another car's
    /// spray cone is in the spray by its distance along and across the cone; its height is not counted (the chase camera
    /// sits about 2 m up, over the cone's axis).
    /// range: 0..8
    /// unit: m
    /// area: Graphics/Rain
    LENS_SPRAY_HEIGHT: f32 = 3.5;
    /// Remaster rain, camera droplets (#201 phase 6c): new small drops (7-14 px across at 1080p) per second on a 16:9 screen
    /// with a fully wet lens (the wetness scales it). They drift slowly and dry away after `LENS_SMALL_LIFE`.
    /// range: 0..800
    /// unit: 1/s
    /// area: Graphics/Rain
    LENS_RATE_SMALL: f32 = 250.0;
    /// Remaster rain, camera droplets: new medium drops (18-30 px across at 1080p) per second, as `LENS_RATE_SMALL`. The wind
    /// takes them all the way off the screen.
    /// range: 0..50
    /// unit: 1/s
    /// area: Graphics/Rain
    LENS_RATE_MEDIUM: f32 = 12.0;
    /// Remaster rain, camera droplets: new big drops (36-54 px across at 1080p) per second, as `LENS_RATE_MEDIUM`.
    /// range: 0..20
    /// unit: 1/s
    /// area: Graphics/Rain
    LENS_RATE_BIG: f32 = 5.0;
    /// Remaster rain, camera droplets: a small drop's mean life (each lives 0.7 to 1.3 times it, fading over its second half).
    /// range: 0.2..5
    /// unit: s
    /// area: Graphics/Rain
    LENS_SMALL_LIFE: f32 = 1.25;
    /// Remaster rain, camera droplets: how hard the wind pushes the drops out from the middle of the screen. A medium or big
    /// drop moves this x the car's speed (m/s) x its distance from the flow's centre per second, so it speeds up on its way
    /// out: at 210 km/h and the default about 0.44 times its distance (a drop at the side edge of a 1080p screen: 420 px/s).
    /// range: 0..0.03
    /// unit: 1/m
    /// area: Graphics/Rain
    LENS_FLOW: f32 = 0.0076;
    /// Remaster rain, camera droplets: the wind pushes a drop near the flow's centre as if it were this far out (screen
    /// heights), so no drop sticks in the middle.
    /// range: 0..0.5
    /// area: Graphics/Rain
    LENS_FLOW_MIN: f32 = 0.12;
    /// Remaster rain, camera droplets: a new drop sits 0.1 to 0.3 s, then the wind's push on it grows to full over this time.
    /// range: 0..3
    /// unit: s
    /// area: Graphics/Rain
    LENS_RAMP: f32 = 0.9;
    /// Remaster rain, camera droplets: the share of the wind's push a small drop feels (medium and big drops 1).
    /// range: 0..1
    /// area: Graphics/Rain
    LENS_SMALL_FLOW: f32 = 0.25;
    /// Remaster rain, camera droplets: the share of the wind's push on a drop moving up the screen (sideways and down 1).
    /// range: 0..1
    /// area: Graphics/Rain
    LENS_UP: f32 = 0.6;
    /// Remaster rain, camera droplets: under this speed no wind moves the drops (they gather and the big ones run down)...
    /// range: 0..30
    /// unit: m/s
    /// area: Graphics/Rain
    LENS_WIND_LO: f32 = 4.0;
    /// Remaster rain, camera droplets: ...from this speed on the wind alone moves them.
    /// range: 0..60
    /// unit: m/s
    /// area: Graphics/Rain
    LENS_WIND_HI: f32 = 14.0;
    /// Remaster rain, camera droplets: how fast a big drop runs down the lens with no wind (1080p px per second; a smaller
    /// one by the square of its size, so small drops stay).
    /// range: 0..300
    /// unit: px/s
    /// area: Graphics/Rain
    LENS_FALL: f32 = 60.0;
    /// Remaster rain, camera droplets: a drop dries away (fading over the last second) after this many seconds without wind,
    /// so a standing car's lens does not fill up.
    /// range: 1..60
    /// unit: s
    /// area: Graphics/Rain
    LENS_STILL_LIFE: f32 = 8.0;
}

// REMASTER rain camera droplets (#201 phase 6c) [design choice]: the lens's frame is the screen's: screen heights from its
// middle, y down. The drops are born across LENS_AREA_X either side (wider than a 21:9 screen) and 0.5 up and down, so the
// simulation does not depend on the window up to 21:9. #703: a wider window (32:9) widens the area to its own edge plus
// LENS_EDGE (`Lens::area_x`), so its sides get drops too.
const LENS_AREA_X: f32 = 1.25;
// past the screen's side edge (screen heights): more than the biggest drop's reach (27 px of 1080, x 1.25 long, x 1.08 wobble)
const LENS_EDGE: f32 = 0.05;
// the wind's flow centre, below (+) or above (-) the screen's middle in screen heights [O] rain-road.mp4: 26 px above at 1080p
const LENS_CENTRE_Y: f32 = -0.025;
// a new drop appears over this many seconds (a splash, not a fade)
const LENS_POP: f32 = 0.05;
// the most drops on the lens at once (a standing car in full spray stays under it)
const LENS_MAX: usize = 1024;
// a lens that first gets wet runs this many seconds at once, so a wet race never starts with a bare lens
const LENS_PREROLL: f32 = 2.5;
// the longest step the drops take (a longer frame takes several)
const LENS_STEP: f32 = 1.0 / 30.0;
// the radius range of a small, medium and big drop (1080p px; most near the small end of their range)
const LENS_RAD: [[f32; 2]; 3] = [[3.5, 7.0], [9.0, 15.0], [18.0, 27.0]];

/// History of the mud: one sample a second, back to this many seconds (a seek further back starts clean).
const HIST_SECS: usize = 1200;

/// The rain doses wrap at this many bead lives (the shader hashes a bead's generation: one visible change in 4096 lives).
const DOSE_WRAP: f32 = 4096.0;

/// The directions a car's faces look in, in its own frame (x right, y up, z forward): right, left, top, front, rear
/// (`CarGrime::dose`).
const FACES: [Vec3; 5] = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::Z, Vec3::NEG_Z];

/// How wet (0..1) and how dirty (0..1) one car is, and what the rain has put on its faces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CarGrime {
    pub wet: f32,
    pub dirt: f32,
    /// the rain's velocity as the car meets it, in the car's own frame (m/s; x right, y up, z forward)
    pub air: Vec3,
    /// how much of the rain reaches the car (0 dry weather or under cover .. 1 heavy rain in the open)
    pub rain: f32,
    /// the rain each face direction has taken (`FACES`), in bead lives, 0..`DOSE_WRAP` (look only: a seek leaves it)
    pub dose: [f32; 5],
    /// the air's velocity over the body, the car's frame (m/s; `-vel`): the running drops' shear (`carwater.rs`)
    pub wind: Vec3,
    /// how fast each face takes rain (`bead_rates`: right, left, top, front, rear), standing-roof rates
    pub rates: [f32; 5],
}

/// How fast the beads of the faces (`FACES`) turn over in rain that meets the car at `air` (m/s, the car's frame) and falls at
/// `fall` m/s, in standing-roof rates: the rain's speed against each face over `fall`, the top with `top_front` of the
/// front's, each between `min` and `max`.
pub fn bead_rates(air: Vec3, fall: f32, top_front: f32, min: f32, max: f32) -> [f32; 5] {
    let fall = fall.max(0.1);
    let mut r = FACES.map(|f| (-f.dot(air)).max(0.0) / fall);
    r[2] += top_front.max(0.0) * r[3];
    r.map(|x| x.clamp(min.max(0.0), max.max(min.max(0.0))))
}

/// The spray behind one car (game space): a cone from `apex` (the car's rear) along `dir`, `len` long, its radius
/// growing from `r0` to `r1`, at `strength` (the spray share, `fx::spray_share`).
#[derive(Clone, Copy, Debug)]
pub struct SprayCone {
    /// the racer that sprays
    pub car: usize,
    pub apex: Vec3,
    pub dir: Vec3,
    pub len: f32,
    pub r0: f32,
    pub r1: f32,
    pub strength: f32,
}

impl SprayCone {
    /// How much spray reaches a camera at `eye` (game space): `strength_at` the point on the cone's axis height under or over
    /// it, none above `LENS_SPRAY_HEIGHT` over the cone's apex (the mist is low) or below it.
    pub fn strength_at_lens(&self, eye: Vec3) -> f32 {
        let up = eye.y - self.apex.y;
        if !(-0.5..=LENS_SPRAY_HEIGHT.get()).contains(&up) {
            return 0.0;
        }
        self.strength_at(Vec3::new(eye.x, self.apex.y, eye.z))
    }

    /// How much spray reaches `p` (game space), 0..strength: strongest at the axis next to the car, fading along the cone
    /// and towards its edge.
    pub fn strength_at(&self, p: Vec3) -> f32 {
        let d = p - self.apex;
        let along = d.dot(self.dir);
        if along <= 0.0 || along >= self.len {
            return 0.0;
        }
        let t = along / self.len;
        let r = self.r0 + (self.r1 - self.r0) * t;
        let off = (d - self.dir * along).length();
        if off >= r {
            return 0.0;
        }
        let edge = (off / r.max(1e-3)).clamp(0.0, 1.0);
        self.strength * (1.0 - t) * (1.0 - edge * edge)
    }
}

/// REMASTER rain (#201 phases 6, 6c) [design choice]: the camera's lens and the water drops on it. `wet` (0..1) gains from
/// the spray of the cars ahead (`LENS_SPRAY_GAIN` x the cone strength at the camera) and from the rain itself down to a
/// floor (`LENS_BASE_*`), and dries at `LENS_DRY_RATE`; new drops come at that share of the `LENS_RATE_*`. The drops
/// (phase 6c, after rain-road.mp4, 09-remaster 9.47.6): small ones drift slowly and dry away, medium and big ones sit a
/// moment and then the wind takes them out from the middle of the screen, faster the further out they are and the faster
/// the car, all the way off the edge. lens.wgsl draws them (`instances`). Render-side like the cars' grime: the sim,
/// recordings and rewinds never see it.
#[derive(Clone, Debug, Default)]
pub struct Lens {
    pub wet: f32,
    /// motorview `--cam-wet`: this wetness whatever the weather and the camera
    pub force: Option<f32>,
    drops: Vec<LensDropState>,
    /// the births owed per size class (fractions carry over)
    owed: [f32; 3],
    /// Watcom's LCG (as fx.rs), so a headless shot's drops repeat
    seed: u32,
    /// the drops' running number
    next: u32,
    /// set once the lens got its first drops (`LENS_PREROLL`)
    primed: bool,
    /// #703: the window's width / height, set by the host before each step (0: 16:9 or narrower; `area_x`)
    pub aspect: f32,
}

/// One drop on the lens (`Lens`): where it is and how it is shaped, in the lens's frame (`LENS_AREA_X`).
#[derive(Clone, Copy, Debug)]
struct LensDropState {
    /// its running number (the tests follow a drop by it)
    #[allow(dead_code)]
    id: u32,
    /// 0 small, 1 medium, 2 big
    size: usize,
    pos: glam::Vec2,
    /// screen heights
    rad: f32,
    age: f32,
    /// seconds without wind (`LENS_STILL_LIFE`)
    still: f32,
    /// a small drop's life
    life: f32,
    /// how long it sits before the wind takes it
    hold: f32,
    /// the way out for a drop born on the flow's centre
    out: glam::Vec2,
    seed: f32,
    aspect: f32,
    turn: f32,
}

impl LensDropState {
    /// Its radius and opacity now: popping in, a small one shrinking a little as it fades, any fading after
    /// `LENS_STILL_LIFE` without wind.
    fn look(&self) -> (f32, f32) {
        let pop = (self.age / LENS_POP).clamp(0.0, 1.0);
        let dry = if self.size == 0 { smooth(0.5 * self.life, self.life, self.age) } else { 0.0 };
        let still = LENS_STILL_LIFE.get();
        let stale = smooth(still - 1.0, still, self.still);
        (self.rad * (1.0 - 0.25 * dry), pop * (1.0 - dry) * (1.0 - stale))
    }
}

/// GLSL's smoothstep
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Lens {
    /// The least wetness the weather leaves on the lens: none in a dry race, `LENS_BASE_INCAR` from the bumper and in-car
    /// cameras and `LENS_BASE_CHASE` from the others in heavy rain, `LENS_LIGHT` times that in light rain.
    pub fn floor(cam: crate::drive::CamMode, weather: Weather) -> f32 {
        let base = if cam.hides_car() { LENS_BASE_INCAR.get() } else { LENS_BASE_CHASE.get() };
        match weather {
            Weather::Dry => 0.0,
            Weather::LightRain => base * LENS_LIGHT.get(),
            Weather::Rain => base,
        }
        .clamp(0.0, 1.0)
    }

    /// One step of `dt` seconds with the camera in `exposure` (0..1, `Session::camera_spray`) of another car's spray, the
    /// followed car at `speed` (m/s: the wind on the drops).
    pub fn step(&mut self, dt: f32, exposure: f32, floor: f32, speed: f32) {
        let rate = LENS_SPRAY_GAIN.get() * exposure.clamp(0.0, 1.0) - LENS_DRY_RATE.get();
        self.wet = (self.wet + rate * dt).clamp(floor, 1.0);
        let wet = self.force.unwrap_or(self.wet).clamp(0.0, 1.0);
        if wet > 0.0 && !self.primed {
            self.primed = true;
            for _ in 0..(LENS_PREROLL / LENS_STEP) as usize {
                self.drops_step(LENS_STEP, wet, speed);
            }
        }
        let mut left = dt.max(0.0);
        while left > 1e-6 {
            let h = left.min(LENS_STEP);
            self.drops_step(h, wet, speed);
            left -= h;
        }
    }

    /// A new race: a dry lens, no drops.
    pub fn clean(&mut self) {
        let (force, aspect) = (self.force, self.aspect);
        *self = Lens { force, aspect, ..Default::default() };
    }

    /// The drops to draw (lens.wgsl `vs_drop`), oldest first; none on a dry lens.
    pub fn instances(&self) -> Vec<crate::render::LensDrop> {
        self.drops
            .iter()
            .filter_map(|d| {
                let (rad, alpha) = d.look();
                (alpha > 0.0).then_some(crate::render::LensDrop { a: [d.pos.x, d.pos.y, rad, alpha], b: [d.seed, d.aspect, d.turn, 0.0] })
            })
            .collect()
    }

    /// The birth area's half width in screen heights: `LENS_AREA_X`, or out to past the side edge of a wider window (#703).
    fn area_x(&self) -> f32 {
        LENS_AREA_X.max(self.aspect * 0.5 + LENS_EDGE)
    }

    /// 0..1, Watcom's `rand` (fx.rs)
    fn rnd(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
        ((self.seed >> 16) & 0x7fff) as f32 / 32768.0
    }

    /// The drops move `h` seconds on (wind, or running down when slow), the ones that left or dried go, new ones come at the
    /// wetness `wet`.
    fn drops_step(&mut self, h: f32, wet: f32, speed: f32) {
        let (lo, hi) = (LENS_WIND_LO.get(), LENS_WIND_HI.get());
        let wind = smooth(lo.min(hi - 1e-3), hi, speed);
        let k = LENS_FLOW.get().max(0.0) * speed.max(0.0);
        let (rmin, ramp, up) = (LENS_FLOW_MIN.get().max(0.0), LENS_RAMP.get().max(0.0), LENS_UP.get());
        let small_flow = LENS_SMALL_FLOW.get();
        let fall = LENS_FALL.get().max(0.0) / 1080.0;
        let big = LENS_RAD[2][1] / 1080.0;
        let centre = glam::Vec2::new(0.0, LENS_CENTRE_Y);
        for d in &mut self.drops {
            d.age += h;
            d.still += h * (1.0 - wind);
            // the wind: out from the flow's centre, faster further out, building up once the drop has sat its moment
            let rel = d.pos - centre;
            let r = rel.length();
            let dir = if r > 1e-4 { rel / r } else { d.out };
            let push = smooth(d.hold, d.hold + ramp, d.age) * if d.size == 0 { small_flow } else { 1.0 };
            let mut v = dir * (k * r.max(rmin) * push);
            if v.y < 0.0 {
                v.y *= up;
            }
            // no wind: the bigger drops run down
            let run = glam::Vec2::new(0.0, fall * (d.rad / big).powi(2) * smooth(d.hold, d.hold + 0.3, d.age));
            d.pos += (v * wind + run * (1.0 - wind)) * h;
        }
        let still = LENS_STILL_LIFE.get();
        let area_x = self.area_x();
        self.drops.retain(|d| (d.size != 0 || d.age < d.life) && d.still < still && d.pos.x.abs() < area_x + d.rad && d.pos.y.abs() < 0.5 + d.rad);
        // births: the class's rate on a 16:9 screen, over the wider birth area; the cap grows with the area (#703)
        let area = 2.0 * area_x / (16.0 / 9.0);
        let most = (LENS_MAX as f32 * area_x / LENS_AREA_X) as usize;
        let rates = [LENS_RATE_SMALL.get(), LENS_RATE_MEDIUM.get(), LENS_RATE_BIG.get()];
        for (size, rate) in rates.into_iter().enumerate() {
            let jitter = 0.5 + self.rnd();
            self.owed[size] += rate.max(0.0) * wet * area * h * jitter;
            while self.owed[size] >= 1.0 {
                self.owed[size] -= 1.0;
                if self.drops.len() < most {
                    let d = self.new_drop(size);
                    self.drops.push(d);
                }
            }
        }
    }

    /// A new drop of `size` anywhere in the birth area.
    fn new_drop(&mut self, size: usize) -> LensDropState {
        let [r0, r1] = LENS_RAD[size];
        let rad = (r0 + (r1 - r0) * self.rnd().powf(1.5)) / 1080.0;
        let pos = glam::Vec2::new((self.rnd() * 2.0 - 1.0) * self.area_x(), self.rnd() - 0.5);
        let life = LENS_SMALL_LIFE.get().max(0.05) * (0.7 + 0.6 * self.rnd());
        let hold = 0.1 + 0.2 * self.rnd();
        let a = self.rnd() * std::f32::consts::TAU;
        let (seed, aspect, turn) = (self.rnd(), 1.0 + 0.25 * self.rnd(), self.rnd() * std::f32::consts::PI);
        self.next = self.next.wrapping_add(1);
        LensDropState { id: self.next, size, pos, rad, age: 0.0, still: 0.0, life, hold, out: glam::Vec2::new(a.cos(), a.sin()), seed, aspect, turn }
    }
}

/// The spray cones of every car throwing spray: a wet race, a rear wheel on paved ground open to the rain, faster than
/// `SPRAY_MIN_SPEED`. Pointed against the car's travel; drawn positions (`view_pose`). None in a dry race. #736: as
/// strong as the road under the car's rear wheels is open to the sky (`fx::wet_road_open`).
pub fn spray_cones(race: &Race) -> Vec<SprayCone> {
    if !race.world.wet {
        return Vec::new();
    }
    let (time, r0, r1) = (SPRAY_CONE_TIME.get().max(0.0), SPRAY_CONE_R0.get().max(0.0), SPRAY_CONE_R1.get().max(0.0));
    race.racers
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let vel = r.car.world_vel();
            let speed = vel.length();
            let share = crate::fx::spray_share(speed)?;
            // REMASTER #560: a network car skips the car step, so its wheels' ground is looked up here (as `record_film`)
            let net = r.net.is_some();
            let mats = if net { r.car.ground_mats(&race.world) } else { r.car.wheel_mat };
            let v = race.view_pose(i);
            // the most open of the rear wheels on paved ground: none there, or both under cover, throw no spray
            let open = (2..4)
                .filter(|&w| (net || r.car.wheel_contact[w]) && mats[w].and_then(|m| race.world.materials.get(m)).is_some_and(|m| m.paved))
                .map(|w| crate::fx::wet_road_open(&race.world, crate::drive::wheel_contact_at(&r.car.p, &v, w)))
                .fold(0.0, f32::max);
            if open <= 0.0 {
                return None;
            }
            let strength = share * open;
            let back = r.car.p.corners.iter().map(|c| c.z).fold(0.0, f32::min);
            Some(SprayCone { car: i, apex: v.pos + v.rot * Vec3::new(0.0, 0.0, back), dir: -vel / speed, len: speed * time, r0, r1, strength })
        })
        .collect()
}

/// Every racer's wet and mud, with the mud's history for seeks.
#[derive(Default)]
pub struct Grime {
    cars: Vec<CarGrime>,
    /// (sim seconds, each car's mud), one a second, oldest first
    hist: VecDeque<(f32, Vec<f32>)>,
    /// the first step sets the paint as wet as the weather (the cars stood on the grid in the rain)
    started: bool,
    /// motorview `--car-grime`: every car at these values, whatever the race does
    pub force: Option<[f32; 2]>,
    /// motorview `--car-air`: every car meets the rain as if it drove this fast along its nose (m/s), whatever it does
    pub force_air: Option<f32>,
}

impl Grime {
    /// How wet the weather makes the paint.
    fn target(w: Weather) -> f32 {
        match w {
            Weather::Dry => 0.0,
            Weather::LightRain => CAR_WET_LIGHT.get().clamp(0.0, 1.0),
            Weather::Rain => 1.0,
        }
    }

    /// One step of `dt` seconds, the session's clock at `now`.
    pub fn step(&mut self, dt: f32, now: f32, race: &Race) {
        let n = race.racers.len();
        self.cars.resize(n, CarGrime::default());
        let target = Self::target(race.weather());
        if !self.started {
            self.started = true;
            self.cars.iter_mut().for_each(|c| c.wet = target);
        }
        let (up, down) = (CAR_WET_RATE.get().max(0.0) * dt, CAR_DRY_RATE.get().max(0.0) * dt);
        for c in &mut self.cars {
            c.wet = if c.wet < target { (c.wet + up).min(target) } else { (c.wet - down).max(target) };
        }
        // #770: what the rain puts on each face: its speed against the face as the car meets it, none under cover
        // (`fx::wet_road_open`, as the wheel spray), less in light rain
        let (fall, life) = (CAR_RAIN_FALL.get().max(0.1), CAR_BEAD_LIFE.get().max(0.1));
        let (top_front, min, max) = (CAR_BEAD_TOP_FRONT.get(), CAR_BEAD_RATE_MIN.get(), CAR_BEAD_RATE_MAX.get());
        for (i, (r, c)) in race.racers.iter().zip(&mut self.cars).enumerate() {
            let v = race.view_pose(i);
            let vel = self.force_air.map_or(r.car.world_vel(), |s| v.rot * Vec3::Z * s);
            c.air = v.rot.transpose() * (Vec3::new(0.0, -fall, 0.0) - vel);
            c.rain = if target > 0.0 { target * crate::fx::wet_road_open(&race.world, v.pos) } else { 0.0 };
            let rates = bead_rates(c.air, fall, top_front, min, max);
            c.rates = rates;
            c.wind = v.rot.transpose() * -vel;
            for (d, rate) in c.dose.iter_mut().zip(rates) {
                *d = (*d + rate * c.rain * dt / life).rem_euclid(DOSE_WRAP);
            }
        }
        // mud only in a wet race (#201 phase 5: the user's choice); a dry race keeps it as it is
        if !race.world.wet {
            return;
        }
        let cones = spray_cones(race);
        let (soft_rate, full, spray_rate, wash) = (CAR_DIRT_SOFT.get(), CAR_DIRT_SPEED.get().max(0.1), CAR_DIRT_SPRAY.get(), CAR_DIRT_WASH.get());
        for (i, (r, c)) in race.racers.iter().zip(&mut self.cars).enumerate() {
            // the share of the wheels in contact with grass or gravel (as the grass trail finds them)
            let net = r.net.is_some();
            let mats = if net { r.car.ground_mats(&race.world) } else { r.car.wheel_mat };
            let soft = (0..4).filter(|&w| (net || r.car.wheel_contact[w]) && mats[w].and_then(|m| race.world.materials.get(m)).is_some_and(motor_sim::world::Material::soft)).count() as f32 / 4.0;
            let speed = (r.car.world_vel().length() / full).min(1.0);
            let pos = race.view_pose(i).pos;
            let spray = cones.iter().filter(|k| k.car != i).map(|k| k.strength_at(pos)).fold(0.0, f32::max);
            c.dirt = (c.dirt + (soft_rate * soft * speed + spray_rate * spray - wash * c.dirt) * dt).clamp(0.0, 1.0);
        }
        if self.hist.back().is_none_or(|h| now - h.0 >= 1.0) {
            self.hist.push_back((now, self.cars.iter().map(|c| c.dirt).collect()));
            if self.hist.len() > HIST_SECS {
                self.hist.pop_front();
            }
        }
    }

    /// The clock went back to `now` (a seek): the mud as it was then (clean before the first sample).
    pub fn seek(&mut self, now: f32) {
        while self.hist.back().is_some_and(|h| h.0 > now) {
            self.hist.pop_back();
        }
        let at = self.hist.back().map(|h| h.1.clone());
        for (k, c) in self.cars.iter_mut().enumerate() {
            c.dirt = at.as_ref().and_then(|d| d.get(k).copied()).unwrap_or(0.0);
        }
    }

    /// A new race (a restart): clean cars, wet as the weather from the next step.
    pub fn clean(&mut self) {
        self.cars.clear();
        self.hist.clear();
        self.started = false;
    }

    /// Per racer (grid slot) its wet, mud and rain doses for the renderer (`Frame::car_grime`); `force` (wet and mud) when set.
    pub fn values(&self) -> Vec<CarGrime> {
        match self.force {
            Some([wet, dirt]) => (0..self.cars.len().max(1)).map(|i| CarGrime { wet, dirt, ..self.car(i) }).collect(),
            None => self.cars.clone(),
        }
    }

    /// One racer's values (tests, `--dump`).
    pub fn car(&self, i: usize) -> CarGrime {
        self.cars.get(i).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #770: a standing car's roof takes the rain, its sides the floor; at speed the nose takes the most, the top a share of
    /// it, the tail none.
    #[test]
    fn rain_meets_the_faces_of_a_standing_and_a_fast_car() {
        let [right, left, top, front, rear] = bead_rates(Vec3::new(0.0, -9.0, 0.0), 9.0, 0.25, 0.25, 4.0);
        assert_eq!((right, left, top, front, rear), (0.25, 0.25, 1.0, 0.25, 0.25));
        // 27 m/s along the nose (z forward): the rain comes at the car from the front
        let [right, _, top, front, rear] = bead_rates(Vec3::new(0.0, -9.0, -27.0), 9.0, 0.25, 0.25, 4.0);
        assert_eq!((right, top, front, rear), (0.25, 1.75, 3.0, 0.25));
        assert_eq!(bead_rates(Vec3::new(0.0, -9.0, -90.0), 9.0, 0.25, 0.25, 4.0)[3], 4.0, "capped");
    }

    #[test]
    fn cone_is_strong_behind_and_empty_beside() {
        let k = SprayCone { car: 0, apex: Vec3::ZERO, dir: Vec3::NEG_Z, len: 30.0, r0: 1.5, r1: 3.0, strength: 1.0 };
        assert!(k.strength_at(Vec3::new(0.0, 0.0, -3.0)) > 0.8);
        assert!(k.strength_at(Vec3::new(0.0, 0.0, -20.0)) < k.strength_at(Vec3::new(0.0, 0.0, -5.0)));
        assert_eq!(k.strength_at(Vec3::new(4.0, 0.0, -3.0)), 0.0);
        assert_eq!(k.strength_at(Vec3::new(0.0, 0.0, 3.0)), 0.0);
        assert_eq!(k.strength_at(Vec3::new(0.0, 0.0, -31.0)), 0.0);
        // a camera 2 m up behind the car is in the mist, 6 m up it is not
        assert!(k.strength_at(Vec3::new(0.0, 2.0, -6.0)) < 0.5 * k.strength_at_lens(Vec3::new(0.0, 2.0, -6.0)).max(1e-3));
        assert!(k.strength_at_lens(Vec3::new(0.0, 2.0, -6.0)) > 0.6);
        assert_eq!(k.strength_at_lens(Vec3::new(0.0, 6.0, -6.0)), 0.0);
    }

    /// The lens wets in spray, dries out of it, and never falls under the weather's floor (the bumper and in-car cameras share
    /// one floor).
    #[test]
    fn lens_wets_in_spray_and_dries_to_its_floor() {
        use crate::drive::CamMode;
        let floor = Lens::floor(CamMode::Chase, Weather::Rain);
        assert!(floor > 0.0 && Lens::floor(CamMode::InCar, Weather::Rain) > 0.0);
        // #201 phase 6b: the rain always keeps drops on the lens, light rain too
        assert!(floor >= 0.2 && Lens::floor(CamMode::Chase, Weather::LightRain) >= 0.1, "{floor}");
        assert_eq!(Lens::floor(CamMode::Bumper, Weather::Rain), Lens::floor(CamMode::InCar, Weather::Rain));
        assert!(Lens::floor(CamMode::Chase, Weather::LightRain) < floor);
        assert_eq!(Lens::floor(CamMode::Chase, Weather::Dry), 0.0);
        let mut l = Lens::default();
        for _ in 0..60 {
            l.step(1.0 / 60.0, 1.0, floor, 50.0);
        }
        assert!(l.wet > 0.5, "a second in full spray: {}", l.wet);
        for _ in 0..60 * 30 {
            l.step(1.0 / 60.0, 0.0, floor, 50.0);
        }
        assert_eq!(l.wet, floor, "out of the spray it dries down to the rain's floor");
        for _ in 0..60 * 30 {
            l.step(1.0 / 60.0, 0.0, 0.0, 50.0);
        }
        assert_eq!(l.wet, 0.0, "a dry race dries it completely");
        for _ in 0..60 * 30 {
            l.step(1.0 / 60.0, 1.0, 0.0, 50.0);
        }
        assert_eq!(l.wet, 1.0, "never over 1");
    }

    /// in sight on a 16:9 screen
    fn on_screen(d: &LensDropState) -> bool {
        d.pos.x.abs() < 8.0 / 9.0 + d.rad && d.pos.y.abs() < 0.5 + d.rad
    }

    /// whole and clear of a 16:9 screen's edges
    fn inside(d: &LensDropState) -> bool {
        d.pos.x.abs() < 8.0 / 9.0 - d.rad - 0.02 && d.pos.y.abs() < 0.5 - d.rad - 0.02
    }

    /// #201 phase 6c (rain-road.mp4): at speed the small drops dry away on the screen within two seconds, the medium and
    /// big ones leave it whole; at the rain's floor about 160 are in sight.
    #[test]
    fn small_drops_dry_and_the_wind_takes_the_others_off_the_screen() {
        use std::collections::HashMap;
        let floor = Lens::floor(crate::drive::CamMode::Chase, Weather::Rain);
        let mut l = Lens::default();
        let mut seen: HashMap<u32, LensDropState> = HashMap::new();
        let (mut small, mut bigger, mut counts) = (0, 0, Vec::new());
        for i in 0..60 * 30 {
            l.step(1.0 / 60.0, 0.0, floor, 58.0);
            let now: HashMap<u32, LensDropState> = l.drops.iter().map(|d| (d.id, *d)).collect();
            for (id, d) in &seen {
                if now.contains_key(id) {
                    continue;
                }
                let (_, alpha) = d.look();
                if d.size == 0 {
                    if inside(d) {
                        assert!(d.age < 2.0 && alpha < 0.1, "a small drop went at {:?}, age {:.2}, opacity {alpha:.2}", d.pos, d.age);
                        small += 1;
                    }
                } else {
                    assert!(!inside(d), "drop {} (size {}) went on the screen at {:?}", id, d.size, d.pos);
                    assert!(alpha > 0.99, "drop {} (size {}) faded ({alpha:.2})", id, d.size);
                    bigger += 1;
                }
            }
            if i > 60 * 5 {
                counts.push(l.drops.iter().filter(|d| on_screen(d)).count());
            }
            seen = now;
        }
        assert!(small > 500 && bigger > 50, "{small} small and {bigger} bigger drops ended");
        let mean = counts.iter().sum::<usize>() as f32 / counts.len() as f32;
        assert!((220.0..330.0).contains(&mean), "{mean:.0} drops in sight at the rain's floor");
    }

    /// #703: a 32:9 window gets drops out to its side edges; up to 21:9 the drops are the same as with no aspect set.
    #[test]
    fn a_wider_window_widens_the_lens_area_only_past_21_9() {
        let floor = Lens::floor(crate::drive::CamMode::Chase, Weather::Rain);
        let run = |aspect: f32| {
            let mut l = Lens { aspect, ..Default::default() };
            for _ in 0..60 * 10 {
                l.step(1.0 / 60.0, 0.0, floor, 58.0);
            }
            l
        };
        let base = run(0.0).instances();
        for aspect in [4.0 / 3.0, 16.0 / 9.0, 2560.0 / 1080.0, 3440.0 / 1440.0, 3840.0 / 1600.0] {
            assert_eq!(run(aspect).instances(), base, "aspect {aspect:.3}");
        }
        let wide = run(32.0 / 9.0);
        let edge = 16.0 / 9.0;
        assert!(wide.drops.iter().any(|d| d.pos.x.abs() > 1.25 + 0.1), "no drops past 1.25 at 32:9");
        // the outer bands (the last 0.3 screen heights either side) are about as full as the middle
        let band = |l: &Lens, lo: f32, hi: f32| l.drops.iter().filter(|d| (lo..hi).contains(&d.pos.x.abs())).count() as f32 / (hi - lo);
        let (outer, middle) = (band(&wide, edge - 0.3, edge), band(&wide, 0.0, 0.3));
        assert!(outer > 0.3 * middle, "outer band {outer:.0} against the middle {middle:.0} per screen height");
    }

    /// #201 phase 6c: standing, nothing blows away: the drops stay or run down, never past `LENS_MAX`; a dry lens gets
    /// none; the same steps make the same drops; a restart cleans the lens.
    #[test]
    fn standing_drops_run_down_and_a_dry_lens_stays_bare() {
        let floor = Lens::floor(crate::drive::CamMode::Chase, Weather::Rain);
        let (mut a, mut b) = (Lens::default(), Lens::default());
        for _ in 0..60 * 20 {
            let before: std::collections::HashMap<u32, glam::Vec2> = a.drops.iter().map(|d| (d.id, d.pos)).collect();
            a.step(1.0 / 60.0, 1.0, floor, 0.0);
            b.step(1.0 / 60.0, 1.0, floor, 0.0);
            for d in &a.drops {
                if let Some(p) = before.get(&d.id) {
                    assert!(d.pos.x == p.x && d.pos.y >= p.y, "a standing drop moved from {p:?} to {:?}", d.pos);
                }
            }
            assert!(a.drops.len() <= LENS_MAX);
        }
        assert!(!a.drops.is_empty());
        assert_eq!(a.instances(), b.instances(), "the same steps, the same drops");
        a.force = Some(0.5);
        a.clean();
        assert!(a.drops.is_empty() && a.wet == 0.0 && a.force == Some(0.5));
        let mut dry = Lens::default();
        for _ in 0..60 * 5 {
            dry.step(1.0 / 60.0, 0.0, 0.0, 50.0);
        }
        assert!(dry.instances().is_empty(), "a dry lens has no drops");
        let mut forced = Lens { force: Some(1.0), ..Default::default() };
        forced.step(1.0 / 60.0, 0.0, 0.0, 0.0);
        assert!(!forced.instances().is_empty(), "--cam-wet wets the lens at once (the pre-roll)");
    }

    #[test]
    fn seek_restores_the_mud_of_that_second() {
        let mut g = Grime { cars: vec![CarGrime { wet: 1.0, dirt: 0.5, ..Default::default() }], ..Default::default() };
        g.hist = VecDeque::from([(0.0, vec![0.0]), (1.0, vec![0.1]), (2.0, vec![0.3])]);
        g.seek(1.5);
        assert_eq!(g.car(0), CarGrime { wet: 1.0, dirt: 0.1, ..Default::default() });
        g.seek(-1.0);
        assert_eq!(g.car(0).dirt, 0.0);
    }
}
