use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, div, prelude::*, px,
};

use crate::git::types::{
    ConflictFileData, ConflictResolution, ConflictSegment, DiffOptions, FileChangeKind,
    FileStatusItem,
};
use crate::state::workspace::{RepoTabState, SelectedWorkingFile};
use crate::ui::app_view::{DragTarget, InlineInputTarget, MenuAction, MyGitApp};
use crate::ui::diff_panel::{DiffActionMode, DiffSearchView, render_diff_panel};
use crate::ui::text_input::render_text_field_content;
use crate::ui::theme::{Theme, render_checkbox};

/// Renders Local Changes with clean collapsible Staged / Unstaged groups:
/// - Click section header to fold/unfold Staged or Unstaged
/// - Hover row for quick `+` / `−`, or Double-click / Space key to Stage <-> Unstage
/// - Resizable vertical splitter between file column and Diff panel
#[allow(clippy::too_many_arguments)]
pub fn render_changes_view(
    tab: &RepoTabState,
    file_col_width: f32,
    split_mode: bool,
    diff_opts: DiffOptions,
    diff_search: DiffSearchView<'_>,
    focused_input: Option<InlineInputTarget>,
    diff_scroll: &UniformListScrollHandle,
    diff_hscroll_x: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let left_col = div()
        .w(px(file_col_width))
        .flex_shrink_0()
        .h_full()
        .bg(Theme::bg_base())
        .flex()
        .flex_col()
        .overflow_hidden()
        .when_some(tab.status.operation.as_ref(), |el, op| {
            let conflicts_left = tab.status.conflicts.len();
            let step_text = match (op.step, op.total) {
                (Some(s), Some(t)) => format!("{} {s}/{t}", op.kind.label()),
                _ => op.kind.label().to_string(),
            };
            let sha_short = op
                .current_sha
                .as_deref()
                .map(|s| &s[..s.len().min(7)])
                .unwrap_or("");
            el.child(
                div()
                    .flex_shrink_0()
                    .p(px(10.0))
                    .bg(Theme::bg_card())
                    .border_b_1()
                    .border_color(Theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if conflicts_left > 0 {
                                        Theme::error()
                                    } else {
                                        Theme::success()
                                    })
                                    .child(SharedString::from(step_text)),
                            )
                            .child(
                                div()
                                    .text_color(Theme::text_muted())
                                    .child(SharedString::from(sha_short.to_string())),
                            ),
                    )
                    .when_some(op.current_msg.clone(), |d, m| {
                        d.child(
                            div()
                                .truncate()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(m)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("op-continue-btn")
                                    .flex_1()
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .text_center()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .when(conflicts_left == 0, |s| {
                                        s.bg(Theme::accent())
                                            .text_color(Theme::accent_fg())
                                            .cursor_pointer()
                                    })
                                    .when(conflicts_left > 0, |s| {
                                        s.border_1()
                                            .border_color(Theme::border())
                                            .text_color(Theme::text_subtle())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_operation_continue(cx);
                                    }))
                                    .child("Continue"),
                            )
                            .child(
                                div()
                                    .id("op-skip-btn")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(Theme::border())
                                    .hover(|s| s.bg(Theme::bg_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_operation_skip(cx);
                                    }))
                                    .child("Skip"),
                            )
                            .child(
                                div()
                                    .id("op-abort-btn")
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(Theme::border())
                                    .text_color(Theme::error())
                                    .hover(|s| s.bg(Theme::bg_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch_menu_action(MenuAction::AbortOperation, cx);
                                    }))
                                    .child("Abort"),
                            ),
                    ),
            )
        })
        // File groups scrollable area
        .child(
            div()
                .id("changes-file-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .text_xs()
                        // Unmerged Files
                        .when(!tab.status.conflicts.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .border_b_1()
                                    .border_color(Theme::border())
                                    .child(
                                        div()
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .bg(Theme::bg_sidebar())
                                            .text_color(Theme::error())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child("Unmerged Files")
                                            .child(format!("{}", tab.status.conflicts.len())),
                                    )
                                    .children(tab.status.conflicts.iter().enumerate().map(
                                        |(i, item)| {
                                            let active = matches!(
                                                &tab.selected_working_file,
                                                Some(SelectedWorkingFile::Conflict(p)) if p == &item.path
                                            );
                                            render_status_row(
                                                ("cf-row", i),
                                                item,
                                                active,
                                                RowSection::Conflict,
                                                cx,
                                            )
                                        },
                                    )),
                            )
                        })
                        // Staged (collapsible)
                        .child(
                            div()
                                .flex_shrink_0()
                                .border_b_1()
                                .border_color(Theme::border())
                                .child(
                                    div()
                                        .id("staged-section-hdr")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .bg(Theme::bg_sidebar())
                                        .hover(|s| s.bg(Theme::bg_hover()))
                                        .cursor_pointer()
                                        .text_color(Theme::text_muted())
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_staged_expanded(cx);
                                        }))
                                        .child(format!(
                                            "{} Staged ({})",
                                            if tab.staged_expanded { "▾" } else { "▸" },
                                            tab.status.staged.len()
                                        ))
                                        .when(!tab.status.staged.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .id("unstage-all-btn")
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(Theme::text_primary()))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.action_unstage_all(cx);
                                                        }),
                                                    )
                                                    .child("Unstage All"),
                                            )
                                        }),
                                )
                                .when(tab.staged_expanded && tab.status.staged.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .text_color(Theme::text_subtle())
                                            .child("无暂存文件"),
                                    )
                                })
                                .when(tab.staged_expanded, |d| {
                                    d.children(tab.status.staged.iter().enumerate().map(
                                        |(i, item)| {
                                            let active = matches!(
                                                &tab.selected_working_file,
                                                Some(SelectedWorkingFile::Staged(p)) if p == &item.path
                                            );
                                            render_status_row(
                                                ("st-row", i),
                                                item,
                                                active,
                                                RowSection::Staged,
                                                cx,
                                            )
                                        },
                                    ))
                                }),
                        )
                        // Unstaged (collapsible)
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .id("unstaged-section-hdr")
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .bg(Theme::bg_sidebar())
                                        .hover(|s| s.bg(Theme::bg_hover()))
                                        .cursor_pointer()
                                        .text_color(Theme::text_muted())
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_unstaged_expanded(cx);
                                        }))
                                        .child(format!(
                                            "{} Unstaged ({})",
                                            if tab.unstaged_expanded { "▾" } else { "▸" },
                                            tab.status.unstaged.len()
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .when(
                                                    !tab.status.unstaged.is_empty()
                                                        || !tab.status.staged.is_empty(),
                                                    |d| {
                                                        d.child(
                                                            div()
                                                                .id("changes-stash-btn")
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.text_color(
                                                                        Theme::text_primary(),
                                                                    )
                                                                })
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    cx.listener(
                                                                        |this, _, _, cx| {
                                                                            cx.stop_propagation();
                                                                            this.open_new_stash_modal(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ),
                                                                )
                                                                .child("Stash"),
                                                        )
                                                    },
                                                )
                                                .when(!tab.status.unstaged.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .id("stage-all-btn")
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.text_color(Theme::text_primary())
                                                            })
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(|this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.action_stage_all(cx);
                                                                }),
                                                            )
                                                            .child("Stage All"),
                                                    )
                                                }),
                                        ),
                                )
                                .when(
                                    tab.unstaged_expanded && tab.status.unstaged.is_empty(),
                                    |d| {
                                        d.child(
                                            div()
                                                .px(px(10.0))
                                                .py(px(8.0))
                                                .text_color(Theme::text_subtle())
                                                .child("工作区干净"),
                                        )
                                    },
                                )
                                .when(tab.unstaged_expanded, |d| {
                                    d.children(tab.status.unstaged.iter().enumerate().map(
                                        |(i, item)| {
                                            let active = matches!(
                                                &tab.selected_working_file,
                                                Some(SelectedWorkingFile::Unstaged { path, .. }) if path == &item.path
                                            );
                                            render_status_row(
                                                ("un-row", i),
                                                item,
                                                active,
                                                RowSection::Unstaged,
                                                cx,
                                            )
                                        },
                                    ))
                                }),
                        ),
                ),
        )
        // Commit / Amend box
        .when(tab.status.operation.is_none(), |el| {
            let is_focused = focused_input == Some(InlineInputTarget::CommitMessage);
            let placeholder = if tab.amend_mode {
                format!("Amend commit message… ({})", Theme::shortcut("Enter"))
            } else {
                format!("Commit summary… ({})", Theme::shortcut("Enter"))
            };
            el.child(
                div()
                    .flex_shrink_0()
                    .p(px(10.0))
                    .bg(Theme::bg_card())
                    .border_t_1()
                    .border_color(Theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .text_xs()
                    .child(
                        div()
                            .id("commit-msg-input")
                            .min_h(px(46.0))
                            .p(px(8.0))
                            .rounded(px(5.0))
                            .bg(Theme::bg_input())
                            .border_1()
                            .border_color(if is_focused {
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
                                        InlineInputTarget::CommitMessage,
                                        ev.click_count >= 2,
                                        cx,
                                    );
                                }),
                            )
                            .child(render_text_field_content(
                                &tab.commit_message,
                                &placeholder,
                                is_focused,
                                true,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("amend-toggle")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .text_color(if tab.amend_mode {
                                        Theme::text_primary()
                                    } else {
                                        Theme::text_muted()
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_amend_mode(cx);
                                    }))
                                    .child(render_checkbox(tab.amend_mode))
                                    .child("Amend"),
                            )
                            .child(
                                div()
                                    .id("commit-submit-btn")
                                    .px(px(12.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(Theme::accent())
                                    .text_color(Theme::accent_fg())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_commit(cx);
                                    }))
                                    .child(if tab.amend_mode { "Amend" } else { "Commit" }),
                            ),
                    ),
            )
        });

    let empty_hint = if tab.working_diff_loading {
        "正在加载 Diff…"
    } else {
        "选择文件查看 Diff（双击或按 Space 快捷 Stage/Unstage）"
    };

    let right_col = match &tab.selected_working_file {
        Some(SelectedWorkingFile::Conflict(_)) => {
            if let Some(cf) = &tab.active_conflict {
                render_conflict_resolver(cf, cx).into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(Theme::text_muted())
                    .child(if tab.working_diff_loading {
                        "正在加载冲突文件…"
                    } else {
                        "无法读取冲突文件"
                    })
                    .into_any_element()
            }
        }
        Some(SelectedWorkingFile::Staged(path)) => render_diff_panel(
            tab.working_diff.as_ref(),
            split_mode,
            diff_opts,
            diff_search,
            DiffActionMode::WorkingStaged {
                file_path: path.clone(),
            },
            &tab.selected_diff_lines,
            diff_scroll,
            diff_hscroll_x,
            None,
            empty_hint,
            cx,
        ),
        Some(SelectedWorkingFile::Unstaged { path, .. }) => render_diff_panel(
            tab.working_diff.as_ref(),
            split_mode,
            diff_opts,
            diff_search,
            DiffActionMode::WorkingUnstaged {
                file_path: path.clone(),
            },
            &tab.selected_diff_lines,
            diff_scroll,
            diff_hscroll_x,
            None,
            empty_hint,
            cx,
        ),
        None => div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(Theme::text_muted())
            .child("选择文件查看 Diff")
            .into_any_element(),
    };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .overflow_hidden()
        .child(left_col)
        .child(MyGitApp::render_v_splitter("changes-file-split", DragTarget::FileCol, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(Theme::bg_content())
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(right_col),
        )
}

#[derive(Clone, Copy)]
enum RowSection {
    Conflict,
    Staged,
    Unstaged,
}

fn render_status_row(
    id: (&'static str, usize),
    item: &FileStatusItem,
    active: bool,
    section: RowSection,
    cx: &mut Context<MyGitApp>,
) -> gpui::AnyElement {
    let (dir, name) = split_dir_name(&item.path);
    let badge_color = match item.kind {
        FileChangeKind::Unmerged | FileChangeKind::Deleted => Theme::error(),
        FileChangeKind::Added | FileChangeKind::Untracked => Theme::success(),
        _ => Theme::warning(),
    };
    let path_click = item.path.clone();
    let path_toggle = item.path.clone();
    let path_ctx = item.path.clone();
    let is_untracked = item.kind == FileChangeKind::Untracked;
    let grp: SharedString = format!("{}-{}", id.0, id.1).into();

    div()
        .id(id)
        .group(grp.clone())
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(5.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .when(active, |s| s.bg(Theme::bg_selected()))
        .when(!active, |s| s.hover(|h| h.bg(Theme::bg_hover())))
        // Direct manipulation: single-click views diff, double-click / Space toggles stage/unstage
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if ev.click_count >= 2 {
                    match section {
                        RowSection::Unstaged => this.action_stage_file(path_click.clone(), cx),
                        RowSection::Staged => this.action_unstage_file(path_click.clone(), cx),
                        RowSection::Conflict => {}
                    }
                    return;
                }
                let sel = match section {
                    RowSection::Conflict => SelectedWorkingFile::Conflict(path_click.clone()),
                    RowSection::Staged => SelectedWorkingFile::Staged(path_click.clone()),
                    RowSection::Unstaged => SelectedWorkingFile::Unstaged {
                        path: path_click.clone(),
                        untracked: is_untracked,
                    },
                };
                this.select_working_file(sel, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_working_file_context_menu(
                    ev.position,
                    path_ctx.clone(),
                    matches!(section, RowSection::Staged),
                    is_untracked,
                    cx,
                );
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .w(px(14.0))
                        .flex_shrink_0()
                        .text_center()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(badge_color)
                        .child(item.kind.short_code()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_color(Theme::text_primary())
                                .child(SharedString::from(name)),
                        )
                        .when(!dir.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_color(Theme::text_subtle())
                                    .child(SharedString::from(dir)),
                            )
                        }),
                ),
        )
        .when(!matches!(section, RowSection::Conflict), |el| {
            let is_unstaged = matches!(section, RowSection::Unstaged);
            el.child(
                div()
                    .id(("row-act", id.1 * 2 + usize::from(is_unstaged)))
                    .opacity(0.0)
                    .group_hover(grp, |s| s.opacity(1.0))
                    .w(px(20.0))
                    .h(px(20.0))
                    .flex_shrink_0()
                    .rounded(px(4.0))
                    .bg(Theme::bg_card())
                    .border_1()
                    .border_color(Theme::border())
                    .text_color(Theme::text_muted())
                    .hover(|s| {
                        s.border_color(Theme::accent())
                            .text_color(Theme::text_primary())
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if is_unstaged {
                                this.action_stage_file(path_toggle.clone(), cx);
                            } else {
                                this.action_unstage_file(path_toggle.clone(), cx);
                            }
                        }),
                    )
                    .child(if is_unstaged { "+" } else { "−" }),
            )
        })
        .into_any_element()
}

fn render_conflict_resolver(cf: &ConflictFileData, cx: &mut Context<MyGitApp>) -> impl IntoElement {
    let resolved = cf.resolved_count();
    let total = cf.conflict_count();
    let all_done = cf.all_resolved();
    let path_ext = cf.path.clone();

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .px(px(12.0))
                .py(px(6.0))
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
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .truncate()
                                .child(SharedString::from(cf.path.clone())),
                        )
                        .child(
                            div()
                                .text_color(Theme::text_muted())
                                .child(format!("{resolved}/{total} resolved")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("cf-all-ours")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(Theme::border())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resolve_all_conflicts(ConflictResolution::Ours, cx);
                                }))
                                .child("All Ours"),
                        )
                        .child(
                            div()
                                .id("cf-all-theirs")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(Theme::border())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resolve_all_conflicts(ConflictResolution::Theirs, cx);
                                }))
                                .child("All Theirs"),
                        )
                        .child(
                            div()
                                .id("cf-ext-tool")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::text_muted())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_open_external_merge(path_ext.clone(), cx);
                                }))
                                .child("External Tool"),
                        )
                        .child(
                            div()
                                .id("cf-mark-resolved")
                                .px(px(10.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .when(all_done, |s| {
                                    s.bg(Theme::accent())
                                        .text_color(Theme::accent_fg())
                                        .cursor_pointer()
                                })
                                .when(!all_done, |s| {
                                    s.border_1()
                                        .border_color(Theme::border())
                                        .text_color(Theme::text_subtle())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action_save_resolved_conflict(cx);
                                }))
                                .child("Mark Resolved"),
                        ),
                ),
        )
        .child(
            div()
                .id("conflict-blocks-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .text_xs()
                        .children(cf.segments.iter().filter_map(|seg| match seg {
                            ConflictSegment::Normal(_) => None,
                            ConflictSegment::Conflict(blk) => {
                                let bid = blk.id;
                                let res = blk.resolution.clone();
                                let ours_active = matches!(res, Some(ConflictResolution::Ours));
                                let theirs_active = matches!(res, Some(ConflictResolution::Theirs));
                                let both_active = matches!(res, Some(ConflictResolution::Both));
                                Some(
                                    div()
                                        .flex_shrink_0()
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(Theme::border())
                                        .bg(Theme::bg_card())
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .bg(Theme::bg_hunk_bar())
                                                .border_b_1()
                                                .border_color(Theme::border())
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(if res.is_some() {
                                                            Theme::success()
                                                        } else {
                                                            Theme::error()
                                                        })
                                                        .child(format!("Conflict #{}", bid + 1)),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .child(render_cf_choice_btn(
                                                            ("cf-ours", bid),
                                                            "Ours",
                                                            ours_active,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.resolve_conflict_block(
                                                                    bid,
                                                                    ConflictResolution::Ours,
                                                                    cx,
                                                                );
                                                            }),
                                                        ))
                                                        .child(render_cf_choice_btn(
                                                            ("cf-theirs", bid),
                                                            "Theirs",
                                                            theirs_active,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.resolve_conflict_block(
                                                                    bid,
                                                                    ConflictResolution::Theirs,
                                                                    cx,
                                                                );
                                                            }),
                                                        ))
                                                        .child(render_cf_choice_btn(
                                                            ("cf-both", bid),
                                                            "Both",
                                                            both_active,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.resolve_conflict_block(
                                                                    bid,
                                                                    ConflictResolution::Both,
                                                                    cx,
                                                                );
                                                            }),
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .w_full()
                                                .child(
                                                    div()
                                                        .w_1_2()
                                                        .border_r_1()
                                                        .border_color(Theme::border())
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .px(px(10.0))
                                                                .py(px(4.0))
                                                                .bg(Theme::bg_sidebar())
                                                                .border_b_1()
                                                                .border_color(
                                                                    Theme::border_subtle(),
                                                                )
                                                                .text_color(Theme::text_muted())
                                                                .child(format!(
                                                                    "Ours ({})",
                                                                    blk.ours_label
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .p(px(8.0))
                                                                .font_family(Theme::mono_font())
                                                                .when(
                                                                    ours_active || both_active,
                                                                    |s| s.bg(Theme::diff_add_bg()),
                                                                )
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.0))
                                                                .children(blk.ours.iter().map(
                                                                    |l| {
                                                                        div().child(
                                                                            SharedString::from(
                                                                                l.clone(),
                                                                            ),
                                                                        )
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w_1_2()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .px(px(10.0))
                                                                .py(px(4.0))
                                                                .bg(Theme::bg_sidebar())
                                                                .border_b_1()
                                                                .border_color(
                                                                    Theme::border_subtle(),
                                                                )
                                                                .text_color(Theme::text_muted())
                                                                .child(format!(
                                                                    "Theirs ({})",
                                                                    blk.theirs_label
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .p(px(8.0))
                                                                .font_family(Theme::mono_font())
                                                                .when(
                                                                    theirs_active || both_active,
                                                                    |s| s.bg(Theme::diff_add_bg()),
                                                                )
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.0))
                                                                .children(blk.theirs.iter().map(
                                                                    |l| {
                                                                        div().child(
                                                                            SharedString::from(
                                                                                l.clone(),
                                                                            ),
                                                                        )
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        ),
                                )
                            }
                        })),
                ),
        )
}

fn render_cf_choice_btn(
    id: (&'static str, usize),
    label: &'static str,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .when(active, |s| {
            s.bg(Theme::accent())
                .text_color(Theme::accent_fg())
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .when(!active, |s| {
            s.bg(Theme::bg_card())
                .border_1()
                .border_color(Theme::border())
                .hover(|h| h.bg(Theme::bg_hover()))
        })
        .on_click(on_click)
        .child(label)
}

pub fn split_dir_name(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches('/');
    let is_dir = path.ends_with('/');
    match trimmed.rsplit_once('/') {
        Some((d, n)) => (
            d.to_string(),
            if is_dir {
                format!("{n}/")
            } else {
                n.to_string()
            },
        ),
        None => (String::new(), path.to_string()),
    }
}
