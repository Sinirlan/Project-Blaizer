//! Which lines are kept: the player's detail level (`LogLevel` in settings.cfg, `--log-level`) and the `MOTOR_LOG`
//! filter on top of it (#637).

use log::LevelFilter;

/// The areas the game logs under (`log::info!(target: "net", ...)`). Anything else that starts with `motor` (a module
/// path of our own crates) is ours too; every other target (wgpu, naga, winit, egui, gilrs, cpal, ...) is foreign.
pub const AREAS: [&str; 9] = ["render", "phys", "ai", "net", "audio", "input", "data", "ui", "sys"];

/// Foreign targets that are quieter than `Level`'s foreign level below Trace: symphonia warns about the "junk" (tags)
/// before the audio in every file the game probes, ten lines a start that say nothing.
const QUIET: [(&str, LevelFilter); 1] = [("symphonia", LevelFilter::Error)];

/// The player's detail level: settings.cfg `LogLevel normal|detailed|trace`, the `--log-level` flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    /// our areas at info, foreign crates at warn
    #[default]
    Normal,
    /// our areas at debug, foreign crates at warn
    Detailed,
    /// our areas at trace, foreign crates at info
    Trace,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Normal, Level::Detailed, Level::Trace];

    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.name().eq_ignore_ascii_case(s.trim()))
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Normal => "normal",
            Level::Detailed => "detailed",
            Level::Trace => "trace",
        }
    }

    /// (our areas, foreign crates)
    fn filters(self) -> (LevelFilter, LevelFilter) {
        match self {
            Level::Normal => (LevelFilter::Info, LevelFilter::Warn),
            Level::Detailed => (LevelFilter::Debug, LevelFilter::Warn),
            Level::Trace => (LevelFilter::Trace, LevelFilter::Info),
        }
    }
}

/// A target is ours: one of `AREAS` (or below one, `net::lan`), or a module path of our crates.
pub fn is_own(target: &str) -> bool {
    target.starts_with("motor") || AREAS.iter().any(|a| target.strip_prefix(a).is_some_and(|r| r.is_empty() || r.starts_with("::")))
}

/// The level each target is kept at.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    own: LevelFilter,
    foreign: LevelFilter,
    /// `(target prefix, level)`: `QUIET`, then the `MOTOR_LOG` rules; the longest matching prefix wins, the later of two
    /// as long (`MOTOR_LOG` over `QUIET`)
    rules: Vec<(String, LevelFilter)>,
}

impl Filter {
    /// `level` is the player's; `env` the `MOTOR_LOG` text, which wins over it: a bare level (`debug`, or one of
    /// `Level`'s names) and/or `target=level` items, comma separated (`net=trace,phys=debug,wgpu=info`). The items that
    /// do not parse come back as the second value.
    pub fn new(level: Level, env: Option<&str>) -> (Filter, Vec<String>) {
        let (mut own, mut foreign) = level.filters();
        let mut rules: Vec<(String, LevelFilter)> = QUIET.iter().filter(|_| level != Level::Trace).map(|(t, l)| (t.to_string(), *l)).collect();
        let mut bad = Vec::new();
        for item in env.unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
            match item.split_once('=') {
                None => {
                    if let Some(l) = Level::parse(item) {
                        (own, foreign) = l.filters();
                    } else if let Ok(l) = item.parse::<LevelFilter>() {
                        own = l;
                    } else {
                        bad.push(item.to_string());
                    }
                }
                Some((t, l)) => match l.trim().parse::<LevelFilter>() {
                    Ok(l) if !t.trim().is_empty() => rules.push((t.trim().to_string(), l)),
                    _ => bad.push(item.to_string()),
                },
            }
        }
        (Filter { own, foreign, rules }, bad)
    }

    pub fn level_for(&self, target: &str) -> LevelFilter {
        let rule = self.rules.iter().filter(|(p, _)| target.starts_with(p.as_str())).max_by_key(|(p, _)| p.len());
        match rule {
            Some((_, l)) => *l,
            None if is_own(target) => self.own,
            None => self.foreign,
        }
    }

    /// The most detailed level anything is kept at (`log::set_max_level`, the macros' cheap early-out).
    pub fn max(&self) -> LevelFilter {
        self.rules.iter().map(|(_, l)| *l).chain([self.own, self.foreign]).max().unwrap_or(LevelFilter::Off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_own_targets() {
        let (f, bad) = Filter::new(Level::Normal, None);
        assert!(bad.is_empty());
        assert_eq!(f.level_for("net"), LevelFilter::Info);
        assert_eq!(f.level_for("render::sky"), LevelFilter::Info);
        assert_eq!(f.level_for("motorhead::front"), LevelFilter::Info);
        assert_eq!(f.level_for("wgpu_core::device"), LevelFilter::Warn);
        assert_eq!(f.level_for("network"), LevelFilter::Warn, "an area's name as a prefix of another word is not the area");
        assert_eq!(f.max(), LevelFilter::Info);
        assert_eq!(f.level_for("symphonia_core::formats::probe"), LevelFilter::Error);
        let (t, _) = Filter::new(Level::Trace, None);
        assert_eq!(t.level_for("symphonia_core"), LevelFilter::Info);
        let (e, _) = Filter::new(Level::Normal, Some("symphonia=warn"));
        assert_eq!(e.level_for("symphonia_core"), LevelFilter::Warn, "MOTOR_LOG wins over the quiet list");
        assert_eq!((t.level_for("ai"), t.level_for("winit")), (LevelFilter::Trace, LevelFilter::Info));
        assert_eq!(Level::parse(" Detailed"), Some(Level::Detailed));
        assert_eq!(Level::parse("loud"), None);
    }

    #[test]
    fn env_wins_and_longest_prefix() {
        let (f, bad) = Filter::new(Level::Trace, Some("normal, net=trace,wgpu=info,wgpu_hal=off,phys=loud,=debug,junk"));
        assert_eq!(bad, ["phys=loud", "=debug", "junk"]);
        assert_eq!(f.level_for("ai"), LevelFilter::Info, "the bare level replaces the player's");
        assert_eq!(f.level_for("net"), LevelFilter::Trace);
        assert_eq!(f.level_for("wgpu_core"), LevelFilter::Info);
        assert_eq!(f.level_for("wgpu_hal::vulkan"), LevelFilter::Off);
        assert_eq!(f.level_for("naga"), LevelFilter::Warn);
        assert_eq!(f.max(), LevelFilter::Trace);
        let (d, _) = Filter::new(Level::Normal, Some("debug"));
        assert_eq!((d.level_for("ui"), d.level_for("naga")), (LevelFilter::Debug, LevelFilter::Warn), "a plain log level is our areas only");
    }
}
