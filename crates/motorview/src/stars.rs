//! REMASTER Dynamic sky stars (#630 phase 3) [design choice]: the Yale Bright Star Catalogue (`assets/sky/stars/stars.bin`,
//! baked by `re-notes/tools/star_catalog.py`) as a cube grid the sky shader (`shader.wgsl` `star_field`) reads one cell of
//! per pixel, so every star is drawn as a sharp point of its own (and twinkles on its own) at any resolution.
//!
//! The grid: the six faces of a cube around the celestial sphere (equatorial frame: x towards RA 0, y towards RA 6h, z the
//! north pole), each cut into `GRID` x `GRID` cells (about 0.7 degrees at a face's middle). A face is the direction's
//! largest axis `a` and its sign; the face coordinates are the next two axes over that one, (e[a+1], e[a+2]) / |e[a]|, in
//! -1..1. A cell holds the `SLOTS` brightest stars that lie within `MARGIN_DEG` of it (on any face), so a pixel finds every
//! star whose point reaches it in its own cell, across face seams too; the shader cuts a star's point off at that margin.
//!
//! Texture: `Rgba32Uint`, `GRID` x `GRID`, `LAYERS` layers (face f's slots 0-1 in layer 2f, 2-3 in 2f + 1). A star is two
//! u32: [0] = x offset (12 bits) | y offset (12) << 12 | B-V (8) << 24, the offsets in cells from the cell's corner over
//! [-1, 2) as (o + 1) / 3 x 4095; [1] = magnitude (10 bits, (V + 2) x 80) | catalogue index (14) << 10 | 1 << 31 (a star;
//! 0 = an empty slot). B-V is (bv + 0.5) / 3 x 255.

use glam::Vec3;

/// cells per face edge
pub const GRID: u32 = 128;
/// stars per cell (two per texel)
pub const SLOTS: usize = 4;
/// texture layers: two per face
pub const LAYERS: u32 = 12;
/// how far from a cell a star is still put in it (degrees): the largest point the shader draws (`star_field`)
pub const MARGIN_DEG: f32 = 0.25;

/// One catalogue star (J2000 equatorial).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Star {
    /// right ascension (rad)
    pub ra: f32,
    /// declination (rad)
    pub dec: f32,
    /// V magnitude
    pub vmag: f32,
    /// B-V colour index
    pub bv: f32,
}

impl Star {
    /// The embedded catalogue (`assets/sky/stars/stars.bin`).
    pub fn list() -> Vec<Star> {
        decode(include_bytes!("../../../assets/sky/stars/stars.bin")).expect("assets/sky/stars/stars.bin")
    }

    /// The unit vector in the equatorial frame.
    pub fn dir(&self) -> Vec3 {
        Vec3::new(self.dec.cos() * self.ra.cos(), self.dec.cos() * self.ra.sin(), self.dec.sin())
    }
}

/// `stars.bin`: `MHSTARS1`, u32 count, then per star f32 RA, f32 Dec, i16 V x 100, i16 B-V x 1000 (little-endian).
pub fn decode(b: &[u8]) -> Option<Vec<Star>> {
    let rest = b.strip_prefix(b"MHSTARS1")?;
    let n = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let body = rest.get(4..4 + n * 12)?;
    Some(
        body.as_chunks::<12>()
            .0
            .iter()
            .map(|c| Star {
                ra: f32::from_le_bytes(c[0..4].try_into().unwrap()),
                dec: f32::from_le_bytes(c[4..8].try_into().unwrap()),
                vmag: i16::from_le_bytes(c[8..10].try_into().unwrap()) as f32 / 100.0,
                bv: i16::from_le_bytes(c[10..12].try_into().unwrap()) as f32 / 1000.0,
            })
            .collect(),
    )
}

/// The face a direction lies on (2 x axis + 1 if negative) and its face coordinates (shader `star_face`).
pub fn face_of(e: Vec3) -> (usize, f32, f32) {
    let a = e.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    let major = e[axis];
    let (u, v) = (e[(axis + 1) % 3] / major.abs(), e[(axis + 2) % 3] / major.abs());
    (axis * 2 + usize::from(major < 0.0), u, v)
}

/// The packed star (see the module note) at `(ox, oy)` cells from its cell's corner.
fn pack(ox: f32, oy: f32, s: &Star, index: usize) -> [u32; 2] {
    let q = |o: f32| (((o + 1.0) / 3.0).clamp(0.0, 1.0) * 4095.0).round() as u32;
    let bv = (((s.bv + 0.5) / 3.0).clamp(0.0, 1.0) * 255.0).round() as u32;
    let mag = (((s.vmag + 2.0) * 80.0).round() as u32).min(1023);
    [q(ox) | q(oy) << 12 | bv << 24, mag | ((index as u32) & 0x3fff) << 10 | 1 << 31]
}

/// The grid's texels, layer by layer, row by row (4 u32 each), from `stars` (brightest kept where a cell is full).
pub fn grid(stars: &[Star]) -> Vec<u32> {
    let n = GRID as usize;
    let mut cells: Vec<Vec<(f32, [u32; 2])>> = vec![Vec::new(); 6 * n * n];
    let margin = MARGIN_DEG.to_radians();
    for (index, s) in stars.iter().enumerate() {
        let e = s.dir();
        for face in 0..6 {
            let axis = face / 2;
            let den = if face % 2 == 0 { e[axis] } else { -e[axis] };
            // a star belongs to a face's cells only near it (a seam is at 45 degrees)
            if den < 0.5 {
                continue;
            }
            let (u, v) = (e[(axis + 1) % 3] / den, e[(axis + 2) % 3] / den);
            let (gx, gy) = ((u + 1.0) * 0.5 * GRID as f32, (v + 1.0) * 0.5 * GRID as f32);
            // the gnomonic face stretches an angle by up to 1 + u^2 + v^2 (radially)
            let mg = margin * 0.5 * GRID as f32 * (1.0 + u * u + v * v);
            let span = |g: f32| ((g - mg).floor().max(0.0) as i64)..=((g + mg).floor().min(GRID as f32 - 1.0) as i64);
            for cy in span(gy) {
                for cx in span(gx) {
                    let cell = &mut cells[(face * n + cy as usize) * n + cx as usize];
                    cell.push((s.vmag, pack(gx - cx as f32, gy - cy as f32, s, index)));
                }
            }
        }
    }
    let mut out = vec![0u32; LAYERS as usize * n * n * 4];
    for (i, cell) in cells.iter_mut().enumerate() {
        cell.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (face, texel) = (i / (n * n), i % (n * n));
        for (slot, (_, w)) in cell.iter().take(SLOTS).enumerate() {
            let layer = face * 2 + slot / 2;
            let at = (layer * n * n + texel) * 4 + (slot % 2) * 2;
            out[at..at + 2].copy_from_slice(w);
        }
    }
    out
}

/// REMASTER (#630 phase 3): the world -> equatorial rotation for a sky seen from `latitude` (deg), with north at the game
/// azimuth `north` (deg clockwise from the game's +z seen from above; east is 90 degrees clockwise of it, as for a viewer
/// standing on the track) at the sidereal angle `turn` (deg). Columns: the equatorial axes in the renderer's world frame
/// (x right, y up, z = the game's -z). A star at hour angle H = turn - RA: north = cos(lat) sin(dec) - sin(lat) cos(dec)
/// cos(H), east = -cos(dec) sin(H), up = sin(lat) sin(dec) + cos(lat) cos(dec) cos(H).
pub fn world_from_equatorial(north: f32, latitude: f32, turn: f32) -> glam::Mat3 {
    let (n, lat, th) = (north.to_radians(), latitude.to_radians(), turn.to_radians());
    let wn = Vec3::new(n.sin(), 0.0, -n.cos());
    let we = Vec3::new(n.cos(), 0.0, n.sin());
    // the equatorial axes in (north, east, up): x = RA 0, y = RA 6h, z = the pole (cos H x + sin H y with H measured from turn)
    let local = |x: f32, y: f32, z: f32| {
        let c = th.cos() * x + th.sin() * y;
        let s = th.sin() * x - th.cos() * y;
        wn * (lat.cos() * z - lat.sin() * c) - we * s + Vec3::Y * (lat.sin() * z + lat.cos() * c)
    };
    glam::Mat3::from_cols(local(1.0, 0.0, 0.0), local(0.0, 1.0, 0.0), local(0.0, 0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_decodes() {
        let s = Star::list();
        assert_eq!(s.len(), 9096);
        let brightest = s.iter().min_by(|a, b| a.vmag.total_cmp(&b.vmag)).unwrap();
        // Sirius: RA 6h 45m, Dec -16.7
        assert!((brightest.vmag + 1.46).abs() < 0.01 && (brightest.ra.to_degrees() - 101.29).abs() < 0.1);
        // Polaris (HR 424) within a degree of the pole
        assert!(s.iter().any(|p| (p.vmag - 2.02).abs() < 0.01 && p.dec.to_degrees() > 89.0));
        assert!(decode(b"MHSTARS1\x05\0\0\0").is_none());
    }

    #[test]
    fn a_star_is_in_its_own_cell() {
        let stars = Star::list();
        let g = grid(&stars);
        let n = GRID as usize;
        for (index, s) in stars.iter().enumerate().filter(|(_, s)| s.vmag < 3.0) {
            let (face, u, v) = face_of(s.dir());
            let (cx, cy) = ((((u + 1.0) * 0.5 * GRID as f32) as usize).min(n - 1), (((v + 1.0) * 0.5 * GRID as f32) as usize).min(n - 1));
            let found = (0..SLOTS).any(|slot| {
                let at = ((face * 2 + slot / 2) * n * n + cy * n + cx) * 4 + (slot % 2) * 2;
                g[at + 1] >> 31 == 1 && (g[at + 1] >> 10) & 0x3fff == index as u32
            });
            assert!(found, "star {index} (V {}) not in its cell", s.vmag);
        }
    }

    #[test]
    fn the_pole_star_stands_at_the_latitude_over_north() {
        let m = world_from_equatorial(30.0, 50.0, 123.0);
        let pole = m * Vec3::Z;
        assert!((pole.y.asin().to_degrees() - 50.0).abs() < 1e-3);
        // north at the game azimuth 30: (sin 30, -, -cos 30) in the renderer's frame
        let az = pole.x.atan2(-pole.z).to_degrees();
        assert!((az - 30.0).abs() < 1e-3, "{az}");
        // a star on the equator at its culmination (H = 0) stands 90 - lat over south; six hours later it sets in the west
        let south = m * Vec3::new(123f32.to_radians().cos(), 123f32.to_radians().sin(), 0.0);
        assert!((south.y.asin().to_degrees() - 40.0).abs() < 1e-3);
        assert!((south.x.atan2(-south.z).to_degrees() - (30.0 - 180.0)).abs() < 1e-3);
        let set = m * Vec3::new(33f32.to_radians().cos(), 33f32.to_radians().sin(), 0.0);
        // west = north - 90
        assert!(set.y.abs() < 1e-4 && (set.x.atan2(-set.z).to_degrees() - (30.0 - 90.0)).abs() < 1e-3);
    }
}
