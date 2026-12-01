//! Chat commands of a multiplayer room (#7 phase 7b): the owner types `/kick NAME`, `/laps N`, `/track N|name`,
//! `/weather dry|light|heavy|random` (#638), `/record [NAME]` (#412) and `/password [TEXT]`, anybody `/help`. `parse` is a pure function: the game gives it the room as it is and sends
//! what comes back (a message to the server, a line of the chat that nobody else sees, or the text as chat).
//!
//! Design: a line that does not start with `/` is chat; `//text` is the chat line `/text`. The server checks every
//! command again (owner, phase, range): the parser's refusals only spare a round trip and say why in words.

use motor_net::proto::{PlayerId, WeatherPick, LAPS_MAX, RECORD_NAME_CHARS, TRACK_MAX};

/// What the room looks like to the one who types.
pub struct Ctx<'a> {
    /// id and name of everybody in the room
    pub players: &'a [(PlayerId, &'a str)],
    pub me: PlayerId,
    pub owner: PlayerId,
    /// the room is not in its lobby: a race is loading, running or finishing
    pub racing: bool,
    /// `.trk` number and the game's own `TrackName` of the tracks the game has
    pub tracks: &'a [(u8, &'a str)],
}

/// What a typed line does.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// chat: send this text (a `//` has become `/`)
    Say(String),
    Kick(PlayerId),
    Laps(u8),
    Track(u8),
    /// the races' weather (#638)
    Weather(WeatherPick),
    /// record the next race (the name offered as the file name, may be empty); `None` = stop recording (#412)
    Record(Option<String>),
    /// empty = remove the password
    Password(String),
    /// lines for the typer's own chat, nothing is sent (help, usage, a refusal)
    Local(Vec<String>),
}

fn local(text: impl Into<String>) -> Cmd {
    Cmd::Local(vec![text.into()])
}

pub fn parse(text: &str, ctx: &Ctx) -> Cmd {
    let text = text.trim();
    let Some(body) = text.strip_prefix('/') else { return Cmd::Say(text.to_owned()) };
    if body.starts_with('/') {
        return Cmd::Say(body.to_owned());
    }
    let (word, rest) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    let (word, rest) = (word.to_lowercase(), rest.trim());
    match word.as_str() {
        "help" | "?" => {
            return Cmd::Local(vec![
                "OWNER COMMANDS: /KICK NAME · /LAPS N · /TRACK N OR NAME".into(),
                "/WEATHER DRY, LIGHT, HEAVY OR RANDOM".into(),
                "/RECORD NAME RECORDS THE NEXT RACES · /RECORD STOPS IT".into(),
                "/PASSWORD TEXT (EMPTY REMOVES IT) · //TEXT SAYS /TEXT".into(),
            ])
        }
        "kick" | "laps" | "track" | "weather" | "record" | "password" => {}
        _ => return local(format!("UNKNOWN COMMAND /{} · /HELP LISTS THEM", word.to_uppercase())),
    }
    if ctx.me != ctx.owner {
        return local(format!("ONLY THE ROOM'S OWNER CAN USE /{}", word.to_uppercase()));
    }
    match word.as_str() {
        "kick" => kick(rest, ctx),
        "laps" => match rest.parse::<u8>() {
            Ok(n) if (1..=LAPS_MAX).contains(&n) => in_room(ctx, "LAPS", Cmd::Laps(n)),
            _ => local(format!("USAGE: /LAPS 1-{LAPS_MAX}")),
        },
        "track" => match track(rest, ctx.tracks) {
            Some(n) => in_room(ctx, "TRACK", Cmd::Track(n)),
            None => local(format!("USAGE: /TRACK 1-{TRACK_MAX} OR THE TRACK'S NAME")),
        },
        "weather" => match WeatherPick::parse(rest) {
            Some(w) => in_room(ctx, "WEATHER", Cmd::Weather(w)),
            None => local("USAGE: /WEATHER DRY, LIGHT, HEAVY OR RANDOM"),
        },
        // the name is the file name offered after the race: letters, digits, space, - and _ (what `Demos/` takes)
        "record" => {
            let name: String = rest.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(RECORD_NAME_CHARS).collect();
            in_room(ctx, "RECORD", Cmd::Record((!rest.is_empty()).then(|| name.trim().to_owned())))
        }
        _ => Cmd::Password(rest.to_owned()),
    }
}

/// The track, the laps and the weather are the room's; a race has its own.
fn in_room(ctx: &Ctx, what: &str, cmd: Cmd) -> Cmd {
    if ctx.racing {
        local(format!("/{what} IS ONLY IN THE ROOM, NOT DURING A RACE"))
    } else {
        cmd
    }
}

fn kick(rest: &str, ctx: &Ctx) -> Cmd {
    if rest.is_empty() {
        return local("USAGE: /KICK NAME OR /KICK #ID");
    }
    let named: Vec<PlayerId> = ctx.players.iter().filter(|p| p.1.to_lowercase() == rest.to_lowercase()).map(|p| p.0).collect();
    let target = match named[..] {
        [one] => one,
        [] => match rest.strip_prefix('#').and_then(|n| n.parse::<PlayerId>().ok()) {
            Some(id) if ctx.players.iter().any(|p| p.0 == id) => id,
            Some(id) => return local(format!("NO PLAYER #{id} IN THE ROOM")),
            None => return local(format!("NO PLAYER NAMED {} IN THE ROOM", rest.to_uppercase())),
        },
        _ => {
            let ids: Vec<String> = named.iter().map(|id| format!("#{id}")).collect();
            return local(format!("SEVERAL PLAYERS ARE CALLED {} · USE /KICK {}", rest.to_uppercase(), ids.join(" OR /KICK ")));
        }
    };
    if target == ctx.me {
        local("YOU CANNOT KICK YOURSELF")
    } else {
        Cmd::Kick(target)
    }
}

/// A track number, or a name: spaces and case do not count, and a start of a name is enough when only one track
/// starts so.
fn track(rest: &str, tracks: &[(u8, &str)]) -> Option<u8> {
    if let Ok(n) = rest.parse::<u8>() {
        return (1..=TRACK_MAX).contains(&n).then_some(n);
    }
    let key = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    let want = key(rest);
    if want.is_empty() {
        return None;
    }
    if let Some(t) = tracks.iter().find(|t| key(t.1) == want) {
        return Some(t.0);
    }
    let mut starts = tracks.iter().filter(|t| key(t.1).starts_with(&want));
    match (starts.next(), starts.next()) {
        (Some(t), None) => Some(t.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYERS: [(PlayerId, &str); 4] = [(1, "Ann"), (2, "Bob"), (3, "bob"), (4, "Old Cy")];
    const TRACKS: [(u8, &str); 3] = [(1, "RedRock"), (2, "NolbyHills"), (8, "Goldbridge")];

    fn ctx(me: PlayerId, racing: bool) -> Ctx<'static> {
        Ctx { players: &PLAYERS, me, owner: 1, racing, tracks: &TRACKS }
    }

    fn lines(c: Cmd) -> String {
        match c {
            Cmd::Local(l) => l.join(" | "),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plain_text_is_chat_and_a_double_slash_is_a_literal_slash() {
        let c = ctx(1, false);
        assert_eq!(parse("  gg wp ", &c), Cmd::Say("gg wp".into()));
        assert_eq!(parse("//kick Bob", &c), Cmd::Say("/kick Bob".into()));
        assert_eq!(parse("a /laps 3", &c), Cmd::Say("a /laps 3".into()));
    }

    #[test]
    fn help_is_for_everybody_and_unknown_words_are_named() {
        assert!(lines(parse("/help", &ctx(2, false))).contains("/KICK"));
        assert!(lines(parse("/HELP", &ctx(1, true))).contains("/PASSWORD"));
        assert_eq!(lines(parse("/lasp 3", &ctx(1, false))), "UNKNOWN COMMAND /LASP · /HELP LISTS THEM");
        assert!(lines(parse("/", &ctx(1, false))).starts_with("UNKNOWN COMMAND"));
        // a non-owner is told whether or not the arguments are right
        assert_eq!(lines(parse("/kick Ann", &ctx(2, false))), "ONLY THE ROOM'S OWNER CAN USE /KICK");
        assert_eq!(lines(parse("/password", &ctx(2, false))), "ONLY THE ROOM'S OWNER CAN USE /PASSWORD");
    }

    #[test]
    fn kick_takes_a_name_or_an_id() {
        let c = ctx(1, false);
        assert_eq!(parse("/kick Old cy", &c), Cmd::Kick(4));
        assert_eq!(parse("/KICK #2", &c), Cmd::Kick(2));
        assert_eq!(parse("/kick", &c), local("USAGE: /KICK NAME OR /KICK #ID"));
        assert_eq!(lines(parse("/kick Zed", &c)), "NO PLAYER NAMED ZED IN THE ROOM");
        assert_eq!(lines(parse("/kick #9", &c)), "NO PLAYER #9 IN THE ROOM");
        assert_eq!(lines(parse("/kick ann", &c)), "YOU CANNOT KICK YOURSELF");
        // two players with the same name (case aside): the ids say which
        assert_eq!(lines(parse("/kick bob", &c)), "SEVERAL PLAYERS ARE CALLED BOB · USE /KICK #2 OR /KICK #3");
        // it works in a race too
        assert_eq!(parse("/kick #3", &ctx(1, true)), Cmd::Kick(3));
    }

    #[test]
    fn laps_and_track_are_the_rooms_and_have_ranges() {
        let c = ctx(1, false);
        assert_eq!(parse("/laps 5", &c), Cmd::Laps(5));
        for bad in ["/laps", "/laps 0", "/laps 100", "/laps x", "/laps -1"] {
            assert_eq!(lines(parse(bad, &c)), "USAGE: /LAPS 1-99", "{bad}");
        }
        // #638
        assert_eq!(parse("/weather light", &c), Cmd::Weather(WeatherPick::Light));
        assert_eq!(parse("/WEATHER Random", &c), Cmd::Weather(WeatherPick::Random));
        assert_eq!(parse("/weather rain", &c), Cmd::Weather(WeatherPick::Heavy));
        for bad in ["/weather", "/weather snow"] {
            assert_eq!(lines(parse(bad, &c)), "USAGE: /WEATHER DRY, LIGHT, HEAVY OR RANDOM", "{bad}");
        }
        assert_eq!(lines(parse("/weather dry", &ctx(1, true))), "/WEATHER IS ONLY IN THE ROOM, NOT DURING A RACE");
        assert_eq!(lines(parse("/weather dry", &ctx(2, false))), "ONLY THE ROOM'S OWNER CAN USE /WEATHER");
        assert_eq!(parse("/track 3", &c), Cmd::Track(3));
        assert_eq!(parse("/track nolbyhills", &c), Cmd::Track(2));
        assert_eq!(parse("/track Nolby Hills", &c), Cmd::Track(2));
        assert_eq!(parse("/track gold", &c), Cmd::Track(8));
        for bad in ["/track", "/track 0", "/track 9", "/track o", "/track nowhere"] {
            assert_eq!(lines(parse(bad, &c)), "USAGE: /TRACK 1-8 OR THE TRACK'S NAME", "{bad}");
        }
        // the start of a name is enough while only one track starts so
        assert_eq!(parse("/track red", &c), Cmd::Track(1));
        let r = ctx(1, true);
        assert_eq!(lines(parse("/laps 5", &r)), "/LAPS IS ONLY IN THE ROOM, NOT DURING A RACE");
        assert_eq!(lines(parse("/track 2", &r)), "/TRACK IS ONLY IN THE ROOM, NOT DURING A RACE");
    }

    #[test]
    fn record_takes_a_name_or_stops() {
        let c = ctx(1, false);
        assert_eq!(parse("/record Night run", &c), Cmd::Record(Some("Night run".into())));
        assert_eq!(parse("/RECORD", &c), Cmd::Record(None));
        // only what a file name takes, cut at the protocol's length
        assert_eq!(parse("/record a/b:c*", &c), Cmd::Record(Some("abc".into())));
        assert_eq!(parse("/record 0123456789ABCDEFGHIJ", &c), Cmd::Record(Some("0123456789ABCDE".into())));
        assert_eq!(lines(parse("/record x", &ctx(2, false))), "ONLY THE ROOM'S OWNER CAN USE /RECORD");
        assert_eq!(lines(parse("/record x", &ctx(1, true))), "/RECORD IS ONLY IN THE ROOM, NOT DURING A RACE");
        assert!(lines(parse("/help", &c)).contains("/RECORD"));
    }

    #[test]
    fn password_sets_or_removes_in_any_phase() {
        for racing in [false, true] {
            let c = ctx(1, racing);
            assert_eq!(parse("/password  hunter 2 ", &c), Cmd::Password("hunter 2".into()));
            assert_eq!(parse("/password", &c), Cmd::Password(String::new()));
        }
    }
}
