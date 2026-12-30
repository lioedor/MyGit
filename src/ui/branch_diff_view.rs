use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle, div, prelude::*, px,
};

use crate::git::types::{DiffOptions, FileChangeKind};
use crate::state::workspace::{CompareBase, RepoTabState};
use crate::ui::app_view::{DragTarget, InlineInputTarget, MyGitApp};
use crate::ui::changes_view::split_dir_name;
use crate::ui::diff_panel::{DiffActionMode, DiffSearchView, render_diff_panel};
use crate::ui::text_input::render_text_field_content;
use crate::ui::theme::Theme;

/// Renders Branch Diff view with resizable file column & selectable compare base commit/ref.
#[allow(clippy::too_many_arguments)]
pub fn render_branch_diff_view(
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
    let compare_label = tab.effective_compare_label();
    let is_custom = !matches!(tab.branch_diff_base, CompareBase::DefaultBaseline);
    let custom_title = match &tab.branch_diff_base {
        CompareBase::Custom { title, .. } => title.clone(),
        CompareBase::DefaultBaseline => None,
    };

    let q = tab.branch_diff_filter.as_str().trim().to_lowercase();
    let filtered: Vec<_> = tab
        .branch_diff_files
        .iter()
        .filter(|f| q.is_empty() || f.path.to_lowercase().contains(&q))
        .collect();
    let total_add: usize = tab.branch_diff_files.iter().map(|f| f.add).sum();
    let total_del: usize = tab.branch_diff_files.iter().map(|f| f.del).sum();

    let filter_focused = focused_input == Some(InlineInputTarget::BranchDiffFilter);

    let left_col = div()
        .w(px(file_col_width))
        .flex_shrink_0()
        .h_full()
        .bg(Theme::bg_base())
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .p(px(10.0))
                .bg(Theme::bg_sidebar())
                .border_b_1()
                .border_color(Theme::border())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("bd-pick-base-btn")
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_compare_base_modal(cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w_0()
                                        .child(div().text_color(Theme::text_muted()).child("vs"))
                                        .child(
                                            div()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .truncate()
                                                .child(SharedString::from(compare_label.clone())),
                                        ),
                                )
                                .child(div().text_color(Theme::text_muted()).child("▾")),
                        )
                        .when(is_custom, |el| {
                            el.child(
                                div()
                                    .id("bd-reset-base-btn")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(Theme::bg_card())
                                    .border_1()
                                    .border_color(Theme::border())
                                    .text_color(Theme::text_muted())
                                    .hover(|s| {
                                        s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_branch_diff_base(
                                            CompareBase::DefaultBaseline,
                                            cx,
                                        );
                                    }))
                                    .child("重置"),
                            )
                        }),
                )
                .when_some(custom_title, |el, t| {
                    el.child(
                        div()
                            .truncate()
                            .text_color(Theme::text_muted())
                            .child(SharedString::from(t)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .p(px(2.0))
                                .rounded(px(5.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .child(
                                    div()
                                        .id("bd-scope-head")
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .when(!tab.branch_diff_include_wt, |s| {
                                            s.bg(Theme::bg_sidebar())
                                                .text_color(Theme::text_primary())
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                        })
                                        .when(tab.branch_diff_include_wt, |s| {
                                            s.text_color(Theme::text_muted())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_branch_diff_include_wt(false, cx);
                                        }))
                                        .child("HEAD"),
                                )
                                .child(
                                    div()
                                        .id("bd-scope-wt")
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(3.0))
                                        .cursor_pointer()
                                        .when(tab.branch_diff_include_wt, |s| {
                                            s.bg(Theme::bg_sidebar())
                                                .text_color(Theme::text_primary())
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                        })
                                        .when(!tab.branch_diff_include_wt, |s| {
                                            s.text_color(Theme::text_muted())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_branch_diff_include_wt(true, cx);
                                        }))
                                        .child("+ Working Tree"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_color(Theme::text_muted())
                                .child(format!("{}f", tab.branch_diff_files.len()))
                                .child(
                                    div()
                                        .text_color(Theme::success())
                                        .child(format!("+{total_add}")),
                                )
                                .child(
                                    div()
                                        .text_color(Theme::error())
                                        .child(format!("-{total_del}")),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("bd-filter-input")
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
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
                                    InlineInputTarget::BranchDiffFilter,
                                    ev.click_count >= 2,
                                    cx,
                                );
                            }),
                        )
                        .child(render_text_field_content(
                            &tab.branch_diff_filter,
                            "过滤文件…",
                            filter_focused,
                            false,
                        )),
                ),
        )
        .child(
            div()
                .id("bd-files-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .text_xs()
                        .when(filtered.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(px(16.0))
                                    .text_center()
                                    .text_color(Theme::text_subtle())
                                    .child(format!("当前分支相对 {compare_label} 暂无改动")),
                            )
                        })
                        .children(filtered.into_iter().enumerate().map(|(i, f)| {
                            let active =
                                tab.selected_branch_diff_path.as_deref() == Some(f.path.as_str());
                            let (dir, name) = split_dir_name(&f.path);
                            let badge_color = match f.status {
                                FileChangeKind::Added => Theme::success(),
                                FileChangeKind::Deleted => Theme::error(),
                                _ => Theme::warning(),
                            };
                            let p_click = f.path.clone();
                            let p_ctx = f.path.clone();

                            div()
                                .id(("bd-file-row", i))
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(5.0))
                                .border_b_1()
                                .border_color(Theme::border_subtle())
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .when(active, |s| s.bg(Theme::bg_selected()))
                                .when(!active, |s| s.hover(|h| h.bg(Theme::bg_hover())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_branch_diff_file(p_click.clone(), cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        this.open_branch_diff_file_context_menu(
                                            ev.position,
                                            p_ctx.clone(),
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
                                                .w(px(12.0))
                                                .flex_shrink_0()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(badge_color)
                                                .child(f.status.short_code()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.0))
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_color(Theme::text_primary())
                                                                .child(SharedString::from(name)),
                                                        )
                                                        .when(f.in_working_tree, |el| {
                                                            el.child(
                                                                div()
                                                                    .w(px(6.0))
                                                                    .h(px(6.0))
                                                                    .rounded_full()
                                                                    .flex_shrink_0()
                                                                    .bg(Theme::warning()),
                                                            )
                                                        }),
                                                )
                                                .when(!dir.is_empty(), |el| {
                                                    el.child(
                                                        div()
                                                            .truncate()
                                                            .text_color(Theme::text_subtle())
                                                            .child(SharedString::from(dir)),
                                                    )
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
                                                .text_color(Theme::success())
                                                .child(format!("+{}", f.add)),
                                        )
                                        .child(
                                            div()
                                                .text_color(Theme::error())
                                                .child(format!("-{}", f.del)),
                                        ),
                                )
                        })),
                ),
        );

    let range_extra = Some(if tab.branch_diff_include_wt {
        format!("vs {compare_label} (+ Working Tree)")
    } else {
        format!("{compare_label}...HEAD")
    });

    let right_col = render_diff_panel(
        tab.branch_diff_content.as_ref(),
        split_mode,
        diff_opts,
        diff_search,
        DiffActionMode::ReadOnly,
        &tab.readonly_selected_lines,
        diff_scroll,
        diff_hscroll_x,
        range_extra,
        "选择左侧文件查看汇总 Diff",
        cx,
    );

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .overflow_hidden()
        .child(left_col)
        .child(MyGitApp::render_v_splitter("bd-file-split", DragTarget::FileCol, cx))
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
