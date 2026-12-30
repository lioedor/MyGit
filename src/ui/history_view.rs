use std::sync::Arc;

use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, div, prelude::*, px,
    uniform_list,
};

use crate::git::types::{CommitInfo, DiffOptions, FileChangeKind};
use crate::state::workspace::{HistorySearchScope, RepoTabState};
use crate::ui::app_view::{DragTarget, InlineInputTarget, MyGitApp};
use crate::ui::changes_view::split_dir_name;
use crate::ui::diff_panel::{DiffActionMode, DiffSearchView, render_diff_panel};
use crate::ui::text_input::render_text_field_content;
use crate::ui::theme::Theme;

/// Computes the exact filtered commit list currently displayed in the Commits view.
pub fn visible_commits_for_tab(tab: &RepoTabState) -> Vec<CommitInfo> {
    if let Some(results) = &tab.full_repo_search_results {
        return results.clone();
    }
    let q = tab.history_filter_applied.trim().to_lowercase();
    let scope = tab.history_search_scope;
    let source: Vec<&CommitInfo> = if tab.viewing_branch.is_some() {
        tab.viewing_branch_commits.iter().collect()
    } else {
        tab.local_commits
            .iter()
            .chain(tab.baseline_commits.iter())
            .collect()
    };

    source
        .into_iter()
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            match scope {
                HistorySearchScope::All => {
                    c.title.to_lowercase().contains(&q)
                        || c.short_sha.to_lowercase().contains(&q)
                        || c.sha.to_lowercase().contains(&q)
                        || c.author.to_lowercase().contains(&q)
                }
                HistorySearchScope::Message => c.title.to_lowercase().contains(&q),
                HistorySearchScope::Author => c.author.to_lowercase().contains(&q),
                HistorySearchScope::Sha => {
                    c.short_sha.to_lowercase().contains(&q) || c.sha.to_lowercase().contains(&q)
                }
                HistorySearchScope::Content => true,
            }
        })
        .cloned()
        .collect()
}

/// Renders the Commits view with:
/// - GPUI `uniform_list` virtualization (constant O(viewport) performance even with 500+ commits)
/// - Tag pills, resizable columns (`Commit Message | Author | Age | SHA`), and debounced / full-repo search
/// - Expandable multi-line Commit Body / Parents / Email-Date panel + Commit files filter box
/// - Fork-style 2-commit comparison when 2 commits are selected (`Ctrl+Click`)
#[allow(clippy::too_many_arguments)]
pub fn render_history_view(
    tab: &RepoTabState,
    top_height: f32,
    files_width: f32,
    author_w: f32,
    age_w: f32,
    sha_w: f32,
    split_mode: bool,
    diff_opts: DiffOptions,
    diff_search: DiffSearchView<'_>,
    focused_input: Option<InlineInputTarget>,
    diff_scroll: &UniformListScrollHandle,
    diff_hscroll_x: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let scope = tab.history_search_scope;
    let viewing_ref = tab.viewing_branch.clone();
    let in_full_search = tab.full_repo_search_results.is_some();

    let all: Arc<Vec<CommitInfo>> = Arc::new(visible_commits_for_tab(tab));
    let show_load_more = viewing_ref.is_none() && !in_full_search && tab.has_more_baseline;
    let total_vrows = all.len() + usize::from(show_load_more);

    let head_branch = tab.status.display_branch();
    let base_ref = tab.baseline_ref.clone();
    let head_sha: Option<String> = if viewing_ref.is_none() && !in_full_search {
        tab.local_commits
            .first()
            .or_else(|| tab.baseline_commits.first())
            .map(|c| c.sha.clone())
    } else {
        None
    };
    let base_tip_sha: Option<String> = if viewing_ref.is_none() && !in_full_search {
        tab.baseline_commits.first().map(|c| c.sha.clone())
    } else {
        None
    };
    let selected_shas = tab.selected_commit_shas.clone();

    let filter_focused = focused_input == Some(InlineInputTarget::HistoryFilter);
    let is_compare_two = tab.selected_commit_shas.len() == 2;
    let primary_sha = tab.selected_commit_shas.first().map(|s| s.as_str());
    let active_commit = primary_sha.and_then(|sha| all.iter().find(|c| c.sha == sha).cloned());

    // Virtualized Commit List (`uniform_list` renders ONLY visible rows!)
    let commits_for_list = all.clone();
    let head_branch_list = head_branch.clone();
    let base_ref_list = base_ref.clone();
    let vlist = uniform_list(
        "commits-vlist",
        total_vrows,
        cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
            let mut items = Vec::with_capacity(range.len());
            for idx in range {
                if idx == commits_for_list.len() {
                    items.push(
                        div()
                            .id("load-more-vrow")
                            .h(px(30.0))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .id("load-more-commits-btn")
                                    .px(px(12.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::bg_card())
                                    .border_1()
                                    .border_color(Theme::border())
                                    .text_xs()
                                    .text_color(Theme::text_muted())
                                    .hover(|s| {
                                        s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action_load_more_baseline_commits(cx);
                                    }))
                                    .child("加载更多"),
                            )
                            .into_any_element(),
                    );
                    continue;
                }
                let c = &commits_for_list[idx];
                let is_sel = selected_shas.contains(&c.sha);
                let is_head = head_sha.as_deref() == Some(c.sha.as_str());
                let is_base_tip = base_tip_sha.as_deref() == Some(c.sha.as_str());
                let sha_click = c.sha.clone();
                let sha_ctx = c.sha.clone();

                items.push(
                    div()
                        .id(("commit-row", idx))
                        .px(px(12.0))
                        .h(px(30.0))
                        .w_full()
                        .border_b_1()
                        .border_color(Theme::border_subtle())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .when(is_sel, |s| s.bg(Theme::bg_selected()))
                        .when(!is_sel, |s| s.hover(|h| h.bg(Theme::bg_hover())))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.select_commit_row(
                                    sha_click.clone(),
                                    ev.modifiers.control || ev.modifiers.platform,
                                    ev.modifiers.shift,
                                    cx,
                                );
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                this.open_commit_context_menu(ev.position, sha_ctx.clone(), cx);
                            }),
                        )
                        .child(
                            div()
                                .w(px(24.0))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .when(c.is_local, |d| d.bg(Theme::accent()))
                                        .when(!c.is_local, |d| {
                                            d.bg(Theme::bg_base())
                                                .border_2()
                                                .border_color(Theme::text_subtle())
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr(px(10.0))
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .when(is_head && !head_branch_list.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::accent_soft())
                                            .text_color(Theme::accent())
                                            .flex_shrink_0()
                                            .child(SharedString::from(head_branch_list.clone())),
                                    )
                                })
                                .when(is_base_tip && base_ref_list.is_some(), |el| {
                                    el.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::success_soft())
                                            .text_color(Theme::success())
                                            .flex_shrink_0()
                                            .child(SharedString::from(
                                                base_ref_list.clone().unwrap_or_default(),
                                            )),
                                    )
                                })
                                .children(c.tags.iter().take(2).map(|t| {
                                    div()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Theme::warning_soft())
                                        .text_color(Theme::warning())
                                        .flex_shrink_0()
                                        .child(SharedString::from(t.clone()))
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(if c.is_local || is_sel {
                                            Theme::text_primary()
                                        } else {
                                            Theme::text_muted()
                                        })
                                        .child(SharedString::from(c.title.clone())),
                                ),
                        )
                        .child(div().w(px(5.0)).flex_shrink_0())
                        .child(
                            div()
                                .w(px(author_w))
                                .flex_shrink_0()
                                .px(px(6.0))
                                .whitespace_nowrap()
                                .truncate()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(c.author.clone())),
                        )
                        .child(div().w(px(5.0)).flex_shrink_0())
                        .child(
                            div()
                                .w(px(age_w))
                                .flex_shrink_0()
                                .px(px(6.0))
                                .font_family(Theme::mono_font())
                                .whitespace_nowrap()
                                .text_right()
                                .truncate()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(c.relative_date.clone())),
                        )
                        .child(div().w(px(5.0)).flex_shrink_0())
                        .child(
                            div()
                                .w(px(sha_w))
                                .flex_shrink_0()
                                .pl(px(6.0))
                                .font_family(Theme::mono_font())
                                .whitespace_nowrap()
                                .truncate()
                                .text_right()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(c.short_sha.clone())),
                        )
                        .into_any_element(),
                );
            }
            items
        }),
    )
    .flex_1()
    .min_h_0()
    .w_full()
    .bg(Theme::bg_base());

    // Top half: header + filter + virtualized commit rows
    let top_pane = div()
        .h(px(top_height))
        .min_h(px(140.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .px(px(12.0))
                .py(px(5.0))
                .bg(Theme::bg_card())
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .flex_1()
                        .when_some(viewing_ref.clone(), |el, r| {
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::accent_soft())
                                    .text_color(Theme::accent())
                                    .flex_shrink_0()
                                    .child(SharedString::from(format!("分支: {r}"))),
                            )
                            .child(
                                div()
                                    .id("back-to-head-btn")
                                    .px(px(7.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::bg_sidebar())
                                    .border_1()
                                    .border_color(Theme::border())
                                    .text_color(Theme::text_muted())
                                    .hover(|s| {
                                        s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.view_head_commits(cx);
                                    }))
                                    .child("回到 HEAD"),
                            )
                        })
                        .when_some(tab.full_repo_search_query.clone(), |el, sq| {
                            let cnt = tab
                                .full_repo_search_results
                                .as_ref()
                                .map(|v| v.len())
                                .unwrap_or(0);
                            let label = if tab.full_repo_search_loading {
                                format!("全库搜索 “{sq}” 中…")
                            } else {
                                format!("全库搜索 “{sq}” · {cnt} 条")
                            };
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::accent_soft())
                                    .text_color(Theme::accent())
                                    .flex_shrink_0()
                                    .child(SharedString::from(label)),
                            )
                            .child(
                                div()
                                    .id("clear-full-search-btn")
                                    .px(px(7.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::bg_sidebar())
                                    .border_1()
                                    .border_color(Theme::border())
                                    .text_color(Theme::text_muted())
                                    .hover(|s| {
                                        s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_full_repo_commit_search(cx);
                                    }))
                                    .child("清除"),
                            )
                        })
                        .when(
                            viewing_ref.is_none() && tab.full_repo_search_query.is_none(),
                            |el| {
                                el.child(
                                    div()
                                        .text_color(Theme::text_muted())
                                        .truncate()
                                        .child(SharedString::from(
                                            tab.repo_path.to_string_lossy().into_owned(),
                                        )),
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(0.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("history-search-scope-btn")
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded_l(px(4.0))
                                .bg(Theme::bg_sidebar())
                                .border_t_1()
                                .border_b_1()
                                .border_l_1()
                                .border_color(if filter_focused {
                                    Theme::accent()
                                } else {
                                    Theme::border()
                                })
                                .text_color(if scope != HistorySearchScope::All {
                                    Theme::accent()
                                } else {
                                    Theme::text_muted()
                                })
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.open_history_search_scope_menu(ev.position, cx);
                                    }),
                                )
                                .child(SharedString::from(format!("{} ▾", scope.label()))),
                        )
                        .child(
                            div()
                                .id("history-filter-input")
                                .w(px(220.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded_r(px(4.0))
                                .bg(Theme::bg_input())
                                .border_1()
                                .border_color(if filter_focused {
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
                                            InlineInputTarget::HistoryFilter,
                                            ev.click_count >= 2,
                                            cx,
                                        );
                                    }),
                                )
                                .child(render_text_field_content(
                                    &tab.history_filter,
                                    scope.placeholder(),
                                    filter_focused,
                                    false,
                                )),
                        )
                        .when(!tab.history_filter.as_str().trim().is_empty(), |el| {
                            el.child(
                                div()
                                    .id("history-full-search-btn")
                                    .ml(px(4.0))
                                    .px(px(7.0))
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_full_repo_commit_search(cx);
                                    }))
                                    .child("全库 ↵"),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .h(px(26.0))
                .px(px(12.0))
                .bg(Theme::bg_sidebar())
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .items_center()
                .text_xs()
                .text_color(Theme::text_muted())
                .child(div().w(px(24.0)).flex_shrink_0())
                .child(div().flex_1().min_w_0().truncate().child("Commit Message"))
                .child(render_col_resizer("col-res-author", DragTarget::ColAuthor, cx))
                .child(
                    div()
                        .w(px(author_w))
                        .flex_shrink_0()
                        .px(px(6.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child("Author"),
                )
                .child(render_col_resizer("col-res-age", DragTarget::ColAge, cx))
                .child(
                    div()
                        .w(px(age_w))
                        .flex_shrink_0()
                        .px(px(6.0))
                        .whitespace_nowrap()
                        .text_right()
                        .truncate()
                        .child("Date"),
                )
                .child(render_col_resizer("col-res-sha", DragTarget::ColSha, cx))
                .child(
                    div()
                        .w(px(sha_w))
                        .flex_shrink_0()
                        .pl(px(6.0))
                        .whitespace_nowrap()
                        .text_right()
                        .truncate()
                        .child("SHA"),
                ),
        )
        .child(vlist);

    // Bottom half: Single Commit (with expandable full Body/Parents) OR 2-Commit Compare
    let bottom_header = if is_compare_two {
        let s1 = &tab.selected_commit_shas[0];
        let s2 = &tab.selected_commit_shas[1];
        let short1 = &s1[..s1.len().min(7)];
        let short2 = &s2[..s2.len().min(7)];
        Some(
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
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(Theme::accent_soft())
                                .text_color(Theme::accent())
                                .child("Compare 2 Commits"),
                        )
                        .child(
                            div()
                                .font_family(Theme::mono_font())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(format!("{short2} .. {short1}")),
                        ),
                )
                .child(
                    div()
                        .text_color(Theme::text_muted())
                        .child(format!("{} files changed", tab.commit_files.len())),
                )
                .into_any_element(),
        )
    } else {
        active_commit.map(|c| {
            let meta = tab.commit_detail_meta.as_ref();
            let has_body = meta.is_some_and(|m| !m.body.is_empty());
            let full_msg_for_copy = meta
                .map(|m| {
                    if m.body.is_empty() {
                        m.subject.clone()
                    } else {
                        format!("{}\n\n{}", m.subject, m.body)
                    }
                })
                .unwrap_or_else(|| c.title.clone());

            div()
                .flex_shrink_0()
                .bg(Theme::bg_card())
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .flex_col()
                .text_xs()
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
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
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(Theme::bg_sidebar())
                                        .border_1()
                                        .border_color(Theme::border())
                                        .font_family(Theme::mono_font())
                                        .flex_shrink_0()
                                        .child(SharedString::from(c.short_sha.clone())),
                                )
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .truncate()
                                        .child(SharedString::from(c.title.clone())),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_color(Theme::text_muted())
                                        .child(format!("{} · {}", c.author, c.relative_date)),
                                )
                                .child(
                                    div()
                                        .id("commit-body-toggle")
                                        .px(px(7.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(if tab.commit_body_expanded {
                                            Theme::accent_soft()
                                        } else {
                                            Theme::bg_sidebar()
                                        })
                                        .border_1()
                                        .border_color(if tab.commit_body_expanded {
                                            Theme::accent()
                                        } else {
                                            Theme::border()
                                        })
                                        .text_color(if tab.commit_body_expanded || has_body {
                                            Theme::accent()
                                        } else {
                                            Theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_commit_body_expanded(cx);
                                        }))
                                        .child(if tab.commit_body_expanded {
                                            "详情 ▴"
                                        } else if has_body {
                                            "详情 • ▾"
                                        } else {
                                            "详情 ▾"
                                        }),
                                ),
                        ),
                )
                .when(tab.commit_body_expanded, |el| {
                    let meta_line = meta
                        .map(|m| {
                            let parents = if m.parents.is_empty() {
                                "root".to_string()
                            } else {
                                m.parents
                                    .iter()
                                    .map(|p| &p[..p.len().min(7)])
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            };
                            format!(
                                "Author: {} <{}>  ·  Date: {}  ·  Parents: {}",
                                m.author, m.email, m.date, parents
                            )
                        })
                        .unwrap_or_else(|| format!("SHA: {}", c.sha));
                    let body_text = meta.map(|m| m.body.clone()).unwrap_or_default();

                    el.child(
                        div()
                            .px(px(12.0))
                            .py(px(8.0))
                            .bg(Theme::bg_sidebar())
                            .border_t_1()
                            .border_color(Theme::border_subtle())
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_color(Theme::text_muted())
                                            .truncate()
                                            .child(SharedString::from(meta_line)),
                                    )
                                    .child(
                                        div()
                                            .id("copy-full-commit-msg")
                                            .flex_shrink_0()
                                            .px(px(7.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::bg_card())
                                            .border_1()
                                            .border_color(Theme::border())
                                            .text_color(Theme::text_muted())
                                            .hover(|s| {
                                                s.bg(Theme::bg_hover())
                                                    .text_color(Theme::text_primary())
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dispatch_menu_action(
                                                    crate::ui::app_view::MenuAction::CopyText(
                                                        full_msg_for_copy.clone(),
                                                    ),
                                                    cx,
                                                );
                                            }))
                                            .child("复制完整信息"),
                                    ),
                            )
                            .when(!body_text.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("commit-body-scroll")
                                        .max_h(px(120.0))
                                        .overflow_y_scroll()
                                        .font_family(Theme::mono_font())
                                        .text_color(Theme::text_primary())
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .children(body_text.lines().map(|l| {
                                                    div().child(SharedString::from(l.to_string()))
                                                })),
                                        ),
                                )
                            }),
                    )
                })
                .into_any_element()
        })
    };

    let cf_q = tab.commit_files_filter.as_str().trim().to_lowercase();
    let cf_focused = focused_input == Some(InlineInputTarget::CommitFilesFilter);
    let filtered_files: Vec<(usize, &_)> = tab
        .commit_files
        .iter()
        .enumerate()
        .filter(|(_, f)| cf_q.is_empty() || f.path.to_lowercase().contains(&cf_q))
        .collect();

    let bottom_pane = if let Some(hdr) = bottom_header {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(hdr)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(files_width))
                            .flex_shrink_0()
                            .h_full()
                            .bg(Theme::bg_sidebar())
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .when(tab.commit_files.len() > 4, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .p(px(6.0))
                                        .border_b_1()
                                        .border_color(Theme::border_subtle())
                                        .child(
                                            div()
                                                .id("commit-files-filter-input")
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(4.0))
                                                .bg(Theme::bg_input())
                                                .border_1()
                                                .border_color(if cf_focused {
                                                    Theme::accent()
                                                } else {
                                                    Theme::border()
                                                })
                                                .text_xs()
                                                .overflow_hidden()
                                                .cursor_text()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.focus_inline_input(
                                                                InlineInputTarget::CommitFilesFilter,
                                                                ev.click_count >= 2,
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .child(render_text_field_content(
                                                    &tab.commit_files_filter,
                                                    &format!(
                                                        "过滤提交文件 ({})…",
                                                        tab.commit_files.len()
                                                    ),
                                                    cf_focused,
                                                    false,
                                                )),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("commit-files-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .text_xs()
                                            .children(filtered_files.into_iter().map(|(i, f)| {
                                                let is_sel = i == tab.selected_commit_file_idx;
                                                let (_, name) = split_dir_name(&f.path);
                                                let badge_color = match f.status {
                                                    FileChangeKind::Added => Theme::success(),
                                                    FileChangeKind::Deleted => Theme::error(),
                                                    _ => Theme::warning(),
                                                };
                                                let p_ctx = f.path.clone();
                                                div()
                                                    .id(("cfile", i))
                                                    .flex_shrink_0()
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .when(is_sel, |s| s.bg(Theme::bg_selected()))
                                                    .when(!is_sel, |s| {
                                                        s.hover(|h| h.bg(Theme::bg_hover()))
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.select_commit_file(i, cx);
                                                    }))
                                                    .on_mouse_down(
                                                        MouseButton::Right,
                                                        cx.listener(
                                                            move |this, ev: &MouseDownEvent, _, cx| {
                                                                this.open_commit_file_context_menu(
                                                                    ev.position,
                                                                    p_ctx.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ),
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
                                                                    .text_color(badge_color)
                                                                    .child(f.status.short_code()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .truncate()
                                                                    .child(SharedString::from(name)),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(Theme::text_muted())
                                                            .child(format!("+{} -{}", f.add, f.del)),
                                                    )
                                            })),
                                    ),
                            ),
                    )
                    .child(MyGitApp::render_v_splitter(
                        "commit-files-split",
                        DragTarget::CommitFiles,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(Theme::bg_content())
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(render_diff_panel(
                                tab.commit_file_diff.as_ref(),
                                split_mode,
                                diff_opts,
                                diff_search,
                                DiffActionMode::ReadOnly,
                                &tab.readonly_selected_lines,
                                diff_scroll,
                                diff_hscroll_x,
                                None,
                                "选择文件查看 Diff",
                                cx,
                            )),
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(Theme::text_muted())
            .child(format!(
                "右键提交可 Interactive Rebase / Squash / Drop / Reword / Reset / Tag；↑/↓ 切换提交，{} 选 2 条自动对比",
                Theme::shortcut("Click")
            ))
            .into_any_element()
    };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(top_pane)
        .child(MyGitApp::render_h_splitter(
            "commits-vsplit",
            DragTarget::CommitsTop,
            cx,
        ))
        .child(bottom_pane)
}

fn render_col_resizer(
    id: &'static str,
    target: DragTarget,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(5.0))
        .h_full()
        .flex_shrink_0()
        .cursor_col_resize()
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(Theme::accent_soft()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.start_drag(target, ev.position, cx);
            }),
        )
        .child(div().w(px(1.0)).h(px(14.0)).bg(Theme::border()))
}
