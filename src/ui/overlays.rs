use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels,
    Point, SharedString, StatefulInteractiveElement, Styled, div, prelude::*, px, uniform_list,
};

use crate::git::types::{
    BlameLine, BranchKind, CommitInfo, DiffLineKind, DiffResult, InteractiveRebaseAction,
    InteractiveRebaseEntry, ReflogEntry, RepoHealth, ResetMode,
};
use crate::state::workspace::{CompareBase, RepoTabState};
use crate::ui::app_view::{MenuAction, MyGitApp};
use crate::ui::syntax::highlight_line;
use crate::ui::text_input::{TextField, render_text_field_content};
use crate::ui::theme::{Theme, render_checkbox};

#[derive(Clone)]
pub enum ContextMenuItem {
    Separator,
    Item {
        label: String,
        shortcut: Option<&'static str>,
        danger: bool,
        disabled: bool,
        action: MenuAction,
    },
}

#[derive(Clone)]
pub struct ContextMenuState {
    pub position: Point<Pixels>,
    pub items: Vec<ContextMenuItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileInspectorTab {
    History,
    Blame,
}

#[derive(Clone)]
pub enum ActiveModal {
    CommandPalette {
        query: TextField,
    },
    OpenRepo {
        filter: TextField,
    },
    InteractiveRebase {
        base_label: String,
        base_target: String,
        entries: Vec<InteractiveRebaseEntry>,
        selected_idx: usize,
        editing_message: bool,
        message_field: TextField,
    },
    BranchSearch {
        query: TextField,
    },
    NewBranch {
        name: TextField,
        base: TextField,
        pin: bool,
        active_field: usize,
        popover_open: bool,
    },
    NewWorktree {
        branch: TextField,
        base: TextField,
        active_field: usize,
        popover_open: bool,
    },
    RenameBranch {
        old_name: String,
        new_name: TextField,
    },
    CreateTag {
        target_sha: String,
        target_short: String,
        name: TextField,
        message: TextField,
        active_field: usize,
    },
    RepoHealth {
        health: RepoHealth,
    },
    NewStash {
        message: TextField,
        keep_index: bool,
    },
    CherryPick {
        sha_input: TextField,
        candidates: Vec<(String, String, String, String, String)>,
    },
    CompareBasePicker {
        ref_input: TextField,
    },
    RewordCommit {
        sha: String,
        message: TextField,
    },
    Confirm {
        title: String,
        message: String,
        confirm_label: String,
        danger: bool,
        action: MenuAction,
    },
    Reflog {
        entries: Vec<ReflogEntry>,
        loading: bool,
    },
    FileHistory {
        path: String,
        mode: FileInspectorTab,
        commits: Vec<CommitInfo>,
        selected_idx: usize,
        diff: Option<DiffResult>,
        blame: Vec<BlameLine>,
        loading: bool,
    },
}

/// Renders floating right-click context menu with full scroll/mouse occlusion.
pub fn render_context_menu(
    menu: &ContextMenuState,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let x = f32::from(menu.position.x).max(8.0);
    let y = f32::from(menu.position.y).max(8.0);

    div()
        .id("ctx-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_context_menu(cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_context_menu(cx);
            }),
        )
        .child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .min_w(px(236.0))
                .py(px(4.0))
                .rounded(px(8.0))
                .bg(Theme::bg_card())
                .border_1()
                .border_color(Theme::border())
                .shadow_lg()
                .flex()
                .flex_col()
                .text_xs()
                .children(menu.items.iter().enumerate().map(|(i, item)| match item {
                    ContextMenuItem::Separator => div()
                        .my(px(4.0))
                        .h(px(1.0))
                        .bg(Theme::border())
                        .into_any_element(),
                    ContextMenuItem::Item {
                        label,
                        shortcut,
                        danger,
                        disabled,
                        action,
                    } => {
                        let act = action.clone();
                        let disabled = *disabled;
                        let danger = *danger;
                        div()
                            .id(("ctx-item", i))
                            .px(px(12.0))
                            .py(px(5.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .when(disabled, |s| s.text_color(Theme::text_subtle()))
                            .when(!disabled, |s| {
                                s.cursor_pointer()
                                    .hover(|h| h.bg(Theme::bg_hover()))
                                    .text_color(if danger {
                                        Theme::error()
                                    } else {
                                        Theme::text_primary()
                                    })
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !disabled {
                                        this.close_context_menu(cx);
                                        this.dispatch_menu_action(act.clone(), cx);
                                    }
                                }),
                            )
                            .child(SharedString::from(label.clone()))
                            .when_some(*shortcut, |d, sc| {
                                d.child(div().text_color(Theme::text_muted()).child(sc))
                            })
                            .into_any_element()
                    }
                })),
        )
}

/// Renders active modal dialog with strict `.occlude()` + scroll-wheel stop_propagation.
pub fn render_modal(
    modal: &ActiveModal,
    tab: Option<&RepoTabState>,
    recent_repos: &[PathBuf],
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let dialog = match modal {
        ActiveModal::CommandPalette { query } => {
            render_palette_dialog(query, tab, cx).into_any_element()
        }
        ActiveModal::OpenRepo { filter } => {
            render_open_repo_dialog(filter, tab, recent_repos, cx).into_any_element()
        }
        ActiveModal::InteractiveRebase {
            base_label,
            entries,
            selected_idx,
            editing_message,
            message_field,
            ..
        } => render_interactive_rebase_dialog(
            base_label,
            entries,
            *selected_idx,
            *editing_message,
            message_field,
            cx,
        )
        .into_any_element(),
        ActiveModal::BranchSearch { query } => {
            render_branch_search_dialog(query, tab, cx).into_any_element()
        }
        ActiveModal::NewBranch {
            name,
            base,
            pin,
            active_field,
            popover_open,
        } => render_new_branch_dialog(name, base, *pin, *active_field, *popover_open, tab, cx)
            .into_any_element(),
        ActiveModal::NewWorktree {
            branch,
            base,
            active_field,
            popover_open,
        } => render_new_worktree_dialog(branch, base, *active_field, *popover_open, tab, cx)
            .into_any_element(),
        ActiveModal::RenameBranch { old_name, new_name } => {
            render_rename_branch_dialog(old_name, new_name, cx).into_any_element()
        }
        ActiveModal::CreateTag {
            target_short,
            name,
            message,
            active_field,
            ..
        } => render_create_tag_dialog(target_short, name, message, *active_field, cx)
            .into_any_element(),
        ActiveModal::RepoHealth { health } => {
            render_repo_health_dialog(health, cx).into_any_element()
        }
        ActiveModal::NewStash {
            message,
            keep_index,
        } => render_new_stash_dialog(message, *keep_index, cx).into_any_element(),
        ActiveModal::CherryPick {
            sha_input,
            candidates,
        } => render_cherry_pick_dialog(sha_input, candidates, cx).into_any_element(),
        ActiveModal::CompareBasePicker { ref_input } => {
            render_compare_base_dialog(ref_input, tab, cx).into_any_element()
        }
        ActiveModal::RewordCommit { sha, message } => {
            render_reword_dialog(sha, message, cx).into_any_element()
        }
        ActiveModal::Confirm {
            title,
            message,
            confirm_label,
            danger,
            ..
        } => render_confirm_dialog(title, message, confirm_label, *danger, cx).into_any_element(),
        ActiveModal::Reflog { entries, loading } => {
            render_reflog_dialog(entries, *loading, cx).into_any_element()
        }
        ActiveModal::FileHistory {
            path,
            mode,
            commits,
            selected_idx,
            diff,
            blame,
            loading,
        } => render_file_history_dialog(
            path,
            *mode,
            commits,
            *selected_idx,
            diff.as_ref(),
            blame,
            *loading,
            cx,
        )
        .into_any_element(),
    };

    div()
        .id("modal-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(Theme::bg_backdrop())
        .flex()
        .justify_center()
        .items_start()
        .pt(px(56.0))
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_modal(cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_modal(cx);
            }),
        )
        .child(
            div()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_modal_popovers(cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_modal_popovers(cx);
                    }),
                )
                .on_scroll(|_, _, cx| {
                    cx.stop_propagation();
                })
                .child(dialog),
        )
}

fn render_open_repo_dialog(
    filter: &TextField,
    tab: Option<&RepoTabState>,
    recent_repos: &[PathBuf],
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let q = filter.as_str().trim().to_lowercase();
    let worktrees: Vec<_> = tab
        .map(|t| {
            t.worktrees
                .iter()
                .filter(|wt| {
                    q.is_empty()
                        || wt.name.to_lowercase().contains(&q)
                        || wt.path.to_string_lossy().to_lowercase().contains(&q)
                        || wt.branch_display().to_lowercase().contains(&q)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let recents: Vec<_> = recent_repos
        .iter()
        .filter(|p| q.is_empty() || p.to_string_lossy().to_lowercase().contains(&q))
        .cloned()
        .collect();

    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("打开仓库 / Worktree 到新 Tab", cx))
        .child(
            div()
                .p(px(12.0))
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_input_box(
                    "open-repo-filter",
                    filter,
                    "过滤最近仓库，或粘贴本地路径后回车…",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                )))
                .child(
                    div()
                        .id("open-repo-browse-btn")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .bg(Theme::accent())
                        .text_color(Theme::accent_fg())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .cursor_pointer()
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_modal(cx);
                            this.open_native_repo_picker(cx);
                        }))
                        .child("浏览文件夹…"),
                ),
        )
        .child(
            div()
                .id("open-repo-list-scroll")
                .max_h(px(360.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .when(!recents.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .text_color(Theme::text_muted())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child("最近打开的仓库"),
                                    )
                                    .children(recents.into_iter().enumerate().map(|(i, p)| {
                                        let name = p
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("repo")
                                            .to_string();
                                        let full_str = p.to_string_lossy().into_owned();
                                        div()
                                            .id(("recent-repo", i))
                                            .flex_shrink_0()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|h| h.bg(Theme::bg_hover()))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.close_modal(cx);
                                                this.open_or_focus_repo_tab(p.clone(), cx);
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .truncate()
                                                            .child(SharedString::from(name)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(Theme::text_subtle())
                                                            .truncate()
                                                            .child(SharedString::from(full_str)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(Theme::accent())
                                                    .child("打开"),
                                            )
                                    })),
                            )
                        })
                        .when(!worktrees.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .text_color(Theme::text_muted())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child("当前仓库关联的 Worktrees"),
                                    )
                                    .children(worktrees.into_iter().enumerate().map(|(i, wt)| {
                                        let p = wt.path.clone();
                                        div()
                                            .id(("open-wt", i))
                                            .flex_shrink_0()
                                            .px(px(8.0))
                                            .py(px(6.0))
                                            .rounded(px(5.0))
                                            .cursor_pointer()
                                            .hover(|h| h.bg(Theme::bg_hover()))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.close_modal(cx);
                                                this.open_or_focus_repo_tab(p.clone(), cx);
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div().truncate().child(SharedString::from(
                                                            format!(
                                                                "{} · {}",
                                                                wt.name,
                                                                wt.branch_display()
                                                            ),
                                                        )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(Theme::text_subtle())
                                                            .truncate()
                                                            .child(SharedString::from(
                                                                wt.path
                                                                    .to_string_lossy()
                                                                    .into_owned(),
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_color(Theme::accent())
                                                    .child("打开"),
                                            )
                                    })),
                            )
                        }),
                ),
        )
}

fn render_interactive_rebase_dialog(
    base_label: &str,
    entries: &[InteractiveRebaseEntry],
    selected_idx: usize,
    editing_message: bool,
    message_field: &TextField,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let pick_cnt = entries
        .iter()
        .filter(|e| e.action == InteractiveRebaseAction::Pick)
        .count();
    let fix_cnt = entries
        .iter()
        .filter(|e| {
            matches!(
                e.action,
                InteractiveRebaseAction::Fixup | InteractiveRebaseAction::Squash
            )
        })
        .count();
    let reword_cnt = entries
        .iter()
        .filter(|e| e.action == InteractiveRebaseAction::Reword)
        .count();
    let drop_cnt = entries
        .iter()
        .filter(|e| e.action == InteractiveRebaseAction::Drop)
        .count();

    div()
        .w(px(680.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(
            &format!("Interactive Rebase · onto {base_label} (旧 → 新，快捷键 p/f/s/r/d)"),
            cx,
        ))
        .child(
            div()
                .id("irebase-list")
                .max_h(px(380.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .children(entries.iter().enumerate().map(|(i, e)| {
                            let is_sel = i == selected_idx;
                            let total = entries.len();
                            let pill_colors = match e.action {
                                InteractiveRebaseAction::Pick => {
                                    (Theme::bg_sidebar(), Theme::text_primary())
                                }
                                InteractiveRebaseAction::Fixup | InteractiveRebaseAction::Squash => {
                                    (Theme::accent_soft(), Theme::accent())
                                }
                                InteractiveRebaseAction::Reword => {
                                    (Theme::warning_soft(), Theme::warning())
                                }
                                InteractiveRebaseAction::Drop => {
                                    (Theme::error_soft(), Theme::error())
                                }
                            };
                            let show_msg_edit = is_sel
                                && matches!(
                                    e.action,
                                    InteractiveRebaseAction::Reword
                                        | InteractiveRebaseAction::Squash
                                );

                            div()
                                .id(("ir-row", i))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(if is_sel {
                                    Theme::accent()
                                } else {
                                    Theme::border_subtle()
                                })
                                .bg(if is_sel {
                                    Theme::bg_selected()
                                } else {
                                    Theme::bg_base()
                                })
                                .p(px(8.0))
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.irebase_select(i, false, cx);
                                    }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .id(("ir-act", i))
                                                        .w(px(60.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(pill_colors.0)
                                                        .text_color(pill_colors.1)
                                                        .text_center()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .cursor_pointer()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.irebase_cycle_action(i, cx);
                                                            }),
                                                        )
                                                        .child(e.action.label()),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(Theme::mono_font())
                                                        .text_color(Theme::text_muted())
                                                        .flex_shrink_0()
                                                        .child(SharedString::from(
                                                            e.short_sha.clone(),
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_color(
                                                            if e.action
                                                                == InteractiveRebaseAction::Drop
                                                            {
                                                                Theme::text_subtle()
                                                            } else {
                                                                Theme::text_primary()
                                                            },
                                                        )
                                                        .child(SharedString::from(e.title.clone())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .flex_shrink_0()
                                                .child(render_ir_quick_btn(
                                                    ("ir-p", i),
                                                    "P",
                                                    e.action == InteractiveRebaseAction::Pick,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.irebase_set_action(
                                                            i,
                                                            InteractiveRebaseAction::Pick,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(render_ir_quick_btn(
                                                    ("ir-f", i),
                                                    "F",
                                                    e.action == InteractiveRebaseAction::Fixup,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.irebase_set_action(
                                                            i,
                                                            InteractiveRebaseAction::Fixup,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(render_ir_quick_btn(
                                                    ("ir-s", i),
                                                    "S",
                                                    e.action == InteractiveRebaseAction::Squash,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.irebase_set_action(
                                                            i,
                                                            InteractiveRebaseAction::Squash,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(render_ir_quick_btn(
                                                    ("ir-r", i),
                                                    "R",
                                                    e.action == InteractiveRebaseAction::Reword,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.irebase_set_action(
                                                            i,
                                                            InteractiveRebaseAction::Reword,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(render_ir_quick_btn(
                                                    ("ir-d", i),
                                                    "D",
                                                    e.action == InteractiveRebaseAction::Drop,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.irebase_set_action(
                                                            i,
                                                            InteractiveRebaseAction::Drop,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .id(("ir-up", i))
                                                        .px(px(5.0))
                                                        .py(px(2.0))
                                                        .rounded(px(3.0))
                                                        .bg(Theme::bg_sidebar())
                                                        .text_color(if i > 0 {
                                                            Theme::text_primary()
                                                        } else {
                                                            Theme::text_subtle()
                                                        })
                                                        .cursor_pointer()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.irebase_move(i, -1, cx);
                                                            }),
                                                        )
                                                        .child("↑"),
                                                )
                                                .child(
                                                    div()
                                                        .id(("ir-dn", i))
                                                        .px(px(5.0))
                                                        .py(px(2.0))
                                                        .rounded(px(3.0))
                                                        .bg(Theme::bg_sidebar())
                                                        .text_color(if i + 1 < total {
                                                            Theme::text_primary()
                                                        } else {
                                                            Theme::text_subtle()
                                                        })
                                                        .cursor_pointer()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.irebase_move(i, 1, cx);
                                                            }),
                                                        )
                                                        .child("↓"),
                                                ),
                                        ),
                                )
                                .when(show_msg_edit, |el| {
                                    el.child(render_text_input_box(
                                        "ir-msg-box",
                                        message_field,
                                        "点击输入新提交信息…",
                                        editing_message,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.irebase_select(i, true, cx);
                                            if ev.click_count >= 2 {
                                                this.select_all_active_modal_text(cx);
                                            }
                                        }),
                                    ))
                                })
                        })),
                ),
        )
        .child(
            div()
                .px(px(14.0))
                .py(px(10.0))
                .bg(Theme::bg_sidebar())
                .border_t_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_color(Theme::text_muted())
                        .child(format!(
                            "计划汇总: {pick_cnt} Pick · {fix_cnt} Squash/Fixup · {reword_cnt} Reword · {drop_cnt} Drop"
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("Start Rebase", cx)),
                ),
        )
}

fn render_ir_quick_btn(
    id: (&'static str, usize),
    label: &'static str,
    active: bool,
    on_down: impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(5.0))
        .py(px(2.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .when(active, |s| {
            s.bg(Theme::accent()).text_color(Theme::accent_fg())
        })
        .when(!active, |s| {
            s.bg(Theme::bg_sidebar())
                .text_color(Theme::text_muted())
                .hover(|h| h.text_color(Theme::text_primary()))
        })
        .on_mouse_down(MouseButton::Left, on_down)
        .child(label)
}

fn render_text_input_box(
    id: &'static str,
    field: &TextField,
    placeholder: &str,
    focused: bool,
    on_down: impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(5.0))
        .bg(Theme::bg_input())
        .border_1()
        .border_color(if focused {
            Theme::accent()
        } else {
            Theme::border()
        })
        .text_xs()
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, on_down)
        .child(render_text_field_content(field, placeholder, focused, false))
}

fn render_palette_dialog(
    query: &TextField,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let actions = MyGitApp::palette_entries_for(tab, query.as_str());
    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().text_color(Theme::text_muted()).child("›"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(render_text_field_content(
                            query,
                            "输入命令：fetch / rebase / reflog / patch / terminal / cherry-pick / stash…",
                            true,
                            false,
                        )),
                )
                .child(div().text_color(Theme::text_subtle()).child("ESC")),
        )
        .child(
            div()
                .id("palette-list")
                .max_h(px(340.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .py(px(4.0))
                        .flex()
                        .flex_col()
                        .when(actions.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(16.0))
                                    .text_center()
                                    .text_color(Theme::text_muted())
                                    .child("无匹配命令"),
                            )
                        })
                        .children(actions.into_iter().enumerate().map(
                            |(i, (group, label, act))| {
                                div()
                                    .id(("pal-row", i))
                                    .flex_shrink_0()
                                    .px(px(12.0))
                                    .py(px(7.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .when(i == 0, |s| s.bg(Theme::bg_selected_muted()))
                                    .hover(|h| h.bg(Theme::bg_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_modal(cx);
                                        this.dispatch_menu_action(act.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .w(px(68.0))
                                            .flex_shrink_0()
                                            .text_color(Theme::text_muted())
                                            .child(group),
                                    )
                                    .child(SharedString::from(label))
                            },
                        )),
                ),
        )
}

fn render_branch_search_dialog(
    query: &TextField,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let q = query.as_str().trim().to_lowercase();
    let mut rows: Vec<(BranchKind, String, bool)> = Vec::new();
    if let Some(t) = tab {
        for b in &t.branches.local {
            if q.is_empty() || b.name.to_lowercase().contains(&q) {
                let pinned = t.pinned_local.contains(&b.name);
                rows.push((BranchKind::Local, b.name.clone(), pinned));
            }
        }
        for b in &t.branches.remote {
            if q.is_empty() || b.name.to_lowercase().contains(&q) {
                let pinned = t.pinned_remote.contains(&b.name);
                rows.push((BranchKind::Remote, b.name.clone(), pinned));
            }
        }
    }
    let total_matches = rows.len();
    rows.truncate(60);

    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(render_text_field_content(
                            query,
                            "搜索本地或远程分支（点击切换/Fetch，右侧 Pin）…",
                            true,
                            false,
                        )),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(Theme::text_muted())
                        .child(format!("{total_matches} matches")),
                ),
        )
        .child(
            div()
                .id("branch-search-scroll")
                .max_h(px(340.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(rows.into_iter().enumerate().map(|(i, (kind, name, pinned))| {
                            let name_act = name.clone();
                            let name_pin = name.clone();
                            let name_reb = name.clone();
                            div()
                                .id(("bs-row", i))
                                .flex_shrink_0()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .hover(|h| h.bg(Theme::bg_hover()))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id(("bs-click", i))
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.close_modal(cx);
                                            if kind == BranchKind::Local {
                                                this.action_checkout_branch(name_act.clone(), cx);
                                            } else {
                                                this.action_fetch_remote_ref(name_act.clone(), cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(if kind == BranchKind::Local {
                                                    Theme::accent()
                                                } else {
                                                    Theme::success()
                                                }),
                                        )
                                        .child(div().truncate().child(SharedString::from(name)))
                                        .child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(3.0))
                                                .bg(Theme::bg_sidebar())
                                                .text_color(Theme::text_subtle())
                                                .flex_shrink_0()
                                                .child(if kind == BranchKind::Local {
                                                    "Local"
                                                } else {
                                                    "Remote"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id(("bs-reb", i))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(Theme::bg_sidebar())
                                                .border_1()
                                                .border_color(Theme::border())
                                                .text_color(Theme::text_muted())
                                                .hover(|s| s.text_color(Theme::text_primary()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.close_modal(cx);
                                                    this.action_rebase_onto(name_reb.clone(), cx);
                                                }))
                                                .child("Rebase"),
                                        )
                                        .child(
                                            div()
                                                .id(("bs-pin", i))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .border_1()
                                                .border_color(Theme::border())
                                                .cursor_pointer()
                                                .when(pinned, |s| {
                                                    s.bg(Theme::accent_soft())
                                                        .text_color(Theme::accent())
                                                })
                                                .when(!pinned, |s| {
                                                    s.bg(Theme::bg_sidebar())
                                                        .text_color(Theme::text_muted())
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_pin_branch(
                                                        kind,
                                                        name_pin.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(if pinned { "Pinned" } else { "Pin" }),
                                        ),
                                )
                        })),
                ),
        )
}

fn render_new_branch_dialog(
    name: &TextField,
    base: &TextField,
    pin: bool,
    active_field: usize,
    popover_open: bool,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    // Note: no `.overflow_hidden()` on outer card so the Start Point popover floats cleanly OVER!
    div()
        .w(px(460.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("新建分支 (Tab 切换输入框)", cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_color(Theme::text_muted()).child("新分支名"))
                .child(render_text_input_box(
                    "nb-name",
                    name,
                    "",
                    active_field == 0,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.set_modal_active_field(0, cx);
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .text_color(Theme::text_muted())
                        .child("基于引用 (Start Point)"),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(render_select_input_box(
                            "nb-base",
                            base,
                            active_field == 1,
                            popover_open,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_or_toggle_modal_start_point_popover(
                                    ev.click_count >= 2,
                                    cx,
                                );
                            }),
                        ))
                        .when(popover_open, |el| {
                            el.child(
                                gpui::deferred(render_floating_start_point_popover(
                                    "nb-ref",
                                    base.as_str(),
                                    tab,
                                    cx,
                                ))
                                .with_priority(10),
                            )
                        }),
                )
                .child(
                    div()
                        .id("nb-pin-toggle")
                        .pt(px(2.0))
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .cursor_pointer()
                        .text_color(if pin {
                            Theme::text_primary()
                        } else {
                            Theme::text_muted()
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_modal_bool(cx)))
                        .child(render_checkbox(pin))
                        .child("创建后 Pin 到 Branches 顶部"),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(6.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("创建并切换", cx)),
                ),
        )
}

fn render_new_worktree_dialog(
    branch: &TextField,
    base: &TextField,
    active_field: usize,
    popover_open: bool,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(460.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("新建 Worktree（将在同级目录创建并打开 Tab）", cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_color(Theme::text_muted()).child("新分支名"))
                .child(render_text_input_box(
                    "nwt-branch",
                    branch,
                    "",
                    active_field == 0,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.set_modal_active_field(0, cx);
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .text_color(Theme::text_muted())
                        .child("基于引用 (Start Point)"),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(render_select_input_box(
                            "nwt-base",
                            base,
                            active_field == 1,
                            popover_open,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_or_toggle_modal_start_point_popover(
                                    ev.click_count >= 2,
                                    cx,
                                );
                            }),
                        ))
                        .when(popover_open, |el| {
                            el.child(
                                gpui::deferred(render_floating_start_point_popover(
                                    "nwt-ref",
                                    base.as_str(),
                                    tab,
                                    cx,
                                ))
                                .with_priority(10),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(6.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("创建并打开", cx)),
                ),
        )
}

fn render_select_input_box(
    id: &'static str,
    field: &TextField,
    focused: bool,
    popover_open: bool,
    on_down: impl Fn(&MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(5.0))
        .bg(Theme::bg_input())
        .border_1()
        .border_color(if focused {
            Theme::accent()
        } else {
            Theme::border()
        })
        .text_xs()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .on_mouse_down(MouseButton::Left, on_down)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(render_text_field_content(
                    field,
                    "点击选择或搜索引用…",
                    focused,
                    false,
                )),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_color(Theme::text_muted())
                .child(if popover_open { "▴" } else { "▾" }),
        )
}

/// True floating Popover dropdown overlaying below the Start Point input without expanding the modal.
fn render_floating_start_point_popover(
    id_prefix: &'static str,
    base_input: &str,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let mut all_refs: Vec<(String, &'static str)> = Vec::new();
    let mut push_unique = |name: String, tag: &'static str| {
        if !all_refs.iter().any(|(r, _)| r == &name) {
            all_refs.push((name, tag));
        }
    };

    push_unique("HEAD".to_string(), "HEAD");
    if let Some(t) = tab {
        if let Some(b) = &t.baseline_ref {
            push_unique(b.clone(), "基线");
        }
        for p in &t.pinned_local {
            push_unique(p.clone(), "Pin");
        }
        for p in &t.pinned_remote {
            push_unique(p.clone(), "Pin");
        }
        for b in &t.branches.local {
            push_unique(b.name.clone(), "Local");
        }
        for b in &t.branches.remote {
            push_unique(b.name.clone(), "Remote");
        }
    }

    let trimmed = base_input.trim();
    let q = trimmed.to_lowercase();
    let exact_match = !q.is_empty() && all_refs.iter().any(|(r, _)| r.eq_ignore_ascii_case(trimmed));
    let filtered: Vec<(String, &'static str)> = all_refs
        .into_iter()
        .filter(|(r, _)| q.is_empty() || exact_match || r.to_lowercase().contains(&q))
        .take(30)
        .collect();

    div()
        .id((id_prefix, 999_999usize))
        .absolute()
        .left_0()
        .right_0()
        .top(px(34.0))
        .occlude()
        .max_h(px(190.0))
        .rounded(px(8.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_y_scroll()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .w_full()
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .when(filtered.is_empty(), |el| {
                    el.child(
                        div()
                            .px(px(8.0))
                            .py(px(8.0))
                            .text_color(Theme::text_subtle())
                            .child("无匹配引用（可直接回车使用自定义 SHA / Ref）"),
                    )
                })
                .children(filtered.into_iter().enumerate().map(|(i, (r, tag))| {
                    let is_cur = r.eq_ignore_ascii_case(trimmed);
                    let r_click = r.clone();
                    div()
                        .id((id_prefix, i))
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .when(is_cur, |s| {
                            s.bg(Theme::bg_selected())
                                .text_color(Theme::text_primary())
                                .font_weight(gpui::FontWeight::MEDIUM)
                        })
                        .when(!is_cur, |s| {
                            s.text_color(Theme::text_muted())
                                .hover(|h| h.bg(Theme::bg_hover()).text_color(Theme::text_primary()))
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_modal_base_ref(r_click.clone(), cx);
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .flex_shrink_0()
                                        .text_color(Theme::accent())
                                        .child(if is_cur { "✓" } else { "" }),
                                )
                                .child(div().truncate().child(SharedString::from(r))),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .bg(Theme::bg_sidebar())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .text_color(Theme::text_subtle())
                                .child(tag),
                        )
                })),
        )
}

fn render_rename_branch_dialog(
    old_name: &str,
    new_name: &TextField,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(440.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(&format!("重命名分支 · {old_name}"), cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_color(Theme::text_muted()).child("新分支名"))
                .child(render_text_input_box(
                    "rename-br-input",
                    new_name,
                    "",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(4.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("重命名", cx)),
                ),
        )
}

fn render_create_tag_dialog(
    target_short: &str,
    name: &TextField,
    message: &TextField,
    active_field: usize,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(440.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(
            &format!("在 {target_short} 创建 Tag (Tab 切换输入框)"),
            cx,
        ))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_color(Theme::text_muted()).child("Tag 名称"))
                .child(render_text_input_box(
                    "tag-name-input",
                    name,
                    "",
                    active_field == 0,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.set_modal_active_field(0, cx);
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .text_color(Theme::text_muted())
                        .child("附注说明（留空则创建轻量 Tag）"),
                )
                .child(render_text_input_box(
                    "tag-msg-input",
                    message,
                    "可选说明…",
                    active_field == 1,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.set_modal_active_field(1, cx);
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(4.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("创建 Tag", cx)),
                ),
        )
}

fn render_repo_health_dialog(health: &RepoHealth, cx: &mut Context<MyGitApp>) -> impl IntoElement {
    let all_ok = health.fsmonitor_enabled
        && health.untracked_cache_enabled
        && health.commit_graph_exists;

    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("超大仓库性能体检与加速配置", cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(render_health_row(
                    "rh-fsm",
                    "Builtin FSMonitor (core.fsmonitor)",
                    "免全盘 stat 扫描，大仓库 git status 提速 5–20×",
                    health.fsmonitor_enabled,
                    cx.listener(|this, _, _, cx| this.action_optimize_fsmonitor(cx)),
                ))
                .child(render_health_row(
                    "rh-utc",
                    "Untracked Cache (core.untrackedCache)",
                    "缓存目录修改时间戳，显著减少未跟踪文件遍历耗时",
                    health.untracked_cache_enabled,
                    cx.listener(|this, _, _, cx| this.action_optimize_untracked_cache(cx)),
                ))
                .child(render_health_row(
                    "rh-cg",
                    "Commit-Graph 索引 (with changed-paths)",
                    "加速 git log / merge-base / 文件历史与分支差异计算",
                    health.commit_graph_exists,
                    cx.listener(|this, _, _, cx| this.action_optimize_commit_graph(cx)),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(px(6.0))
                        .child(
                            div()
                                .text_color(if all_ok {
                                    Theme::success()
                                } else {
                                    Theme::text_muted()
                                })
                                .child(if all_ok {
                                    "当前仓库已全部启用推荐加速项"
                                } else {
                                    "建议为 Chromium / WebRTC 级仓库开启以上加速项"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(cancel_btn(cx))
                                .when(!all_ok, |el| {
                                    el.child(
                                        div()
                                            .id("rh-optimize-all")
                                            .px(px(12.0))
                                            .py(px(5.0))
                                            .rounded(px(5.0))
                                            .bg(Theme::accent())
                                            .text_color(Theme::accent_fg())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_modal(cx);
                                                this.action_optimize_all_repo_health(cx);
                                            }))
                                            .child("一键全部优化"),
                                    )
                                }),
                        ),
                ),
        )
}

fn render_health_row(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    enabled: bool,
    on_enable: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(6.0))
        .bg(Theme::bg_base())
        .border_1()
        .border_color(Theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(Theme::text_primary())
                        .child(title),
                )
                .child(div().text_color(Theme::text_muted()).child(desc)),
        )
        .child(if enabled {
            div()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(Theme::success_soft())
                .text_color(Theme::success())
                .flex_shrink_0()
                .child("已启用")
                .into_any_element()
        } else {
            div()
                .id(id)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(Theme::bg_card())
                .border_1()
                .border_color(Theme::border())
                .text_color(Theme::text_primary())
                .hover(|s| s.bg(Theme::bg_hover()))
                .cursor_pointer()
                .flex_shrink_0()
                .on_click(on_enable)
                .child("启用")
                .into_any_element()
        })
}

fn render_new_stash_dialog(
    message: &TextField,
    keep_index: bool,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(440.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("Stash Changes", cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(div().text_color(Theme::text_muted()).child("说明（可选）"))
                .child(render_text_input_box(
                    "nst-msg",
                    message,
                    "WIP note…",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .id("nst-keep")
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .cursor_pointer()
                        .text_color(if keep_index {
                            Theme::text_primary()
                        } else {
                            Theme::text_muted()
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_modal_bool(cx)))
                        .child(render_checkbox(keep_index))
                        .child("保留已 Staged 改动 (--keep-index)"),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .pt(px(6.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("Stash", cx)),
                ),
        )
}

fn render_cherry_pick_dialog(
    sha_input: &TextField,
    candidates: &[(String, String, String, String, String)],
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("Cherry-pick Commit", cx))
        .child(
            div()
                .p(px(12.0))
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_input_box(
                    "cp-sha",
                    sha_input,
                    "输入 Commit SHA 后回车…",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                )))
                .child(primary_submit_btn("Pick", cx)),
        )
        .child(
            div()
                .id("cp-candidates")
                .max_h(px(280.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .when(candidates.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(px(12.0))
                                    .text_center()
                                    .text_color(Theme::text_subtle())
                                    .child("其他分支暂无可挑选提交，可直接粘贴 Commit SHA"),
                            )
                        })
                        .children(candidates.iter().enumerate().map(
                            |(i, (sha, refs, title, author, age))| {
                                let s = sha.clone();
                                div()
                                    .id(("cp-cand", i))
                                    .flex_shrink_0()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|h| h.bg(Theme::bg_hover()))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.close_modal(cx);
                                        this.action_cherry_pick(s.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(SharedString::from(title.clone())),
                                            )
                                            .child(
                                                div()
                                                    .text_color(Theme::text_muted())
                                                    .truncate()
                                                    .child(SharedString::from(format!(
                                                        "{sha} · {refs} · {author} · {age}"
                                                    ))),
                                            ),
                                    )
                                    .child(div().text_color(Theme::accent()).child("Pick"))
                            },
                        )),
                ),
        )
}

fn render_compare_base_dialog(
    ref_input: &TextField,
    tab: Option<&RepoTabState>,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let default_ref = tab
        .and_then(|t| t.baseline_ref.clone())
        .unwrap_or_else(|| "HEAD~1".to_string());
    let local_commits = tab.map(|t| t.local_commits.clone()).unwrap_or_default();
    let base_commits = tab
        .map(|t| t.baseline_commits.iter().take(15).cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    div()
        .w(px(540.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header("选择 Branch Diff 对比基准（默认基线）", cx))
        .child(
            div()
                .p(px(12.0))
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_input_box(
                    "cmp-ref-input",
                    ref_input,
                    "输入任意 Commit SHA / 分支名 / HEAD~2 后回车…",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                )))
                .child(primary_submit_btn("对比", cx)),
        )
        .child(
            div()
                .id("cmp-list-scroll")
                .max_h(px(320.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("cmp-default")
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(Theme::bg_sidebar())
                                .hover(|h| h.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_modal(cx);
                                    this.set_branch_diff_base(CompareBase::DefaultBaseline, cx);
                                }))
                                .child(SharedString::from(format!("默认基线: {default_ref}")))
                                .child(div().text_color(Theme::success()).child("默认")),
                        )
                        .when(!local_commits.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .text_color(Theme::text_muted())
                                            .child("当前分支提交"),
                                    )
                                    .children(local_commits.into_iter().enumerate().map(
                                        |(i, c)| {
                                            let sha = c.sha.clone();
                                            let short = c.short_sha.clone();
                                            let title = c.title.clone();
                                            div()
                                                .id(("cmp-loc", i))
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(4.0))
                                                .cursor_pointer()
                                                .hover(|h| h.bg(Theme::bg_hover()))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.close_modal(cx);
                                                    this.set_branch_diff_base(
                                                        CompareBase::Custom {
                                                            ref_spec: sha.clone(),
                                                            label: short.clone(),
                                                            title: Some(title.clone()),
                                                        },
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .font_family(Theme::mono_font())
                                                                .text_color(Theme::accent())
                                                                .child(SharedString::from(
                                                                    c.short_sha,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .child(SharedString::from(c.title)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_color(Theme::text_subtle())
                                                        .child(SharedString::from(c.relative_date)),
                                                )
                                        },
                                    )),
                            )
                        })
                        .when(!base_commits.is_empty(), |el| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .text_color(Theme::text_muted())
                                            .child("基线历史提交"),
                                    )
                                    .children(base_commits.into_iter().enumerate().map(
                                        |(i, c)| {
                                            let sha = c.sha.clone();
                                            let short = c.short_sha.clone();
                                            let title = c.title.clone();
                                            div()
                                                .id(("cmp-base", i))
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(4.0))
                                                .cursor_pointer()
                                                .hover(|h| h.bg(Theme::bg_hover()))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.close_modal(cx);
                                                    this.set_branch_diff_base(
                                                        CompareBase::Custom {
                                                            ref_spec: sha.clone(),
                                                            label: short.clone(),
                                                            title: Some(title.clone()),
                                                        },
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .font_family(Theme::mono_font())
                                                                .text_color(Theme::text_muted())
                                                                .child(SharedString::from(
                                                                    c.short_sha,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_color(Theme::text_muted())
                                                                .child(SharedString::from(c.title)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_color(Theme::text_subtle())
                                                        .child(SharedString::from(c.relative_date)),
                                                )
                                        },
                                    )),
                            )
                        }),
                ),
        )
}

fn render_reword_dialog(
    sha: &str,
    message: &TextField,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let short = &sha[..sha.len().min(7)];
    div()
        .w(px(460.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(&format!("Reword {short}"), cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(render_text_input_box(
                    "reword-msg",
                    message,
                    "输入新的提交信息后回车…",
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count >= 2 {
                            this.select_all_active_modal_text(cx);
                        }
                    }),
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(cancel_btn(cx))
                        .child(primary_submit_btn("保存", cx)),
                ),
        )
}

fn render_confirm_dialog(
    title: &str,
    message: &str,
    confirm_label: &str,
    danger: bool,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(440.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(if danger { Theme::error() } else { Theme::border() })
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(title, cx))
        .child(
            div()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .text_color(Theme::text_primary())
                        .child(SharedString::from(message.to_string())),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(cancel_btn(cx))
                        .child(
                            div()
                                .id("confirm-submit-btn")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(if danger { Theme::error() } else { Theme::accent() })
                                .text_color(Theme::accent_fg())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_active_modal(cx);
                                }))
                                .child(SharedString::from(confirm_label.to_string())),
                        ),
                ),
        )
}

fn render_reflog_dialog(
    entries: &[ReflogEntry],
    loading: bool,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .w(px(680.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(modal_header(
            "Reflog / Undo 最近操作（可一键回滚误操作的 Rebase / Reset / Drop）",
            cx,
        ))
        .child(
            div()
                .id("reflog-scroll")
                .max_h(px(420.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .when(loading, |el| {
                            el.child(
                                div()
                                    .p(px(24.0))
                                    .text_center()
                                    .text_color(Theme::text_muted())
                                    .child("正在读取 Reflog…"),
                            )
                        })
                        .when(!loading && entries.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(px(24.0))
                                    .text_center()
                                    .text_color(Theme::text_muted())
                                    .child("暂无 Reflog 记录"),
                            )
                        })
                        .children(entries.iter().enumerate().map(|(i, e)| {
                            let sha_mix = e.sha.clone();
                            let sha_hard = e.sha.clone();
                            let sha_br = e.sha.clone();
                            let sel_label = e.selector.clone();
                            div()
                                .id(("rf-row", i))
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(Theme::bg_base())
                                .border_1()
                                .border_color(Theme::border_subtle())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .w(px(68.0))
                                                .flex_shrink_0()
                                                .font_family(Theme::mono_font())
                                                .text_color(Theme::accent())
                                                .child(SharedString::from(e.selector.clone())),
                                        )
                                        .child(
                                            div()
                                                .w(px(62.0))
                                                .flex_shrink_0()
                                                .font_family(Theme::mono_font())
                                                .text_color(Theme::text_muted())
                                                .child(SharedString::from(e.short_sha.clone())),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .flex_1()
                                                .text_color(Theme::text_primary())
                                                .child(SharedString::from(e.action_msg.clone())),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(Theme::text_subtle())
                                                .child(SharedString::from(e.relative_date.clone())),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .id(("rf-mix", i))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(Theme::bg_sidebar())
                                                .border_1()
                                                .border_color(Theme::border())
                                                .text_color(Theme::text_muted())
                                                .hover(|s| s.text_color(Theme::text_primary()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.close_modal(cx);
                                                    this.action_reset_to_commit(
                                                        sha_mix.clone(),
                                                        ResetMode::Mixed,
                                                        cx,
                                                    );
                                                }))
                                                .child("Mixed"),
                                        )
                                        .child(
                                            div()
                                                .id(("rf-hard", i))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(Theme::bg_sidebar())
                                                .border_1()
                                                .border_color(Theme::border())
                                                .text_color(Theme::error())
                                                .hover(|s| s.bg(Theme::error_soft()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.prompt_hard_reset(
                                                        sha_hard.clone(),
                                                        sel_label.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("Hard"),
                                        )
                                        .child(
                                            div()
                                                .id(("rf-br", i))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(Theme::bg_sidebar())
                                                .border_1()
                                                .border_color(Theme::border())
                                                .text_color(Theme::accent())
                                                .hover(|s| s.bg(Theme::accent_soft()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_new_branch_modal(
                                                        Some(sha_br.clone()),
                                                        cx,
                                                    );
                                                }))
                                                .child("新建分支"),
                                        ),
                                )
                        })),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_file_history_dialog(
    path: &str,
    mode: FileInspectorTab,
    commits: &[CommitInfo],
    selected_idx: usize,
    diff: Option<&DiffResult>,
    blame: &[BlameLine],
    loading: bool,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let header_bar = div()
        .px(px(14.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(Theme::border())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(
                    div()
                        .font_family(Theme::mono_font())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .truncate()
                        .child(SharedString::from(path.to_string())),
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
                                .id("fh-tab-hist")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .when(mode == FileInspectorTab::History, |s| {
                                    s.bg(Theme::bg_card())
                                        .text_color(Theme::text_primary())
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                })
                                .when(mode != FileInspectorTab::History, |s| {
                                    s.text_color(Theme::text_muted())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_file_inspector_tab(FileInspectorTab::History, cx);
                                }))
                                .child(format!("提交历史 ({})", commits.len())),
                        )
                        .child(
                            div()
                                .id("fh-tab-blame")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .when(mode == FileInspectorTab::Blame, |s| {
                                    s.bg(Theme::bg_card())
                                        .text_color(Theme::text_primary())
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                })
                                .when(mode != FileInspectorTab::Blame, |s| {
                                    s.text_color(Theme::text_muted())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_file_inspector_tab(FileInspectorTab::Blame, cx);
                                }))
                                .child("Blame"),
                        ),
                ),
        )
        .child(
            div()
                .id("fh-close-x")
                .px(px(4.0))
                .cursor_pointer()
                .text_color(Theme::text_muted())
                .hover(|s| s.text_color(Theme::text_primary()))
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)))
                .child("✕"),
        );

    let body = if loading {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(Theme::text_muted())
            .child("正在加载…")
            .into_any_element()
    } else if mode == FileInspectorTab::History {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .id("fh-commits-scroll")
                    .w(px(320.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(Theme::bg_sidebar())
                    .border_r_1()
                    .border_color(Theme::border())
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .when(commits.is_empty(), |el| {
                                el.child(
                                    div()
                                        .p(px(16.0))
                                        .text_center()
                                        .text_color(Theme::text_subtle())
                                        .child("暂无该文件的提交记录"),
                                )
                            })
                            .children(commits.iter().enumerate().map(|(i, c)| {
                                let is_sel = i == selected_idx;
                                div()
                                    .id(("fh-c", i))
                                    .flex_shrink_0()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .border_b_1()
                                    .border_color(Theme::border_subtle())
                                    .cursor_pointer()
                                    .when(is_sel, |s| s.bg(Theme::bg_selected()))
                                    .when(!is_sel, |s| s.hover(|h| h.bg(Theme::bg_hover())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_file_history_commit(i, cx);
                                    }))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(Theme::text_primary())
                                            .child(SharedString::from(c.title.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .text_color(Theme::text_muted())
                                            .child(
                                                div()
                                                    .truncate()
                                                    .child(SharedString::from(c.author.clone())),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_family(Theme::mono_font())
                                                    .child(SharedString::from(format!(
                                                        "{} · {}",
                                                        c.short_sha, c.relative_date
                                                    ))),
                                            ),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .id("fh-diff-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(Theme::bg_content())
                    .overflow_y_scroll()
                    .child(render_compact_modal_diff(path, diff)),
            )
            .into_any_element()
    } else if blame.is_empty() {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(Theme::text_muted())
            .child("无法生成 Blame（文件可能尚未提交）")
            .into_any_element()
    } else {
        // Virtualized Blame list (`uniform_list` for smooth 120fps scrolling on 1500+ lines)
        let blame_arc = Arc::new(blame.to_vec());
        let path_owned = path.to_string();
        uniform_list(
            "fh-blame-vlist",
            blame_arc.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, _cx| {
                let mut rows = Vec::with_capacity(range.len());
                for i in range {
                    let b = &blame_arc[i];
                    let same_prev = i > 0 && blame_arc[i - 1].sha == b.sha;
                    rows.push(
                        div()
                            .h(px(20.0))
                            .w_full()
                            .flex()
                            .items_stretch()
                            .font_family(Theme::mono_font())
                            .text_xs()
                            .line_height(px(20.0))
                            .when(!same_prev && i > 0, |s| {
                                s.border_t_1().border_color(Theme::border_subtle())
                            })
                            .child(
                                div()
                                    .w(px(66.0))
                                    .px(px(6.0))
                                    .flex_shrink_0()
                                    .bg(Theme::bg_gutter())
                                    .text_color(Theme::accent())
                                    .whitespace_nowrap()
                                    .child(if same_prev {
                                        String::new()
                                    } else {
                                        b.short_sha.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(110.0))
                                    .px(px(6.0))
                                    .flex_shrink_0()
                                    .bg(Theme::bg_gutter())
                                    .text_color(Theme::text_muted())
                                    .truncate()
                                    .child(if same_prev {
                                        String::new()
                                    } else {
                                        b.author.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(82.0))
                                    .px(px(4.0))
                                    .flex_shrink_0()
                                    .bg(Theme::bg_gutter())
                                    .text_color(Theme::text_subtle())
                                    .whitespace_nowrap()
                                    .child(if same_prev {
                                        String::new()
                                    } else {
                                        b.date.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(48.0))
                                    .px(px(6.0))
                                    .flex_shrink_0()
                                    .bg(Theme::bg_gutter())
                                    .border_r_1()
                                    .border_color(Theme::border_subtle())
                                    .text_right()
                                    .text_color(Theme::text_subtle())
                                    .whitespace_nowrap()
                                    .child(b.line_no.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(8.0))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(highlight_line(&path_owned, &b.text)),
                            )
                            .into_any_element(),
                    );
                }
                rows
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .bg(Theme::bg_content())
        .into_any_element()
    };

    div()
        .w(px(960.0))
        .h(px(620.0))
        .rounded(px(10.0))
        .bg(Theme::bg_card())
        .border_1()
        .border_color(Theme::border())
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_xs()
        .child(header_bar)
        .child(body)
}

fn render_compact_modal_diff(file_path: &str, diff: Option<&DiffResult>) -> impl IntoElement {
    let Some(DiffResult::Ready { hunks, .. }) = diff else {
        return div()
            .p(px(24.0))
            .text_center()
            .text_color(Theme::text_muted())
            .child("选择左侧提交查看该次改动")
            .into_any_element();
    };
    div()
        .w_full()
        .font_family(Theme::mono_font())
        .flex()
        .flex_col()
        .children(hunks.iter().map(|h| {
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(3.0))
                        .bg(Theme::bg_hunk_bar())
                        .border_t_1()
                        .border_b_1()
                        .border_color(Theme::border_subtle())
                        .text_color(Theme::text_muted())
                        .child(SharedString::from(h.header.clone())),
                )
                .children(h.lines.iter().map(|l| {
                    let bg = match l.kind {
                        DiffLineKind::Add => Some(Theme::diff_add_bg()),
                        DiffLineKind::Del => Some(Theme::diff_del_bg()),
                        DiffLineKind::Context => None,
                    };
                    let (pf, pc) = match l.kind {
                        DiffLineKind::Add => ("+", Theme::success()),
                        DiffLineKind::Del => ("-", Theme::error()),
                        DiffLineKind::Context => (" ", Theme::text_subtle()),
                    };
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_stretch()
                        .min_h(px(20.0))
                        .line_height(px(20.0))
                        .when_some(bg, |d, c| d.bg(c))
                        .child(
                            div()
                                .w(px(50.0))
                                .px(px(6.0))
                                .flex_shrink_0()
                                .text_right()
                                .bg(Theme::bg_gutter())
                                .text_color(Theme::text_subtle())
                                .border_r_1()
                                .border_color(Theme::border_subtle())
                                .whitespace_nowrap()
                                .child(l.new_line.or(l.old_line).map(|n| n.to_string()).unwrap_or_default()),
                        )
                        .child(
                            div()
                                .w(px(16.0))
                                .flex_shrink_0()
                                .text_center()
                                .text_color(pc)
                                .child(pf),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr(px(10.0))
                                .child(highlight_line(file_path, &l.text)),
                        )
                }))
        }))
        .into_any_element()
}

fn modal_header(title: &str, cx: &mut Context<MyGitApp>) -> impl IntoElement {
    div()
        .px(px(14.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(Theme::border())
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(SharedString::from(title.to_string())),
        )
        .child(
            div()
                .id("modal-close-x")
                .px(px(4.0))
                .cursor_pointer()
                .text_color(Theme::text_muted())
                .hover(|s| s.text_color(Theme::text_primary()))
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)))
                .child("✕"),
        )
}

fn cancel_btn(cx: &mut Context<MyGitApp>) -> impl IntoElement {
    div()
        .id("modal-cancel-btn")
        .px(px(12.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .bg(Theme::bg_sidebar())
        .border_1()
        .border_color(Theme::border())
        .text_color(Theme::text_muted())
        .hover(|s| s.bg(Theme::bg_hover()).text_color(Theme::text_primary()))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)))
        .child("取消")
}

fn primary_submit_btn(label: &'static str, cx: &mut Context<MyGitApp>) -> impl IntoElement {
    div()
        .id("modal-submit-btn")
        .px(px(12.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .bg(Theme::accent())
        .text_color(Theme::accent_fg())
        .font_weight(gpui::FontWeight::MEDIUM)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.submit_active_modal(cx)))
        .child(label)
}
