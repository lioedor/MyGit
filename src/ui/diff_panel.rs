use std::collections::HashSet;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, div, point, prelude::*, px, uniform_list,
};

use crate::git::types::{DiffLineKind, DiffOptions, DiffResult};
use crate::ui::app_view::{DragTarget, InlineInputTarget, MenuAction, MyGitApp};
use crate::ui::syntax::highlight_line;
use crate::ui::text_input::{TextField, render_search_icon, render_text_field_content};
use crate::ui::theme::Theme;

/// Editable staging context when rendering a diff inside `Local Changes`.
#[derive(Clone)]
pub enum DiffActionMode {
    ReadOnly,
    WorkingUnstaged { file_path: String },
    WorkingStaged { file_path: String },
}

/// View-only snapshot of Diff `Ctrl+F` search bar state.
pub struct DiffSearchView<'a> {
    pub open: bool,
    pub query: &'a TextField,
    pub focused: bool,
    pub active_match: Option<(usize, usize)>,
    pub match_count: usize,
    pub current_idx: usize,
}

/// Continuous code-editor style Diff panel:
/// - True monospace font (`Theme::mono_font()`)
/// - Non-wrapping 56px line number gutter
/// - Seamless continuous code lines + drag-to-select & copy
/// - Diff `Ctrl+F` search bar + Hunk `↑`/`↓` jump navigation
/// - Visible draggable right-edge scrollbar via `ScrollHandle`
#[allow(clippy::too_many_arguments)]
pub fn render_diff_panel(
    diff: Option<&DiffResult>,
    split_mode: bool,
    diff_opts: DiffOptions,
    search: DiffSearchView<'_>,
    mode: DiffActionMode,
    selected_lines: &HashSet<(usize, usize)>,
    scroll_handle: &UniformListScrollHandle,
    diff_hscroll_x: f32,
    header_extra: Option<String>,
    empty_label: &str,
    cx: &mut Context<MyGitApp>,
) -> AnyElement {
    let Some(diff) = diff else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(Theme::text_muted())
            .child(SharedString::from(empty_label.to_string()))
            .into_any_element();
    };

    match diff {
        DiffResult::Directory { path, hint } => {
            let p_stage = path.clone();
            let is_unstaged = matches!(mode, DiffActionMode::WorkingUnstaged { .. });
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .w(px(460.0))
                        .p(px(20.0))
                        .rounded(px(8.0))
                        .bg(Theme::bg_card())
                        .border_1()
                        .border_color(Theme::border())
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(Theme::text_primary())
                                .child(SharedString::from(path.clone())),
                        )
                        .child(
                            div()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(hint.clone())),
                        )
                        .when(is_unstaged, |el| {
                            el.child(
                                div().flex().gap(px(8.0)).pt(px(4.0)).child(
                                    div()
                                        .id("diff-dir-stage")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(Theme::accent())
                                        .text_color(Theme::accent_fg())
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.action_stage_file(p_stage.clone(), cx);
                                        }))
                                        .child("Stage"),
                                ),
                            )
                        }),
                )
                .into_any_element()
        }
        DiffResult::Error { path, message } => div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(
                div()
                    .w(px(460.0))
                    .p(px(20.0))
                    .rounded(px(8.0))
                    .bg(Theme::bg_card())
                    .border_1()
                    .border_color(Theme::error())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .text_xs()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(Theme::error())
                            .child(SharedString::from(format!("无法加载 Diff: {path}"))),
                    )
                    .child(
                        div()
                            .text_color(Theme::text_muted())
                            .child(SharedString::from(message.clone())),
                    ),
            )
            .into_any_element(),
        DiffResult::TooLarge {
            path,
            bytes,
            line_count,
        } => {
            let mb = (*bytes as f64) / (1024.0 * 1024.0);
            let path_for_load = path.clone();
            let path_for_stage = path.clone();
            let mode_for_btn = mode.clone();
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .w(px(440.0))
                        .p(px(20.0))
                        .rounded(px(8.0))
                        .bg(Theme::bg_card())
                        .border_1()
                        .border_color(Theme::border())
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(Theme::warning())
                                .child(format!(
                                    "大文件渲染保护已触发 ({:.2} MB / {} 行)",
                                    mb, line_count
                                )),
                        )
                        .child(
                            div()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(path.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .pt(px(4.0))
                                .child(
                                    div()
                                        .id("diff-force-load-btn")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(Theme::bg_sidebar())
                                        .border_1()
                                        .border_color(Theme::border())
                                        .hover(|s| s.bg(Theme::bg_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.force_preview_active_diff(&path_for_load, cx);
                                        }))
                                        .child("按块加载前 500 行"),
                                )
                                .when_some(
                                    match mode_for_btn {
                                        DiffActionMode::WorkingUnstaged { .. } => {
                                            Some(("Stage 此文件", true))
                                        }
                                        DiffActionMode::WorkingStaged { .. } => {
                                            Some(("Unstage 此文件", false))
                                        }
                                        DiffActionMode::ReadOnly => None,
                                    },
                                    |el, (label, is_stage)| {
                                        el.child(
                                            div()
                                                .id("diff-large-stage-btn")
                                                .px(px(10.0))
                                                .py(px(5.0))
                                                .rounded(px(5.0))
                                                .bg(Theme::accent())
                                                .text_color(Theme::accent_fg())
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if is_stage {
                                                        this.action_stage_file(
                                                            path_for_stage.clone(),
                                                            cx,
                                                        );
                                                    } else {
                                                        this.action_unstage_file(
                                                            path_for_stage.clone(),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                                .child(label),
                                        )
                                    },
                                ),
                        ),
                )
                .into_any_element()
        }
        DiffResult::Ready {
            path,
            add,
            del,
            is_binary,
            truncated,
            hunks,
        } => {
            let is_editable = !matches!(mode, DiffActionMode::ReadOnly);
            let selected_count = selected_lines.len();

            // Omit redundant hunk banner when ReadOnly and there's only 1 continuous hunk
            let show_hunk_headers = is_editable || hunks.len() > 1;

            let header = div()
                .px(px(12.0))
                .py(px(5.0))
                .flex_shrink_0()
                .bg(Theme::bg_card())
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .font_family(Theme::mono_font())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(Theme::text_primary())
                                .truncate()
                                .child(SharedString::from(path.clone())),
                        )
                        .child(
                            div()
                                .font_family(Theme::mono_font())
                                .text_color(Theme::success())
                                .child(format!("+{add}")),
                        )
                        .child(
                            div()
                                .font_family(Theme::mono_font())
                                .text_color(Theme::error())
                                .child(format!("-{del}")),
                        )
                        .when(*truncated, |el| {
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::warning_soft())
                                    .text_color(Theme::warning())
                                    .child("已截断前 500 行"),
                            )
                        })
                        .when_some(header_extra, |el, extra| {
                            el.child(
                                div()
                                    .text_color(Theme::text_muted())
                                    .child(SharedString::from(extra)),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .when(is_editable && selected_count > 0, |el| {
                            let is_unstaged =
                                matches!(mode, DiffActionMode::WorkingUnstaged { .. });
                            let btn_text = if is_unstaged {
                                format!("Stage {selected_count} Lines")
                            } else {
                                format!("Unstage {selected_count} Lines")
                            };
                            el.child(
                                div()
                                    .id("diff-stage-lines-btn")
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::accent())
                                    .text_color(Theme::accent_fg())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_stage_selected_lines(is_unstaged, cx);
                                    }))
                                    .child(btn_text),
                            )
                        })
                        .when(hunks.len() > 1, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .id("diff-prev-hunk-btn")
                                            .px(px(5.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::bg_sidebar())
                                            .border_1()
                                            .border_color(Theme::border())
                                            .text_color(Theme::text_muted())
                                            .hover(|s| {
                                                s.bg(Theme::bg_hover())
                                                    .text_color(Theme::text_primary())
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.jump_diff_hunk(-1, cx);
                                            }))
                                            .child("↑"),
                                    )
                                    .child(
                                        div()
                                            .id("diff-next-hunk-btn")
                                            .px(px(5.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::bg_sidebar())
                                            .border_1()
                                            .border_color(Theme::border())
                                            .text_color(Theme::text_muted())
                                            .hover(|s| {
                                                s.bg(Theme::bg_hover())
                                                    .text_color(Theme::text_primary())
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.jump_diff_hunk(1, cx);
                                            }))
                                            .child("↓"),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("diff-search-open-btn")
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .cursor_pointer()
                                .when(search.open, |s| {
                                    s.bg(Theme::accent_soft()).border_color(Theme::accent())
                                })
                                .when(!search.open, |s| {
                                    s.bg(Theme::bg_sidebar())
                                        .border_color(Theme::border())
                                        .hover(|h| h.bg(Theme::bg_hover()))
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_diff_search(cx);
                                }))
                                .child(render_search_icon()),
                        )
                        .child(
                            div()
                                .id("diff-ignore-ws-btn")
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .border_1()
                                .cursor_pointer()
                                .when(diff_opts.ignore_whitespace, |s| {
                                    s.bg(Theme::accent_soft())
                                        .border_color(Theme::accent())
                                        .text_color(Theme::accent())
                                })
                                .when(!diff_opts.ignore_whitespace, |s| {
                                    s.bg(Theme::bg_sidebar())
                                        .border_color(Theme::border())
                                        .text_color(Theme::text_muted())
                                        .hover(|h| {
                                            h.bg(Theme::bg_hover())
                                                .text_color(Theme::text_primary())
                                        })
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_diff_ignore_whitespace(cx);
                                }))
                                .child("-w"),
                        )
                        .child(
                            div()
                                .id("diff-full-ctx-btn")
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .border_1()
                                .cursor_pointer()
                                .when(diff_opts.full_context, |s| {
                                    s.bg(Theme::accent_soft())
                                        .border_color(Theme::accent())
                                        .text_color(Theme::accent())
                                })
                                .when(!diff_opts.full_context, |s| {
                                    s.bg(Theme::bg_sidebar())
                                        .border_color(Theme::border())
                                        .text_color(Theme::text_muted())
                                        .hover(|h| {
                                            h.bg(Theme::bg_hover())
                                                .text_color(Theme::text_primary())
                                        })
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_diff_full_context(cx);
                                }))
                                .child("全览"),
                        )
                        .child(
                            div()
                                .id("diff-copy-btn")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_sidebar())
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_active_diff_selection(cx);
                                }))
                                .child(if selected_count > 0 {
                                    format!("复制 ({selected_count} 行)")
                                } else {
                                    "复制".to_string()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .p(px(2.0))
                                .rounded(px(5.0))
                                .bg(Theme::bg_sidebar())
                                .border_1()
                                .border_color(Theme::border())
                                .child(
                                    div()
                                        .id("diff-mode-inline")
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .when(!split_mode, |s| {
                                            s.bg(Theme::bg_card())
                                                .text_color(Theme::text_primary())
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                        })
                                        .when(split_mode, |s| s.text_color(Theme::text_muted()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_diff_split_mode(false, cx);
                                        }))
                                        .child("Inline"),
                                )
                                .child(
                                    div()
                                        .id("diff-mode-split")
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .when(split_mode, |s| {
                                            s.bg(Theme::bg_card())
                                                .text_color(Theme::text_primary())
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                        })
                                        .when(!split_mode, |s| s.text_color(Theme::text_muted()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_diff_split_mode(true, cx);
                                        }))
                                        .child("Split"),
                                ),
                        ),
                );

            let search_bar = if search.open {
                let match_label = if search.query.as_str().trim().is_empty() {
                    String::new()
                } else if search.match_count == 0 {
                    "0/0".to_string()
                } else {
                    format!("{}/{}", search.current_idx + 1, search.match_count)
                };
                Some(
                    div()
                        .flex_shrink_0()
                        .px(px(12.0))
                        .py(px(5.0))
                        .bg(Theme::bg_sidebar())
                        .border_b_1()
                        .border_color(Theme::border())
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .child(
                            div()
                                .id("diff-search-input")
                                .w(px(280.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_input())
                                .border_1()
                                .border_color(if search.focused {
                                    Theme::accent()
                                } else {
                                    Theme::border()
                                })
                                .overflow_hidden()
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.focus_inline_input(
                                            InlineInputTarget::DiffSearch,
                                            ev.click_count >= 2,
                                            cx,
                                        );
                                    }),
                                )
                                .child(render_text_field_content(
                                    search.query,
                                    "在 Diff 中搜索 (Enter 下一个)…",
                                    search.focused,
                                    false,
                                )),
                        )
                        .when(!match_label.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_color(if search.match_count == 0 {
                                        Theme::error()
                                    } else {
                                        Theme::text_muted()
                                    })
                                    .child(SharedString::from(match_label)),
                            )
                        })
                        .child(
                            div()
                                .id("diff-search-prev")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_diff_search_match(-1, cx);
                                }))
                                .child("↑"),
                        )
                        .child(
                            div()
                                .id("diff-search-next")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step_diff_search_match(1, cx);
                                }))
                                .child("↓"),
                        )
                        .child(
                            div()
                                .id("diff-search-close")
                                .px(px(5.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_diff_search(cx);
                                }))
                                .child("✕"),
                        ),
                )
            } else {
                None
            };

            let search_q = if search.open {
                search.query.as_str().trim().to_lowercase()
            } else {
                String::new()
            };
            let active_match = search.active_match;

            let body = if *is_binary {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(Theme::text_muted())
                    .child("二进制文件（不显示文本 Diff）")
                    .into_any_element()
            } else if hunks.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(Theme::text_muted())
                    .child("无文本差异")
                    .into_any_element()
            } else {
                // Virtualized uniform_list viewport: ONLY renders & syntax-highlights visible rows (~35)
                // instead of thousands of DOM nodes, eliminating CPU spikes on load & 120Hz trackpad scroll!
                #[derive(Clone, Copy)]
                enum DiffRowRef {
                    HunkHeader(usize),
                    CodeLine(usize, usize),
                }

                let mut row_map: Vec<DiffRowRef> = Vec::new();
                let mut max_line_chars: usize = 0;
                for (h_idx, hunk) in hunks.iter().enumerate() {
                    if show_hunk_headers {
                        row_map.push(DiffRowRef::HunkHeader(h_idx));
                    }
                    for (l_idx, line) in hunk.lines.iter().enumerate() {
                        let len = line.text.chars().count();
                        if len > max_line_chars {
                            max_line_chars = len;
                        }
                        row_map.push(DiffRowRef::CodeLine(h_idx, l_idx));
                    }
                }
                let total_rows = row_map.len();

                // Synchronized sticky-gutter horizontal scrolling:
                // - In Split mode, Left & Right halves ALWAYS stay 50% / 50% of the visible viewport!
                // - Line numbers & hunk actions stay sticky; only code content scrolls horizontally!
                let view_w = f32::from(scroll_handle.0.borrow().base_handle.bounds().size.width);
                let visible_code_w = if view_w > 40.0 {
                    if split_mode {
                        (view_w * 0.5 - 54.0).max(80.0)
                    } else {
                        (view_w - 130.0).max(120.0)
                    }
                } else {
                    400.0
                };
                let content_code_w = (max_line_chars as f32 * 7.4 + 28.0).max(visible_code_w);
                let max_hscroll_x = (content_code_w - visible_code_w).max(0.0);
                let hscroll_x = diff_hscroll_x.clamp(0.0, max_hscroll_x);

                let mode_for_list = mode.clone();
                let search_q_list = search_q;

                let vlist = uniform_list(
                    "diff-vlist",
                    total_rows,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        let mut out = Vec::with_capacity(range.len());
                        let Some(DiffResult::Ready {
                            path: cur_path,
                            hunks: cur_hunks,
                            ..
                        }) = this.active_diff_result()
                        else {
                            return out;
                        };
                        let cur_path = cur_path.clone();
                        let cur_selected: HashSet<(usize, usize)> = this
                            .active_diff_selected_lines()
                            .cloned()
                            .unwrap_or_default();
                        let cur_hscroll = this.diff_hscroll_x().clamp(0.0, max_hscroll_x);

                        // Snapshot only the visible slice references (at most ~50 rows)
                        let visible_entries: Vec<_> = range
                            .filter_map(|row_idx| {
                                let entry = *row_map.get(row_idx)?;
                                match entry {
                                    DiffRowRef::HunkHeader(h_idx) => cur_hunks
                                        .get(h_idx)
                                        .map(|h| (row_idx, Some((h_idx, h.header.clone())), None)),
                                    DiffRowRef::CodeLine(h_idx, l_idx) => cur_hunks
                                        .get(h_idx)
                                        .and_then(|h| h.lines.get(l_idx))
                                        .map(|l| (row_idx, None, Some((h_idx, l_idx, l.clone())))),
                                }
                            })
                            .collect();

                        for (_row_idx, hdr, line_opt) in visible_entries {
                            if let Some((h_idx, hunk_header)) = hdr {
                                out.push(
                                    div()
                                        .id(("diff-hunk-hdr", h_idx))
                                        .w_full()
                                        .h(px(22.0))
                                        .line_height(px(22.0))
                                        .px(px(10.0))
                                        .bg(Theme::bg_hunk_bar())
                                        .border_t_1()
                                        .border_b_1()
                                        .border_color(Theme::border_subtle())
                                        .font_family(Theme::mono_font())
                                        .text_xs()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_color(Theme::text_muted())
                                                .truncate()
                                                .flex_1()
                                                .child(SharedString::from(hunk_header)),
                                        )
                                        .child(render_hunk_actions(&mode_for_list, h_idx, cx))
                                        .into_any_element(),
                                );
                            } else if let Some((h_idx, l_idx, line)) = line_opt {
                                let is_sel = cur_selected.contains(&(h_idx, l_idx));
                                let is_active_match = active_match == Some((h_idx, l_idx));
                                let is_search_hit = !search_q_list.is_empty()
                                    && line.text.to_lowercase().contains(&search_q_list);
                                if split_mode {
                                    out.push(
                                        render_split_line(
                                            &cur_path,
                                            h_idx,
                                            l_idx,
                                            &line,
                                            is_editable,
                                            is_sel,
                                            is_search_hit,
                                            is_active_match,
                                            cur_hscroll,
                                            cx,
                                        )
                                        .into_any_element(),
                                    );
                                } else {
                                    out.push(
                                        render_inline_line(
                                            &cur_path,
                                            h_idx,
                                            l_idx,
                                            &line,
                                            is_editable,
                                            is_sel,
                                            is_search_hit,
                                            is_active_match,
                                            cur_hscroll,
                                            cx,
                                        )
                                        .into_any_element(),
                                    );
                                }
                            }
                        }
                        out
                    }),
                )
                .track_scroll(scroll_handle)
                .flex_1()
                .h_full()
                .min_h_0()
                .min_w_0()
                .bg(Theme::bg_content());

                let vscrollbar = render_vertical_scrollbar("diff-vbar", scroll_handle, cx);
                let hscrollbar = render_horizontal_scrollbar(
                    "diff-hbar",
                    scroll_handle,
                    hscroll_x,
                    max_hscroll_x,
                    visible_code_w,
                    cx,
                );

                div()
                    .id("diff-viewport-shell")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                        if max_hscroll_x <= 0.5 {
                            return;
                        }
                        let pd = ev.delta.pixel_delta(px(22.0));
                        let dx = if f32::from(pd.x).abs() > 0.1 {
                            f32::from(pd.x)
                        } else if ev.modifiers.shift && f32::from(pd.y).abs() > 0.1 {
                            f32::from(pd.y)
                        } else {
                            0.0
                        };
                        if dx.abs() > 0.1 {
                            this.scroll_diff_horizontal(-dx, max_hscroll_x, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .relative()
                            .flex()
                            .overflow_hidden()
                            .child(vlist)
                            .when_some(vscrollbar, |el, bar| el.child(bar)),
                    )
                    .when_some(hscrollbar, |el, bar| el.child(bar))
                    .into_any_element()
            };

            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(header)
                .when_some(search_bar, |el, bar| el.child(bar))
                .child(body)
                .into_any_element()
        }
    }
}

/// Renders a crisp vertical scrollbar supporting BOTH click-to-jump and smooth thumb dragging.
pub fn render_vertical_scrollbar(
    id: &'static str,
    list_handle: &UniformListScrollHandle,
    cx: &mut Context<MyGitApp>,
) -> Option<AnyElement> {
    let handle = list_handle.0.borrow().base_handle.clone();
    let max_y = f32::from(handle.max_offset().y);
    let view_h = f32::from(handle.bounds().size.height);
    if max_y <= 1.0 || view_h <= 10.0 {
        return None;
    }
    let total_h = view_h + max_y;
    let scroll_y = (-f32::from(handle.offset().y)).clamp(0.0, max_y);
    let thumb_h = ((view_h / total_h) * view_h).clamp(28.0, view_h);
    let travel = (view_h - thumb_h).max(1.0);
    let thumb_top = (scroll_y / max_y) * travel;

    let handle_clone = handle;
    let bounds_top = f32::from(handle_clone.bounds().origin.y);

    Some(
        div()
            .id(id)
            .w(px(12.0))
            .h_full()
            .flex_shrink_0()
            .relative()
            .bg(Theme::scrollbar_track())
            .border_l_1()
            .border_color(Theme::border_subtle())
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let rel_y = (f32::from(ev.position.y) - bounds_top).clamp(0.0, view_h);
                    let grab_offset = if rel_y >= thumb_top && rel_y <= thumb_top + thumb_h {
                        rel_y - thumb_top
                    } else {
                        let new_top = (rel_y - thumb_h * 0.5).clamp(0.0, travel);
                        let ratio = (new_top / travel).clamp(0.0, 1.0);
                        let cur_x = handle_clone.offset().x;
                        handle_clone.set_offset(point(cur_x, px(-(ratio * max_y))));
                        thumb_h * 0.5
                    };
                    this.start_drag(
                        DragTarget::DiffScrollbar {
                            track_top: bounds_top,
                            view_h,
                            thumb_h,
                            max_y,
                            grab_offset,
                        },
                        ev.position,
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .right(px(2.0))
                    .top(px(thumb_top))
                    .h(px(thumb_h))
                    .rounded(px(4.0))
                    .bg(Theme::scrollbar_thumb()),
            )
            .into_any_element(),
    )
}

/// Renders a crisp horizontal scrollbar supporting click-to-jump and smooth thumb dragging
/// for sticky-gutter synchronized code scrolling in both Inline and Split Diff modes.
pub fn render_horizontal_scrollbar(
    id: &'static str,
    list_handle: &UniformListScrollHandle,
    scroll_x: f32,
    max_x: f32,
    visible_code_w: f32,
    cx: &mut Context<MyGitApp>,
) -> Option<AnyElement> {
    let bounds = list_handle.0.borrow().base_handle.bounds();
    let track_w = f32::from(bounds.size.width);
    if max_x <= 1.0 || track_w <= 20.0 {
        return None;
    }
    let total_code_w = visible_code_w + max_x;
    let thumb_w = ((visible_code_w / total_code_w) * track_w).clamp(36.0, track_w);
    let travel = (track_w - thumb_w).max(1.0);
    let thumb_left = (scroll_x.clamp(0.0, max_x) / max_x) * travel;
    let bounds_left = f32::from(bounds.origin.x);

    Some(
        div()
            .id(id)
            .h(px(12.0))
            .w_full()
            .flex_shrink_0()
            .relative()
            .bg(Theme::scrollbar_track())
            .border_t_1()
            .border_color(Theme::border_subtle())
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let rel_x = (f32::from(ev.position.x) - bounds_left).clamp(0.0, track_w);
                    let grab_offset = if rel_x >= thumb_left && rel_x <= thumb_left + thumb_w {
                        rel_x - thumb_left
                    } else {
                        let new_left = (rel_x - thumb_w * 0.5).clamp(0.0, travel);
                        let ratio = (new_left / travel).clamp(0.0, 1.0);
                        this.set_diff_hscroll_x(ratio * max_x, max_x, cx);
                        thumb_w * 0.5
                    };
                    this.start_drag(
                        DragTarget::DiffHScrollbar {
                            track_left: bounds_left,
                            view_w: track_w,
                            thumb_w,
                            max_x,
                            grab_offset,
                        },
                        ev.position,
                        cx,
                    );
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .left(px(thumb_left))
                    .w(px(thumb_w))
                    .rounded(px(4.0))
                    .bg(Theme::scrollbar_thumb()),
            )
            .into_any_element(),
    )
}

fn render_hunk_actions(
    mode: &DiffActionMode,
    h_idx: usize,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    match mode {
        DiffActionMode::ReadOnly => div().into_any_element(),
        DiffActionMode::WorkingUnstaged { file_path } => {
            let p1 = file_path.clone();
            let p2 = file_path.clone();
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id(("stage-hunk", h_idx))
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(Theme::bg_card())
                        .border_1()
                        .border_color(Theme::border())
                        .hover(|s| s.bg(Theme::bg_hover()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.action_hunk(p1.clone(), h_idx, true, false, cx);
                        }))
                        .child("Stage Hunk"),
                )
                .child(
                    div()
                        .id(("discard-hunk", h_idx))
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(Theme::bg_card())
                        .border_1()
                        .border_color(Theme::border())
                        .text_color(Theme::error())
                        .hover(|s| s.bg(Theme::bg_hover()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch_menu_action(
                                MenuAction::DiscardHunk(p2.clone(), h_idx),
                                cx,
                            );
                        }))
                        .child("Discard"),
                )
                .into_any_element()
        }
        DiffActionMode::WorkingStaged { file_path } => {
            let p1 = file_path.clone();
            div()
                .id(("unstage-hunk", h_idx))
                .px(px(7.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(Theme::bg_card())
                .border_1()
                .border_color(Theme::border())
                .hover(|s| s.bg(Theme::bg_hover()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.action_hunk(p1.clone(), h_idx, true, true, cx);
                }))
                .child("Unstage Hunk")
                .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inline_line(
    file_path: &str,
    h_idx: usize,
    l_idx: usize,
    line: &crate::git::types::DiffLine,
    is_editable: bool,
    is_sel: bool,
    is_search_hit: bool,
    is_active_match: bool,
    hscroll_x: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let bg = if is_sel {
        Some(Theme::diff_sel_bg())
    } else if is_active_match || is_search_hit {
        Some(Theme::warning_soft())
    } else {
        match line.kind {
            DiffLineKind::Add => Some(Theme::diff_add_bg()),
            DiffLineKind::Del => Some(Theme::diff_del_bg()),
            DiffLineKind::Context => None,
        }
    };
    let (prefix, prefix_color) = match line.kind {
        DiffLineKind::Add => ("+", Theme::success()),
        DiffLineKind::Del => ("-", Theme::error()),
        DiffLineKind::Context => (" ", Theme::text_subtle()),
    };
    let old_no = line.old_line.map(|n| n.to_string()).unwrap_or_default();
    let new_no = line.new_line.map(|n| n.to_string()).unwrap_or_default();

    div()
        .id(("diff-line", h_idx * 100_000 + l_idx))
        .w_full()
        .h(px(22.0))
        .line_height(px(22.0))
        .font_family(Theme::mono_font())
        .text_xs()
        .flex()
        .items_stretch()
        .overflow_hidden()
        .cursor_text()
        .when_some(bg, |d, c| d.bg(c))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.begin_diff_line_selection(
                    h_idx,
                    l_idx,
                    is_editable,
                    ev.modifiers.shift,
                    ev.modifiers.control || ev.modifiers.platform,
                    cx,
                );
            }),
        )
        .on_mouse_move(cx.listener(move |this, _ev: &MouseMoveEvent, _, cx| {
            if this.is_dragging_diff_selection() {
                this.extend_diff_line_selection(h_idx, l_idx, is_editable, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_diff_context_menu(ev.position, cx);
            }),
        )
        .child(
            div()
                .w(px(56.0))
                .px(px(6.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_right()
                .bg(Theme::bg_gutter())
                .text_color(Theme::text_subtle())
                .border_r_1()
                .border_color(Theme::border_subtle())
                .child(old_no),
        )
        .child(
            div()
                .w(px(56.0))
                .px(px(6.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_right()
                .bg(Theme::bg_gutter())
                .text_color(Theme::text_subtle())
                .border_r_1()
                .border_color(Theme::border_subtle())
                .child(new_no),
        )
        .child(
            div()
                .w(px(18.0))
                .flex_shrink_0()
                .text_center()
                .text_color(prefix_color)
                .child(prefix),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .ml(px(-hscroll_x))
                        .pr(px(16.0))
                        .whitespace_nowrap()
                        .text_color(Theme::text_primary())
                        .child(highlight_line(file_path, &line.text)),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_split_line(
    file_path: &str,
    h_idx: usize,
    l_idx: usize,
    line: &crate::git::types::DiffLine,
    is_editable: bool,
    is_sel: bool,
    is_search_hit: bool,
    is_active_match: bool,
    hscroll_x: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let old_no = line.old_line.map(|n| n.to_string()).unwrap_or_default();
    let new_no = line.new_line.map(|n| n.to_string()).unwrap_or_default();
    let left_text = if line.kind == DiffLineKind::Add {
        ""
    } else {
        line.text.as_str()
    };
    let right_text = if line.kind == DiffLineKind::Del {
        ""
    } else {
        line.text.as_str()
    };
    let left_bg = if is_sel && line.kind != DiffLineKind::Add {
        Some(Theme::diff_sel_bg())
    } else if (is_active_match || is_search_hit) && line.kind != DiffLineKind::Add {
        Some(Theme::warning_soft())
    } else if line.kind == DiffLineKind::Del {
        Some(Theme::diff_del_bg())
    } else {
        None
    };
    let right_bg = if is_sel && line.kind != DiffLineKind::Del {
        Some(Theme::diff_sel_bg())
    } else if (is_active_match || is_search_hit) && line.kind != DiffLineKind::Del {
        Some(Theme::warning_soft())
    } else if line.kind == DiffLineKind::Add {
        Some(Theme::diff_add_bg())
    } else {
        None
    };

    div()
        .id(("diff-sline", h_idx * 100_000 + l_idx))
        .w_full()
        .h(px(22.0))
        .line_height(px(22.0))
        .font_family(Theme::mono_font())
        .text_xs()
        .flex()
        .items_stretch()
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.begin_diff_line_selection(
                    h_idx,
                    l_idx,
                    is_editable,
                    ev.modifiers.shift,
                    ev.modifiers.control || ev.modifiers.platform,
                    cx,
                );
            }),
        )
        .on_mouse_move(cx.listener(move |this, _ev: &MouseMoveEvent, _, cx| {
            if this.is_dragging_diff_selection() {
                this.extend_diff_line_selection(h_idx, l_idx, is_editable, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_diff_context_menu(ev.position, cx);
            }),
        )
        .child(
            div()
                .w_1_2()
                .min_w_0()
                .flex()
                .items_stretch()
                .border_r_1()
                .border_color(Theme::border())
                .when_some(left_bg, |d, c| d.bg(c))
                .child(
                    div()
                        .w(px(54.0))
                        .px(px(6.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_right()
                        .bg(Theme::bg_gutter())
                        .text_color(Theme::text_subtle())
                        .border_r_1()
                        .border_color(Theme::border_subtle())
                        .child(old_no),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .px(px(8.0))
                                .ml(px(-hscroll_x))
                                .whitespace_nowrap()
                                .text_color(Theme::text_primary())
                                .child(highlight_line(file_path, left_text)),
                        ),
                ),
        )
        .child(
            div()
                .w_1_2()
                .min_w_0()
                .flex()
                .items_stretch()
                .when_some(right_bg, |d, c| d.bg(c))
                .child(
                    div()
                        .w(px(54.0))
                        .px(px(6.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_right()
                        .bg(Theme::bg_gutter())
                        .text_color(Theme::text_subtle())
                        .border_r_1()
                        .border_color(Theme::border_subtle())
                        .child(new_no),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .px(px(8.0))
                                .ml(px(-hscroll_x))
                                .whitespace_nowrap()
                                .text_color(Theme::text_primary())
                                .child(highlight_line(file_path, right_text)),
                        ),
                ),
        )
}
