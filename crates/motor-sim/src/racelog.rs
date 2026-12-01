//! The race log (#619 phase 3) [design choice, not in the original]: `races.log` beside settings.cfg, one text line per
//! finished race against rivals (a single race or a League race). A playtest verdict then comes with its numbers
//! (`levelpace --reference` prints them), and a new snapshot of the player's laps is one command. The game writes it
//! (`front.rs`, right after the hiscores); `levelpace` reads it; this module is the one place that knows the format.
//!
//! A line is `key value` tokens separated by spaces (no value holds a space; a number that does not exist is `-`):
//!
//! ```text
//! at 2026-11-22T10:31:05Z build 0.9.3+34e5aaf mode single track 8 laps 5 style rivals level hard catchup off
//!   you 10 place 3 race 192345 best 37990 mean 38412 laps 40100,38000,38210,38050,38100
//!   ai 10 place 1 best 37800 mean 38900 gap -1200  ai 10 place 2 best 38100 mean 39100 gap -300  ...
//! ```
//!
//! (one physical line.) Header keys: `at` (UTC), `build` (the version and the short commit, `0.9.3+34e5aaf`; a space in it is written as `+`), `mode`
//! (`single` | `league`), `track` (the file number), `laps`, `style` (`classic` | `rivals`), `level` (`hard` | `medium` |
//! `easy` | `beginner` for a single race, `div0`..`div3` for a League race), `catchup` (`on` | `off`: the rubber band is
//! live in this race), `cheat NAME` only when a name cheat was on, and `weather rain` only in a wet race (#201). Then the player's group, `you CAR`, and one group
//! per AI car, `ai CAR`, in finishing order. A group's keys: `place` (the finishing place, from 1), `race` (the finishing
//! time, ms, the player's only), `best` (best lap, ms), `mean` (mean flying lap, ms: every lap but the first, so it
//! needs two laps), `gap` (an AI car's finishing time minus the player's, ms: negative = it finished ahead; `-` when it
//! had not finished when the results came) and `laps` (the player's lap times, ms, comma-separated). Unknown header keys
//! are ignored, so the format can grow.

use crate::session::{AiRow, AiStyle, Difficulty, Weather};
use crate::sheet::RaceSheet;
use crate::Race;
use std::fmt::Write as _;
use std::path::Path;

/// The file's name, beside settings.cfg.
pub const FILE_NAME: &str = "races.log";

/// One car's line of a finished race.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoggedCar {
    /// the car's file number (`carNN.car`)
    pub car: u32,
    /// finishing place, from 1
    pub place: u32,
    /// the player's finishing time (ms)
    pub race_ms: Option<u32>,
    pub best_ms: Option<u32>,
    /// the mean flying lap (ms), `None` before a second lap
    pub mean_ms: Option<u32>,
    /// an AI car's finishing time minus the player's (ms)
    pub gap_ms: Option<i64>,
    /// the player's lap times (ms)
    pub laps_ms: Vec<u32>,
}

/// One finished race.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaceLine {
    /// UTC, `2026-11-22T10:31:05Z`
    pub at: String,
    pub build: String,
    pub league: bool,
    pub track: u32,
    pub laps: u32,
    pub style: AiStyle,
    pub row: AiRow,
    /// the rubber band is live
    pub catchup: bool,
    pub cheat: Option<String>,
    /// the race's weather (#201); a line without the key is dry
    pub weather: Weather,
    pub you: LoggedCar,
    pub ai: Vec<LoggedCar>,
}

/// What the log needs of one car, by slot, after the race (`RaceLine::from_race` reads it off the race and its sheet).
#[derive(Clone, Debug, Default)]
pub struct CarFacts {
    pub human: bool,
    pub car: u32,
    pub lap_ms: Vec<u32>,
    pub best_ms: Option<u32>,
    pub finished_ms: Option<u32>,
}

/// The race's own numbers, for `RaceLine::assemble`.
#[derive(Clone, Debug)]
pub struct Meta {
    pub at: String,
    pub build: String,
    pub league: bool,
    pub track: u32,
    pub laps: u32,
    pub style: AiStyle,
    pub row: AiRow,
    pub catchup: bool,
    pub cheat: Option<String>,
    pub weather: Weather,
}

/// The mean of the laps after the first (the first is a standing start), ms; `None` before a second lap.
pub fn mean_flying_ms(laps: &[u32]) -> Option<u32> {
    let flying = laps.get(1..).filter(|l| !l.is_empty())?;
    Some((flying.iter().map(|&l| l as f64).sum::<f64>() / flying.len() as f64).round() as u32)
}

/// `hard` / `div2`.
pub fn level_name(row: AiRow) -> String {
    match row {
        AiRow::Difficulty(Difficulty::Hard) => "hard".into(),
        AiRow::Difficulty(Difficulty::Medium) => "medium".into(),
        AiRow::Difficulty(Difficulty::Easy) => "easy".into(),
        AiRow::Difficulty(Difficulty::Beginner) => "beginner".into(),
        AiRow::Division(d) => format!("div{d}"),
    }
}

fn parse_level(s: &str) -> Option<AiRow> {
    Some(match s {
        "hard" => AiRow::Difficulty(Difficulty::Hard),
        "medium" => AiRow::Difficulty(Difficulty::Medium),
        "easy" => AiRow::Difficulty(Difficulty::Easy),
        "beginner" => AiRow::Difficulty(Difficulty::Beginner),
        _ => AiRow::Division(s.strip_prefix("div")?.parse().ok().filter(|&d| d <= 3)?),
    })
}

/// `-` for a number that does not exist.
fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

fn num<T: std::str::FromStr>(v: &str, what: &str) -> Result<T, String> {
    v.parse().map_err(|_| format!("{what} `{v}` is not a number"))
}

fn opt_num<T: std::str::FromStr>(v: &str, what: &str) -> Result<Option<T>, String> {
    if v == "-" {
        Ok(None)
    } else {
        num(v, what).map(Some)
    }
}

impl RaceLine {
    /// The line of a finished race: `facts[slot]`, `order` = the slots in finishing order. `None` without a human car.
    pub fn assemble(meta: Meta, order: &[usize], facts: &[CarFacts]) -> Option<RaceLine> {
        let me = facts.iter().position(|f| f.human)?;
        let place_of = |slot: usize| order.iter().position(|&s| s == slot).map_or(0, |p| p as u32 + 1);
        let car_of = |slot: usize| {
            let f = &facts[slot];
            LoggedCar { car: f.car, place: place_of(slot), race_ms: None, best_ms: f.best_ms, mean_ms: mean_flying_ms(&f.lap_ms), gap_ms: None, laps_ms: Vec::new() }
        };
        let you = LoggedCar { race_ms: facts[me].finished_ms, laps_ms: facts[me].lap_ms.clone(), ..car_of(me) };
        let mut ai: Vec<LoggedCar> = (0..facts.len())
            .filter(|&s| s != me)
            .map(|s| LoggedCar { gap_ms: facts[s].finished_ms.zip(you.race_ms).map(|(a, b)| a as i64 - b as i64), ..car_of(s) })
            .collect();
        ai.sort_by_key(|c| c.place);
        let Meta { at, build, league, track, laps, style, row, catchup, cheat, weather } = meta;
        Some(RaceLine { at, build: build.replace(' ', "+"), league, track, laps, style, row, catchup, cheat, weather, you, ai })
    }

    /// The line of a finished race: the race itself and the sheet of its results (`RaceSheet::build`).
    pub fn from_race(race: &Race, sheet: &RaceSheet, track: u32, at: String, build: String, league: bool) -> Option<RaceLine> {
        let facts: Vec<CarFacts> = race
            .racers
            .iter()
            .enumerate()
            .map(|(slot, r)| {
                let c = sheet.cars.get(slot);
                CarFacts { human: r.human, car: r.car_id, lap_ms: c.map(|c| c.lap_ms.clone()).unwrap_or_default(), best_ms: c.and_then(|c| c.best_lap), finished_ms: r.progress.finished_ms }
            })
            .collect();
        let meta = Meta { at, build, league, track, laps: race.laps, style: race.ai_style(), row: race.ai_row(), catchup: race.ai_vector[10] != 0.0, cheat: race.name_cheat.map(|c| format!("{c:?}").to_lowercase()), weather: race.weather() };
        RaceLine::assemble(meta, &sheet.order, &facts)
    }

    /// The text of the line (no newline).
    pub fn format(&self) -> String {
        let mut s = format!(
            "at {} build {} mode {} track {} laps {} style {} level {} catchup {}",
            self.at,
            self.build,
            if self.league { "league" } else { "single" },
            self.track,
            self.laps,
            self.style.name(),
            level_name(self.row),
            if self.catchup { "on" } else { "off" }
        );
        if let Some(c) = &self.cheat {
            let _ = write!(s, " cheat {c}");
        }
        if self.weather.wet() {
            let _ = write!(s, " weather {}", self.weather.name());
        }
        let _ = write!(s, " you {} place {} race {} best {} mean {}", self.you.car, self.you.place, opt(self.you.race_ms), opt(self.you.best_ms), opt(self.you.mean_ms));
        if !self.you.laps_ms.is_empty() {
            let _ = write!(s, " laps {}", self.you.laps_ms.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
        }
        for c in &self.ai {
            let _ = write!(s, " ai {} place {} best {} mean {} gap {}", c.car, c.place, opt(c.best_ms), opt(c.mean_ms), opt(c.gap_ms));
        }
        s
    }

    /// One line of `races.log`.
    pub fn parse(line: &str) -> Result<RaceLine, String> {
        let t: Vec<&str> = line.split_whitespace().collect();
        if !t.len().is_multiple_of(2) {
            return Err("an odd number of words: every key has a value".into());
        }
        let (mut at, mut build, mut mode, mut track, mut laps, mut style, mut row, mut catchup, mut cheat) = (None, None, None, None, None, None, None, None, None);
        let mut weather = Weather::Dry;
        let mut you: Option<LoggedCar> = None;
        let mut ai: Vec<LoggedCar> = Vec::new();
        // which group the car keys go to: none yet, you, or ai[i]
        let mut group: Option<Option<usize>> = None;
        for kv in t.chunks(2) {
            let (k, v) = (kv[0], kv[1]);
            match k {
                "at" => at = Some(v.to_string()),
                "build" => build = Some(v.to_string()),
                "mode" => mode = Some(match v {
                    "single" => false,
                    "league" => true,
                    _ => return Err(format!("mode `{v}` is not single or league")),
                }),
                "track" => track = Some(num(v, "track")?),
                "laps" if group.is_none() => laps = Some(num(v, "laps")?),
                "style" => style = Some(AiStyle::parse(v).ok_or(format!("style `{v}` is not classic or rivals"))?),
                "level" => row = Some(parse_level(v).ok_or(format!("level `{v}` is not hard, medium, easy, beginner or div0..div3"))?),
                "catchup" => catchup = Some(match v {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("catchup `{v}` is not on or off")),
                }),
                "cheat" => cheat = Some(v.to_string()),
                "weather" => weather = Weather::parse(v).ok_or(format!("weather `{v}` is not dry, light or rain"))?,
                "you" => {
                    you = Some(LoggedCar { car: num(v, "car")?, ..LoggedCar::default() });
                    group = Some(None);
                }
                "ai" => {
                    ai.push(LoggedCar { car: num(v, "car")?, ..LoggedCar::default() });
                    group = Some(Some(ai.len() - 1));
                }
                "place" | "race" | "best" | "mean" | "gap" | "laps" => {
                    let car = match group.ok_or(format!("`{k}` before any `you` or `ai` group"))? {
                        None => you.as_mut().ok_or("`you` group missing")?,
                        Some(i) => &mut ai[i],
                    };
                    match k {
                        "place" => car.place = num(v, "place")?,
                        "race" => car.race_ms = opt_num(v, "race")?,
                        "best" => car.best_ms = opt_num(v, "best")?,
                        "mean" => car.mean_ms = opt_num(v, "mean")?,
                        "gap" => car.gap_ms = opt_num(v, "gap")?,
                        _ => car.laps_ms = if v == "-" { Vec::new() } else { v.split(',').map(|x| num(x, "lap")).collect::<Result<_, _>>()? },
                    }
                }
                _ => {}
            }
        }
        let need = |name: &str| format!("no `{name}`");
        Ok(RaceLine {
            at: at.ok_or_else(|| need("at"))?,
            build: build.ok_or_else(|| need("build"))?,
            league: mode.ok_or_else(|| need("mode"))?,
            track: track.ok_or_else(|| need("track"))?,
            laps: laps.ok_or_else(|| need("laps"))?,
            style: style.ok_or_else(|| need("style"))?,
            row: row.ok_or_else(|| need("level"))?,
            catchup: catchup.ok_or_else(|| need("catchup"))?,
            cheat,
            weather,
            you: you.ok_or_else(|| need("you"))?,
            ai,
        })
    }
}

/// The lines of a log and what was wrong with the others (`line N: why`). Blank lines and `#` comments are free.
pub fn parse_log(text: &str) -> (Vec<RaceLine>, Vec<String>) {
    let (mut lines, mut bad) = (Vec::new(), Vec::new());
    for (n, raw) in text.lines().enumerate() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        match RaceLine::parse(l) {
            Ok(r) => lines.push(r),
            Err(e) => bad.push(format!("line {}: {e}", n + 1)),
        }
    }
    (lines, bad)
}

/// Appends `line` to the log at `path` (the folder is made if it is not there yet).
pub fn append(path: &Path, line: &RaceLine) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", line.format())
}

/// `2026-11-22T10:31:05Z` for a Unix time (UTC; days-to-civil after H. Hinnant).
pub fn utc_stamp(secs: u64) -> String {
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// Now, as `utc_stamp`.
pub fn now_stamp() -> String {
    utc_stamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(human: bool, car: u32, laps: &[u32], finished: Option<u32>) -> CarFacts {
        CarFacts { human, car, lap_ms: laps.to_vec(), best_ms: laps.iter().copied().min(), finished_ms: finished }
    }

    fn meta() -> Meta {
        Meta { at: "2026-11-22T10:31:05Z".into(), build: "0.9.0-alpha 34e5aaf".into(), league: false, track: 8, laps: 3, style: AiStyle::Rivals, row: AiRow::Difficulty(Difficulty::Hard), catchup: false, cheat: None, weather: Weather::Dry }
    }

    /// slot 0 is an AI car that won, slot 1 the player (second), slot 2 an AI car that had not finished
    fn sample() -> RaceLine {
        let f = [facts(false, 4, &[40_000, 38_000, 38_400], Some(116_400)), facts(true, 10, &[40_500, 38_200, 38_600], Some(117_300)), facts(false, 9, &[41_000, 39_000], None)];
        RaceLine::assemble(meta(), &[0, 1, 2], &f).unwrap()
    }

    #[test]
    fn assembles_the_places_means_and_gaps() {
        let l = sample();
        assert_eq!((l.you.car, l.you.place, l.you.race_ms, l.you.best_ms, l.you.mean_ms), (10, 2, Some(117_300), Some(38_200), Some(38_400)));
        assert_eq!(l.you.laps_ms, vec![40_500, 38_200, 38_600]);
        let ai: Vec<_> = l.ai.iter().map(|c| (c.car, c.place, c.mean_ms, c.gap_ms)).collect();
        // finishing order, the AI car ahead has a negative gap, the one still racing none
        assert_eq!(ai, vec![(4, 1, Some(38_200), Some(-900)), (9, 3, Some(39_000), None)]);
    }

    #[test]
    fn a_line_survives_format_and_parse() {
        let l = sample();
        let text = l.format();
        assert!(!text.contains('\n') && text.starts_with("at 2026-11-22T10:31:05Z build 0.9.0-alpha+34e5aaf mode single track 8 laps 3 style rivals level hard catchup off you 10 place 2 race 117300"), "{text}");
        assert_eq!(RaceLine::parse(&text).unwrap().format(), text);
        // the build's space became a plus when the line was made
        assert_eq!(l.build, "0.9.0-alpha+34e5aaf");
        assert_eq!(RaceLine::parse(&text).unwrap(), l);
    }

    #[test]
    fn league_cheat_and_missing_numbers_round_trip() {
        let f = [facts(true, 10, &[41_000], Some(41_000)), facts(false, 5, &[], None)];
        let m = Meta { league: true, row: AiRow::Division(2), catchup: true, cheat: Some("casper".into()), weather: Weather::Rain, ..meta() };
        let l = RaceLine::assemble(m, &[0, 1], &f).unwrap();
        // one lap has no mean flying lap, a car with no laps no best
        assert_eq!((l.you.mean_ms, l.ai[0].best_ms, l.ai[0].mean_ms, l.ai[0].gap_ms), (None, None, None, None));
        let text = l.format();
        assert!(text.contains("mode league") && text.contains("level div2") && text.contains("catchup on") && text.contains("cheat casper") && text.contains("weather rain") && text.contains("mean -"), "{text}");
        assert_eq!(RaceLine::parse(&text).unwrap(), l);
        // light rain (#201 phase 4d) is its own word
        let m = Meta { weather: Weather::LightRain, ..meta() };
        let l = RaceLine::assemble(m, &[0, 1], &f).unwrap();
        let text = l.format();
        assert!(text.contains("weather light"), "{text}");
        assert_eq!(RaceLine::parse(&text).unwrap(), l);
    }

    #[test]
    fn no_human_no_line() {
        assert!(RaceLine::assemble(meta(), &[0], &[facts(false, 4, &[1, 2], Some(3))]).is_none());
    }

    #[test]
    fn a_bad_line_says_what_is_wrong() {
        let good = sample().format();
        assert!(RaceLine::parse("at x build y").unwrap_err().contains("no `mode`"));
        assert!(RaceLine::parse(&good.replace("level hard", "level soft")).unwrap_err().contains("level `soft`"));
        assert!(RaceLine::parse(&good.replace("mode single", "mode double")).unwrap_err().contains("mode `double`"));
        assert!(RaceLine::parse(&good.replace("track 8", "track eight")).unwrap_err().contains("track `eight`"));
        assert!(RaceLine::parse(&format!("{good} extra")).unwrap_err().contains("odd number"));
        assert!(RaceLine::parse("place 3 at x").unwrap_err().contains("before any"));
        // an unknown header key is ignored
        assert!(RaceLine::parse(&good.replace("catchup off", "catchup off wind none")).is_ok());
    }

    #[test]
    fn a_log_skips_comments_and_reports_bad_lines() {
        let text = format!("# races\n\n{}\nnot a line\n{}\n", sample().format(), sample().format());
        let (lines, bad) = parse_log(&text);
        assert_eq!(lines.len(), 2);
        assert_eq!(bad.len(), 1);
        assert!(bad[0].starts_with("line 4:"), "{bad:?}");
    }

    #[test]
    fn the_stamp_is_the_utc_date() {
        assert_eq!(utc_stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_stamp(1_700_000_000), "2023-11-14T22:13:20Z");
        // a leap day, and the day after the end of February in a common year
        assert_eq!(utc_stamp(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(utc_stamp(1_677_628_800), "2023-03-01T00:00:00Z");
        assert_eq!(utc_stamp(1_795_086_399), "2026-11-19T11:06:39Z");
    }

    #[test]
    fn the_mean_flying_lap_skips_the_first() {
        assert_eq!(mean_flying_ms(&[]), None);
        assert_eq!(mean_flying_ms(&[40_000]), None);
        assert_eq!(mean_flying_ms(&[50_000, 40_000, 41_000]), Some(40_500));
    }

    #[test]
    fn append_makes_the_folder_and_adds_lines() {
        let dir = std::env::temp_dir().join(format!("racelog-test-{}", std::process::id()));
        let path = dir.join("a").join(FILE_NAME);
        append(&path, &sample()).unwrap();
        append(&path, &sample()).unwrap();
        let (lines, bad) = parse_log(&std::fs::read_to_string(&path).unwrap());
        assert_eq!((lines.len(), bad.len()), (2, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
