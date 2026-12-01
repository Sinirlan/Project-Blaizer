//! The chat lines over a multiplayer race (#7 phase 7a): what the room's chat kept arriving while the race runs,
//! the line being typed, and the wrapping both HUDs share. The drawing is in `hud.rs` (CLASSIC) and
//! `hud_glass.rs` (REMASTER).

use crate::front::menu_modern::ChatLine;
use std::collections::VecDeque;

/// The id of the race's chat line in `Game::editing` (the Multi page takes 20..=29).
pub const EDIT_ID: usize = 30;
/// Seconds a line stays on screen, and the last second of it it fades out in.
pub const CHAT_SHOW: f32 = 10.0;
pub const CHAT_FADE: f32 = 1.0;
/// Lines kept, and lines shown at most.
const KEEP: usize = 8;
pub const SHOWN: usize = 5;
/// Rows one line takes at most when wrapped.
pub const MAX_ROWS: usize = 2;

/// The chat of one race: lines with their age, and the text being typed.
#[derive(Default, Debug)]
pub struct RaceChat {
    lines: VecDeque<(f32, ChatLine)>,
    /// the line being typed (`Game::editing` holds `EDIT_ID` while it is open)
    pub text: String,
}

impl RaceChat {
    /// A line arrived (age 0).
    pub fn push(&mut self, line: ChatLine) {
        self.lines.push_back((0.0, line));
        while self.lines.len() > KEEP {
            self.lines.pop_front();
        }
    }

    /// `dt` seconds passed.
    pub fn tick(&mut self, dt: f32) {
        for (age, _) in &mut self.lines {
            *age += dt;
        }
        while self.lines.front().is_some_and(|(a, _)| *a >= CHAT_SHOW) {
            self.lines.pop_front();
        }
    }

    /// The lines to draw, oldest first, with their opacity: the newest `SHOWN` that are young enough; while typing
    /// the recent lines stay, fully opaque.
    pub fn visible(&self, typing: bool) -> Vec<(f32, &ChatLine)> {
        let mut v: Vec<(f32, &ChatLine)> = self
            .lines
            .iter()
            .filter(|(a, _)| typing || *a < CHAT_SHOW)
            .map(|(a, l)| (if typing { 1.0 } else { ((CHAT_SHOW - a) / CHAT_FADE).clamp(0.0, 1.0) }, l))
            .collect();
        let skip = v.len().saturating_sub(SHOWN);
        v.drain(..skip);
        v
    }
}

/// `text` broken into rows at its spaces: the first row at most `first_w` wide, the others `next_w`, at most `rows`
/// of them (the rest is cut). `width` measures a string. A word wider than a row is cut by characters.
pub fn wrap(text: &str, first_w: f32, next_w: f32, rows: usize, width: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let limit = |n: usize| if n == 0 { first_w } else { next_w };
    for word in text.split_whitespace() {
        let mut word = word.to_owned();
        loop {
            let next = if line.is_empty() { word.clone() } else { format!("{line} {word}") };
            if width(&next) <= limit(out.len()) {
                line = next;
                break;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
                if out.len() >= rows {
                    return out;
                }
                continue;
            }
            // a word that is wider than a row alone: as many characters as fit
            let chars: Vec<char> = word.chars().collect();
            let mut n = 1;
            while n < chars.len() && width(&chars[..=n].iter().collect::<String>()) <= limit(out.len()) {
                n += 1;
            }
            out.push(chars[..n].iter().collect());
            if out.len() >= rows {
                return out;
            }
            word = chars[n..].iter().collect();
            if word.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() && out.len() < rows {
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str) -> ChatLine {
        ChatLine { from: Some(("A".into(), [1, 2, 3])), text: t.into() }
    }

    #[test]
    fn lines_age_fade_and_leave() {
        let mut c = RaceChat::default();
        for i in 0..7 {
            c.push(line(&i.to_string()));
        }
        // 7 pushed, 5 shown, newest last
        let v = c.visible(false);
        assert_eq!(v.len(), SHOWN);
        assert_eq!(v.last().unwrap().1.text, "6");
        assert!(v.iter().all(|(a, _)| *a == 1.0));
        c.tick(CHAT_SHOW - 0.5);
        assert!((c.visible(false)[0].0 - 0.5).abs() < 1e-4);
        c.tick(1.0);
        assert!(c.visible(false).is_empty());
    }

    #[test]
    fn typing_keeps_the_recent_lines_up() {
        let mut c = RaceChat::default();
        c.push(line("hi"));
        c.tick(CHAT_SHOW - 0.1);
        assert_eq!(c.visible(true)[0].0, 1.0);
        let mut c = RaceChat::default();
        for i in 0..20 {
            c.push(line(&i.to_string()));
        }
        assert_eq!(c.lines.len(), KEEP);
    }

    #[test]
    fn wraps_at_spaces_and_cuts_long_words() {
        let w = |s: &str| s.chars().count() as f32;
        assert_eq!(wrap("hello big world", 9.0, 9.0, 2, &w), vec!["hello big", "world"]);
        assert_eq!(wrap("a b", 20.0, 20.0, 2, &w), vec!["a b"]);
        // the first row is narrower (the sender's name is in front of it)
        assert_eq!(wrap("hello big world", 5.0, 9.0, 3, &w), vec!["hello", "big world"]);
        // at most `rows`
        assert_eq!(wrap("aaa bbb ccc ddd", 3.0, 3.0, 2, &w), vec!["aaa", "bbb"]);
        // one word wider than a row is cut by characters
        assert_eq!(wrap("abcdefgh", 3.0, 3.0, 3, &w), vec!["abc", "def", "gh"]);
        assert!(wrap("", 5.0, 5.0, 2, &w).is_empty());
    }

    #[test]
    fn the_chat_keys_are_the_digits_of_both_rows() {
        use crate::front::menu_modern::digit_of;
        use winit::keyboard::KeyCode;
        assert_eq!(digit_of(KeyCode::Digit0), Some(0));
        assert_eq!(digit_of(KeyCode::Numpad7), Some(7));
        assert_eq!(digit_of(KeyCode::KeyT), None);
    }
}
