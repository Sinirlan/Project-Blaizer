//! REMASTER per-track fog tuning [design choice, 17-fog-rework.md]: the Remaster haze needs hand-set
//! values per track (the track files can't tell a clear track from a foggy one: CueStart is 0.2-0.31
//! on all of them). A table in code gives the defaults; `<install>/remaster/fog/trackNN.fog` overrides
//! it and is written from the motorview F11 window. Distances are metres (the view-distance option
//! does not move the fog; the clip plane is guarded in the shader).

use crate::render::{DustZone, FogColour, FogTune, MAX_DUST_ZONES};
use std::path::{Path, PathBuf};

/// The code defaults per track (index = track number - 1). First Start = CueStart x ViewDistance and Full = ViewDistance of
/// the track [O], the rest guesses set from shots (phase 4); since #444 phase 8 the user's tuned F11 saves
/// (`remaster/fog/trackNN.fog` of 2026-10-27 to 11-23), so a fresh install gets the tuned haze.
const TABLE: [FogTune; 8] = [
    FogTune { start: 70.0, full: 500.0, opacity: 0.95, density: 0.33, height: 40.0, ..FogTune::BASE },  // 1 RedRock
    FogTune { start: 270.0, full: 410.0, opacity: 0.75, density: 0.03, height: 5.0, glow: 0.4, sky_haze: 0.0, shafts: 0.55, dust: 0.12, ..FogTune::BASE },  // 2 NolbyHills (clear sky; #839 sun beams in the tunnel)
    FogTune { start: 100.0, full: 310.0, opacity: 0.97, height: 60.0, brightness: 1.5, sky_haze: 1.0, lamps: 1.5, ..FogTune::BASE },  // 3 NeoCity (night: lifted)
    FogTune { start: 200.0, full: 600.0, opacity: 0.83, curve: 0.85, density: 0.08, height: 15.0, glow: 0.56, sky_haze: 0.25, ..FogTune::BASE },  // 4 Atlantika (no dust, #848: no tunnel; its roofed places are underpasses and overhangs)
    FogTune { start: 100.0, full: 500.0, opacity: 0.9, density: 0.1, height: 5.0, ..FogTune::BASE },  // 5 OkkunSpeedway (night)
    FogTune { start: 200.0, full: 450.0, density: 0.06, height: 10.0, dust: 0.05, dust_zones: OLYMPOS_ZONES, ..FogTune::BASE },  // 6 Olympos (clear sky; #839 sun beams in the tunnels)
    FogTune { start: 50.0, full: 219.0, density: 0.45, height: 5.0, tint: [0.5410086, 0.91944844, 0.5368455], glow: 0.95, anisotropy: 0.45, sky_haze: 0.35, lamps: 20.0, ..FogTune::BASE },  // 7 RuhrStadt
    FogTune { start: 100.0, full: 580.0, opacity: 0.75, density: 0.1, height: 40.0, brightness: 0.9, sky_haze: 0.42, lamps: 15.0, ..FogTune::BASE },  // 8 Goldbridge (night: lifted)
];

/// #839: Olympos' start straight (covered road x 80..174, z -636..-607 [O: assets/weather/shelter/track06.txt]): the
/// perforated canopy over the grid lets the sun through its holes, a flat haze at full dust; weakened there (user, 2026-12-06)
const OLYMPOS_ZONES: [DustZone; MAX_DUST_ZONES] = {
    let none = DustZone { at: [0.0; 3], radius: 0.0, factor: 1.0 };
    [DustZone { at: [127.0, -3.0, -621.0], radius: 60.0, factor: 0.35 }, none, none, none]
};

/// The table's values for `track` (the global default for an unknown track).
pub fn track_default(track: u32) -> FogTune {
    track.checked_sub(1).and_then(|i| TABLE.get(i as usize)).copied().unwrap_or_default()
}

pub fn path(root: &Path, track: u32) -> PathBuf {
    root.join(format!("remaster/fog/track{track:02}.fog"))
}

/// The fog of `track`: the table, then the keys of its file. Problems are reported.
pub fn load(root: &Path, track: u32) -> FogTune {
    let base = track_default(track);
    let p = path(root, track);
    let Ok(text) = std::fs::read_to_string(&p) else { return base };
    let (f, warnings) = from_text(&text, base);
    for w in warnings {
        log::warn!(target: "render", "{}: {w}", p.display());
    }
    f
}

/// `Key value` lines over `base`; `#` starts a comment. `Colour` takes `sky`, `track` or `R G B`
/// (0..1), `Tint` and `BeamTint` (#856) take `R G B`, every other key one number. A `# Motorhead fog v1` file is migrated:
/// its `Density` was per view distance (`base.full`), `GlowPower` has no equivalent and is dropped.
pub fn from_text(text: &str, base: FogTune) -> (FogTune, Vec<String>) {
    let (mut f, mut warnings) = (base, Vec::new());
    let v1 = text.lines().next().is_some_and(|l| l.contains("fog v1"));
    // a file's `DustZone` lines replace the table's zones (the first one clears them)
    let mut zones = 0;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let key = it.next().unwrap_or("").to_ascii_lowercase();
        let vals: Vec<f32> = it.clone().filter_map(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).collect();
        let one = vals.first().copied();
        let three = (vals.len() >= 3).then(|| [vals[0], vals[1], vals[2]]);
        let mut need = |what: &str| warnings.push(format!("line {}: '{line}' needs {what}", n + 1));
        match key.as_str() {
            "colour" | "color" => match (it.next().map(str::to_ascii_lowercase).as_deref(), three) {
                (Some("sky"), _) => f.colour = FogColour::Sky,
                (Some("track"), _) => f.colour = FogColour::Track,
                (_, Some(c)) => f.colour = FogColour::Rgb(c),
                _ => need("sky, track or R G B"),
            },
            "tint" => match three {
                Some(c) => f.tint = c,
                None => need("R G B"),
            },
            "beamtint" => match three {
                Some(c) => f.beam_tint = c,
                None => need("R G B"),
            },
            "dustzone" => match *vals.as_slice() {
                [x, y, z, r, k] if zones < MAX_DUST_ZONES => {
                    if zones == 0 {
                        f.dust_zones = [DustZone { at: [0.0; 3], radius: 0.0, factor: 1.0 }; MAX_DUST_ZONES];
                    }
                    f.dust_zones[zones] = DustZone { at: [x, y, z], radius: r.max(0.0), factor: k.max(0.0) };
                    zones += 1;
                }
                [_, _, _, _, _] => warnings.push(format!("line {}: more than {MAX_DUST_ZONES} DustZone lines", n + 1)),
                _ => need("X Y Z RADIUS FACTOR"),
            },
            "glowpower" => warnings.push(format!("line {}: GlowPower (fog v1) is dropped: the glow lobe is Anisotropy now", n + 1)),
            _ => {
                let Some(v) = one else {
                    need("a number");
                    continue;
                };
                match key.as_str() {
                    "start" => f.start = v,
                    "full" | "end" => f.full = v,
                    "opacity" => f.opacity = v,
                    "curve" => f.curve = v,
                    "density" => f.density = if v1 { v * 100.0 / base.full.max(1.0) } else { v },
                    "height" => f.height = v,
                    "brightness" => f.brightness = v,
                    "glow" => f.glow = v,
                    "anisotropy" => f.anisotropy = v,
                    "skyhaze" => f.sky_haze = v,
                    "lamps" => f.lamps = v,
                    "shafts" => f.shafts = v,
                    "dust" => f.dust = v,
                    _ => warnings.push(format!("line {}: unknown key {key}", n + 1)),
                }
            }
        }
    }
    (f, warnings)
}

pub fn to_text(f: &FogTune) -> String {
    let colour = match f.colour {
        FogColour::Sky => "sky".to_string(),
        FogColour::Track => "track".to_string(),
        FogColour::Rgb([r, g, b]) => format!("{r} {g} {b}"),
    };
    format!(
        "# Motorhead fog v2 (17-fog-rework.md; metres, colours 0..1)\nStart {}\nFull {}\nOpacity {}\nCurve {}\nDensity {}\nHeight {}\nColour {colour}\nBrightness {}\nTint {} {} {}\nGlow {}\nAnisotropy {}\nSkyHaze {}\nLamps {}\nShafts {}\nDust {}\nBeamTint {} {} {}\n",
        f.start, f.full, f.opacity, f.curve, f.density, f.height, f.brightness, f.tint[0], f.tint[1], f.tint[2], f.glow, f.anisotropy, f.sky_haze, f.lamps, f.shafts, f.dust, f.beam_tint[0], f.beam_tint[1], f.beam_tint[2]
    ) + &f.dust_zones.iter().filter(|z| z.radius > 0.0).map(|z| format!("DustZone {} {} {} {} {}\n", z.at[0], z.at[1], z.at[2], z.radius, z.factor)).collect::<String>()
}

pub fn save(root: &Path, track: u32, f: &FogTune) -> std::io::Result<PathBuf> {
    let p = path(root, track);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, to_text(f))?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let f = FogTune { start: 20.0, full: 150.0, opacity: 0.9, curve: 1.5, density: 0.35, height: 42.5, colour: FogColour::Rgb([0.5, 0.6, 0.7]), brightness: 1.2, tint: [1.0, 0.9, 0.8], glow: 0.2, anisotropy: 0.6, sky_haze: 0.4, lamps: 12.0, shafts: 0.7, dust: 0.04, beam_tint: [1.2, 1.0, 0.8], dust_zones: OLYMPOS_ZONES };
        let (g, w) = from_text(&to_text(&f), FogTune::default());
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(f, g);
        let (g, _) = from_text("Colour sky\n", f);
        assert_eq!(g.colour, FogColour::Sky);
    }

    /// #839 phase 3 [design choice, from aimed shots in each covered stretch]: the tracks with a sun in their tunnels have dust
    /// (Olympos, NolbyHills); Atlantika has none (#848: only underpasses and overhangs, which glowed), nor RedRock, RuhrStadt
    /// and the night tracks (no sun reaches them)
    #[test]
    fn dust_per_track() {
        let d = |t: u32| track_default(t).dust;
        assert_eq!([d(2), d(6)], [0.12, 0.05]);
        for t in [1, 3, 4, 5, 7, 8] {
            assert_eq!(d(t), 0.0, "track {t}");
        }
    }

    /// #839: a file's DustZone lines replace the table's zones; a short line is a warning
    #[test]
    fn dust_zones_replace_table() {
        let (g, w) = from_text("DustZone 1 2 3 40 0.5\nDustZone 4 5\n", track_default(6));
        assert_eq!(w.len(), 1);
        assert_eq!(g.dust_zones[0], DustZone { at: [1.0, 2.0, 3.0], radius: 40.0, factor: 0.5 });
        assert_eq!(g.dust_zones[1].radius, 0.0);
        let (g, _) = from_text("Dust 0.1\n", track_default(6));
        assert_eq!(g.dust_zones, track_default(6).dust_zones);
    }

    #[test]
    fn partial_file_keeps_table() {
        let (g, w) = from_text("Density 0 # none\nBogus 1\nTint 1\n", track_default(2));
        assert_eq!(g.density, 0.0);
        assert_eq!(g.height, track_default(2).height);
        assert_eq!(w.len(), 2);
    }

    #[test]
    fn v1_migrates() {
        let (g, w) = from_text("# Motorhead fog v1\nDensity 0.9\nHeight 280\nGlow 0.8\nGlowPower 6\nLamps 1\n", track_default(3));
        // (a v1 density was a share of the track's Full distance)
        assert!((g.density - 0.9 * 100.0 / track_default(3).full).abs() < 1e-6);
        assert_eq!(g.height, 280.0);
        assert_eq!(g.lamps, 1.0);
        assert_eq!(w.len(), 1);
    }
}
