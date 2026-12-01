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
mod tests;
