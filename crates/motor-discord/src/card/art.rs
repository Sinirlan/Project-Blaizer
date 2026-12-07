//! The art pack (#784 phase 3, `motorhead GAME --card-art DIR`, re-notes/23 "Art pack"): `art.txt` names a PNG per car
//! and track. Read afresh for every card, so a pack made again is used without a restart. Whatever is missing or broken
//! is a reason for the log; the card is drawn without it.

use std::path::Path;

use tiny_skia::Pixmap;

/// The `ArtVersion` this program reads.
pub const ART_VERSION: u32 = 1;

/// What the art pack has for one card.
#[derive(Default)]
pub struct Art {
    pub car: Option<Pixmap>,
    pub map: Option<Pixmap>,
    /// why something is missing, for the log
    pub notes: Vec<String>,
}

/// The file named for `Car n` / `Track n` in `art.txt`.
fn file_of(index: &str, what: &str, n: u64) -> Result<Option<String>, String> {
    let mut version = None;
    let mut found = None;
    for line in index.lines() {
        let mut w = line.split_whitespace();
        match (w.next(), w.next(), w.next()) {
            (Some("ArtVersion"), Some(v), _) => version = v.parse::<u32>().ok(),
            (Some(k), Some(num), Some(file)) if k == what && num.parse() == Ok(n) => found = Some(file.to_owned()),
            _ => {}
        }
    }
    match version {
        Some(ART_VERSION) => Ok(found),
        Some(v) => Err(format!("art.txt is ArtVersion {v}, this program reads {ART_VERSION}: make the art pack again or update motorhead-discord")),
        None => Err("art.txt has no ArtVersion".to_owned()),
    }
}

impl Art {
    /// The car and track pictures from `dir` (`None` = no `ArtDir`: nothing to say either).
    pub fn load(dir: Option<&Path>, car: Option<u64>, track: Option<u64>) -> Art {
        let mut art = Art::default();
        let Some(dir) = dir else { return art };
        let index = match std::fs::read_to_string(dir.join("art.txt")) {
            Ok(t) => t,
            Err(e) => {
                art.notes.push(format!("{}: {e}", dir.join("art.txt").display()));
                return art;
            }
        };
        let mut one = |what: &str, n: Option<u64>| -> Option<Pixmap> {
            let n = n?;
            let file = match file_of(&index, what, n) {
                Ok(Some(f)) => f,
                Ok(None) => {
                    art.notes.push(format!("art.txt has no {what} {n}"));
                    return None;
                }
                Err(e) => {
                    art.notes.push(e);
                    return None;
                }
            };
            // a name from the file, not a path: nothing outside ArtDir is read
            if file.contains(['/', '\\']) || file.starts_with('.') {
                art.notes.push(format!("art.txt: {what} {n} is not a file name ({file})"));
                return None;
            }
            match Pixmap::load_png(dir.join(&file)) {
                Ok(p) => Some(p),
                Err(e) => {
                    art.notes.push(format!("{}: {e}", dir.join(&file).display()));
                    None
                }
            }
        };
        let (c, m) = (one("Car", car), one("Track", track));
        art.car = c;
        art.map = m;
        art
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_and_what_is_missing() {
        let t = "ArtVersion 1\nGame 0.9.4\nCar 3 car03.png 833x457 Python V12\nTrack 8 track8.png 640x640 Goldbridge\n";
        assert_eq!(file_of(t, "Car", 3), Ok(Some("car03.png".to_owned())));
        assert_eq!(file_of(t, "Track", 8), Ok(Some("track8.png".to_owned())));
        assert_eq!(file_of(t, "Car", 12), Ok(None));
        assert!(file_of("ArtVersion 2\n", "Car", 1).unwrap_err().contains("ArtVersion 2"));
        assert!(file_of("Car 1 a.png\n", "Car", 1).is_err());

        let dir = crate::testdir("art");
        assert!(Art::load(None, Some(1), Some(1)).notes.is_empty());
        let a = Art::load(Some(&dir), Some(3), Some(8));
        assert!(a.car.is_none() && a.notes[0].contains("art.txt"));
        std::fs::write(dir.join("art.txt"), format!("{t}Car 4 ../x.png 1x1 X\n")).unwrap();
        let mut p = Pixmap::new(4, 2).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 128));
        p.save_png(dir.join("car03.png")).unwrap();
        std::fs::write(dir.join("track8.png"), b"not a png").unwrap();
        let a = Art::load(Some(&dir), Some(3), Some(8));
        assert_eq!(a.car.as_ref().map(|p| (p.width(), p.height())), Some((4, 2)));
        assert!(a.map.is_none() && a.notes.len() == 1 && a.notes[0].contains("track8.png"), "{:?}", a.notes);
        assert!(Art::load(Some(&dir), Some(4), None).notes[0].contains("not a file name"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
