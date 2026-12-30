use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, div, prelude::*, px,
};

use crate::git::types::{DiffOptions, FileChangeKind};
use crate::state::workspace::RepoTabState;
use crate::ui::app_view::{DragTarget, MenuAction, MyGitApp};
use crate::ui::changes_view::split_dir_name;
use crate::ui::diff_panel::{DiffActionMode, DiffSearchView, render_diff_panel};
use crate::ui::theme::Theme;

/// Renders the Stash Inspector with resizable file column & syntax-highlighted Diff.
#[allow(clippy::too_many_arguments)]
pub fn render_stash_view(
    tab: &RepoTabState,
    stash_ref: &str,
    file_col_width: f32,
    split_mode: bool,
    diff_opts: DiffOptions,
    diff_search: DiffSearchView<'_>,
    diff_scroll: &UniformListScrollHandle,
    diff_hscroll_x: f32,
    cx: &mut Context<MyGitApp>,
) -> impl IntoElement {
    let entry = tab.stashes.iter().find(|s| s.reference == stash_ref);
    let Some(st) = entry else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(Theme::text_muted())
            .child("该 Stash 已不存在")
            .into_any_element();
    };

    let ref_pop = st.reference.clone();
    let ref_apply = st.reference.clone();
    let ref_drop = st.reference.clone();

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
                        .justify_between()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(SharedString::from(st.reference.clone())),
                        )
                        .child(
                            div()
                                .text_color(Theme::text_muted())
                                .child(SharedString::from(st.age.clone())),
                        ),
                )
                .child(
                    div()
                        .text_color(Theme::text_primary())
                        .child(SharedString::from(st.message.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("stash-pop-btn")
                                .flex_1()
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(Theme::accent())
                                .text_color(Theme::accent_fg())
                                .text_center()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_stash_apply(ref_pop.clone(), true, cx);
                                }))
                                .child("Pop"),
                        )
                        .child(
                            div()
                                .id("stash-apply-btn")
                                .flex_1()
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .text_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.action_stash_apply(ref_apply.clone(), false, cx);
                                }))
                                .child("Apply"),
                        )
                        .child(
                            div()
                                .id("stash-drop-btn")
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::error())
                                .hover(|s| s.bg(Theme::bg_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch_menu_action(
                                        MenuAction::StashDrop(ref_drop.clone()),
                                        cx,
                                    );
                                }))
                                .child("Drop"),
                        ),
                ),
        )
        .child(
            div()
                .id("stash-files-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .text_xs()
                        .children(tab.selected_stash_files.iter().enumerate().map(|(i, f)| {
                            let active = i == tab.selected_stash_file_idx;
                            let (dir, name) = split_dir_name(&f.path);
                            let color = match f.status {
                                FileChangeKind::Added => Theme::success(),
                                FileChangeKind::Deleted => Theme::error(),
                                _ => Theme::warning(),
                            };
                            div()
                                .id(("st-file", i))
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(5.0))
                                .border_b_1()
                                .border_color(Theme::border_subtle())
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .when(active, |s| s.bg(Theme::bg_selected()))
                                .when(!active, |s| s.hover(|h| h.bg(Theme::bg_hover())))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_stash_file(i, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div().text_color(color).child(f.status.short_code()),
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
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(Theme::text_muted())
                                        .child(format!("+{} -{}", f.add, f.del)),
                                )
                        })),
                ),
        );

    let right_col = render_diff_panel(
        tab.stash_file_diff.as_ref(),
        split_mode,
        diff_opts,
        diff_search,
        DiffActionMode::ReadOnly,
        &tab.readonly_selected_lines,
        diff_scroll,
        diff_hscroll_x,
        Some(st.reference.clone()),
        "选择文件查看 Stash Diff",
        cx,
    );

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .overflow_hidden()
        .child(left_col)
        .child(MyGitApp::render_v_splitter(
            "stash-file-split",
            DragTarget::FileCol,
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
                .child(right_col),
        )
        .into_any_element()
}
