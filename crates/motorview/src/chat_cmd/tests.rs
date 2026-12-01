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
