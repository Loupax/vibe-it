//! C-PICK-MIGRATE: `:help` in a floating window of its own (KEYS.md "Help", T250-T256; DECISIONS.md
//! 2026-12-04 "The pickers and `:help` on floating windows").
//!
//! The help page (`help.html`, built into the binary) is read into a **document**: paragraphs of styled
//! text (`Para`), turned into the rows of a shell-owned text buffer (`float::TextBuf::doc`) and wrapped to
//! its window's width when the window is drawn (`Floats::reflow`, the painter measures the words). The
//! window is focusable and opens focused, so every key is its own (C-FLOATWIN T200): `j`/`k` and the other
//! scroll keys move it (`Keys::help_key`), Esc or `:q` close it through the floating windows' own paths
//! (T203, T204), and the page under it is never touched: no navigation, no scroll, no key.
//!
//! The HTML is the shell's own and simple (headings, paragraphs, lists, two-column tables, `code`, `b`,
//! `em`): this is not an HTML parser, only what that file uses.

use std::collections::HashMap;

use smithay::input::keyboard::Keysym;
use smithay::utils::{Logical, Point};

use crate::config::{GHOST_FG, HELP_CODE_FG, HELP_HEAD_FG, STATUS_BAR_MODE_FG};
use crate::float::{BufOpts, Geom, Line, Rgb, Span, WinOpts};
use crate::keys::{KeyInput, Keys};
use crate::layout::Layout;

/// The help window's title (its keys, since nothing else says them).
pub const TITLE: &str = "help   j/k scroll, Ctrl-d/Ctrl-u half a page, gg/G top/bottom, Esc or :q closes";

/// The help window: 90% of the page each way, centred.
pub const GEOM: Geom = Geom {
    x: 0.05,
    y: 0.05,
    w: 0.9,
    h: 0.9,
};

/// One paragraph: its spans, and how many spaces start each of its continuation rows (a list item's, a
/// table row's hanging indent). An empty one is a blank row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Para {
    pub spans: Line,
    pub indent: usize,
}

/// A document: its paragraphs, and what its rows were last made from.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub paras: Vec<Para>,
    /// The width key the rows were wrapped at (`Floats::reflow`); None: one row per paragraph.
    pub wrapped: Option<(u32, u32)>,
    /// The paragraph each row belongs to.
    pub line_para: Vec<usize>,
}

impl Doc {
    pub fn new(paras: Vec<Para>) -> Doc {
        Doc {
            paras,
            wrapped: None,
            line_para: Vec::new(),
        }
    }

    /// The rows of every paragraph wrapped to `width` (`measure`'s unit; 0 or less: not wrapped), and the
    /// paragraph each row is from. Each word is measured once.
    pub fn wrap(&self, width: f32, measure: &mut dyn FnMut(&str) -> f32) -> (Vec<Line>, Vec<usize>) {
        let mut cache: HashMap<String, f32> = HashMap::new();
        let mut m = |t: &str| -> f32 {
            if let Some(&w) = cache.get(t) {
                return w;
            }
            let w = measure(t);
            cache.insert(t.to_string(), w);
            w
        };
        let (mut lines, mut owner) = (Vec::new(), Vec::new());
        for (i, p) in self.paras.iter().enumerate() {
            for l in wrap(p, width, &mut m) {
                lines.push(l);
                owner.push(i);
            }
        }
        (lines, owner)
    }
}

/// Appends `text` in style (`fg`) to `line`, joined to its last span when that has the same style.
fn push(line: &mut Line, text: &str, fg: Option<Rgb>) {
    if let Some(last) = line.last_mut() {
        if last.fg == fg && last.bg.is_none() {
            last.text.push_str(text);
            return;
        }
    }
    line.push(Span {
        text: text.to_string(),
        fg,
        bg: None,
    });
}

/// One paragraph's rows no wider than `width` (a word wider than that has a row of its own), broken at
/// spaces; continuation rows start with `indent` spaces.
pub fn wrap(p: &Para, width: f32, measure: &mut dyn FnMut(&str) -> f32) -> Vec<Line> {
    if p.spans.is_empty() {
        return vec![Vec::new()];
    }
    if width <= 0.0 {
        return vec![p.spans.clone()];
    }
    let indent = " ".repeat(p.indent);
    let indent_w = measure(&indent);
    let mut out = Vec::new();
    let mut line: Line = Vec::new();
    let (mut x, mut words) = (0.0f32, 0usize);
    for span in &p.spans {
        // Pieces: a word with the spaces after it.
        let mut rest = span.text.as_str();
        while !rest.is_empty() {
            let word_end = rest.find(' ').unwrap_or(rest.len());
            let piece_end = rest[word_end..].find(|c| c != ' ').map_or(rest.len(), |i| word_end + i);
            let (piece, word) = (&rest[..piece_end], &rest[..word_end]);
            rest = &rest[piece_end..];
            if words > 0 && !word.is_empty() && x + measure(word) > width {
                // Trailing spaces of the row are dropped.
                if let Some(last) = line.last_mut() {
                    let t = last.text.trim_end().len();
                    last.text.truncate(t);
                }
                out.push(std::mem::take(&mut line));
                (x, words) = (0.0, 0);
                if !indent.is_empty() {
                    push(&mut line, &indent, None);
                    x = indent_w;
                }
            }
            if words == 0 && word.is_empty() {
                // Spaces at a row's start are not drawn.
                continue;
            }
            push(&mut line, piece, span.fg);
            x += measure(piece);
            words += 1;
        }
    }
    if let Some(last) = line.last_mut() {
        let t = last.text.trim_end().len();
        last.text.truncate(t);
    }
    out.push(line);
    out
}

/// `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&nbsp;` and numeric entities; anything else stays.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "hellip" => Some('…'),
            _ => name
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The help page's paragraphs: headings in `HELP_HEAD_FG` (the title in `STATUS_BAR_MODE_FG`), paragraphs
/// and list items (`• `) as text with `code` in `HELP_CODE_FG` and `b` in `STATUS_BAR_MODE_FG`, a table row
/// as its first cell, two spaces, then the rest (header rows dimmed); a blank row after each block.
pub fn parse(html: &str) -> Vec<Para> {
    let mut paras: Vec<Para> = Vec::new();
    let mut cur = Para::default();
    // Inline style stack depth.
    let (mut code, mut bold, mut head, mut th) = (0usize, 0usize, None::<Rgb>, false);
    let mut skip = 0usize; // inside <head>, <style>, <title>
    let mut cell = 0usize;
    let flush = |paras: &mut Vec<Para>, cur: &mut Para| {
        if let Some(last) = cur.spans.last_mut() {
            let t = last.text.trim_end().len();
            last.text.truncate(t);
        }
        cur.spans.retain(|s| !s.text.is_empty());
        if !cur.spans.is_empty() {
            paras.push(std::mem::take(cur));
        }
        *cur = Para::default();
    };
    let blank = |paras: &mut Vec<Para>| {
        if paras.last().is_some_and(|p| !p.spans.is_empty()) {
            paras.push(Para::default());
        }
    };
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |i| &r[i + 3..]);
            continue;
        }
        if rest.starts_with('<') {
            let end = rest.find('>').map_or(rest.len(), |i| i + 1);
            let tag = &rest[1..end.saturating_sub(1).max(1)];
            rest = &rest[end..];
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            match (name.as_str(), closing) {
                ("head" | "style" | "title" | "script", false) => skip += 1,
                ("head" | "style" | "title" | "script", true) => skip = skip.saturating_sub(1),
                ("h1" | "h2" | "h3", false) => {
                    flush(&mut paras, &mut cur);
                    blank(&mut paras);
                    head = Some(if name == "h1" { STATUS_BAR_MODE_FG } else { HELP_HEAD_FG });
                }
                ("h1" | "h2" | "h3", true) => {
                    head = None;
                    flush(&mut paras, &mut cur);
                }
                ("p" | "ul" | "ol" | "table" | "div" | "pre", _) => {
                    flush(&mut paras, &mut cur);
                    blank(&mut paras);
                }
                ("li", false) => {
                    flush(&mut paras, &mut cur);
                    push(&mut cur.spans, "• ", None);
                    cur.indent = 2;
                }
                ("li" | "tr", true) => flush(&mut paras, &mut cur),
                ("br", _) => flush(&mut paras, &mut cur),
                ("tr", false) => {
                    flush(&mut paras, &mut cur);
                    cur.indent = 4;
                    cell = 0;
                }
                ("td" | "th", false) => {
                    th = name == "th";
                    if cell > 0 {
                        let t = cur.spans.last().map_or(0, |s| s.text.trim_end().len());
                        if let Some(last) = cur.spans.last_mut() {
                            last.text.truncate(t);
                        }
                        push(&mut cur.spans, "   ", None);
                    }
                    cell += 1;
                }
                ("td" | "th", true) => th = false,
                ("code" | "kbd", false) => code += 1,
                ("code" | "kbd", true) => code = code.saturating_sub(1),
                ("b" | "strong", false) => bold += 1,
                ("b" | "strong", true) => bold = bold.saturating_sub(1),
                _ => {}
            }
            continue;
        }
        let end = rest.find('<').unwrap_or(rest.len());
        let raw = &rest[..end];
        rest = &rest[end..];
        if skip > 0 {
            continue;
        }
        let text = decode(raw);
        // Whitespace runs are one space; none at a paragraph's start.
        let mut t = String::with_capacity(text.len());
        let mut space = cur.spans.last().is_none_or(|s| s.text.ends_with(' '));
        for c in text.chars() {
            if c.is_whitespace() {
                if !space {
                    t.push(' ');
                    space = true;
                }
            } else {
                t.push(c);
                space = false;
            }
        }
        if t.is_empty() {
            continue;
        }
        let fg = if th {
            Some(GHOST_FG)
        } else if let Some(h) = head {
            Some(h)
        } else if code > 0 {
            Some(HELP_CODE_FG)
        } else if bold > 0 {
            Some(STATUS_BAR_MODE_FG)
        } else {
            None
        };
        push(&mut cur.spans, &t, fg);
    }
    flush(&mut paras, &mut cur);
    while paras.last().is_some_and(|p| p.spans.is_empty()) {
        paras.pop();
    }
    paras
}

/// The built-in help page's document.
pub fn document() -> Doc {
    Doc::new(parse(include_str!("help.html")))
}

impl Keys {
    /// `:help` (T250): the help in a focusable floating window of its own, focused, over the page (which is
    /// not navigated). Open already: it gets the keyboard again.
    pub fn help_open(&mut self) {
        if let Some((win, _)) = self.help_win {
            if self.floats.borrow().win(win).is_some() {
                let _ = self.floats.borrow_mut().focus(win);
                self.float_sync();
                return;
            }
        }
        let opened = {
            let mut fl = self.floats.borrow_mut();
            let buf = fl.create_buf(BufOpts::default(), false);
            buf.and_then(|buf| {
                // One row per paragraph until the window is drawn and wraps it (`Floats::reflow`).
                let mut doc = document();
                let (lines, owner) = doc.wrap(0.0, &mut |_| 0.0);
                doc.line_para = owner;
                if let Some(b) = fl.buf_mut(buf) {
                    b.lines = lines;
                    b.scroll = Some(0);
                    b.doc = Some(doc);
                }
                let opts = WinOpts {
                    geom: GEOM,
                    title: TITLE.to_string(),
                    ..WinOpts::default()
                };
                match fl.open_win(buf, opts, false) {
                    Ok(win) => Ok((win, buf)),
                    Err(e) => {
                        fl.close_buf(buf);
                        Err(e)
                    }
                }
            })
        };
        match opened {
            Ok(ids) => {
                self.help_win = Some(ids);
                self.help_g = false;
                self.float_sync();
            }
            Err(e) => self.fail(format!("web: :help: {e}")),
        }
    }

    /// The help window, if open.
    pub fn help_window(&self) -> Option<u64> {
        self.help_win.map(|(w, _)| w).filter(|&w| self.floats.borrow().win(w).is_some())
    }

    /// A window closed: when it was the help's, its buffer goes too.
    pub(crate) fn help_closed(&mut self, win: u64) {
        if let Some((w, buf)) = self.help_win {
            if w == win {
                self.floats.borrow_mut().remove_shell(w, buf);
                self.help_win = None;
            }
        }
    }

    /// Scrolls the help by `by` rows, stopping at its first row and at the row that puts its last one at
    /// the window's bottom.
    fn help_scroll(&mut self, by: isize) {
        let Some((win, buf)) = self.help_win else { return };
        let mut fl = self.floats.borrow_mut();
        let room = fl.win(win).map_or(0, |w| w.room).max(1);
        if let Some(b) = fl.buf_mut(buf) {
            let max = b.lines.len().saturating_sub(room) as isize;
            let top = b.scroll.unwrap_or(0) as isize;
            b.scroll = Some((top + by).clamp(0, max.max(0)) as usize);
        }
    }

    /// The help's first row shown (T251).
    #[cfg(test)]
    pub fn help_top(&self) -> Option<usize> {
        let (_, buf) = self.help_win?;
        self.floats.borrow().buf(buf).and_then(|b| b.scroll)
    }

    /// A key while the help window has the keyboard (T251): `j`/Down/Ctrl-e/Ctrl-n a row down, `k`/Up/Ctrl-y/
    /// Ctrl-p a row up, Ctrl-d/Ctrl-u half a window, Space/PageDown/Ctrl-f and PageUp/Ctrl-b a window, `gg`/Home
    /// the top, `G`/End the bottom. True: the key was one of these. Esc and `:` are the floating window's own
    /// (T252, T253); anything else does nothing.
    pub(crate) fn help_key(&mut self, key: &KeyInput) -> bool {
        use Keysym as K;
        let s = key.sym;
        let room = self
            .help_window()
            .and_then(|w| self.floats.borrow().win(w).map(|w| w.room))
            .unwrap_or(0)
            .max(1) as isize;
        let plain = !key.ctrl && !key.alt && !key.logo;
        let ctrl = key.ctrl && !key.alt && !key.logo;
        let g = std::mem::take(&mut self.help_g);
        let by: isize = if plain && (key.ch == Some('j') || s == K::Down || s == K::KP_Down) {
            1
        } else if plain && (key.ch == Some('k') || s == K::Up || s == K::KP_Up) {
            -1
        } else if ctrl && matches!(key.ch, Some('e') | Some('n')) {
            1
        } else if ctrl && matches!(key.ch, Some('y') | Some('p')) {
            -1
        } else if ctrl && key.ch == Some('d') {
            (room / 2).max(1)
        } else if ctrl && key.ch == Some('u') {
            -(room / 2).max(1)
        } else if (plain && (s == K::space || s == K::Page_Down || s == K::KP_Page_Down)) || (ctrl && key.ch == Some('f')) {
            room
        } else if (plain && (s == K::Page_Up || s == K::KP_Page_Up)) || (ctrl && key.ch == Some('b')) {
            -room
        } else if plain && (s == K::Home || s == K::KP_Home || (g && key.ch == Some('g'))) {
            isize::MIN / 2
        } else if plain && (s == K::End || s == K::KP_End || key.ch == Some('G')) {
            isize::MAX / 2
        } else if plain && key.ch == Some('g') {
            self.help_g = true;
            return true;
        } else {
            return false;
        };
        self.help_scroll(by);
        true
    }

    /// T255: the wheel over the help window scrolls it (three rows a notch) and not the page. False: the
    /// pointer is not over it.
    pub fn help_wheel(&mut self, layout: &Layout, pos: Point<f64, Logical>, dy: f64) -> bool {
        let Some(win) = self.help_window() else { return false };
        if self.floats.borrow().hit(layout, pos) != Some(win) {
            return false;
        }
        // A wheel notch is 15 logical px (input.rs): three rows.
        self.help_wheel_acc += dy / (15.0 / 3.0);
        let rows = self.help_wheel_acc.trunc();
        self.help_wheel_acc -= rows;
        if rows != 0.0 {
            self.help_scroll(rows as isize);
        }
        true
    }
}
