//! The editing state of the text field being typed into (#707): a caret, a selection, undo / redo and the
//! common keys (arrows, Home / End, Delete, Ctrl+A, Ctrl+Z / Y, Ctrl+Backspace / Delete). The text itself stays in
//! the field's own `String` (settings, Multi forms, chat lines); `Game::edit_field` lends it out with its limit and
//! filter. Positions count characters, not bytes. The clipboard keys are `main`'s (it holds the clipboard).
//!
//! [design choice] the original's fields only append and Backspace (0x466c28); both modes get the full set here,
//! and with the caret at the end and nothing selected a field draws exactly as before.

use winit::keyboard::KeyCode;

/// `LineEdit::owner` of the recorded race's name (the other fields use their `Game::editing` id).
pub const DEMO_OWNER: usize = usize::MAX;
/// Undo steps kept per field.
const UNDO_MAX: usize = 64;

#[derive(Clone, Default)]
struct Snap {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Default)]
pub struct LineEdit {
    /// where typing goes; with `anchor` it spans the selection (empty when equal)
    caret: usize,
    anchor: usize,
    /// the field this state belongs to (`Game::editing` id or `DEMO_OWNER`); another field starts afresh
    owner: Option<usize>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// the last change was typed characters: the next ones join its undo step
    typing: bool,
}

/// What a draw site shows of a field: the visible run of the text and where the caret and the selection fall in
/// it (`view`, measured with the site's own width function).
pub struct View {
    pub shown: String,
    /// the caret's character index within `shown`, and whether it sits after its last character
    pub caret: usize,
    pub caret_at_end: bool,
    /// the selected span within `shown` (character indices), when there is one
    pub sel: Option<(usize, usize)>,
}

fn byte(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map_or(text.len(), |(b, _)| b)
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// The start of the word before `at` (spaces first, then the word).
fn word_left(text: &str, at: usize) -> usize {
    let c: Vec<char> = text.chars().collect();
    let mut i = at.min(c.len());
    while i > 0 && c[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !c[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

/// The start of the word after `at` (the rest of this word, then the spaces).
fn word_right(text: &str, at: usize) -> usize {
    let c: Vec<char> = text.chars().collect();
    let mut i = at.min(c.len());
    while i < c.len() && !c[i].is_whitespace() {
        i += 1;
    }
    while i < c.len() && c[i].is_whitespace() {
        i += 1;
    }
    i
}

impl LineEdit {
    /// Bind the state to field `owner`: a different field (or the same one opened again after `release`) starts
    /// with the caret at the end and no undo; the same one only clamps to text changed elsewhere.
    pub fn own(&mut self, owner: usize, text: &str) {
        if self.owner != Some(owner) {
            *self = LineEdit { caret: chars(text), anchor: chars(text), owner: Some(owner), ..LineEdit::default() };
        }
        let n = chars(text);
        self.caret = self.caret.min(n);
        self.anchor = self.anchor.min(n);
    }

    /// Typing ended: the next field (even the same one) starts afresh.
    pub fn release(&mut self) {
        self.owner = None;
    }

    pub fn owner(&self) -> Option<usize> {
        self.owner
    }

    /// The selection as (start, end), start <= end.
    pub fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selected<'a>(&self, text: &'a str) -> &'a str {
        let (a, b) = self.sel();
        &text[byte(text, a)..byte(text, b)]
    }

    fn snap(&mut self, text: &str, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push(Snap { text: text.to_string(), caret: self.caret, anchor: self.anchor });
            if self.undo.len() > UNDO_MAX {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = typing;
    }

    /// Remove characters `a..b` (an undo step first) and put the caret at `a`.
    fn delete(&mut self, text: &mut String, a: usize, b: usize) -> bool {
        if a >= b {
            return false;
        }
        self.snap(text, false);
        text.replace_range(byte(text, a)..byte(text, b), "");
        self.caret = a;
        self.anchor = a;
        true
    }

    /// Type (or paste) `s` over the selection: characters `allow` refuses are left out, and the field stops at
    /// `max` characters. Whether the text changed.
    pub fn insert(&mut self, text: &mut String, s: &str, max: usize, allow: impl Fn(char) -> bool) -> bool {
        let (a, b) = self.sel();
        let room = max.saturating_sub(chars(text) - (b - a));
        let add: String = s.chars().filter(|&c| allow(c)).take(room).collect();
        if add.is_empty() {
            return false;
        }
        // one undo step per run of typed characters; a paste (more than one) is its own step
        let single = chars(&add) == 1 && a == b;
        if !single {
            self.typing = false;
        }
        self.snap(text, single);
        text.replace_range(byte(text, a)..byte(text, b), &add);
        self.caret = a + chars(&add);
        self.anchor = self.caret;
        true
    }

    /// Paste: line breaks and tabs become spaces, then as `insert`.
    pub fn paste(&mut self, text: &mut String, s: &str, max: usize, allow: impl Fn(char) -> bool) -> bool {
        let flat: String = s.replace("\r\n", " ").chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        self.typing = false;
        let done = self.insert(text, &flat, max, allow);
        self.typing = false;
        done
    }

    /// Cut the selection out (an undo step); the text cut.
    pub fn cut(&mut self, text: &mut String) -> String {
        let out = self.selected(text).to_string();
        let (a, b) = self.sel();
        self.delete(text, a, b);
        out
    }

    fn restore(&mut self, text: &mut String, s: Snap) -> Snap {
        let now = Snap { text: std::mem::replace(text, s.text), caret: self.caret, anchor: self.anchor };
        self.caret = s.caret.min(chars(text));
        self.anchor = s.anchor.min(chars(text));
        now
    }

    /// An editing key: whether it was one (it then leaves the field open). Enter, Esc, Up / Down and other keys
    /// are the field's own handler's.
    pub fn key(&mut self, text: &mut String, k: KeyCode, ctrl: bool, shift: bool) -> bool {
        let n = chars(text);
        let (a, b) = self.sel();
        let moved = |s: &mut Self, to: usize| {
            s.caret = to;
            if !shift {
                s.anchor = to;
            }
            s.typing = false;
            true
        };
        match k {
            KeyCode::KeyA if ctrl => {
                self.anchor = 0;
                self.caret = n;
                self.typing = false;
                true
            }
            KeyCode::KeyZ if ctrl && shift => self.redo_step(text),
            KeyCode::KeyY if ctrl => self.redo_step(text),
            KeyCode::KeyZ if ctrl => {
                if let Some(s) = self.undo.pop() {
                    let now = self.restore(text, s);
                    self.redo.push(now);
                }
                self.typing = false;
                true
            }
            // with a selection and no Shift, Left / Right drop it at its start / end
            KeyCode::ArrowLeft if !shift && a != b => moved(self, a),
            KeyCode::ArrowRight if !shift && a != b => moved(self, b),
            KeyCode::ArrowLeft => moved(self, if ctrl { word_left(text, self.caret) } else { self.caret.saturating_sub(1) }),
            KeyCode::ArrowRight => moved(self, if ctrl { word_right(text, self.caret) } else { (self.caret + 1).min(n) }),
            KeyCode::Home => moved(self, 0),
            KeyCode::End => moved(self, n),
            KeyCode::Backspace => {
                if a != b {
                    self.delete(text, a, b);
                } else {
                    let from = if ctrl { word_left(text, a) } else { a.saturating_sub(1) };
                    self.delete(text, from, a);
                }
                true
            }
            KeyCode::Delete => {
                if a != b {
                    self.delete(text, a, b);
                } else {
                    let to = if ctrl { word_right(text, a) } else { (a + 1).min(n) };
                    self.delete(text, a, to);
                }
                true
            }
            _ => false,
        }
    }

    fn redo_step(&mut self, text: &mut String) -> bool {
        if let Some(s) = self.redo.pop() {
            let now = self.restore(text, s);
            self.undo.push(now);
        }
        self.typing = false;
        true
    }

}

/// The part of `text` a field `room` wide shows with the caret at `caret` and the selection's other end at `anchor`
/// (`Game::edit_marks`): all of it when it fits, else the run that ends at the caret (the text's tail with the caret
/// at the end, as the fields always showed) and goes on to the right while it fits. `width` is the site's own measure.
pub fn view(text: &str, (caret, anchor): (usize, usize), room: f32, width: impl Fn(&str) -> f32) -> View {
    let c: Vec<char> = text.chars().collect();
    let caret = caret.min(c.len());
    let s = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    let (first, last) = if width(text) <= room {
        (0, c.len())
    } else {
        let first = (0..=caret).find(|&f| width(&s(f, caret)) <= room).unwrap_or(caret);
        let mut last = caret;
        while last < c.len() && width(&s(first, last + 1)) <= room {
            last += 1;
        }
        (first, last)
    };
    let (a, b) = (caret.min(anchor), caret.max(anchor));
    let (sa, sb) = (a.clamp(first, last), b.clamp(first, last));
    View {
        shown: s(first, last),
        caret: caret.clamp(first, last) - first,
        caret_at_end: caret >= last,
        sel: (sa < sb).then_some((sa - first, sb - first)),
    }
}

impl View {
    /// The shown text before character `i` (for measuring the caret / selection x).
    pub fn head(&self, i: usize) -> &str {
        &self.shown[..byte(&self.shown, i)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> LineEdit {
        let mut e = LineEdit::default();
        e.own(0, text);
        e
    }

    #[test]
    fn types_at_the_caret_and_keeps_the_limit() {
        let mut t = "ace".to_string();
        let mut e = ed(&t);
        e.key(&mut t, KeyCode::ArrowLeft, false, false);
        e.key(&mut t, KeyCode::ArrowLeft, false, false);
        e.insert(&mut t, "b", 5, |_| true);
        assert_eq!((t.as_str(), e.caret()), ("abce", 2));
        e.insert(&mut t, "xyz", 5, |c| c != 'y');
        assert_eq!(t, "abxce", "filtered, then cut at the limit");
    }

    #[test]
    fn selection_is_replaced_and_cut() {
        let mut t = "hello world".to_string();
        let mut e = ed(&t);
        e.key(&mut t, KeyCode::ArrowLeft, true, true);
        assert_eq!(e.selected(&t), "world");
        e.insert(&mut t, "Q", 99, |_| true);
        assert_eq!(t, "hello Q");
        e.key(&mut t, KeyCode::KeyA, true, false);
        assert_eq!(e.cut(&mut t), "hello Q");
        assert!(t.is_empty());
    }

    #[test]
    fn words_and_deletes() {
        let mut t = "one two  three".to_string();
        let mut e = ed(&t);
        e.key(&mut t, KeyCode::Backspace, true, false);
        assert_eq!(t, "one two  ");
        e.key(&mut t, KeyCode::Home, false, false);
        e.key(&mut t, KeyCode::ArrowRight, true, false);
        assert_eq!(e.caret(), 4);
        e.key(&mut t, KeyCode::Delete, true, false);
        assert_eq!(t, "one ");
        e.key(&mut t, KeyCode::Home, false, false);
        e.key(&mut t, KeyCode::Delete, false, false);
        assert_eq!(t, "ne ");
    }

    #[test]
    fn undo_groups_typing_and_redo() {
        let mut t = String::new();
        let mut e = ed(&t);
        for c in ["a", "b", "c"] {
            e.insert(&mut t, c, 99, |_| true);
        }
        e.key(&mut t, KeyCode::Backspace, false, false);
        e.key(&mut t, KeyCode::KeyZ, true, false);
        assert_eq!(t, "abc");
        e.key(&mut t, KeyCode::KeyZ, true, false);
        assert_eq!(t, "", "the typed run is one step");
        e.key(&mut t, KeyCode::KeyY, true, false);
        assert_eq!(t, "abc");
        e.key(&mut t, KeyCode::KeyZ, true, true);
        assert_eq!(t, "ab");
    }

    #[test]
    fn paste_flattens_lines() {
        let mut t = String::new();
        let mut e = ed(&t);
        e.paste(&mut t, "a\r\nb\tc\n", 99, |c| c.is_ascii_graphic() || c == ' ');
        assert_eq!(t, "a b c ");
    }

    #[test]
    fn owner_change_resets_and_clamps() {
        let mut t = "abc".to_string();
        let mut e = ed(&t);
        e.key(&mut t, KeyCode::Home, false, false);
        e.own(0, "ab");
        assert_eq!(e.caret(), 0, "same field: the caret stays");
        e.release();
        e.own(0, "ab");
        assert_eq!(e.caret(), 2, "opened again: at the end");
    }

    #[test]
    fn multibyte_safe() {
        let mut t = "åäö".to_string();
        let mut e = ed(&t);
        e.key(&mut t, KeyCode::ArrowLeft, false, true);
        assert_eq!(e.selected(&t), "ö");
        e.key(&mut t, KeyCode::Backspace, false, false);
        assert_eq!(t, "åä");
    }

    #[test]
    fn view_scrolls_to_the_caret() {
        // one unit per character, room for 4
        let w = |s: &str| s.chars().count() as f32;
        let t = "abcdefgh";
        let v = view(t, (8, 8), 4.0, w);
        assert_eq!((v.shown.as_str(), v.caret, v.caret_at_end), ("efgh", 4, true), "the tail, as before");
        let v = view(t, (1, 3), 4.0, w);
        assert_eq!((v.shown.as_str(), v.caret, v.sel), ("abcd", 1, Some((1, 3))));
        assert_eq!(v.head(v.caret), "a");
    }
}
