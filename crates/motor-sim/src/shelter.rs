//! Rain (#736, our design; the original has no weather): where the road is under cover (a tunnel, a bridge, a roof), so a
//! wet race grips there as on a dry road (`Car::grip`).
//!
//! The track's collision mesh has no roofs [O, #736: Olympos has no down-facing face at all, NolbyHills 10 with no road
//! under them], so the sim cannot find cover itself. The test that can is the Remaster renderer's (motorview
//! `probes::BakeSource::shelter_at`: rays straight up against the drawn world and its fill, with the World Editor's cover
//! boxes). `motorview --bake-shelter` runs it offline and writes `assets/weather/shelter/trackNN.txt`, which is embedded
//! here: every program (the game, motorrace, a replay, each network peer) reads the same numbers [design choice: no
//! physics follows a graphics setting or the render scene].
//!
//! File: `# Motorhead shelter v1`, then one `x z y open` line per covered road layer: a column of the 1 m grid at the
//! whole metres `x`, `z` (game coordinates), the road's height `y` there and how open it is to the sky, 0 (under cover)
//! to 1 (open). A column may hold several layers (the road under a bridge and the deck on it). A place the file does not
//! list is open.

use glam::Vec3;
use std::collections::HashMap;

/// A column's layer counts for a point this far above or below its road height at most (m); farther, the point is open.
pub const LAYER_REACH: f32 = 2.0;

/// The first line of a shelter file.
pub const HEADER: &str = "# Motorhead shelter v1";

/// The covered road of a track (`World::shelter`); empty = open everywhere.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shelter {
    /// (x, z) of the 1 m column -> its covered layers (road y, open 0..1)
    cols: HashMap<(i32, i32), Vec<(f32, f32)>>,
}

impl Shelter {
    /// The embedded map of a shipped track (empty for one without cover or an unknown number).
    pub fn for_track(track: u32) -> Shelter {
        let text = match track {
            1 => include_str!("../../../assets/weather/shelter/track01.txt"),
            2 => include_str!("../../../assets/weather/shelter/track02.txt"),
            3 => include_str!("../../../assets/weather/shelter/track03.txt"),
            4 => include_str!("../../../assets/weather/shelter/track04.txt"),
            5 => include_str!("../../../assets/weather/shelter/track05.txt"),
            6 => include_str!("../../../assets/weather/shelter/track06.txt"),
            7 => include_str!("../../../assets/weather/shelter/track07.txt"),
            8 => include_str!("../../../assets/weather/shelter/track08.txt"),
            _ => return Shelter::default(),
        };
        Shelter::parse(text).unwrap_or_else(|e| {
            log::warn!(target: "phys", "shelter map of track {track}: {e}; the road counts as open");
            Shelter::default()
        })
    }

    /// A map from its text (`#` starts a comment).
    pub fn parse(text: &str) -> Result<Shelter, String> {
        let mut s = Shelter::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let v: Vec<&str> = line.split_whitespace().collect();
            let bad = || format!("line {}: `{line}` is not `x z y open`", i + 1);
            if v.len() != 4 {
                return Err(bad());
            }
            let (x, z) = (v[0].parse::<i32>().map_err(|_| bad())?, v[1].parse::<i32>().map_err(|_| bad())?);
            let (y, open) = (v[2].parse::<f32>().map_err(|_| bad())?, v[3].parse::<f32>().map_err(|_| bad())?);
            s.add(x, z, y, open);
        }
        Ok(s)
    }

    /// Add a layer to column (x, z); `open` is clamped to 0..1.
    pub fn add(&mut self, x: i32, z: i32, y: f32, open: f32) {
        self.cols.entry((x, z)).or_default().push((y, open.clamp(0.0, 1.0)));
    }

    pub fn is_empty(&self) -> bool {
        self.cols.is_empty()
    }

    /// The layers listed (for the bake's report).
    pub fn layers(&self) -> impl Iterator<Item = (i32, i32, f32, f32)> + '_ {
        self.cols.iter().flat_map(|(&(x, z), l)| l.iter().map(move |&(y, o)| (x, z, y, o)))
    }

    /// The map as its file, sorted (z, x, y) so a rebake diffs well.
    pub fn to_text(&self, note: &str) -> String {
        let mut rows: Vec<(i32, i32, f32, f32)> = self.layers().collect();
        rows.sort_by(|a, b| (a.1, a.0).cmp(&(b.1, b.0)).then(a.2.total_cmp(&b.2)));
        let mut out = format!("{HEADER}\n# {note}\n# x z y open: a 1 m column (game coordinates), its road height, 0 = under cover .. 1 = open\n");
        for (x, z, y, o) in rows {
            out.push_str(&format!("{x} {z} {y:.2} {o:.2}\n"));
        }
        out
    }

    /// How open to the sky the road at `p` (game coordinates, a wheel's contact point) is: 1 in the open, 0 under cover.
    /// Bilinear over the four columns round `p`; each takes its layer nearest `p.y` within `LAYER_REACH`, else 1. Where
    /// none of the four is listed the result is exactly 1.0 (`Car::grip` relies on it: open road runs the float
    /// operations of a map-less race).
    pub fn open_at(&self, p: Vec3) -> f32 {
        if self.cols.is_empty() {
            return 1.0;
        }
        let (fx, fz) = (p.x.floor(), p.z.floor());
        let (tx, tz) = (p.x - fx, p.z - fz);
        let (ix, iz) = (fx as i32, fz as i32);
        let c = |dx: i32, dz: i32| self.column(ix + dx, iz + dz, p.y);
        let (c00, c10, c01, c11) = (c(0, 0), c(1, 0), c(0, 1), c(1, 1));
        if c00 == 1.0 && c10 == 1.0 && c01 == 1.0 && c11 == 1.0 {
            return 1.0;
        }
        let a = c00 + (c10 - c00) * tx;
        let b = c01 + (c11 - c01) * tx;
        (a + (b - a) * tz).clamp(0.0, 1.0)
    }

    fn column(&self, x: i32, z: i32, y: f32) -> f32 {
        let Some(layers) = self.cols.get(&(x, z)) else { return 1.0 };
        layers.iter().map(|&(ly, o)| ((ly - y).abs(), o)).filter(|&(d, _)| d <= LAYER_REACH).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(1.0, |(_, o)| o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_text_round_trip() {
        let s = Shelter::parse("# Motorhead shelter v1\n10 -4 2.50 0.00\n10 -4 9.00 0.40 # deck\n11 -4 2.5 0.25\n").unwrap();
        assert_eq!(Shelter::parse(&s.to_text("test")).unwrap(), s);
        assert!(Shelter::parse("1 2 3").is_err());
        assert!(Shelter::parse("a 2 3 4").is_err());
    }

    #[test]
    fn open_at_reads_layers_and_blends() {
        let mut s = Shelter::default();
        for x in 0..=3 {
            for z in 0..=3 {
                s.add(x, z, 0.0, 0.0);
            }
        }
        s.add(1, 1, 6.0, 0.5);
        // inside the covered patch, on the road layer
        assert_eq!(s.open_at(Vec3::new(1.5, 0.1, 1.5)), 0.0);
        // on the deck 6 m up: its own layer
        assert_eq!(s.open_at(Vec3::new(1.0, 6.0, 1.0)), 0.5);
        // half a metre past the last listed column: half open
        assert!((s.open_at(Vec3::new(3.5, 0.0, 1.0)) - 0.5).abs() < 1e-6);
        // far from it, and too high above it: exactly open
        assert_eq!(s.open_at(Vec3::new(40.0, 0.0, 40.0)).to_bits(), 1.0f32.to_bits());
        assert_eq!(s.open_at(Vec3::new(1.5, 3.0, 1.5)).to_bits(), 1.0f32.to_bits());
        assert_eq!(Shelter::default().open_at(Vec3::ZERO).to_bits(), 1.0f32.to_bits());
    }

    #[test]
    fn shipped_maps_parse() {
        for t in 1..=8 {
            let text = match t {
                1 => include_str!("../../../assets/weather/shelter/track01.txt"),
                2 => include_str!("../../../assets/weather/shelter/track02.txt"),
                3 => include_str!("../../../assets/weather/shelter/track03.txt"),
                4 => include_str!("../../../assets/weather/shelter/track04.txt"),
                5 => include_str!("../../../assets/weather/shelter/track05.txt"),
                6 => include_str!("../../../assets/weather/shelter/track06.txt"),
                7 => include_str!("../../../assets/weather/shelter/track07.txt"),
                _ => include_str!("../../../assets/weather/shelter/track08.txt"),
            };
            assert!(text.starts_with(HEADER), "track {t}");
            Shelter::parse(text).unwrap();
        }
    }
}
