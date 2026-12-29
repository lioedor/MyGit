use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement, Keystroke, ParentElement, SharedString,
    Styled, div, prelude::*, px,
};

use crate::ui::theme::Theme;

/// Full-featured UTF-8 text input model supporting cursor navigation (Left/Right/Up/Down/Home/End,
/// Ctrl+word jump), Shift/Ctrl+A selection, and Cut/Copy/Paste/Delete across every input in MyGit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
}

/// Result of handling a single keystroke inside a `TextField`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldKeyOutcome {
    /// Keystroke was not handled by the text field (e.g. Enter on single-line, Tab, Escape).
    Ignored,
    /// Selection or cursor moved, text content unchanged.
    CursorMoved,
    /// Text content changed.
    TextChanged,
}

impl TextField {
    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            anchor: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
    }

    pub fn set_text(&mut self, value: impl Into<String>) {
        self.text = value.into();
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        let c = self.clamp_boundary(self.cursor);
        let a = self.clamp_boundary(a);
        if a == c {
            None
        } else if a < c {
            Some((a, c))
        } else {
            Some((c, a))
        }
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (s, e) = self.selection_range()?;
        self.text.get(s..e)
    }

    fn clamp_boundary(&self, mut pos: usize) -> usize {
        if pos > self.text.len() {
            pos = self.text.len();
        }
        while pos > 0 && !self.text.is_char_boundary(pos) {
            pos -= 1;
        }
        pos
    }

    fn prev_char_boundary(&self, pos: usize) -> usize {
        let pos = self.clamp_boundary(pos);
        if pos == 0 {
            return 0;
        }
        let mut p = pos - 1;
        while p > 0 && !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    fn next_char_boundary(&self, pos: usize) -> usize {
        let pos = self.clamp_boundary(pos);
        if pos >= self.text.len() {
            return self.text.len();
        }
        let mut p = pos + 1;
        while p < self.text.len() && !self.text.is_char_boundary(p) {
            p += 1;
        }
        p
    }

    fn prev_word_boundary(&self, pos: usize) -> usize {
        let mut p = self.clamp_boundary(pos);
        while p > 0 {
            let prev = self.prev_char_boundary(p);
            let ch = self.text[prev..p].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            p = prev;
        }
        while p > 0 {
            let prev = self.prev_char_boundary(p);
            let ch = self.text[prev..p].chars().next().unwrap_or(' ');
            if ch.is_whitespace() || ch == '/' || ch == '\\' || ch == '-' || ch == '_' {
                break;
            }
            p = prev;
        }
        p
    }

    fn next_word_boundary(&self, pos: usize) -> usize {
        let mut p = self.clamp_boundary(pos);
        while p < self.text.len() {
            let next = self.next_char_boundary(p);
            let ch = self.text[p..next].chars().next().unwrap_or(' ');
            if ch.is_whitespace() || ch == '/' || ch == '\\' || ch == '-' || ch == '_' {
                break;
            }
            p = next;
        }
        while p < self.text.len() {
            let next = self.next_char_boundary(p);
            let ch = self.text[p..next].chars().next().unwrap_or(' ');
            if !ch.is_whitespace() {
                break;
            }
            p = next;
        }
        p
    }

    fn line_start(&self, pos: usize) -> usize {
        let pos = self.clamp_boundary(pos);
        self.text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self, pos: usize) -> usize {
        let pos = self.clamp_boundary(pos);
        self.text[pos..]
            .find('\n')
            .map(|rel| pos + rel)
            .unwrap_or(self.text.len())
    }

    fn move_vertical(&self, delta: isize) -> usize {
        let cur = self.clamp_boundary(self.cursor);
        let cur_start = self.line_start(cur);
        let col_chars = self.text[cur_start..cur].chars().count();

        if delta < 0 {
            if cur_start == 0 {
                return 0;
            }
            let prev_end = cur_start - 1;
            let prev_start = self.line_start(prev_end);
            nth_char_byte_offset(&self.text[prev_start..prev_end], col_chars) + prev_start
        } else {
            let cur_end = self.line_end(cur);
            if cur_end >= self.text.len() {
                return self.text.len();
            }
            let next_start = cur_end + 1;
            let next_end = self.line_end(next_start);
            nth_char_byte_offset(&self.text[next_start..next_end], col_chars) + next_start
        }
    }

    fn move_cursor(&mut self, new_pos: usize, keep_selection: bool) {
        let new_pos = self.clamp_boundary(new_pos);
        if keep_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.clamp_boundary(self.cursor));
            }
        } else {
            self.anchor = None;
        }
        self.cursor = new_pos;
    }

    fn delete_selection(&mut self) -> bool {
        let Some((s, e)) = self.selection_range() else {
            return false;
        };
        self.text.replace_range(s..e, "");
        self.cursor = s;
        self.anchor = None;
        true
    }

    pub fn insert_str(&mut self, s: &str) {
        self.delete_selection();
        let pos = self.clamp_boundary(self.cursor);
        self.text.insert_str(pos, s);
        self.cursor = pos + s.len();
        self.anchor = None;
    }

    /// Processes a GPUI `Keystroke` against this text field (arrows, Home/End, Shift-select,
    /// Ctrl+A/C/X/V, Backspace, Delete, and printable characters).
    pub fn handle_keystroke<T>(
        &mut self,
        ks: &Keystroke,
        multiline: bool,
        cx: &mut Context<T>,
    ) -> TextFieldKeyOutcome {
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let alt = ks.modifiers.alt;

        if ctrl && !alt {
            match ks.key.to_ascii_lowercase().as_str() {
                "a" => {
                    self.select_all();
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "c" => {
                    if let Some(sel) = self.selected_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(sel.to_string()));
                    } else if !self.text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone()));
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "x" => {
                    if let Some(sel) = self.selected_text().map(ToString::to_string) {
                        cx.write_to_clipboard(ClipboardItem::new_string(sel));
                        self.delete_selection();
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "v" => {
                    if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let cleaned = if multiline {
                            clip.replace("\r\n", "\n")
                        } else {
                            clip.replace(['\r', '\n'], " ")
                        };
                        self.insert_str(&cleaned);
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "left" => {
                    let target = if cfg!(target_os = "macos") && ks.modifiers.platform {
                        if multiline {
                            self.line_start(self.cursor)
                        } else {
                            0
                        }
                    } else {
                        self.prev_word_boundary(self.cursor)
                    };
                    self.move_cursor(target, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "right" => {
                    let target = if cfg!(target_os = "macos") && ks.modifiers.platform {
                        if multiline {
                            self.line_end(self.cursor)
                        } else {
                            self.text.len()
                        }
                    } else {
                        self.next_word_boundary(self.cursor)
                    };
                    self.move_cursor(target, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "up" if cfg!(target_os = "macos") && ks.modifiers.platform => {
                    self.move_cursor(0, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "down" if cfg!(target_os = "macos") && ks.modifiers.platform => {
                    self.move_cursor(self.text.len(), shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "home" => {
                    self.move_cursor(0, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "end" => {
                    self.move_cursor(self.text.len(), shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "backspace" => {
                    if self.delete_selection() {
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    let cur = self.clamp_boundary(self.cursor);
                    let prev = if cfg!(target_os = "macos") && ks.modifiers.platform {
                        if multiline { self.line_start(cur) } else { 0 }
                    } else {
                        self.prev_word_boundary(cur)
                    };
                    if prev < cur {
                        self.text.replace_range(prev..cur, "");
                        self.cursor = prev;
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                _ => return TextFieldKeyOutcome::Ignored,
            }
        }

        // macOS Option+Arrow / Option+Backspace word navigation & deletion
        if alt && !ctrl {
            match ks.key.as_str() {
                "left" => {
                    let target = self.prev_word_boundary(self.cursor);
                    self.move_cursor(target, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "right" => {
                    let target = self.next_word_boundary(self.cursor);
                    self.move_cursor(target, shift);
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "backspace" => {
                    if self.delete_selection() {
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    let cur = self.clamp_boundary(self.cursor);
                    let prev = self.prev_word_boundary(cur);
                    if prev < cur {
                        self.text.replace_range(prev..cur, "");
                        self.cursor = prev;
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                "delete" => {
                    if self.delete_selection() {
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    let cur = self.clamp_boundary(self.cursor);
                    let next = self.next_word_boundary(cur);
                    if next > cur {
                        self.text.replace_range(cur..next, "");
                        return TextFieldKeyOutcome::TextChanged;
                    }
                    return TextFieldKeyOutcome::CursorMoved;
                }
                _ => return TextFieldKeyOutcome::Ignored,
            }
        }

        if alt {
            return TextFieldKeyOutcome::Ignored;
        }

        match ks.key.as_str() {
            "left" => {
                if !shift {
                    if let Some((s, _)) = self.selection_range() {
                        self.move_cursor(s, false);
                        return TextFieldKeyOutcome::CursorMoved;
                    }
                }
                let target = self.prev_char_boundary(self.cursor);
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "right" => {
                if !shift {
                    if let Some((_, e)) = self.selection_range() {
                        self.move_cursor(e, false);
                        return TextFieldKeyOutcome::CursorMoved;
                    }
                }
                let target = self.next_char_boundary(self.cursor);
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "up" if multiline => {
                let target = self.move_vertical(-1);
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "down" if multiline => {
                let target = self.move_vertical(1);
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "home" => {
                let target = if multiline {
                    self.line_start(self.cursor)
                } else {
                    0
                };
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "end" => {
                let target = if multiline {
                    self.line_end(self.cursor)
                } else {
                    self.text.len()
                };
                self.move_cursor(target, shift);
                TextFieldKeyOutcome::CursorMoved
            }
            "backspace" => {
                if self.delete_selection() {
                    return TextFieldKeyOutcome::TextChanged;
                }
                let cur = self.clamp_boundary(self.cursor);
                if cur > 0 {
                    let prev = self.prev_char_boundary(cur);
                    self.text.replace_range(prev..cur, "");
                    self.cursor = prev;
                    return TextFieldKeyOutcome::TextChanged;
                }
                TextFieldKeyOutcome::CursorMoved
            }
            "delete" => {
                if self.delete_selection() {
                    return TextFieldKeyOutcome::TextChanged;
                }
                let cur = self.clamp_boundary(self.cursor);
                if cur < self.text.len() {
                    let next = self.next_char_boundary(cur);
                    self.text.replace_range(cur..next, "");
                    return TextFieldKeyOutcome::TextChanged;
                }
                TextFieldKeyOutcome::CursorMoved
            }
            "enter" if multiline => {
                self.insert_str("\n");
                TextFieldKeyOutcome::TextChanged
            }
            _ => {
                if let Some(ch) = &ks.key_char {
                    if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                        self.insert_str(ch);
                        return TextFieldKeyOutcome::TextChanged;
                    }
                }
                TextFieldKeyOutcome::Ignored
            }
        }
    }
}

fn nth_char_byte_offset(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len())
}

/// Renders the inner text content of a `TextField` with accurate cursor caret and selection highlight.
pub fn render_text_field_content(
    field: &TextField,
    placeholder: &str,
    focused: bool,
    multiline: bool,
) -> AnyElement {
    if field.is_empty() {
        return div()
            .w_full()
            .min_w_0()
            .h(px(18.0))
            .line_height(px(18.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .when(focused, |el| el.child(render_caret()))
            .when(!placeholder.is_empty(), |el| {
                el.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .h(px(18.0))
                        .line_height(px(18.0))
                        .truncate()
                        .text_color(Theme::text_subtle())
                        .child(SharedString::from(placeholder.to_string())),
                )
            })
            .into_any_element();
    }

    let cursor = field.clamp_boundary(field.cursor);
    let sel = if focused { field.selection_range() } else { None };

    if !multiline {
        return render_single_line_segments(&field.text, 0, cursor, sel, focused);
    }

    // Multiline rendering: split by '\n' preserving exact byte offsets per line
    let mut lines_out = Vec::new();
    let mut line_start = 0usize;
    for raw_line in field.text.split('\n') {
        let line_end = line_start + raw_line.len();
        let line_sel = sel.and_then(|(s, e)| {
            let ls = s.max(line_start);
            let le = e.min(line_end);
            if ls < le {
                Some((ls - line_start, le - line_start))
            } else {
                None
            }
        });
        let cursor_in_line = focused && cursor >= line_start && cursor <= line_end;
        let rel_cursor = cursor.saturating_sub(line_start);
        lines_out.push(render_single_line_segments(
            raw_line,
            rel_cursor,
            rel_cursor,
            line_sel,
            cursor_in_line,
        ));
        line_start = line_end + 1;
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children(lines_out)
        .into_any_element()
}

fn render_single_line_segments(
    line: &str,
    _offset_hint: usize,
    cursor: usize,
    sel: Option<(usize, usize)>,
    show_caret: bool,
) -> AnyElement {
    let cursor = cursor.min(line.len());
    let mut row = div()
        .w_full()
        .min_w_0()
        .h(px(18.0))
        .line_height(px(18.0))
        .flex()
        .items_center()
        .overflow_hidden()
        .text_color(Theme::text_primary());

    if let Some((s, e)) = sel {
        let s = s.min(line.len());
        let e = e.min(line.len());
        let before = &line[..s];
        let mid = &line[s..e];
        let after = &line[e..];
        if !before.is_empty() {
            row = row.child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(before.to_string())),
            );
        }
        if show_caret && cursor == s {
            row = row.child(render_caret());
        }
        if !mid.is_empty() {
            row = row.child(
                div()
                    .whitespace_nowrap()
                    .bg(Theme::bg_selected())
                    .rounded(px(2.0))
                    .child(SharedString::from(mid.to_string())),
            );
        }
        if show_caret && cursor == e {
            row = row.child(render_caret());
        }
        if !after.is_empty() {
            row = row.child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(after.to_string())),
            );
        }
    } else if show_caret {
        let before = &line[..cursor];
        let after = &line[cursor..];
        if !before.is_empty() {
            row = row.child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(before.to_string())),
            );
        }
        row = row.child(render_caret());
        if !after.is_empty() {
            row = row.child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(after.to_string())),
            );
        }
    } else {
        row = row.child(
            div()
                .whitespace_nowrap()
                .child(SharedString::from(line.to_string())),
        );
    }

    row.into_any_element()
}

fn render_caret() -> impl IntoElement {
    div()
        .w(px(1.5))
        .h(px(14.0))
        .flex_shrink_0()
        .bg(Theme::accent())
}

/// Crisp, theme-adaptive minimalist magnifying glass icon (zero font/emoji dependency).
pub fn render_search_icon() -> AnyElement {
    div()
        .w(px(12.0))
        .h(px(12.0))
        .relative()
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .top(px(1.0))
                .left(px(1.0))
                .w(px(8.0))
                .h(px(8.0))
                .rounded_full()
                .border_1()
                .border_color(Theme::text_muted()),
        )
        .child(
            div()
                .absolute()
                .bottom(px(1.0))
                .right(px(1.0))
                .w(px(3.0))
                .h(px(3.0))
                .rounded(px(1.0))
                .bg(Theme::text_muted()),
        )
        .into_any_element()
}
