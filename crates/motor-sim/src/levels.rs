//! RIVALS (#617, design choice): the levels' pace per track. The practice tables are the cars' own limit, and how far
//! that is from a player's laps differs from track to track (a lone Hard Titan was 3 s a lap quicker than a strong
//! player on Olympos and 2 s slower on NeoCity), so the Hard level is set per track: `assets/ai/levels.txt` gives the
//! share of the practised speeds a driver on form drives and how far its form drops below that (`Level`). `driven`
//! turns it into what a race's own AI row drives: Hard and the rows level with it take it as it is, a row between
//! Easy and Hard (Medium, a League division) keeps its place between the two, Easy and below stay as they were.
//! Classic never reads this. The measuring tool is the example `levelpace`; re-notes/04 §4.4.8.

motor_tune::tunable! {
    /// Rivals (#617): a factor on every track's form drop (`assets/ai/levels.txt`): 0 = the drivers repeat their lap
    /// to a few hundredths, 1 = as set per track, 2 = twice the drop [design choice].
    /// range: 0..3
    /// applies: reload
    /// area: AI/Rivals
    pub FORM_SCALE: f32 = 1.0;
}

motor_tune::tunable! {
    /// Rivals (#618): how much of its car's edge the AI keeps in the League final (Division 0, two cars). The final's AI
    /// drives a Serpent the player cannot pick; this is the share of its practised-lap lead over the player's car it
    /// keeps: 0 = it laps like the player's car, 1 = the full Serpent [design choice].
    /// range: 0..1
    /// applies: reload
    /// area: AI/Rivals
    pub FINAL_EDGE: f32 = 0.5;
}

/// RIVALS (#618): how much more headroom a lap gap takes than the gap itself: a car's lap follows its corner speed
/// only on the bends and not at all on the straights and the launch, and the Serpent's lead over the Titan on
/// OkkunSpeedway (the only track of the final) is 2.1 % of the lap on its tables and 2.6 % in the race, while its
/// tables' corner speeds are 1 % above the Titan's. Measured: headroom 1.021 moved a final's winner's mean flying lap by
/// 0.30 s of the 0.73 s between the cars, so 2.4 [design choice].
const FINAL_SLOPE: f32 = 2.4;

/// RIVALS (#618): the factor on the headroom of an AI car that laps alone in `own_lap` s where the player's car laps in
/// `pace_lap` s (the practised laps): the AI keeps `edge` of its lead. 1 for a car no quicker than the player's or a
/// lap that does not read.
pub fn final_headroom(own_lap: f32, pace_lap: f32, edge: f32) -> f32 {
    if !(own_lap.is_finite() && pace_lap.is_finite() && own_lap > 0.0 && pace_lap > own_lap) {
        return 1.0;
    }
    1.0 + (1.0 - edge.clamp(0.0, 1.0)) * FINAL_SLOPE * (pace_lap - own_lap) / own_lap
}

/// What a level drives on a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    /// the share of the practised speeds a driver on form drives (1 = the table)
    pub share: f32,
    /// how far the pace drops below that off form (0.06 = 6 %)
    pub form: f32,
}

impl Level {
    /// The table as it is, steady: a track with no row, the benches.
    pub const FULL: Level = Level { share: 1.0, form: 0.0 };
}

const SHIPPED: &str = include_str!("../../../assets/ai/levels.txt");
/// The ranges a row may hold.
const SHARE: (f32, f32) = (0.5, 1.1);
const FORM: (f32, f32) = (0.0, 0.3);

/// The rows of a levels text: `track N share S form F`, `#` starts a comment. A row that does not read is an error
/// with its line.
pub fn parse(text: &str) -> Result<Vec<(u32, Level)>, String> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('#').next().unwrap_or("").split_whitespace().collect();
        if f.is_empty() {
            continue;
        }
        let num = |k: usize, (lo, hi): (f32, f32)| f.get(k).and_then(|v| v.parse::<f32>().ok()).filter(|v| (lo..=hi).contains(v));
        match (f.as_slice(), f.get(1).and_then(|v| v.parse::<u32>().ok()), num(3, SHARE), num(5, FORM)) {
            (["track", _, "share", _, "form", _], Some(track), Some(share), Some(form)) => rows.push((track, Level { share, form })),
            _ => return Err(format!("`{line}`: want `track N share {}..{} form {}..{}`", SHARE.0, SHARE.1, FORM.0, FORM.1)),
        }
    }
    Ok(rows)
}

/// The Hard level of `track`: the embedded table's row; or, for the bench (`levelpace`: a table is tried before it is
/// built in), the row of the file the environment variable `MOTOR_LEVELS_FILE` names. No row, or a text that does not
/// read: the practised speeds as they are, steady.
pub fn hard(track: u32) -> Level {
    static ROWS: std::sync::OnceLock<Vec<(u32, Level)>> = std::sync::OnceLock::new();
    let rows = ROWS.get_or_init(|| {
        let text = std::env::var_os("MOTOR_LEVELS_FILE").and_then(|f| std::fs::read_to_string(f).ok());
        parse(text.as_deref().unwrap_or(SHIPPED)).unwrap_or_default()
    });
    let row = rows.iter().find(|r| r.0 == track).map_or(Level::FULL, |r| r.1);
    // BENCH (#619): `levelpace --fit` tries a share before it is written to the file
    match SHARE_OVERRIDE.read().ok().and_then(|o| o.iter().find(|r| r.0 == track).map(|r| r.1)) {
        Some(share) => Level { share: share.clamp(SHARE.0, SHARE.1), ..row },
        None => row,
    }
}

/// BENCH (#619): shares that stand in for the table's, per track, for the rest of the process (`levelpace --fit` tries a
/// share, measures, tries the next, with every track's races running at once). Empty = the table. Only the benches call
/// this: the game and Classic never do, and nothing in the table's own `form` changes.
static SHARE_OVERRIDE: std::sync::RwLock<Vec<(u32, f32)>> = std::sync::RwLock::new(Vec::new());

/// Replace the share overrides (`(track, share)`; an empty list clears them). See `SHARE_OVERRIDE`.
pub fn set_share_overrides(rows: &[(u32, f32)]) {
    if let Ok(mut o) = SHARE_OVERRIDE.write() {
        *o = rows.to_vec();
    }
}

/// The part of a level's form drop its drivers lose on average: the mean form (0.5) times the part of the drop the 26
/// League drivers have between them (0.73 at `racecraft::FORM_STEADY` 0.6).
const FORM_MEAN: f32 = 0.37;

/// What the cars of a race drive: `GameAi::set_headroom` and `GameAi::set_form`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Driven {
    /// the practised speeds over the level's (1 = the table, 1.1 = a level 10 % under it)
    pub headroom: f32,
    /// how far a driver's pace drops below that off form
    pub form: f32,
}

/// What a race drives whose AI row has `level` (the corner speed of the track's Hard row over this row's: 1 = Hard,
/// more = a slower row, less = a League row above Hard) on a track whose Easy row has `easy` and whose Hard level is
/// `hard`:
/// - Hard, and a row above it: `hard`. A League row above Hard asked for more than the practised speeds, which are
///   the cars' limit already; it drives what Hard drives.
/// - a row between Easy and Hard (Medium): as far between Easy's share and Hard's as it was before Hard was set
///   (`hard` at the full table), with that part of the form drop. That share is the row's mean pace: its drivers on
///   form are above it by what the drop takes on average (`FORM_MEAN`), never above Hard's. With the drop under the
///   share Medium came down to Easy where Hard is set lowest [O: Olympos, fields of eight, the winner's mean flying
///   lap: Hard 65.26, Easy 68.70, Medium 68.08; it had been 61 % of the way from Hard to Easy].
/// - Easy, and a row below it (Beginner): its own share of the table, steady, as before (`level` itself, to the bit).
pub fn driven(level: f32, easy: f32, hard: Level) -> Driven {
    let own = 1.0 / level.max(1e-3);
    let low = (1.0 / easy.max(1e-3)).min(1.0);
    if own >= 1.0 {
        return Driven { headroom: 1.0 / hard.share.max(1e-3), form: hard.form };
    }
    if own <= low {
        return Driven { headroom: level, form: 0.0 };
    }
    let w = (own - low) / (1.0 - low);
    let form = hard.form * w;
    if hard.share >= 1.0 && form == 0.0 {
        return Driven { headroom: level, form };
    }
    let mean = low + w * (hard.share.max(low) - low);
    let on_form = (mean / (1.0 - FORM_MEAN * form)).min(hard.share.max(low));
    Driven { headroom: 1.0 / on_form, form }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_table_reads_and_names_the_eight_tracks() {
        let rows = parse(SHIPPED).expect("assets/ai/levels.txt");
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), (1..=8).collect::<Vec<_>>());
        for (track, l) in rows {
            // never as slow as a Medium row was; above 1 (the practised speeds) only where a player's verdict asked for it
            // (#619, `levelpace --fit`: the parser's 1.1 at most)
            assert!((0.85..=SHARE.1).contains(&l.share), "track {track}: share {}", l.share);
            assert!((0.0..=0.12).contains(&l.form), "track {track}: form {}", l.form);
        }
    }

    #[test]
    fn a_share_override_replaces_the_share_and_keeps_the_form() {
        // track 99 has no row: the override alone, form 0; the shipped tracks (other tests read them) are never touched
        assert_eq!(hard(99), Level::FULL);
        set_share_overrides(&[(99, 0.8)]);
        assert_eq!(hard(99), Level { share: 0.8, form: 0.0 });
        assert_eq!(hard(5), parse(SHIPPED).unwrap().iter().find(|r| r.0 == 5).unwrap().1);
        // the parser's range holds for an override too
        set_share_overrides(&[(99, 3.0)]);
        assert_eq!(hard(99).share, SHARE.1);
        set_share_overrides(&[]);
        assert_eq!(hard(99), Level::FULL);
    }

    #[test]
    fn the_final_ai_keeps_part_of_its_edge() {
        // Serpent 25.16, Titan 25.68 on OkkunSpeedway
        assert!((final_headroom(25.16, 25.68, 0.5) - (1.0 + 0.5 * FINAL_SLOPE * 0.52 / 25.16)).abs() < 1e-5);
        assert!((final_headroom(25.16, 25.68, 0.0) - (1.0 + FINAL_SLOPE * 0.52 / 25.16)).abs() < 1e-5);
        assert_eq!(final_headroom(25.16, 25.68, 1.0), 1.0);
        // never faster for a slower AI, and no nonsense in, no change out
        assert_eq!(final_headroom(26.0, 25.0, 0.5), 1.0);
        assert_eq!(final_headroom(f32::NAN, 25.0, 0.5), 1.0);
        assert_eq!(final_headroom(0.0, 25.0, 0.5), 1.0);
    }

    #[test]
    fn rows_parse_and_bad_ones_are_told() {
        assert_eq!(parse("# note\n\ntrack 5 share 0.95 form 0.06  # Okkun\n"), Ok(vec![(5, Level { share: 0.95, form: 0.06 })]));
        for bad in ["track 5 share 0.95", "track x share 0.95 form 0", "track 5 share 2 form 0", "track 5 form 0 share 1", "track 5 share 0.9 form 0.5"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_row_drives_its_place_between_easy_and_hard() {
        let hard = Level { share: 0.92, form: 0.06 };
        let at_hard = Driven { headroom: 1.0 / 0.92, form: 0.06 };
        // Easy at 0.8 of Hard's corner speed (level 1.25), Medium at 0.9 (level 1.111)
        let (easy, medium) = (1.25, 1.0 / 0.9);
        assert_eq!(driven(1.0, easy, hard), at_hard);
        // a League row above Hard drives Hard
        assert_eq!(driven(0.8, easy, hard), at_hard);
        // Medium was half way from Easy to Hard, and is again on average, with half the form drop: on form it is
        // above that by what the drop takes
        let m = driven(medium, easy, hard);
        assert!((m.form - 0.03).abs() < 1e-5 && (1.0 / m.headroom * (1.0 - FORM_MEAN * m.form) - 0.86).abs() < 1e-5, "{m:?}");
        // a row just under Hard is never above Hard on form
        assert!(driven(1.001, easy, hard).headroom >= at_hard.headroom);
        // no form drop: the share itself
        assert!((1.0 / driven(medium, easy, Level { share: 0.92, form: 0.0 }).headroom - 0.86).abs() < 1e-5);
        // Easy and Beginner: untouched to the bit, steady
        assert_eq!(driven(easy, easy, hard), Driven { headroom: easy, form: 0.0 });
        assert_eq!(driven(1.6, easy, hard), Driven { headroom: 1.6, form: 0.0 });
        // Hard at the full table: every row at or under Hard drives what its AI row says
        for level in [1.0, medium, easy, 1.6] {
            assert_eq!(driven(level, easy, Level::FULL), Driven { headroom: level, form: 0.0 }, "{level}");
        }
        // Hard set below Easy (never shipped): the rows between stop at Easy
        assert!((driven(medium, easy, Level { share: 0.7, form: 0.0 }).headroom - 1.25).abs() < 1e-5);
        // an Easy row as quick as Hard's: a slower row keeps its own
        assert_eq!(driven(1.2, 1.0, hard).headroom, 1.2);
    }
}
