// A headless terminal that mirrors a session's PTY output, so the daemon owns
// a canonical screen-cell model (like tmux) instead of a raw byte ring. On
// (re-)attach we serialize this model into one clean frame — no mid-escape
// scrollback slicing, no stale Ink frames — instead of replaying raw bytes.
//
// Electron used @xterm/headless + addon-serialize; here vt100 parses the
// screen. Parsing is synchronous, so there is no flush() step: whatever was
// written before serialize() is in the snapshot. vt100 can only show the
// newest `rows` scrollback lines (a larger view offset underflows) and stores
// ~40 bytes per cell, so its own scrollback is only a small staging area:
// lines that scroll off are captured as compact SGR strings into `history`.
use std::collections::VecDeque;

use vt100::{Cell, Color, Parser};

// Match the renderer's scrollback (src/Terminal.tsx) so a clean-frame repaint
// (reset + write of this serialized model) never drops history the renderer
// held — the mid-session "nuke conversation history" regression (063b335).
const MODEL_SCROLLBACK: usize = 50000;
const STAGING: usize = 1024;

pub struct ScreenModel {
    parser: Parser,
    history: VecDeque<(String, bool)>,
}

#[derive(Clone, Copy, PartialEq, Default)]
struct Sgr {
    fg: Option<Color>,
    bg: Option<Color>,
    bold: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Sgr {
    fn of(c: &Cell) -> Self {
        let col = |c: Color| if c == Color::Default { None } else { Some(c) };
        Sgr {
            fg: col(c.fgcolor()),
            bg: col(c.bgcolor()),
            bold: c.bold(),
            italic: c.italic(),
            underline: c.underline(),
            inverse: c.inverse(),
        }
    }

    fn write(&self, out: &mut String) {
        out.push_str("\x1b[0");
        for (on, code) in [(self.bold, "1"), (self.italic, "3"), (self.underline, "4"), (self.inverse, "7")] {
            if on {
                out.push(';');
                out.push_str(code);
            }
        }
        if let Some(c) = self.fg {
            push_color(out, c, 30, 90, 38);
        }
        if let Some(c) = self.bg {
            push_color(out, c, 40, 100, 48);
        }
        out.push('m');
    }

    fn visible_when_blank(&self) -> bool {
        self.bg.is_some() || self.inverse || self.underline
    }
}

fn push_color(out: &mut String, c: Color, base: u8, bright: u8, ext: u8) {
    match c {
        Color::Idx(i) if i < 8 => out.push_str(&format!(";{}", base + i)),
        Color::Idx(i) if i < 16 => out.push_str(&format!(";{}", bright + i - 8)),
        Color::Idx(i) => out.push_str(&format!(";{ext};5;{i}")),
        Color::Rgb(r, g, b) => out.push_str(&format!(";{ext};2;{r};{g};{b}")),
        Color::Default => {}
    }
}

impl ScreenModel {
    pub fn new(cols: u16, rows: u16) -> Self {
        ScreenModel {
            parser: Parser::new(rows.max(1), cols.max(1), STAGING),
            history: VecDeque::new(),
        }
    }

    pub fn write(&mut self, data: &[u8]) {
        let mut rest = data;
        while !rest.is_empty() {
            // xterm drops its scrollback on ED3 and RIS; mirror that.
            let clear = [&b"\x1b[3J"[..], b"\x1bc"]
                .iter()
                .filter_map(|pat| rest.windows(pat.len()).position(|w| w == *pat).map(|i| i + pat.len()))
                .min();
            let end = clear.unwrap_or(rest.len());
            self.feed(&rest[..end]);
            if clear.is_some() {
                self.history.clear();
            }
            rest = &rest[end..];
        }
    }

    // vt100 bumps a non-zero view offset once per line pushed into scrollback,
    // so parking the view at 1 makes it a counter of new lines. Feeding at most
    // rows-1 bytes at a time keeps that count (one line per LF or wrap) within
    // the newest `rows` lines vt100 can still show.
    fn feed(&mut self, data: &[u8]) {
        let step = usize::from(self.parser.screen().size().0).saturating_sub(1).max(1);
        for piece in data.chunks(step) {
            self.parser.process(piece);
            self.collect();
        }
    }

    fn collect(&mut self) {
        if self.parser.screen().alternate_screen() {
            return;
        }
        let off = self.parser.screen().scrollback();
        let new = if off == 0 {
            self.parser.set_scrollback(usize::MAX);
            self.parser.screen().scrollback()
        } else {
            off - 1
        };
        let (rows, cols) = self.parser.screen().size();
        let readable = new.min(usize::from(rows));
        for _ in readable..new {
            self.push_history(String::new(), false);
        }
        for k in (1..=readable).rev() {
            self.parser.set_scrollback(k);
            let screen = self.parser.screen();
            let wrapped = screen.row_wrapped(0);
            let line = format_row(screen, 0, cols, wrapped);
            self.push_history(line, wrapped);
        }
        self.parser.set_scrollback(1);
    }

    fn push_history(&mut self, line: String, wrapped: bool) {
        self.history.push_back((line, wrapped));
        if self.history.len() > MODEL_SCROLLBACK {
            self.history.pop_front();
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.parser.set_size(rows.max(1), cols.max(1));
    }

    pub fn serialize(&mut self) -> String {
        self.parser.set_scrollback(0);
        let out = self.serialize_view();
        self.parser.set_scrollback(1);
        out
    }

    fn serialize_view(&self) -> String {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let alt = screen.alternate_screen();
        if self.history.is_empty() && !alt && screen.contents().trim().is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for (line, wrapped) in &self.history {
            out.push_str(line);
            if !wrapped {
                out.push_str("\r\n");
            }
        }
        if alt {
            out.push_str("\x1b[?1049h\x1b[H");
        }
        for r in 0..rows {
            let last = r + 1 == rows;
            let wrapped = !last && screen.row_wrapped(r);
            out.push_str(&format_row(screen, r, cols, wrapped));
            if !last && !wrapped {
                out.push_str("\r\n");
            }
        }
        out.push_str(&String::from_utf8_lossy(&screen.cursor_state_formatted()));
        out.push_str(&String::from_utf8_lossy(&screen.attributes_formatted()));
        out.push_str(&String::from_utf8_lossy(&screen.input_mode_formatted()));
        out
    }
}

// One self-contained line: starts and ends at default attributes. A
// soft-wrapped row is written to its full width (and the caller adds no line
// break), so xterm.js autowraps into the next row and keeps the wrap flag.
fn format_row(screen: &vt100::Screen, r: u16, cols: u16, wrapped: bool) -> String {
    let end = if wrapped {
        cols
    } else {
        (0..cols)
            .rev()
            .find(|&c| {
                screen
                    .cell(r, c)
                    .is_some_and(|cell| cell.has_contents() || Sgr::of(cell).visible_when_blank())
            })
            .map_or(0, |c| c + 1)
    };
    let mut out = String::new();
    let mut cur = Sgr::default();
    for c in 0..end {
        let Some(cell) = screen.cell(r, c) else { break };
        if cell.is_wide_continuation() {
            continue;
        }
        let sgr = Sgr::of(cell);
        if sgr != cur {
            sgr.write(&mut out);
            cur = sgr;
        }
        if cell.has_contents() {
            out.push_str(&cell.contents());
        } else {
            out.push(' ');
        }
    }
    if cur != Sgr::default() {
        out.push_str("\x1b[0m");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(m: &mut ScreenModel) -> String {
        m.parser.set_scrollback(0);
        let c = m.parser.screen().contents();
        m.parser.set_scrollback(1);
        c
    }

    fn replay(snap: &str, cols: u16, rows: u16) -> Parser {
        let mut p = Parser::new(rows, cols, MODEL_SCROLLBACK);
        p.process(snap.as_bytes());
        p
    }

    #[test]
    fn daemon_screen_serialize_round_trips_text_sgr_and_korean() {
        let mut m = ScreenModel::new(80, 24);
        m.write("\x1b[1;32mhello\x1b[0m world\r\n한글 가나다\r\n".as_bytes());
        let s = m.serialize();
        assert!(s.contains("hello"));
        assert!(s.contains("world"));
        assert!(s.contains("한글 가나다"));
        assert!(s.contains(";32"), "SGR color preserved: {s:?}");
        let p = replay(&s, 80, 24);
        assert_eq!(p.screen().contents(), contents(&mut m));
        assert!(p.screen().cell(0, 0).unwrap().bold());
    }

    #[test]
    fn daemon_screen_queued_writes_are_in_snapshot() {
        let mut m = ScreenModel::new(80, 24);
        m.write(b"line-a\r\n");
        m.write(b"line-b\r\n");
        let s = m.serialize();
        assert!(s.contains("line-a"));
        assert!(s.contains("line-b"));
    }

    #[test]
    fn daemon_screen_resize_stays_serializable() {
        let mut m = ScreenModel::new(80, 24);
        m.write(b"before-resize\r\n");
        m.resize(100, 30);
        m.write(b"after-resize\r\n");
        let s = m.serialize();
        assert!(s.contains("before-resize"));
        assert!(s.contains("after-resize"));
    }

    #[test]
    fn daemon_screen_empty_model_serializes_to_nothing() {
        let mut m = ScreenModel::new(80, 24);
        assert_eq!(m.serialize(), "");
    }

    #[test]
    fn daemon_screen_scrollback_is_kept_and_screen_repaints_exactly() {
        let mut m = ScreenModel::new(20, 5);
        for i in 0..40 {
            m.write(format!("line {i}\r\n").as_bytes());
        }
        m.write(b"\x1b[31mtail");
        let s = m.serialize();
        assert!(s.contains("line 0\r\n"), "history kept");
        let mut p = replay(&s, 20, 5);
        assert_eq!(p.screen().contents(), contents(&mut m));
        assert_eq!(p.screen().cursor_position(), m.parser.screen().cursor_position());
        p.set_scrollback(usize::MAX);
        assert_eq!(p.screen().scrollback(), 36);
    }

    #[test]
    fn daemon_screen_history_beyond_staging_and_ed3_clears_it() {
        let mut m = ScreenModel::new(30, 10);
        let mut big = String::new();
        for i in 0..3000 {
            big.push_str(&format!("\x1b[3{}mrow {i}\x1b[0m\r\n", i % 8));
        }
        m.write(big.as_bytes());
        assert_eq!(m.history.len(), 2991);
        let s = m.serialize();
        assert!(s.starts_with("\x1b[0;30mrow 0\x1b[0m\r\n"), "{:?}", &s[..40]);
        assert!(s.contains("row 2999"));
        let mut p = replay(&s, 30, 10);
        assert_eq!(p.screen().contents(), contents(&mut m));
        m.write(b"\x1b[H\x1b[2J\x1b[3Jfresh");
        assert!(m.history.is_empty());
        assert!(!m.serialize().contains("row 0"));
    }

    #[test]
    fn daemon_screen_soft_wrap_survives() {
        let mut m = ScreenModel::new(10, 4);
        m.write(b"abcdefghijKLM");
        let s = m.serialize();
        let p = replay(&s, 10, 4);
        assert!(p.screen().row_wrapped(0));
        assert_eq!(p.screen().contents(), "abcdefghijKLM");
        assert_eq!(p.screen().cursor_position(), (1, 3));
    }
}
