//! A line of the feed (`motor-net`'s `daily/feed.rs`, re-notes/23 "Feed") and the Discord message made of it (#784 phase 2,
//! our design): one embed each. Names are the players' own, so every one goes through `md`, and a message may ping nobody
//! (`allowed_mentions`). A card (phase 4, `card`) goes with a slim embed: title, one line, the picture.

use serde_json::{json, Value};

use crate::card;
use crate::config::{Config, Kind};

/// The version of a feed line this program reads.
pub const FEED_VERSION: u64 = 1;
/// The most tier promotions a week's final message names.
const UPS_MAX: usize = 20;

const ORANGE: u32 = 0xff9a3c;
const PURPLE: u32 = 0xb86bff;
const BLUE: u32 = 0x5ad1ff;
const GREY: u32 = 0x8a93a3;
const GOLD: u32 = 0xffd24a;

/// The name of a card in its message.
pub const CARD_FILE: &str = "card.png";

/// What is sent for one line: the JSON message and, for a card, its PNG.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub json: Value,
    pub card: Option<Vec<u8>>,
    /// with a card: the text message, sent instead when Discord refuses the card
    pub fallback: Option<Value>,
}

impl Message {
    pub fn text(json: Value) -> Message {
        Message { json, card: None, fallback: None }
    }

    /// The text message that replaces a refused card (`None` without a card).
    pub fn without_card(&self) -> Option<Message> {
        self.fallback.clone().map(Message::text)
    }
}

/// A line of the feed, as far as it was read.
#[derive(Debug, Clone)]
pub struct Event {
    pub key: String,
    pub at_ms: u64,
    pub kind: String,
    body: Value,
}

impl Event {
    /// One line of the file. An error says why it is not one this program can read.
    pub fn parse(line: &str) -> Result<Event, String> {
        let body: Value = serde_json::from_str(line).map_err(|e| format!("not JSON ({e})"))?;
        match body.get("v").and_then(Value::as_u64) {
            Some(FEED_VERSION) => {}
            Some(v) => return Err(format!("feed version {v}, this program reads {FEED_VERSION}: update motorhead-discord")),
            None => return Err("no version".to_owned()),
        }
        let text = |k: &str| body.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(|| format!("no {k}"));
        let (key, kind) = (text("key")?, text("kind")?);
        let at_ms = body.get("at_ms").and_then(Value::as_u64).ok_or("no at_ms")?;
        Ok(Event { key, at_ms, kind, body })
    }

    pub(crate) fn num(&self, k: &str) -> Result<u64, String> {
        self.body.get(k).and_then(Value::as_u64).ok_or_else(|| format!("no {k}"))
    }

    /// A number that may be `null`.
    pub(crate) fn opt(&self, k: &str) -> Option<u64> {
        self.body.get(k).and_then(Value::as_u64)
    }

    pub(crate) fn text(&self, k: &str) -> Result<&str, String> {
        self.body.get(k).and_then(Value::as_str).ok_or_else(|| format!("no {k}"))
    }

    pub(crate) fn list(&self, k: &str) -> Result<&Vec<Value>, String> {
        self.body.get(k).and_then(Value::as_array).ok_or_else(|| format!("no {k}"))
    }

    /// A true / false that may be missing.
    pub(crate) fn flag(&self, k: &str) -> Option<bool> {
        self.body.get(k).and_then(Value::as_bool)
    }

    /// The kind of post the settings want for this line; `Ok(None)` = nothing to post.
    pub fn select(&self, cfg: &Config) -> Result<Option<Kind>, String> {
        let kind = match self.kind.as_str() {
            "week_rolled" => Kind::Weekly,
            "lap" => {
                let (to, from) = (self.num("to")?, self.opt("from"));
                if to == 1 {
                    Kind::Leader
                } else if to <= u64::from(cfg.places_top) && from.is_none_or(|f| to < f) {
                    Kind::Places
                } else {
                    return Ok(None);
                }
            }
            "blind_started" => Kind::Blind,
            "week_final" => Kind::Final,
            "season_over" => Kind::Season,
            k => return Err(format!("unknown kind \"{k}\": update motorhead-discord")),
        };
        Ok(cfg.posts.contains(&kind).then_some(kind))
    }

    /// The webhook's message of this line, posted as `kind` (what `select` said).
    pub fn message(&self, kind: Kind) -> Result<Value, String> {
        let embed = match kind {
            Kind::Weekly => self.weekly()?,
            Kind::Leader => self.leader()?,
            Kind::Places => self.places()?,
            Kind::Blind => self.blind()?,
            Kind::Final => self.week_final()?,
            Kind::Season => self.season()?,
        };
        Ok(json!({ "embeds": [embed], "allowed_mentions": { "parse": [] } }))
    }

    /// The message of this line posted as `kind`, a card when the settings want one; `notes` gets what the log should
    /// hear (art that is missing: the card is drawn without it).
    pub fn post(&self, kind: Kind, cfg: &Config, notes: &mut Vec<String>) -> Result<Message, String> {
        let text = self.message(kind)?;
        if !cfg.card(kind) || !card::can_draw(kind) {
            return Ok(Message::text(text));
        }
        match card::render(self, kind, cfg.art_dir.as_deref()) {
            Ok(c) => {
                notes.extend(c.notes);
                Ok(Message { json: self.slim(&text, kind)?, card: Some(c.png), fallback: Some(text) })
            }
            Err(e) => {
                notes.push(format!("no card ({e}): posted as text"));
                Ok(Message::text(text))
            }
        }
    }

    /// The text message cut down to go with its card: the title and colour, the first line (the week roll: track and
    /// car, and the week's end in each reader's own time), the card as the embed's image.
    fn slim(&self, text: &Value, kind: Kind) -> Result<Value, String> {
        let em = &text["embeds"][0];
        let first = em["description"].as_str().and_then(|d| d.lines().next()).unwrap_or_default();
        let description = if kind == Kind::Weekly {
            let ends = self.num("ends_ms")? / 1000;
            format!("{first}\nEnds <t:{ends}:F> (<t:{ends}:R>)")
        } else {
            first.to_owned()
        };
        Ok(json!({
            "embeds": [{ "title": em["title"], "description": description, "color": em["color"], "image": { "url": format!("attachment://{CARD_FILE}") } }],
            "allowed_mentions": { "parse": [] },
            "attachments": [{ "id": 0, "filename": CARD_FILE }],
        }))
    }

    /// `Goldbridge · Python V12`
    fn track_and_car(&self) -> Result<String, String> {
        Ok(format!("**{}** \u{b7} **{}**", md(self.text("track_name")?), md(self.text("car_name")?)))
    }

    /// The small line under a lap: track, car and week (a footer shows no markdown).
    fn footer(&self) -> Result<Value, String> {
        let mut s = format!("{} \u{b7} {} \u{b7} {}", self.text("track_name")?, self.text("car_name")?, self.text("week")?);
        if let Some(n) = self.opt("drivers") {
            s.push_str(&format!(" \u{b7} {n} driver{}", if n == 1 { "" } else { "s" }));
        }
        Ok(json!({ "text": s }))
    }

    fn weekly(&self) -> Result<Value, String> {
        let weather = match self.text("weather")? {
            "dry" => "Dry",
            "light" => "Light rain",
            "heavy" => "Heavy rain",
            w => return Err(format!("unknown weather \"{w}\"")),
        };
        let ends = self.num("ends_ms")? / 1000;
        let mut fields = vec![
            json!({ "name": "Weather", "value": weather, "inline": true }),
            json!({ "name": "Attempts", "value": format!("{} a day", self.num("attempts")?), "inline": true }),
            json!({ "name": "Ends", "value": format!("<t:{ends}:F> (<t:{ends}:R>)"), "inline": false }),
        ];
        if self.body.get("blind").and_then(Value::as_bool) == Some(true) {
            fields.push(json!({ "name": "Blind Sunday", "value": "New top 10 times stay hidden during the last 24 hours." }));
        }
        Ok(json!({
            "title": format!("Weekly challenge {}", self.text("week")?),
            "description": self.track_and_car()?,
            "color": ORANGE,
            "fields": fields,
        }))
    }

    fn leader(&self) -> Result<Value, String> {
        let (name, ms) = (md(self.text("name")?), self.num("ms")?);
        let (prev, leader) = (self.opt("prev_ms"), self.opt("leader_ms"));
        let held = self.opt("from") == Some(1);
        let (title, text) = if held {
            match prev {
                // the lap that counts became an official one, no faster
                Some(p) if ms >= p => ("Fastest lap", format!("**{name}** keeps the lead with an official lap: **{}**", time(ms))),
                _ => ("Fastest lap", format!("**{name}** goes faster still: **{}**{}", time(ms), gap(ms, prev))),
            }
        } else if self.opt("drivers") == Some(1) {
            ("New leader", format!("**{name}** sets the week's first time: **{}**", time(ms)))
        } else {
            ("New leader", format!("**{name}** takes the lead: **{}**{}", time(ms), gap(ms, leader)))
        };
        let mut lines = vec![text];
        if !held {
            lines.extend(self.passed()?);
        }
        lines.extend(self.unofficial());
        Ok(json!({ "title": title, "description": lines.join("\n"), "color": PURPLE, "footer": self.footer()? }))
    }

    fn places(&self) -> Result<Value, String> {
        let (name, to, ms) = (md(self.text("name")?), self.num("to")?, self.num("ms")?);
        let climb = match self.opt("from") {
            Some(from) => format!("**{name}** climbs to **P{to}** (from P{from})"),
            None => format!("**{name}** enters at **P{to}**"),
        };
        // the gap is to the leader, and blind Sunday may hide the leader's time
        let behind = self.opt("leader_ms").map_or_else(String::new, |l| format!(" ({} to the leader)", gap_s(ms, l)));
        let mut lines = vec![climb, format!("Lap **{}**{behind}", time(ms))];
        lines.extend(self.passed()?);
        lines.extend(self.unofficial());
        Ok(json!({ "title": "Position change", "description": lines.join("\n"), "color": BLUE, "footer": self.footer()? }))
    }

    fn passed(&self) -> Result<Option<String>, String> {
        let names: Vec<String> = self.list("passed")?.iter().filter_map(Value::as_str).map(md).collect();
        Ok((!names.is_empty()).then(|| format!("Passed: {}", names.join(", "))))
    }

    fn unofficial(&self) -> Option<String> {
        (self.body.get("official").and_then(Value::as_bool) == Some(false)).then(|| "*Unofficial lap*".to_owned())
    }

    fn blind(&self) -> Result<Value, String> {
        let ends = self.num("ends_ms")? / 1000;
        let text = format!(
            "{}\nThe last 24 hours of {} have started: new top {} times are hidden until the week ends <t:{ends}:R>.",
            self.track_and_car()?,
            self.text("week")?,
            self.num("hidden")?
        );
        Ok(json!({ "title": "Blind Sunday", "description": text, "color": GREY }))
    }

    fn week_final(&self) -> Result<Value, String> {
        let mut lines = vec![self.track_and_car()?, String::new()];
        for row in self.list("top")? {
            let (Some(place), Some(name), Some(ms)) = (row["place"].as_u64(), row["name"].as_str(), row["ms"].as_u64()) else {
                return Err("a row of top without place, name or ms".to_owned());
            };
            let mut line = format!("`P{place:<2}` **{}** {}", md(name), time(ms));
            if let Some(p) = row["points"].as_u64() {
                line.push_str(&format!(" \u{b7} {p} pts"));
            }
            if let Some(t) = row["tier"].as_str() {
                line.push_str(&format!(" \u{b7} {}", md(t)));
            }
            if row["official"].as_bool() == Some(false) {
                line.push_str(" \u{b7} *unofficial*");
            }
            lines.push(line);
        }
        let ups = self.list("tier_ups")?;
        if !ups.is_empty() {
            lines.push("\n**Moved up**".to_owned());
            for up in ups.iter().take(UPS_MAX) {
                let (Some(name), Some(from), Some(to)) = (up["name"].as_str(), up["from"].as_str(), up["to"].as_str()) else {
                    return Err("a tier promotion without name, from or to".to_owned());
                };
                lines.push(format!("{}: {} \u{2192} **{}**", md(name), md(from), md(to)));
            }
            if ups.len() > UPS_MAX {
                lines.push(format!("and {} more", ups.len() - UPS_MAX));
            }
        }
        Ok(json!({
            "title": format!("Final result {}", self.text("week")?),
            "description": lines.join("\n"),
            "color": GOLD,
            "footer": { "text": format!("{} drivers", self.num("drivers")?) },
        }))
    }

    fn season(&self) -> Result<Value, String> {
        let medals = ["\u{1f947}", "\u{1f948}", "\u{1f949}"];
        let podium: Vec<String> = self.list("podium")?.iter().filter_map(Value::as_str).zip(medals).map(|(n, m)| format!("{m} **{}**", md(n))).collect();
        let text = if podium.is_empty() { "Nobody scored this season.".to_owned() } else { podium.join("\n") };
        Ok(json!({ "title": format!("Season {} is over", self.text("season")?), "description": text, "color": GOLD }))
    }
}

/// A lap time as the Remaster menus write it: `m:ss.mmm`.
pub(crate) fn time(ms: u64) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, (ms / 1000) % 60, ms % 1000)
}

/// `-0.310 s`: `ms` against `than`.
fn gap_s(ms: u64, than: u64) -> String {
    let d = ms.abs_diff(than);
    let sign = if ms < than { "-" } else { "+" };
    format!("{sign}{}.{:03} s", d / 1000, d % 1000)
}

/// ` (-0.310 s)`, or nothing without a time to compare with.
fn gap(ms: u64, than: Option<u64>) -> String {
    than.map_or_else(String::new, |t| format!(" ({})", gap_s(ms, t)))
}

/// A player's text as it is: no markdown, no mention markup, no link.
pub fn md(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 4);
    for c in s.chars().filter(|c| !c.is_control()) {
        if matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '[' | ']' | '(' | ')' | '<' | '>' | '#') {
            o.push('\\');
        }
        o.push(c);
    }
    // a zero-width space: Discord makes no link of it
    o.replace("://", ":/\u{200b}/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn cfg(extra: &str) -> Config {
        Config::parse(&format!("FeedFile f\n{extra}"), Path::new("")).unwrap()
    }

    const WEEK: &str = r#""week":"2026-W49","track":8,"track_name":"Goldbridge","car":3,"car_name":"Python V12","weather":"light""#;

    #[allow(clippy::too_many_arguments)]
    fn lap(name: &str, ms: u64, from: &str, to: u32, prev: &str, leader: &str, passed: &str, drivers: u32) -> Event {
        Event::parse(&format!(
            r#"{{"v":1,"key":"lap-1","kind":"lap","at_ms":1000,{WEEK},"name":"{name}","ms":{ms},"official":true,"from":{from},"to":{to},"prev_ms":{prev},"leader_ms":{leader},"lap_at_ms":1,"passed":[{passed}],"drivers":{drivers},"top":[]}}"#
        ))
        .unwrap()
    }

    fn text(e: &Event, kind: Kind) -> String {
        e.message(kind).unwrap()["embeds"][0]["description"].as_str().unwrap().to_owned()
    }

    #[test]
    fn a_lap_is_a_new_leader_a_climb_or_nothing() {
        let c = cfg("");
        let sel = |from: &str, to| lap("Ann", 1, from, to, "null", "null", "", 9).select(&c).unwrap();
        assert_eq!(sel("3", 1), Some(Kind::Leader));
        assert_eq!(sel("1", 1), Some(Kind::Leader));
        assert_eq!(sel("7", 5), Some(Kind::Places));
        assert_eq!(sel("null", 4), Some(Kind::Places));
        assert_eq!(sel("7", 6), None);
        assert_eq!(sel("4", 4), None);
        // `Posts` and `PlacesTop` are obeyed; the lead is never posted as a climb
        let only = cfg("Posts places\nPlacesTop 10");
        assert_eq!(lap("Ann", 1, "3", 1, "null", "null", "", 9).select(&only).unwrap(), None);
        assert_eq!(lap("Ann", 1, "null", 10, "null", "null", "", 12).select(&only).unwrap(), Some(Kind::Places));
    }

    #[test]
    fn what_a_leader_post_says() {
        let t = text(&lap("Ann", 83_450, "3", 1, "84000", "83760", r#""Bob","Cid""#, 12), Kind::Leader);
        assert_eq!(t, "**Ann** takes the lead: **1:23.450** (-0.310 s)\nPassed: Bob, Cid");
        let t = text(&lap("Ann", 83_450, "1", 1, "84000", "84000", "", 12), Kind::Leader);
        assert_eq!(t, "**Ann** goes faster still: **1:23.450** (-0.550 s)");
        let t = text(&lap("Ann", 84_000, "1", 1, "84000", "84000", "", 12), Kind::Leader);
        assert_eq!(t, "**Ann** keeps the lead with an official lap: **1:24.000**");
        let t = text(&lap("Ann", 61_005, "null", 1, "null", "null", "", 1), Kind::Leader);
        assert_eq!(t, "**Ann** sets the week's first time: **1:01.005**");
        let m = lap("Ann", 83_450, "3", 1, "null", "null", "", 12).message(Kind::Leader).unwrap();
        assert_eq!(m["embeds"][0]["footer"]["text"], "Goldbridge \u{b7} Python V12 \u{b7} 2026-W49 \u{b7} 12 drivers");
        assert_eq!(m["allowed_mentions"], json!({ "parse": [] }));
    }

    #[test]
    fn what_a_climb_says() {
        let t = text(&lap("Ann", 84_100, "7", 4, "85000", "83000", r#""Bob""#, 12), Kind::Places);
        assert_eq!(t, "**Ann** climbs to **P4** (from P7)\nLap **1:24.100** (+1.100 s to the leader)\nPassed: Bob");
        let t = text(&lap("Ann", 84_100, "null", 4, "null", "null", "", 12), Kind::Places);
        assert_eq!(t, "**Ann** enters at **P4**\nLap **1:24.100**");
    }

    #[test]
    fn the_week_the_blind_day_the_final_and_the_season() {
        let c = cfg("");
        let e = Event::parse(&format!(r#"{{"v":1,"key":"roll","kind":"week_rolled","at_ms":1,{WEEK},"attempts":10,"ends_ms":1765152000000,"blind":true}}"#)).unwrap();
        assert_eq!(e.select(&c).unwrap(), Some(Kind::Weekly));
        let m = e.message(Kind::Weekly).unwrap();
        let em = &m["embeds"][0];
        assert_eq!((em["title"].as_str().unwrap(), em["description"].as_str().unwrap()), ("Weekly challenge 2026-W49", "**Goldbridge** \u{b7} **Python V12**"));
        assert_eq!(em["fields"][0]["value"], "Light rain");
        assert_eq!(em["fields"][1]["value"], "10 a day");
        assert_eq!(em["fields"][2]["value"], "<t:1765152000:F> (<t:1765152000:R>)");
        assert_eq!(em["fields"].as_array().unwrap().len(), 4);

        let e = Event::parse(&format!(r#"{{"v":1,"key":"blind","kind":"blind_started","at_ms":1,{WEEK},"ends_ms":1765152000000,"hidden":10}}"#)).unwrap();
        assert_eq!(e.select(&c).unwrap(), Some(Kind::Blind));
        assert!(text(&e, Kind::Blind).ends_with("new top 10 times are hidden until the week ends <t:1765152000:R>."));

        let e = Event::parse(&format!(
            r#"{{"v":1,"key":"final","kind":"week_final","at_ms":1,{WEEK},"drivers":2,"top":[{{"place":1,"name":"Ann","ms":80000,"official":true,"points":50,"tier":"Pro"}},{{"place":2,"name":"Bob","ms":81000,"official":false,"points":40,"tier":"Club"}}],"tier_ups":[{{"name":"Ann","from":"Club","to":"Pro"}}]}}"#
        ))
        .unwrap();
        assert_eq!(e.select(&c).unwrap(), Some(Kind::Final));
        assert_eq!(
            text(&e, Kind::Final),
            "**Goldbridge** \u{b7} **Python V12**\n\n`P1 ` **Ann** 1:20.000 \u{b7} 50 pts \u{b7} Pro\n`P2 ` **Bob** 1:21.000 \u{b7} 40 pts \u{b7} Club \u{b7} *unofficial*\n\n**Moved up**\nAnn: Club \u{2192} **Pro**"
        );

        let e = Event::parse(r#"{"v":1,"key":"season-2026-Q4","kind":"season_over","at_ms":1,"season":"2026-Q4","podium":["Ann","Bob"]}"#).unwrap();
        assert_eq!(e.select(&c).unwrap(), Some(Kind::Season));
        assert_eq!(text(&e, Kind::Season), "\u{1f947} **Ann**\n\u{1f948} **Bob**");
    }

    #[test]
    fn a_card_goes_with_a_slim_embed() {
        let c = cfg("PlacesStyle card\nLeaderStyle text");
        let mut notes = Vec::new();
        let roll = card::sample(Kind::Weekly).unwrap();
        let m = roll.post(Kind::Weekly, &c, &mut notes).unwrap();
        assert!(m.card.as_ref().is_some_and(|p| p.starts_with(b"\x89PNG")));
        let em = &m.json["embeds"][0];
        assert_eq!(em["title"], "Weekly challenge 2026-W49");
        assert_eq!(em["description"], "**Goldbridge** \u{b7} **Python V12**\nEnds <t:1796601600:F> (<t:1796601600:R>)");
        assert_eq!((em["image"]["url"].as_str(), em.get("fields")), (Some("attachment://card.png"), None));
        assert_eq!(m.json["attachments"], json!([{ "id": 0, "filename": "card.png" }]));
        assert_eq!(m.json["allowed_mentions"], json!({ "parse": [] }));
        assert_eq!(m.without_card().unwrap().json, roll.message(Kind::Weekly).unwrap());

        let climb = card::sample(Kind::Places).unwrap();
        let m = climb.post(Kind::Places, &c, &mut notes).unwrap();
        assert_eq!(m.json["embeds"][0]["description"], "**Dee** climbs to **P5** (from P8)");
        // LeaderStyle text: the post of phase 2
        let lead = card::sample(Kind::Leader).unwrap();
        assert_eq!(lead.post(Kind::Leader, &c, &mut notes).unwrap(), Message::text(lead.message(Kind::Leader).unwrap()));
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn a_name_is_only_text() {
        assert_eq!(md("**a_b** `c` <@12> [x](y)"), r"\*\*a\_b\*\* \`c\` \<@12\> \[x\]\(y\)");
        assert_eq!(md("http://a.io\n"), "http:/\u{200b}/a.io");
        let t = text(&lap("<b>*Ann*", 83_450, "3", 1, "null", "null", r#""_Bob_""#, 12), Kind::Leader);
        assert_eq!(t, "**\\<b\\>\\*Ann\\*** takes the lead: **1:23.450**\nPassed: \\_Bob\\_");
    }

    #[test]
    fn a_line_that_cannot_be_read_says_why() {
        assert!(Event::parse("{\"v\":1,\"ke").unwrap_err().starts_with("not JSON"));
        assert!(Event::parse(r#"{"v":2,"key":"k","kind":"lap","at_ms":1}"#).unwrap_err().contains("update motorhead-discord"));
        assert_eq!(Event::parse(r#"{"v":1,"kind":"lap","at_ms":1}"#).unwrap_err(), "no key");
        let e = Event::parse(r#"{"v":1,"key":"k","kind":"party","at_ms":1}"#).unwrap();
        assert!(e.select(&cfg("")).unwrap_err().contains("unknown kind"));
        let e = Event::parse(r#"{"v":1,"key":"k","kind":"week_rolled","at_ms":1}"#).unwrap();
        assert_eq!(e.message(Kind::Weekly).unwrap_err(), "no weather");
    }
}
