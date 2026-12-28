use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::*, px,
};

use crate::git::types::BranchKind;
use crate::state::workspace::{ActiveView, RepoTabState};
use crate::ui::app_view::MyGitApp;
use crate::ui::text_input::render_search_icon;
use crate::ui::theme::Theme;

const MAX_REMOTE_PREVIEW: usize = 8;

/// Renders the resizable left sidebar with Fork-aligned click / double-click / right-click semantics:
/// - Single-click any branch (Pin / Local / Remote): views that branch's commits in `Commits`
/// - Double-click Local branch: Checkout
/// - Double-click Remote branch: Fetch
/// - Right-click any branch: Fetch / Rebase / Interactive Rebase / Push / Branch Diff / Pin / New / Delete
pub fn render_sidebar(
    tab: &RepoTabState,
    sidebar_width: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let changes_count = tab.status.total_changes();
    let conflict_count = tab.status.conflicts.len();
    let branch_diff_count = tab.branch_diff_files.len();
    let local_commit_count = tab.local_commits.len();
    let head_branch = tab.status.head_branch.as_deref();
    let base_ref = tab.baseline_ref.as_deref();
    let viewing_branch = tab.viewing_branch.as_deref();

    let pinned_local: Vec<String> = tab
        .pinned_local
        .iter()
        .filter(|name| tab.branches.local.iter().any(|b| &b.name == *name))
        .cloned()
        .collect();
    let pinned_remote: Vec<String> = tab
        .pinned_remote
        .iter()
        .filter(|name| tab.branches.remote.iter().any(|b| &b.name == *name))
        .cloned()
        .collect();
    let pinned_total = pinned_local.len() + pinned_remote.len();

    let remote_total = tab.branches.remote.len();
    let hidden_remotes = remote_total.saturating_sub(MAX_REMOTE_PREVIEW);

    div()
        .id("sidebar-scroll")
        .w(px(sidebar_width))
        .flex_shrink_0()
        .h_full()
        .bg(Theme::bg_sidebar())
        .overflow_y_scroll()
        .child(
            div()
                .w_full()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .text_xs()
                // 1. Primary Views
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(render_nav_item(
                            "nav-changes",
                            "Local Changes",
                            tab.view == ActiveView::LocalChanges,
                            if conflict_count > 0 {
                                Some((format!("{conflict_count}"), true))
                            } else if changes_count > 0 {
                                Some((format!("{changes_count}"), false))
                            } else {
                                None
                            },
                            cx.listener(|this, _, _, cx| {
                                this.set_active_view(ActiveView::LocalChanges, cx)
                            }),
                        ))
                        .child(render_nav_item(
                            "nav-branch-diff",
                            "Branch Diff",
                            tab.view == ActiveView::BranchDiff,
                            if branch_diff_count > 0 {
                                Some((format!("{branch_diff_count}"), false))
                            } else {
                                None
                            },
                            cx.listener(|this, _, _, cx| {
                                this.set_active_view(ActiveView::BranchDiff, cx)
                            }),
                        ))
                        .child(render_nav_item(
                            "nav-commits",
                            "Commits",
                            tab.view == ActiveView::Commits && viewing_branch.is_none(),
                            if local_commit_count > 0 {
                                Some((format!("+{local_commit_count}"), false))
                            } else {
                                None
                            },
                            cx.listener(|this, _, _, cx| {
                                this.view_head_commits(cx);
                            }),
                        )),
                )
                // 2. BRANCHES
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("branches-hdr")
                                .group("branches-hdr")
                                .px(px(6.0))
                                .py(px(3.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_muted())
                                        .child("BRANCHES"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .opacity(0.0)
                                        .group_hover("branches-hdr", |s| s.opacity(1.0))
                                        .child(
                                            div()
                                                .id("branches-search-btn")
                                                .w(px(20.0))
                                                .h(px(20.0))
                                                .rounded(px(4.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(Theme::bg_hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_branch_search_modal(cx);
                                                }))
                                                .child(render_search_icon()),
                                        )
                                        .child(
                                            div()
                                                .id("branches-new-btn")
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .cursor_pointer()
                                                .text_color(Theme::text_muted())
                                                .hover(|s| {
                                                    s.bg(Theme::bg_hover())
                                                        .text_color(Theme::text_primary())
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_new_branch_modal(None, cx);
                                                }))
                                                .child("+"),
                                        ),
                                ),
                        )
                        // Pin group (expanded by default)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .text_color(Theme::text_subtle())
                                        .child(format!("Pin ({pinned_total})")),
                                )
                                .when(pinned_total == 0, |el| {
                                    el.child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .text_color(Theme::text_subtle())
                                            .child("右键分支可 Pin 到此处"),
                                    )
                                })
                                .children(pinned_local.into_iter().enumerate().map(|(i, name)| {
                                    let is_head = head_branch == Some(name.as_str());
                                    let is_viewing = viewing_branch == Some(name.as_str())
                                        || (viewing_branch.is_none()
                                            && is_head
                                            && tab.view == ActiveView::Commits);
                                    render_branch_row(
                                        ("pin-loc", i),
                                        BranchKind::Local,
                                        name,
                                        is_head,
                                        is_viewing,
                                        false,
                                        0,
                                        true,
                                        cx,
                                    )
                                }))
                                .children(pinned_remote.into_iter().enumerate().map(|(i, name)| {
                                    let is_base = base_ref == Some(name.as_str());
                                    let is_viewing = viewing_branch == Some(name.as_str());
                                    render_branch_row(
                                        ("pin-rem", i),
                                        BranchKind::Remote,
                                        name,
                                        false,
                                        is_viewing,
                                        is_base,
                                        if is_base { tab.baseline_behind } else { 0 },
                                        true,
                                        cx,
                                    )
                                })),
                        )
                        // Local group (collapsed by default)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .id("toggle-local-branches")
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::bg_hover()))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_color(Theme::text_muted())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_local_branches_expanded(cx);
                                        }))
                                        .child(format!(
                                            "{} Local",
                                            if tab.local_branches_expanded {
                                                "▾"
                                            } else {
                                                "▸"
                                            }
                                        ))
                                        .child(
                                            div()
                                                .text_color(Theme::text_subtle())
                                                .child(format!("{}", tab.branches.local.len())),
                                        ),
                                )
                                .when(tab.local_branches_expanded, |el| {
                                    el.child(
                                        div()
                                            .pl(px(8.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .children(tab.branches.local.iter().enumerate().map(
                                                |(i, b)| {
                                                    let is_viewing =
                                                        viewing_branch == Some(b.name.as_str());
                                                    render_branch_row(
                                                        ("loc-br", i),
                                                        BranchKind::Local,
                                                        b.name.clone(),
                                                        b.is_head,
                                                        is_viewing,
                                                        false,
                                                        0,
                                                        false,
                                                        cx,
                                                    )
                                                },
                                            )),
                                    )
                                }),
                        )
                        // Remote group (collapsed by default + preview cap)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .id("toggle-remote-branches")
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::bg_hover()))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_color(Theme::text_muted())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_remote_branches_expanded(cx);
                                        }))
                                        .child(format!(
                                            "{} Remote",
                                            if tab.remote_branches_expanded {
                                                "▾"
                                            } else {
                                                "▸"
                                            }
                                        ))
                                        .child(
                                            div()
                                                .text_color(Theme::text_subtle())
                                                .child(format!("{remote_total}")),
                                        ),
                                )
                                .when(tab.remote_branches_expanded, |el| {
                                    el.child(
                                        div()
                                            .pl(px(8.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.0))
                                            .children(
                                                tab.branches
                                                    .remote
                                                    .iter()
                                                    .take(MAX_REMOTE_PREVIEW)
                                                    .enumerate()
                                                    .map(|(i, b)| {
                                                        let is_base =
                                                            base_ref == Some(b.name.as_str());
                                                        let is_viewing =
                                                            viewing_branch == Some(b.name.as_str());
                                                        render_branch_row(
                                                            ("rem-br", i),
                                                            BranchKind::Remote,
                                                            b.name.clone(),
                                                            false,
                                                            is_viewing,
                                                            is_base,
                                                            if is_base {
                                                                tab.baseline_behind
                                                            } else {
                                                                0
                                                            },
                                                            false,
                                                            cx,
                                                        )
                                                    }),
                                            )
                                            .when(hidden_remotes > 0, |el| {
                                                el.child(
                                                    div()
                                                        .id("search-more-remotes-btn")
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(4.0))
                                                        .cursor_pointer()
                                                        .text_color(Theme::accent())
                                                        .hover(|s| s.bg(Theme::bg_hover()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.open_branch_search_modal(cx);
                                                        }))
                                                        .child(format!(
                                                            "搜索其余 {hidden_remotes} 个远程分支…"
                                                        )),
                                                )
                                            }),
                                    )
                                }),
                        ),
                )
                // 3. WORKTREES (collapsible)
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("worktrees-hdr")
                                .group("worktrees-hdr")
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_worktrees_expanded(cx);
                                }))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_muted())
                                        .child(format!(
                                            "{} WORKTREES ({})",
                                            if tab.worktrees_expanded { "▾" } else { "▸" },
                                            tab.worktrees.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("worktree-new-btn")
                                        .opacity(0.0)
                                        .group_hover("worktrees-hdr", |s| s.opacity(1.0))
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_color(Theme::text_muted())
                                        .hover(|s| {
                                            s.bg(Theme::bg_hover())
                                                .text_color(Theme::text_primary())
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.open_new_worktree_modal(None, cx);
                                            }),
                                        )
                                        .child("+"),
                                ),
                        )
                        .when(tab.worktrees_expanded, |el| {
                            el.children(tab.worktrees.iter().enumerate().map(|(i, wt)| {
                                let is_current = same_path(&wt.path, &tab.repo_path);
                                let wt_path = wt.path.clone();
                                let wt_for_ctx = wt.clone();
                                let br_short = wt
                                    .branch_display()
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or("")
                                    .to_string();

                                div()
                                    .id(("wt-row", i))
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .hover(|h| h.bg(Theme::bg_hover()))
                                    .when(is_current, |s| {
                                        s.text_color(Theme::text_primary())
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .when(!is_current, |s| s.text_color(Theme::text_muted()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            if ev.click_count >= 2 || !is_current {
                                                this.open_or_focus_repo_tab(wt_path.clone(), cx);
                                            }
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            this.open_worktree_context_menu(
                                                ev.position,
                                                wt_for_ctx.clone(),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .flex_1()
                                            .when(is_current, |el| {
                                                el.child(
                                                    div()
                                                        .w(px(2.0))
                                                        .h(px(12.0))
                                                        .rounded_full()
                                                        .flex_shrink_0()
                                                        .bg(Theme::accent()),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .truncate()
                                                    .flex_1()
                                                    .child(SharedString::from(wt.name.clone())),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(Theme::text_subtle())
                                            .truncate()
                                            .child(SharedString::from(br_short)),
                                    )
                            }))
                        }),
                )
                // 4. STASHES (collapsible)
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .id("stashes-hdr")
                                .group("stashes-hdr")
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_stashes_expanded(cx);
                                }))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_muted())
                                        .child(format!(
                                            "{} STASHES ({})",
                                            if tab.stashes_expanded { "▾" } else { "▸" },
                                            tab.stashes.len()
                                        )),
                                )
                                .child(
                                    div()
                                        .id("stash-new-btn")
                                        .opacity(0.0)
                                        .group_hover("stashes-hdr", |s| s.opacity(1.0))
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .text_color(Theme::text_muted())
                                        .hover(|s| {
                                            s.bg(Theme::bg_hover())
                                                .text_color(Theme::text_primary())
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.open_new_stash_modal(cx);
                                            }),
                                        )
                                        .child("+"),
                                ),
                        )
                        .when(tab.stashes_expanded && tab.stashes.is_empty(), |el| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .text_color(Theme::text_subtle())
                                    .child("暂无 Stash"),
                            )
                        })
                        .when(tab.stashes_expanded, |el| {
                            el.children(tab.stashes.iter().enumerate().map(|(i, st)| {
                                let is_active =
                                    tab.view == ActiveView::Stash(st.reference.clone());
                                let st_ref = st.reference.clone();
                                let st_ref_ctx = st.reference.clone();
                                div()
                                    .id(("stash-row", i))
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .when(is_active, |s| {
                                        s.bg(Theme::bg_selected())
                                            .text_color(Theme::text_primary())
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                    })
                                    .when(!is_active, |s| {
                                        s.text_color(Theme::text_muted())
                                            .hover(|h| h.bg(Theme::bg_hover()))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_stash_view(st_ref.clone(), cx);
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            this.open_stash_context_menu(
                                                ev.position,
                                                st_ref_ctx.clone(),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .flex_1()
                                            .child(SharedString::from(st.message.clone())),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(Theme::text_subtle())
                                            .child(SharedString::from(st.age.clone())),
                                    )
                            }))
                        }),
                ),
        )
}

fn render_nav_item(
    id: &'static str,
    label: &'static str,
    active: bool,
    badge: Option<(String, bool)>,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .when(active, |s| {
            s.bg(Theme::bg_selected())
                .text_color(Theme::text_primary())
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .when(!active, |s| {
            s.text_color(Theme::text_muted())
                .hover(|h| h.bg(Theme::bg_hover()))
        })
        .on_click(on_click)
        .child(label)
        .when_some(badge, |el, (txt, is_err)| {
            el.child(
                div()
                    .h(px(18.0))
                    .px(px(6.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .when(is_err, |s| {
                        s.bg(Theme::error_soft()).text_color(Theme::error())
                    })
                    .when(!is_err, |s| {
                        s.bg(Theme::bg_card())
                            .border_1()
                            .border_color(Theme::border())
                            .text_color(Theme::text_muted())
                    })
                    .child(SharedString::from(txt)),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_branch_row(
    id: (&'static str, usize),
    kind: BranchKind,
    name: String,
    is_head: bool,
    is_viewing: bool,
    is_base: bool,
    behind: usize,
    in_pinned: bool,
    cx: &mut Context<MyGitApp>,
) -> gpui::AnyElement {
    let name_click = name.clone();
    let name_ctx = name.clone();
    let name_unpin = name.clone();
    let dot_color = match kind {
        BranchKind::Local => Theme::accent(),
        BranchKind::Remote => Theme::success(),
    };
    let grp_name: SharedString = format!("{}-{}", id.0, id.1).into();

    div()
        .id(id)
        .group(grp_name.clone())
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .when(is_viewing, |s| {
            s.bg(Theme::bg_selected())
                .text_color(Theme::text_primary())
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .when(!is_viewing && is_head, |s| {
            s.text_color(Theme::text_primary())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .hover(|h| h.bg(Theme::bg_hover()))
        })
        .when(!is_viewing && !is_head, |s| {
            s.text_color(Theme::text_muted())
                .hover(|h| h.bg(Theme::bg_hover()))
        })
        // Fork-consistent: single-click views branch commits; double-click Checkout (local) / Fetch (remote)!
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if ev.click_count >= 2 {
                    match kind {
                        BranchKind::Local => {
                            if !is_head {
                                this.action_checkout_branch(name_click.clone(), cx);
                            }
                        }
                        BranchKind::Remote => {
                            this.action_fetch_remote_ref(name_click.clone(), cx);
                        }
                    }
                } else {
                    this.select_branch_in_sidebar(kind, name_click.clone(), is_head, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_branch_context_menu(ev.position, kind, name_ctx.clone(), cx);
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .flex_1()
                .when(is_head, |el| {
                    el.child(
                        div()
                            .w(px(2.0))
                            .h(px(12.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(Theme::accent()),
                    )
                })
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(dot_color),
                )
                .child(div().truncate().child(SharedString::from(name))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .when(is_head, |el| {
                    el.child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .bg(Theme::accent_soft())
                            .text_color(Theme::accent())
                            .child("HEAD"),
                    )
                })
                .when(is_base && behind > 0, |el| {
                    el.child(div().text_color(Theme::warning()).child(format!("↓{behind}")))
                })
                .when(in_pinned, |el| {
                    el.child(
                        div()
                            .id((
                                "unpin",
                                id.1 * 2 + if kind == BranchKind::Local { 0 } else { 1 },
                            ))
                            .opacity(0.0)
                            .group_hover(grp_name, |s| s.opacity(0.8))
                            .px(px(3.0))
                            .hover(|s| s.text_color(Theme::text_primary()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_pin_branch(kind, name_unpin.clone(), cx);
                                }),
                            )
                            .child("×"),
                    )
                }),
        )
        .into_any_element()
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    a.to_string_lossy()
        .replace('\\', "/")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('\\', "/"))
}
