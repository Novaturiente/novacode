//! Overlays (L9.13): fuzzy picker, approval card (L6.1), keys help (L9.10)
//! and a pager for full tool output.

use crate::editor::Editor;
use crate::keys::{A, Keymap, Scope};
use crate::theme::Theme;
use crate::wrap;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use std::cell::Cell;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// Keys are ignored this long after an approval card appears, so type-ahead never answers it.
const APPROVAL_GRACE: Duration = Duration::from_millis(400);

/// Two presses on the same row within this time are a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Rows one wheel step scrolls in overlays.
pub const WHEEL: usize = 3;

/// A wheel step for a view scrolled up from its bottom (`scroll` rows; 0 = newest):
/// `up` shows older rows. The draw stops it at the top.
pub fn wheel_from_bottom(scroll: usize, up: bool) -> usize {
    if up {
        scroll.saturating_add(WHEEL)
    } else {
        scroll.saturating_sub(WHEEL)
    }
}

/// The keymap's up/down keys as one hint label: `↑↓` for the default arrows.
pub fn arrows(km: &Keymap, up: A, down: A) -> String {
    match (km.keys(up), km.keys(down)) {
        (u, d) if u == "up" && d == "down" => "↑↓".into(),
        (u, d) => format!("{u}/{d}"),
    }
}

/// Tells a double-click from a click, for lists that select on click and confirm on a
/// double-click (ask form, pickers).
#[derive(Default)]
pub struct Clicks(Option<(Instant, u16)>);

impl Clicks {
    /// A press on `row`: true when it completes a double-click.
    pub fn double(&mut self, row: u16) -> bool {
        let now = crate::clock::now();
        let double = self
            .0
            .is_some_and(|(at, r)| r == row && now.duration_since(at) < DOUBLE_CLICK);
        // A completed double-click starts over, so a third press is a click again.
        self.0 = (!double).then_some((now, row));
        double
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub value: String,
}

pub enum Picked {
    Pending,
    Cancel,
    Value(String),
}

/// Fuzzy filter as you type; Enter picks.
pub struct Picker {
    pub title: String,
    items: Vec<PickItem>,
    filter: String,
    sel: usize,
    /// The screen row of the first item row, its index and the rows shown, at the last draw (for clicks).
    rows_at: Cell<(u16, usize, usize)>,
    area: Cell<Rect>,
    clicks: Clicks,
}

/// Lower is better; `None` = not a subsequence. A literal (case-insensitive) hit
/// scores under [`SCATTERED`], word starts first, then earlier ones; a scattered
/// subsequence scores `SCATTERED` plus its gaps.
pub fn fuzzy(hay: &str, needle: &str) -> Option<usize> {
    let hay = hay.to_lowercase();
    let needle = needle.to_lowercase();
    if !needle.is_empty()
        && let Some(best) = hay
            .match_indices(needle.as_str())
            .map(|(i, _)| {
                let word_start = !hay[..i].chars().next_back().is_some_and(char::is_alphanumeric);
                let at = hay[..i].chars().count().min(SCATTERED / 2 - 1);
                if word_start { at } else { SCATTERED / 2 + at }
            })
            .min()
    {
        return Some(best);
    }
    let mut score = SCATTERED;
    let mut last = None;
    let mut it = hay.char_indices();
    for n in needle.chars() {
        let (i, _) = it.by_ref().find(|(_, c)| *c == n)?;
        score += last.map_or(i, |l: usize| i - l - 1);
        last = Some(i);
    }
    Some(score)
}

/// The lowest score of a scattered match; literal hits score below it.
/// Kept under app.rs's +1000 for path hits, so a file name hit still wins.
const SCATTERED: usize = 500;

impl Picker {
    pub fn new(title: impl Into<String>, items: Vec<PickItem>) -> Self {
        Self {
            title: title.into(),
            items,
            filter: String::new(),
            sel: 0,
            rows_at: Cell::new((0, 0, 0)),
            area: Cell::new(Rect::default()),
            clicks: Clicks::default(),
        }
    }

    /// The picker covers this screen cell.
    pub fn contains(&self, x: u16, y: u16) -> bool {
        self.area.get().contains(Position::new(x, y))
    }

    /// A press at a screen cell: selects the item there; a double-click picks it.
    pub fn click(&mut self, x: u16, y: u16) -> Picked {
        if !self.contains(x, y) {
            return Picked::Pending;
        }
        let (top, first, n) = self.rows_at.get();
        let Some(i) = y
            .checked_sub(top)
            .map(|r| first + r as usize)
            .filter(|&i| i < first + n)
        else {
            return Picked::Pending;
        };
        self.sel = i;
        if !self.clicks.double(y) {
            return Picked::Pending;
        }
        match self.visible().get(i) {
            Some(item) => Picked::Value(item.value.clone()),
            None => Picked::Pending,
        }
    }

    /// Start on the item with this value (the current choice).
    pub fn select_value(mut self, value: &str) -> Self {
        self.sel = self.items.iter().position(|i| i.value == value).unwrap_or(0);
        self
    }

    fn visible(&self) -> Vec<&PickItem> {
        if self.filter.is_empty() {
            return self.items.iter().collect();
        }
        let mut v: Vec<(usize, &PickItem)> = self
            .items
            .iter()
            .filter_map(|i| fuzzy(&format!("{} {}", i.label, i.value), &self.filter).map(|s| (s, i)))
            .collect();
        v.sort_by_key(|(s, _)| *s);
        v.into_iter().map(|(_, i)| i).collect()
    }

    pub fn handle(&mut self, k: KeyEvent, km: &Keymap) -> Picked {
        let n = self.visible().len();
        match km.lookup(&k, &[Scope::Select]) {
            Some(A::SelUp) => self.sel = self.sel.saturating_sub(1),
            Some(A::SelDown) => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
            Some(A::SelPageUp) => self.sel = self.sel.saturating_sub(10),
            Some(A::SelPageDown) => self.sel = (self.sel + 10).min(n.saturating_sub(1)),
            Some(A::SelCancel) => return Picked::Cancel,
            Some(A::SelConfirm) => {
                return match self.visible().get(self.sel) {
                    Some(i) => Picked::Value(i.value.clone()),
                    None => Picked::Pending,
                };
            }
            _ => match k.code {
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.sel = 0;
                }
                KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                    self.filter.push(c);
                    self.sel = 0;
                }
                _ => {}
            },
        }
        Picked::Pending
    }

    pub fn render(&self, f: &mut Frame, area: Rect, t: &Theme, km: &Keymap) {
        let inner = frame(f, area, &self.title, t);
        self.area.set(area);
        let mut lines = vec![Line::from(vec![
            Span::styled("› ", t.accent),
            Span::styled(self.filter.clone(), t.text),
            Span::styled(if self.filter.is_empty() { "type to filter" } else { "" }, t.dim),
        ])];
        let vis = self.visible();
        // The filter row above the items, the hint row below them.
        let rows = inner.height.saturating_sub(2) as usize;
        let first = (self.sel + 1).saturating_sub(rows);
        self.rows_at
            .set((inner.y + 1, first, vis.len().saturating_sub(first).min(rows)));
        for (i, item) in vis.iter().enumerate().skip(first).take(rows) {
            let selected = i == self.sel;
            let mark = if selected { "▸ " } else { "  " };
            let st = if selected { t.accent } else { t.text };
            lines.push(wrap::truncate(
                vec![
                    Span::styled(mark, t.accent),
                    Span::styled(item.label.clone(), st),
                    Span::styled(format!("  {}", item.detail), t.dim),
                ],
                inner.width as usize,
            ));
        }
        if vis.is_empty() {
            lines.push(Line::styled("  no match", t.dim));
        }
        f.render_widget(Paragraph::new(lines), inner);
        let keys = [
            (arrows(km, A::SelUp, A::SelDown), "move"),
            (km.keys(A::SelConfirm), "pick"),
            (km.keys(A::SelCancel), "cancel"),
        ];
        hint_row(f, inner, &keys, t);
        f.set_cursor_position((inner.x + 2 + self.filter.chars().count() as u16, inner.y));
    }
}

/// Key hints on the last row inside an overlay's frame.
pub fn hint_row<K: AsRef<str>, V: AsRef<str>>(f: &mut Frame, inner: Rect, keys: &[(K, V)], t: &Theme) {
    if inner.height == 0 {
        return;
    }
    let row = Rect {
        y: inner.y + inner.height - 1,
        height: 1,
        ..inner
    };
    f.render_widget(Paragraph::new(crate::hints::hints(keys, inner.width as usize, t)), row);
}

/// Clear `area`, draw a rounded frame with a title, return the inside.
pub fn frame(f: &mut Frame, area: Rect, title: &str, t: &Theme) -> Rect {
    f.render_widget(Clear, area);
    let b = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(t.accent)
        .padding(ratatui::widgets::Padding::horizontal(1))
        .title(Span::styled(format!(" {title} "), t.accent));
    let inner = b.inner(area);
    f.render_widget(b, area);
    inner
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Once,
    Session,
    Always,
    Deny(Option<String>),
}

/// A permission question from the policy (L6.1). The session waits on `reply`.
pub struct ApproveReq {
    /// Same id in every window; the first answer wins (L8.13).
    pub id: u64,
    pub tool: String,
    /// Full command or path.
    pub detail: String,
    pub reason: String,
    pub rule: String,
    /// Held by the risk gate: "always" only covers this exact command for the session.
    pub risky: bool,
    pub reply: oneshot::Sender<Answer>,
}

pub struct ApprovalCard {
    pub req: ApproveReq,
    /// Typing a reason after `n`.
    reason: Option<Editor>,
    /// When the card appeared (see [`APPROVAL_GRACE`]).
    pub(crate) shown: Instant,
    /// Width of the reason box at the last draw, for its up/down moves.
    width: Cell<usize>,
    /// Where the card was last drawn. The card takes no mouse input (TP5).
    area: Cell<Rect>,
}

impl ApprovalCard {
    pub fn new(req: ApproveReq) -> Self {
        Self {
            req,
            reason: None,
            shown: crate::clock::now(),
            width: Cell::new(40),
            area: Cell::new(Rect::default()),
        }
    }

    /// The card covers this screen cell.
    pub fn contains(&self, x: u16, y: u16) -> bool {
        self.area.get().contains(Position::new(x, y))
    }

    /// Only `shown` of the drawn card is on screen (it is growing in, TS4).
    pub fn clip(&self, shown: Rect) {
        self.area.set(self.area.get().intersection(shown));
    }

    /// A paste goes into the reason box, if it is open.
    pub fn paste(&mut self, s: &str) {
        if let Some(r) = &mut self.reason {
            r.paste(s);
        }
    }

    /// The "why not?" box is open (pastes go there).
    pub fn typing(&self) -> bool {
        self.reason.is_some()
    }

    /// `Some` = answered. `a` is the key's editor action from the keymap (for the reason box).
    pub fn handle(&mut self, k: KeyEvent, a: Option<A>) -> Option<Answer> {
        if crate::clock::since(self.shown) < APPROVAL_GRACE {
            return None;
        }
        if let Some(r) = &mut self.reason {
            // `\` then Enter stays a newline, as in the prompt.
            let submit = a == Some(A::Submit) && !r.text()[..r.cursor()].ends_with('\\');
            let ctrl_c = k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL);
            if submit {
                let text = r.full_text();
                return Some(Answer::Deny(Some(text.trim().to_string()).filter(|t| !t.is_empty())));
            }
            if k.code == KeyCode::Esc || ctrl_c {
                return Some(Answer::Deny(None));
            }
            r.handle(a, k, self.width.get());
            return None;
        }
        match k.code {
            // Not Enter: a stray Enter from type-ahead must never approve.
            KeyCode::Char('y') => Some(Answer::Once),
            KeyCode::Char('a') => Some(Answer::Session),
            KeyCode::Char('A') if !self.req.risky => Some(Answer::Always),
            KeyCode::Char('n') => {
                self.reason = Some(Editor::default());
                None
            }
            KeyCode::Esc => Some(Answer::Deny(None)),
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => Some(Answer::Deny(None)),
            _ => None,
        }
    }

    pub fn height(&self, width: u16) -> u16 {
        self.lines(width.saturating_sub(4) as usize, &Theme::default(), true, "enter")
            .0
            .len() as u16
            + 2
    }

    /// Tool name, then the command or path under it, then why it is asked (and what
    /// "always" would allow), then the keys.
    /// `spaced`: blank lines between those parts, dropped when the screen is short.
    /// Also gives the reason box's cursor (row, column). `submit` sends the reason.
    fn lines(&self, w: usize, t: &Theme, spaced: bool, submit: &str) -> (Vec<Line<'static>>, Option<(usize, usize)>) {
        let r = &self.req;
        let bar = [Span::styled("│ ", t.dim)];
        // Line by line: `wrap::wrap` runs lines together, which glued multi-line commands.
        let mut body: Vec<Line<'static>> = r
            .detail
            .lines()
            .flat_map(|l| wrap::wrap(vec![Span::styled(wrap::sanitize(l), t.code)], w, &bar, &bar))
            .collect();
        if body.len() > 12 {
            let more = body.len() - 11;
            body.truncate(11);
            body.push(Line::styled(format!("│ … {more} more lines"), t.dim));
        }
        let mut lines = vec![Line::styled(r.tool.clone(), t.accent.add_modifier(Modifier::BOLD))];
        lines.extend(body);
        if spaced {
            lines.push(Line::default());
        }
        let why_st = if r.risky { t.error } else { t.dim };
        lines.extend(wrap::wrap(vec![Span::styled(r.reason.clone(), why_st)], w, &[], &[]));
        if !r.risky && !r.rule.is_empty() && self.reason.is_none() {
            lines.extend(wrap::wrap(
                vec![Span::styled(format!("A always allows {}", r.rule), t.dim)],
                w,
                &[],
                &[],
            ));
        }
        if spaced {
            lines.push(Line::default());
        }
        let mut cursor = None;
        match &self.reason {
            Some(reason) => {
                // Soft-wrapped rows: the first after "why not? ", the rest lined up under it.
                let pad = "why not? ".len();
                let ew = w.saturating_sub(pad).max(2);
                self.width.set(ew);
                let (rows, (cr, cc)) = reason.view(ew, 3);
                cursor = Some((lines.len() + cr as usize, pad + cc as usize));
                for (i, r) in rows.into_iter().enumerate() {
                    let lead = if i == 0 {
                        Span::styled("why not? ", t.warn)
                    } else {
                        Span::raw(" ".repeat(pad))
                    };
                    lines.push(Line::from(vec![lead, Span::styled(r, t.text)]));
                }
                lines.push(crate::hints::hints(&[(submit, "send"), ("esc", "skip")], w, t));
            }
            None => {
                // Fixed letters, never rebound: the habit for safety decisions stays.
                // Deny second: a narrow card drops hints from the end, never this one.
                let mut keys = vec![("y", "once"), ("n", "deny"), ("a", "this session")];
                if !r.risky {
                    keys.push(("A", "always"));
                }
                lines.push(crate::hints::hints(&keys, w, t));
            }
        }
        (lines, cursor)
    }

    pub fn render(&self, f: &mut Frame, area: Rect, t: &Theme, km: &Keymap) {
        let title = if self.req.risky { "Safety check" } else { "Allow?" };
        let inner = frame(f, area, title, t);
        self.area.set(area);
        let w = inner.width as usize;
        let submit = km.keys(A::Submit);
        let mut lines = self.lines(w, t, true, &submit);
        if lines.0.len() > inner.height as usize {
            lines = self.lines(w, t, false, &submit);
        }
        let (lines, cursor) = lines;
        f.render_widget(Paragraph::new(lines), inner);
        if let Some((r, c)) = cursor.filter(|&(r, _)| r < inner.height as usize) {
            f.set_cursor_position(Position::new(inner.x + c as u16, inner.y + r as u16));
        }
    }
}

/// Scrollable text: full tool output, keys help.
pub struct Pager {
    pub title: String,
    lines: Vec<Line<'static>>,
    top: usize,
    filter: Option<String>,
    /// Typing filters lines (keys help).
    filterable: bool,
    all: Vec<Line<'static>>,
    /// Text rows at the last draw, for the wheel's bottom stop.
    page: Cell<usize>,
}

impl Pager {
    pub fn new(title: impl Into<String>, text: &str, t: &Theme) -> Self {
        let lines: Vec<Line<'static>> = wrap::sanitize(text)
            .lines()
            .map(|l| Line::styled(l.to_string(), t.text))
            .collect();
        Self {
            title: title.into(),
            all: lines.clone(),
            lines,
            top: 0,
            filter: None,
            filterable: false,
            page: Cell::new(10),
        }
    }

    /// A wheel step: `up` scrolls toward the top.
    pub fn wheel(&mut self, up: bool) {
        let max = self.lines.len().saturating_sub(self.page.get());
        self.top = if up {
            self.top.saturating_sub(WHEEL)
        } else {
            (self.top + WHEEL).min(max)
        };
    }

    pub fn keys_help(km: &Keymap, t: &Theme) -> Self {
        let mut all = Vec::new();
        for (scope, head) in [
            (Scope::App, "App"),
            (Scope::Scroll, "Transcript"),
            (Scope::Editor, "Editor"),
            (Scope::Select, "Lists"),
        ] {
            all.push(Line::styled(head, t.heading));
            for b in km.bindings.iter().filter(|b| b.def.scope == scope) {
                let keys = if b.keys.is_empty() {
                    "—".to_string()
                } else {
                    b.keys.join(", ")
                };
                let mut s = vec![
                    Span::styled(format!("  {keys:<24}"), t.accent),
                    Span::styled(b.def.desc, t.text),
                    Span::styled(format!("  {}", b.def.name), t.dim),
                ];
                if b.custom {
                    s.push(Span::styled("  (custom)", t.warn));
                }
                all.push(Line::from(s));
            }
            all.push(Line::default());
        }
        for c in km.conflicts() {
            all.push(Line::styled(format!("conflict: {c}"), t.error));
        }
        Self {
            title: "Keys".into(),
            lines: all.clone(),
            all,
            top: 0,
            filter: Some(String::new()),
            filterable: true,
            page: Cell::new(10),
        }
    }

    fn refilter(&mut self) {
        let f = self.filter.clone().unwrap_or_default().to_lowercase();
        self.lines = self
            .all
            .iter()
            .filter(|l| f.is_empty() || wrap::plain(l).to_lowercase().contains(&f))
            .cloned()
            .collect();
        self.top = 0;
    }

    /// `true` = close.
    pub fn handle(&mut self, k: KeyEvent, page: usize) -> bool {
        let max = self.lines.len().saturating_sub(page);
        match k.code {
            KeyCode::Esc => return true,
            KeyCode::Char('q') if !self.filterable => return true,
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return true,
            KeyCode::Up => self.top = self.top.saturating_sub(1),
            KeyCode::Down => self.top = (self.top + 1).min(max),
            KeyCode::PageUp => self.top = self.top.saturating_sub(page),
            KeyCode::PageDown | KeyCode::Char(' ') if !self.filterable || k.code == KeyCode::PageDown => {
                self.top = (self.top + page).min(max)
            }
            KeyCode::Home => self.top = 0,
            KeyCode::End => self.top = max,
            KeyCode::Char('g') if !self.filterable => self.top = 0,
            KeyCode::Char('G') if !self.filterable => self.top = max,
            KeyCode::Backspace if self.filterable => {
                if let Some(f) = &mut self.filter {
                    f.pop();
                }
                self.refilter();
            }
            KeyCode::Char(c) if self.filterable && !k.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(f) = &mut self.filter {
                    f.push(c);
                }
                self.refilter();
            }
            _ => {}
        }
        false
    }

    pub fn render(&self, f: &mut Frame, area: Rect, t: &Theme) {
        let mut title = self.title.clone();
        if let Some(q) = self.filter.as_ref().filter(|q| !q.is_empty()) {
            title = format!("{title} · /{q}");
        }
        let inner = frame(f, area, &title, t);
        // The last row holds the hints.
        let h = (inner.height as usize).saturating_sub(1);
        self.page.set(h);
        let shown: Vec<Line> = self
            .lines
            .iter()
            .skip(self.top)
            .take(h)
            .map(|l| wrap::truncate(l.spans.clone(), inner.width as usize))
            .collect();
        f.render_widget(Paragraph::new(shown), inner);
        let keys: &[(&str, &str)] = if self.filterable {
            &[("↑↓", "scroll"), ("esc", "close"), ("type", "filter")]
        } else {
            &[
                ("↑↓", "scroll"),
                ("esc", "close"),
                ("space", "page"),
                ("g/G", "top/end"),
            ]
        };
        hint_row(f, inner, keys, t);
    }
}

/// A centred box `pw`% wide and at most `ph`% high.
pub fn centered(area: Rect, pw: u16, ph: u16, want_h: u16) -> Rect {
    let w = (area.width * pw / 100).max(20).min(area.width);
    let h = want_h.min(area.height * ph / 100).max(5).min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn approval_card_keeps_command_lines() {
        let (reply, _rx) = tokio::sync::oneshot::channel();
        let card = ApprovalCard::new(ApproveReq {
            id: 1,
            tool: "bash".into(),
            detail: "python3 -c \"from inventory import Inventory as I\ni=I()\"".into(),
            reason: "r".into(),
            rule: String::new(),
            risky: false,
            reply,
        });
        let text: Vec<String> = card
            .lines(80, &Theme::default(), true, "enter")
            .0
            .iter()
            .map(crate::wrap::plain)
            .collect();
        assert!(
            text[0] == "bash" && text[1].ends_with("Inventory as I") && text[2] == "│ i=I()\"",
            "{text:?}"
        );
        assert_eq!(text[4], "r");
    }

    #[test]
    fn picker_filters_and_picks() {
        let items = ["claude-opus-5-5", "claude-sonnet-4-5", "claude-haiku-4-5"]
            .map(|m| PickItem {
                label: m.into(),
                detail: String::new(),
                value: format!("claude/{m}"),
            })
            .to_vec();
        let km = Keymap::default();
        let mut p = Picker::new("Model", items);
        for c in "hku".chars() {
            p.handle(k(KeyCode::Char(c)), &km);
        }
        assert!(matches!(p.handle(k(KeyCode::Enter), &km), Picked::Value(v) if v == "claude/claude-haiku-4-5"));
        assert!(matches!(p.handle(k(KeyCode::Esc), &km), Picked::Cancel));
        assert_eq!(fuzzy("abc", "x"), None);
        // A literal hit beats a scattered one; a word start beats an earlier mid-word hit.
        let s = |h: &str, n: &str| fuzzy(h, n).unwrap();
        assert!(s("claude-opus", "opus") < s("o-p-u-s", "opus"));
        assert!(s("claude-opus", "OPUS") < s("claude-opus", "cop"));
        assert!(s("gpt-mini", "mini") < s("gemini-pro", "mini"));
        assert!(s("mini-a", "mini") < s("gpt-mini", "mini"));
    }

    fn card(risky: bool, aged: bool) -> ApprovalCard {
        let (tx, _rx) = oneshot::channel();
        let mut c = ApprovalCard::new(ApproveReq {
            id: 1,
            tool: "bash".into(),
            detail: "rm -rf build".into(),
            reason: "deletes files".into(),
            rule: "Bash(rm -rf:*)".into(),
            risky,
            reply: tx,
        });
        if aged {
            c.shown -= APPROVAL_GRACE;
        }
        c
    }

    fn hit(c: &mut ApprovalCard, code: KeyCode) -> Option<Answer> {
        let key = k(code);
        c.handle(key, Keymap::default().lookup(&key, &[Scope::Editor]))
    }

    #[test]
    fn approval_keys() {
        assert_eq!(hit(&mut card(false, true), KeyCode::Char('A')), Some(Answer::Always));
        // "Always" isn't offered for risk-gated commands.
        assert_eq!(hit(&mut card(true, true), KeyCode::Char('A')), None);
        let mut c = card(false, true);
        assert_eq!(hit(&mut c, KeyCode::Char('n')), None);
        for ch in "use cargo clean".chars() {
            hit(&mut c, KeyCode::Char(ch));
        }
        assert_eq!(
            hit(&mut c, KeyCode::Enter),
            Some(Answer::Deny(Some("use cargo clean".into())))
        );
    }

    #[test]
    fn approval_ignores_type_ahead() {
        let mut c = card(false, false);
        assert_eq!(hit(&mut c, KeyCode::Char('a')), None, "a key at once is type-ahead");
        c.shown -= APPROVAL_GRACE;
        assert_eq!(hit(&mut c, KeyCode::Char('a')), Some(Answer::Session));
    }

    #[test]
    fn enter_never_approves() {
        let mut c = card(false, true);
        assert_eq!(hit(&mut c, KeyCode::Enter), None);
        assert_eq!(hit(&mut c, KeyCode::Char('y')), Some(Answer::Once));
    }

    #[test]
    fn reason_box_takes_pastes() {
        let mut c = card(false, true);
        hit(&mut c, KeyCode::Char('n'));
        c.paste("too risky");
        let (lines, cursor) = c.lines(60, &Theme::default(), true, "enter");
        let text: Vec<String> = lines.iter().map(crate::wrap::plain).collect();
        assert!(text.iter().any(|l| l == "why not? too risky"), "{text:?}");
        assert_eq!(cursor.map(|(_, col)| col), Some("why not? too risky".len()));
        assert_eq!(
            hit(&mut c, KeyCode::Enter),
            Some(Answer::Deny(Some("too risky".into())))
        );
        // A long reason wraps and the card grows with it.
        let mut c = card(false, true);
        let before = c.height(40);
        hit(&mut c, KeyCode::Char('n'));
        c.paste(&"word ".repeat(20));
        assert!(c.height(40) > before + 1, "rows counted");
        assert_eq!(hit(&mut c, KeyCode::Esc), Some(Answer::Deny(None)));
    }
}
