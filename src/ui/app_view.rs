use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    Anchor, ClipboardItem, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, PathPromptOptions,
    Pixels, Point, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, WindowControlArea, anchored, deferred, div, point, prelude::*,
    px,
};

use crate::git::ops::{
    FlowOutcome, add_worktree, apply_hunk_or_lines, apply_patch_file, checkout_branch, cherry_pick,
    cherry_pick_abort, cherry_pick_continue, cherry_pick_skip, commit_changes, create_branch,
    create_tag, delete_branch, discard_file, enable_fsmonitor, enable_untracked_cache,
    export_commit_patch, fetch_branch, fetch_prune_all, merge_branch, open_external_merge_tool,
    open_in_external_editor, open_in_terminal, pull_rebase, push_branch, rebase_abort,
    rebase_continue, rebase_onto, rebase_skip, remove_worktree, rename_branch, reset_to_commit,
    restore_file_from_ref, reveal_in_explorer, revert_commit, save_resolved_conflict, stage_all,
    stage_file, stash_apply, stash_drop, stash_push, unstage_all, unstage_file,
    write_commit_graph,
};
use crate::git::query::{
    discover_repo_root, load_branch_diff_file_content, load_branch_diff_files,
    load_commit_detail_meta, load_commit_file_diff, load_commit_files,
    load_compare_commits_file_diff, load_compare_commits_files, load_conflict_file,
    load_file_blame, load_file_history, load_other_branch_commits, load_rebase_entries_from_commit,
    load_ref_commits, load_reflog, load_stash_file_diff, load_stash_files, load_working_file_diff,
    search_repo_commits,
};
use crate::git::rebase_seq::{
    drop_commits, execute_interactive_rebase_plan, reorder_commit, reword_commit, squash_commits,
};
use crate::git::runner::{ActivePidSlot, CommandLogSink, GitRunner, kill_active_pid};
use crate::git::types::{
    BranchKind, CommandLogEntry, ConflictResolution, ConflictSegment, DiffOptions, DiffResult,
    InteractiveRebaseAction, InteractiveRebaseEntry, OperationKind, ResetMode, WorktreeInfo,
};
use crate::state::session::SessionConfig;
use crate::state::workspace::{
    ActiveView, CompareBase, HistorySearchScope, RepoTabState, SelectedWorkingFile,
    fetch_tab_secondary_refresh, fetch_tab_status,
};
use crate::ui::branch_diff_view::render_branch_diff_view;
use crate::ui::changes_view::render_changes_view;
use crate::ui::diff_panel::DiffSearchView;
use crate::ui::history_view::{render_history_view, visible_commits_for_tab};
use crate::ui::overlays::{
    ActiveModal, ContextMenuItem, ContextMenuState, FileInspectorTab, render_context_menu,
    render_modal,
};
use crate::ui::sidebar::render_sidebar;
use crate::ui::stash_view::render_stash_view;
use crate::ui::text_input::{TextField, TextFieldKeyOutcome};
use crate::ui::theme::{Theme, ThemeId, current_theme, is_light_mode, set_theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineInputTarget {
    CommitMessage,
    HistoryFilter,
    BranchDiffFilter,
    CommitFilesFilter,
    DiffSearch,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragTarget {
    Sidebar,
    FileCol,
    CommitsTop,
    CommitFiles,
    DrawerHeight,
    ColAuthor,
    ColAge,
    ColSha,
    DiffScrollbar {
        track_top: f32,
        view_h: f32,
        thumb_h: f32,
        max_y: f32,
        grab_offset: f32,
    },
    DiffHScrollbar {
        track_left: f32,
        view_w: f32,
        thumb_w: f32,
        max_x: f32,
        grab_offset: f32,
    },
}

#[derive(Clone, Copy)]
struct ActiveDrag {
    target: DragTarget,
    start_pos: Point<Pixels>,
    start_size: f32,
}

#[derive(Clone)]
pub enum MenuAction {
    // Branch actions
    FetchRemoteRef(String),
    FetchPruneAll,
    PullRebase,
    MergeBranch(String, bool),
    RebaseOnto(String),
    OpenInteractiveRebase(Option<String>),
    OpenInteractiveRebaseFromCommit(String, String),
    PushBranch(String),
    CheckoutBranch(String),
    TogglePinBranch(BranchKind, String),
    SetBaseline(String),
    OpenNewBranch(Option<String>),
    OpenRenameBranch(String),
    DeleteLocalBranch(String),
    OpenNewWorktree(Option<String>),
    // Commit actions
    SquashSelected,
    DropSelected,
    OpenReword(String),
    OpenCreateTag(String, String),
    MoveCommit(String, isize),
    CherryPickSha(String),
    OpenCherryPickModal,
    RevertCommit(String),
    ResetToCommit(String, ResetMode),
    PromptHardReset(String, String),
    ExportCommitPatch(String, String),
    ApplyPatchPicker,
    OpenReflogModal,
    OpenRepoHealthModal,
    CompareBranchDiffAgainst(CompareBase),
    CopyText(String),
    // Worktree & Tab actions
    OpenWorktreeTab(PathBuf),
    RemoveWorktree(PathBuf),
    OpenInTerminal(PathBuf),
    RevealPath(PathBuf),
    CloseTab(usize),
    // Stash actions
    OpenNewStash,
    StashApply(String, bool),
    StashDrop(String),
    // File actions
    StageFile(String),
    UnstageFile(String),
    DiscardFile(String, bool),
    DiscardHunk(String, usize),
    RestoreFileFromRef(String, String),
    AbortOperation,
    OpenFileInEditor(String),
    RevealFile(String),
    OpenFileHistory(String, FileInspectorTab),
    // View & System
    SwitchView(ActiveView),
    SetHistorySearchScope(HistorySearchScope),
    CopyDiffSelection,
    CopyDiffAll,
    SetTheme(ThemeId),
    ToggleLogDrawer,
    OpenRepoModal,
    OpenBranchSearch,
    RefreshActiveTab,
}

#[derive(Clone)]
struct ToastState {
    message: String,
    is_error: bool,
}

pub struct MyGitApp {
    focus_handle: FocusHandle,
    session: SessionConfig,
    log_sink: CommandLogSink,
    tabs: Vec<RepoTabState>,
    active_tab_idx: usize,
    next_tab_id: u64,
    diff_split_mode: bool,
    diff_ignore_whitespace: bool,
    diff_full_context: bool,
    cmd_drawer_open: bool,

    // Resizable panel dimensions (persisted in session.json)
    sidebar_width: f32,
    file_col_width: f32,
    commits_top_height: f32,
    commit_files_width: f32,
    drawer_height: f32,
    author_col_width: f32,
    age_col_width: f32,
    sha_col_width: f32,
    active_drag: Option<ActiveDrag>,

    diff_scroll_handle: UniformListScrollHandle,
    diff_hscroll_x: f32,
    diff_selecting: bool,
    last_drag_diff_line: Option<(usize, usize)>,
    diff_load_seq: u64,
    diff_search_open: bool,
    diff_search: TextField,
    diff_search_cur: usize,
    diff_hunk_cursor: usize,
    running_task_label: Option<String>,
    running_pid_slot: ActivePidSlot,
    last_activation_refresh: Option<Instant>,
    hovered_tab_idx: Option<usize>,
    theme_menu_open: bool,
    context_menu: Option<ContextMenuState>,
    modal: Option<ActiveModal>,
    focused_inline_input: Option<InlineInputTarget>,
    toast: Option<ToastState>,
    toast_seq: u64,
    filter_seq: u64,
}

impl Focusable for MyGitApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MyGitApp {
    pub fn new(initial_paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let session = SessionConfig::load();
        let initial_theme = session
            .theme_id
            .as_deref()
            .and_then(ThemeId::from_id_str)
            .unwrap_or(if session.light_mode {
                ThemeId::SoftPaper
            } else {
                ThemeId::NordMist
            });
        set_theme(initial_theme);
        let log_sink: CommandLogSink = Arc::new(Mutex::new(VecDeque::new()));
        let mut app = Self {
            focus_handle: cx.focus_handle(),
            diff_split_mode: session.diff_split_mode,
            diff_ignore_whitespace: session.diff_ignore_whitespace,
            diff_full_context: session.diff_full_context,
            sidebar_width: session.sidebar_width.clamp(160.0, 440.0),
            file_col_width: session.file_col_width.clamp(200.0, 560.0),
            commits_top_height: session.commits_top_height.clamp(140.0, 720.0),
            commit_files_width: session.commit_files_width.clamp(180.0, 520.0),
            drawer_height: session.drawer_height.clamp(100.0, 500.0),
            author_col_width: session.author_col_width.clamp(80.0, 360.0),
            age_col_width: session.age_col_width.clamp(118.0, 220.0),
            sha_col_width: session.sha_col_width.clamp(70.0, 180.0),
            session,
            log_sink,
            tabs: Vec::new(),
            active_tab_idx: 0,
            next_tab_id: 1,
            cmd_drawer_open: false,
            active_drag: None,
            diff_scroll_handle: UniformListScrollHandle::new(),
            diff_hscroll_x: 0.0,
            diff_selecting: false,
            last_drag_diff_line: None,
            diff_load_seq: 0,
            diff_search_open: false,
            diff_search: TextField::default(),
            diff_search_cur: 0,
            diff_hunk_cursor: 0,
            running_task_label: None,
            running_pid_slot: Arc::new(Mutex::new(None)),
            last_activation_refresh: None,
            hovered_tab_idx: None,
            theme_menu_open: false,
            context_menu: None,
            modal: None,
            focused_inline_input: None,
            toast: None,
            toast_seq: 0,
            filter_seq: 0,
        };

        let candidates: Vec<PathBuf> = if !initial_paths.is_empty() {
            initial_paths
        } else if !app.session.open_tabs.is_empty() {
            app.session.open_tabs.clone()
        } else if let Ok(cwd) = std::env::current_dir() {
            vec![cwd]
        } else {
            Vec::new()
        };

        for p in candidates {
            if let Ok(root) = discover_repo_root(&p) {
                let key = SessionConfig::repo_key(&root);
                let prefs = app.session.repo_prefs.get(&key);
                let id = app.next_tab_id;
                app.next_tab_id += 1;
                if !app.tabs.iter().any(|t| same_path(&t.repo_path, &root)) {
                    app.tabs.push(RepoTabState::new(id, root.clone(), prefs));
                }
                app.session.record_recent_repo(root);
            }
        }

        if !app.tabs.is_empty() {
            app.active_tab_idx = app
                .session
                .active_tab_index
                .min(app.tabs.len().saturating_sub(1));
            app.refresh_active_tab(cx);
        }

        app
    }

    fn active_tab(&self) -> Option<&RepoTabState> {
        self.tabs.get(self.active_tab_idx)
    }

    fn active_tab_mut(&mut self) -> Option<&mut RepoTabState> {
        self.tabs.get_mut(self.active_tab_idx)
    }

    fn diff_options(&self) -> DiffOptions {
        DiffOptions {
            ignore_whitespace: self.diff_ignore_whitespace,
            full_context: self.diff_full_context,
        }
    }

    pub fn toggle_diff_ignore_whitespace(&mut self, cx: &mut Context<Self>) {
        self.diff_ignore_whitespace = !self.diff_ignore_whitespace;
        self.persist_session();
        self.load_active_view_detail(false, cx);
        cx.notify();
    }

    pub fn toggle_diff_full_context(&mut self, cx: &mut Context<Self>) {
        self.diff_full_context = !self.diff_full_context;
        self.persist_session();
        self.load_active_view_detail(false, cx);
        cx.notify();
    }

    fn persist_session(&mut self) {
        self.session.open_tabs = self.tabs.iter().map(|t| t.repo_path.clone()).collect();
        self.session.active_tab_index = self.active_tab_idx;
        self.session.diff_split_mode = self.diff_split_mode;
        self.session.diff_ignore_whitespace = self.diff_ignore_whitespace;
        self.session.diff_full_context = self.diff_full_context;
        self.session.light_mode = is_light_mode();
        self.session.theme_id = Some(current_theme().id_str().to_string());
        self.session.sidebar_width = self.sidebar_width;
        self.session.file_col_width = self.file_col_width;
        self.session.commits_top_height = self.commits_top_height;
        self.session.commit_files_width = self.commit_files_width;
        self.session.drawer_height = self.drawer_height;
        self.session.author_col_width = self.author_col_width;
        self.session.age_col_width = self.age_col_width;
        self.session.sha_col_width = self.sha_col_width;
        for tab in &self.tabs {
            let key = SessionConfig::repo_key(&tab.repo_path);
            self.session.repo_prefs.insert(key, tab.to_prefs());
        }
        self.session.save();
    }

    fn show_toast(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some(ToastState {
            message: msg.into(),
            is_error,
        });
        cx.notify();

        let secs = if is_error { 5 } else { 3 };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(secs))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.toast_seq == seq {
                    app.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn reset_diff_scroll(&mut self) {
        self.diff_scroll_handle
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.0), px(0.0)));
        self.diff_hscroll_x = 0.0;
        self.diff_selecting = false;
        self.last_drag_diff_line = None;
        self.diff_search_cur = 0;
        self.diff_hunk_cursor = 0;
        if let Some(tab) = self.active_tab_mut() {
            tab.readonly_selected_lines.clear();
            tab.diff_selection_anchor = None;
        }
    }

    pub(crate) fn diff_hscroll_x(&self) -> f32 {
        self.diff_hscroll_x
    }

    pub(crate) fn scroll_diff_horizontal(
        &mut self,
        delta_x: f32,
        max_x: f32,
        cx: &mut Context<Self>,
    ) {
        let next = (self.diff_hscroll_x + delta_x).clamp(0.0, max_x.max(0.0));
        if (next - self.diff_hscroll_x).abs() > 0.25 {
            self.diff_hscroll_x = next;
            cx.notify();
        }
    }

    pub(crate) fn set_diff_hscroll_x(&mut self, value: f32, max_x: f32, cx: &mut Context<Self>) {
        let next = value.clamp(0.0, max_x.max(0.0));
        if (next - self.diff_hscroll_x).abs() > 0.25 {
            self.diff_hscroll_x = next;
            cx.notify();
        }
    }

    /// Dismisses transient floating popups, context menus, and inline input focus on window blur.
    pub fn on_window_deactivated(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.hovered_tab_idx.take().is_some() {
            changed = true;
        }
        if self.theme_menu_open {
            self.theme_menu_open = false;
            changed = true;
        }
        if self.context_menu.take().is_some() {
            changed = true;
        }
        if self.focused_inline_input.take().is_some() {
            changed = true;
        }
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch { popover_open, .. })
            | Some(ActiveModal::NewWorktree { popover_open, .. }) => {
                if *popover_open {
                    *popover_open = false;
                    changed = true;
                }
            }
            Some(ActiveModal::CommandPalette { .. })
            | Some(ActiveModal::BranchSearch { .. })
            | Some(ActiveModal::CompareBasePicker { .. })
            | Some(ActiveModal::RepoHealth { .. })
            | Some(ActiveModal::Reflog { .. }) => {
                self.modal = None;
                changed = true;
            }
            _ => {}
        }
        if changed {
            cx.notify();
        }
    }

    /// Silently refreshes ONLY the active tab when MyGit regains foreground focus (300ms debounce).
    pub fn on_window_activated(&mut self, cx: &mut Context<Self>) {
        if self.running_task_label.is_some() || self.tabs.is_empty() {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_activation_refresh {
            if now.duration_since(last) < Duration::from_millis(300) {
                return;
            }
        }
        self.last_activation_refresh = Some(now);
        self.refresh_active_tab(cx);
    }

    pub fn cancel_running_git_task(&mut self, cx: &mut Context<Self>) {
        if kill_active_pid(&self.running_pid_slot) {
            self.running_task_label = None;
            self.show_toast("已取消正在执行的 Git 命令", true, cx);
        }
    }

    pub fn toggle_commit_body_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.commit_body_expanded = !tab.commit_body_expanded;
        }
        cx.notify();
    }

    pub(crate) fn active_diff_result(&self) -> Option<&DiffResult> {
        let tab = self.active_tab()?;
        match &tab.view {
            ActiveView::LocalChanges => tab.working_diff.as_ref(),
            ActiveView::BranchDiff => tab.branch_diff_content.as_ref(),
            ActiveView::Commits => tab.commit_file_diff.as_ref(),
            ActiveView::Stash(_) => tab.stash_file_diff.as_ref(),
        }
    }

    pub(crate) fn active_diff_selected_lines(&self) -> Option<&HashSet<(usize, usize)>> {
        let tab = self.active_tab()?;
        match &tab.view {
            ActiveView::LocalChanges => Some(&tab.selected_diff_lines),
            ActiveView::BranchDiff | ActiveView::Commits | ActiveView::Stash(_) => {
                Some(&tab.readonly_selected_lines)
            }
        }
    }

    fn compute_diff_search_matches(&self) -> Vec<(usize, usize, usize)> {
        let q = self.diff_search.as_str().trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let Some(DiffResult::Ready { hunks, .. }) = self.active_diff_result() else {
            return Vec::new();
        };
        let is_editable = self
            .active_tab()
            .is_some_and(|t| t.view == ActiveView::LocalChanges);
        let show_hunk_hdrs = is_editable || hunks.len() > 1;
        let mut out = Vec::new();
        let mut visual_row = 0usize;
        for (hi, h) in hunks.iter().enumerate() {
            if show_hunk_hdrs {
                visual_row += 1;
            }
            for (li, line) in h.lines.iter().enumerate() {
                if line.text.to_lowercase().contains(&q) {
                    out.push((hi, li, visual_row));
                }
                visual_row += 1;
            }
        }
        out
    }

    fn scroll_diff_to_visual_row(&self, visual_row: usize) {
        self.diff_scroll_handle
            .scroll_to_item(visual_row, ScrollStrategy::Center);
    }

    pub fn open_diff_search(&mut self, cx: &mut Context<Self>) {
        self.diff_search_open = true;
        self.focused_inline_input = Some(InlineInputTarget::DiffSearch);
        self.diff_search.select_all();
        cx.notify();
    }

    pub fn toggle_diff_search(&mut self, cx: &mut Context<Self>) {
        if self.diff_search_open {
            self.close_diff_search(cx);
        } else {
            self.open_diff_search(cx);
        }
    }

    pub fn close_diff_search(&mut self, cx: &mut Context<Self>) {
        self.diff_search_open = false;
        if self.focused_inline_input == Some(InlineInputTarget::DiffSearch) {
            self.focused_inline_input = None;
        }
        cx.notify();
    }

    pub fn step_diff_search_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let matches = self.compute_diff_search_matches();
        if matches.is_empty() {
            return;
        }
        let len = matches.len() as isize;
        let next = ((self.diff_search_cur as isize + delta).rem_euclid(len)) as usize;
        self.diff_search_cur = next;
        self.scroll_diff_to_visual_row(matches[next].2);
        cx.notify();
    }

    pub fn jump_diff_hunk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(DiffResult::Ready { hunks, .. }) = self.active_diff_result() else {
            return;
        };
        if hunks.is_empty() {
            return;
        }
        let is_editable = self
            .active_tab()
            .is_some_and(|t| t.view == ActiveView::LocalChanges);
        let show_hunk_hdrs = is_editable || hunks.len() > 1;
        let mut hunk_rows = Vec::with_capacity(hunks.len());
        let mut row = 0usize;
        for h in hunks {
            hunk_rows.push(row);
            if show_hunk_hdrs {
                row += 1;
            }
            row += h.lines.len();
        }
        let len = hunk_rows.len() as isize;
        let next = ((self.diff_hunk_cursor as isize + delta).rem_euclid(len)) as usize;
        self.diff_hunk_cursor = next;
        self.scroll_diff_to_visual_row(hunk_rows[next]);
        cx.notify();
    }

    fn schedule_history_filter_debounce(&mut self, cx: &mut Context<Self>) {
        self.filter_seq += 1;
        let seq = self.filter_seq;
        let tab_id = self.active_tab().map(|t| t.id);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.filter_seq != seq {
                    return;
                }
                if let Some(tid) = tab_id {
                    if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tid) {
                        tab.history_filter_applied = tab.history_filter.text.clone();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn set_app_theme(&mut self, theme: ThemeId, cx: &mut Context<Self>) {
        set_theme(theme);
        self.theme_menu_open = false;
        self.persist_session();
        cx.notify();
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = if is_light_mode() {
            ThemeId::NordMist
        } else {
            ThemeId::SoftPaper
        };
        self.set_app_theme(next, cx);
    }

    // =========================================================================
    // Draggable Splitter Helpers
    // =========================================================================
    pub fn render_v_splitter(
        id: &'static str,
        target: DragTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .w(px(5.0))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .flex()
            .justify_center()
            .hover(|s| s.bg(Theme::accent_soft()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.start_drag(target, ev.position, cx);
                }),
            )
            .child(div().w(px(1.0)).h_full().bg(Theme::border()))
    }

    pub fn render_h_splitter(
        id: &'static str,
        target: DragTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .h(px(5.0))
            .w_full()
            .flex_shrink_0()
            .cursor_row_resize()
            .flex()
            .items_center()
            .hover(|s| s.bg(Theme::accent_soft()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.start_drag(target, ev.position, cx);
                }),
            )
            .child(div().h(px(1.0)).w_full().bg(Theme::border()))
    }

    pub fn start_drag(&mut self, target: DragTarget, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let start_size = match target {
            DragTarget::Sidebar => self.sidebar_width,
            DragTarget::FileCol => self.file_col_width,
            DragTarget::CommitsTop => self.commits_top_height,
            DragTarget::CommitFiles => self.commit_files_width,
            DragTarget::DrawerHeight => self.drawer_height,
            DragTarget::ColAuthor => self.author_col_width,
            DragTarget::ColAge => self.age_col_width,
            DragTarget::ColSha => self.sha_col_width,
            DragTarget::DiffScrollbar { .. } | DragTarget::DiffHScrollbar { .. } => 0.0,
        };
        self.active_drag = Some(ActiveDrag {
            target,
            start_pos: pos,
            start_size,
        });
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.active_drag else {
            return;
        };
        let dx = f32::from(ev.position.x - drag.start_pos.x);
        let dy = f32::from(ev.position.y - drag.start_pos.y);
        match drag.target {
            DragTarget::Sidebar => {
                self.sidebar_width = (drag.start_size + dx).clamp(160.0, 440.0);
            }
            DragTarget::FileCol => {
                self.file_col_width = (drag.start_size + dx).clamp(200.0, 560.0);
            }
            DragTarget::CommitsTop => {
                self.commits_top_height = (drag.start_size + dy).clamp(140.0, 720.0);
            }
            DragTarget::CommitFiles => {
                self.commit_files_width = (drag.start_size + dx).clamp(180.0, 520.0);
            }
            DragTarget::DrawerHeight => {
                // Dragging top border of bottom drawer UP increases height
                self.drawer_height = (drag.start_size - dy).clamp(100.0, 520.0);
            }
            DragTarget::ColAuthor => {
                self.author_col_width = (drag.start_size - dx).clamp(80.0, 360.0);
            }
            DragTarget::ColAge => {
                self.age_col_width = (drag.start_size - dx).clamp(118.0, 220.0);
            }
            DragTarget::ColSha => {
                self.sha_col_width = (drag.start_size - dx).clamp(70.0, 180.0);
            }
            DragTarget::DiffScrollbar {
                track_top,
                view_h,
                thumb_h,
                max_y,
                grab_offset,
            } => {
                let travel = (view_h - thumb_h).max(1.0);
                let new_top = (f32::from(ev.position.y) - track_top - grab_offset).clamp(0.0, travel);
                let ratio = (new_top / travel).clamp(0.0, 1.0);
                let handle = self.diff_scroll_handle.0.borrow().base_handle.clone();
                let cur_x = handle.offset().x;
                handle.set_offset(point(cur_x, px(-(ratio * max_y))));
            }
            DragTarget::DiffHScrollbar {
                track_left,
                view_w,
                thumb_w,
                max_x,
                grab_offset,
            } => {
                let travel = (view_w - thumb_w).max(1.0);
                let new_left =
                    (f32::from(ev.position.x) - track_left - grab_offset).clamp(0.0, travel);
                let ratio = (new_left / travel).clamp(0.0, 1.0);
                self.diff_hscroll_x = (ratio * max_x).clamp(0.0, max_x.max(0.0));
            }
        }
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        self.diff_selecting = false;
        self.last_drag_diff_line = None;
        if let Some(drag) = self.active_drag.take() {
            if !matches!(
                drag.target,
                DragTarget::DiffScrollbar { .. } | DragTarget::DiffHScrollbar { .. }
            ) {
                self.persist_session();
            }
            cx.notify();
        }
    }

    pub fn open_native_repo_picker(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Git 仓库或 Worktree 目录".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |app, cx| {
                        app.open_or_focus_repo_tab(path, cx);
                    });
                }
            }
        })
        .detach();
    }

    // =========================================================================
    // Active-Tab-Only Refresh & Lazy Diff Loaders
    // =========================================================================
    /// Two-phase streaming refresh with single-flight coalescing:
    /// - Phase 1 runs ONLY `git status` and updates `Local Changes` immediately.
    /// - Phase 2 runs branches / worktrees / stashes / commits / branch diff in parallel.
    /// - Clicking Refresh while a refresh is already running NEVER discards the in-flight result
    ///   and NEVER piles up duplicate concurrent git queries; instead it coalesces into one follow-up.
    pub fn refresh_active_tab(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_tab_status(cx);
        self.refresh_active_tab_secondary(cx);
    }

    /// Phase 1: Fast single-flight working-tree status refresh (`Local Changes` updates first).
    pub fn refresh_active_tab_status(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.status_refresh_in_flight {
            tab.status_refresh_pending = true;
            return;
        }
        tab.status_refresh_in_flight = true;
        tab.status_refresh_pending = false;
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { fetch_tab_status(repo_path, sink) })
                .await;

            let _ = this.update(cx, |app, cx| {
                let is_active = app.active_tab().map(|t| t.id) == Some(tab_id);
                let mut run_followup = false;
                let mut reload_working_diff = false;
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.status_refresh_in_flight = false;
                    run_followup = tab.status_refresh_pending;
                    tab.status_refresh_pending = false;
                    match result {
                        Ok(status) => {
                            tab.apply_status_update(status);
                            if is_active && tab.view == ActiveView::LocalChanges {
                                reload_working_diff = true;
                            }
                        }
                        Err(e) => {
                            tab.loading = false;
                            tab.last_error = Some(e.to_string());
                            app.show_toast(format!("状态刷新失败: {e}"), true, cx);
                        }
                    }
                }
                if reload_working_diff {
                    app.load_selected_working_detail(false, cx);
                }
                cx.notify();
                if run_followup && app.active_tab().map(|t| t.id) == Some(tab_id) {
                    app.refresh_active_tab_status(cx);
                }
            });
        })
        .detach();
    }

    /// Phase 2: Single-flight parallel refresh for branches, commits, worktrees, stashes, and branch diff.
    fn refresh_active_tab_secondary(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.full_refresh_in_flight {
            tab.full_refresh_pending = true;
            return;
        }
        tab.full_refresh_in_flight = true;
        tab.full_refresh_pending = false;
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let pref_base = tab.baseline_ref.clone();
        let cmp_override = match &tab.branch_diff_base {
            CompareBase::DefaultBaseline => None,
            CompareBase::Custom { ref_spec, .. } => Some(ref_spec.clone()),
        };
        let include_wt = tab.branch_diff_include_wt;
        let base_limit = tab.baseline_limit;
        let wt_paths: HashSet<String> = tab
            .status
            .staged
            .iter()
            .chain(tab.status.unstaged.iter())
            .map(|f| f.path.clone())
            .collect();
        let sink = self.log_sink.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    fetch_tab_secondary_refresh(
                        repo_path,
                        pref_base,
                        cmp_override,
                        include_wt,
                        base_limit,
                        wt_paths,
                        sink,
                    )
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                let is_active = app.active_tab().map(|t| t.id) == Some(tab_id);
                let mut run_followup = false;
                let mut reload_secondary_detail = false;
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.full_refresh_in_flight = false;
                    run_followup = tab.full_refresh_pending;
                    tab.full_refresh_pending = false;
                    match result {
                        Ok(payload) => {
                            tab.apply_secondary_refresh(payload);
                            if is_active && tab.view != ActiveView::LocalChanges {
                                reload_secondary_detail = true;
                            }
                        }
                        Err(e) => {
                            tab.loading = false;
                            tab.last_error = Some(e.to_string());
                            app.show_toast(format!("刷新失败: {e}"), true, cx);
                        }
                    }
                }
                app.persist_session();
                if reload_secondary_detail {
                    app.load_active_view_detail(false, cx);
                }
                cx.notify();
                if run_followup && app.active_tab().map(|t| t.id) == Some(tab_id) {
                    app.refresh_active_tab_secondary(cx);
                }
            });
        })
        .detach();
    }

    fn load_active_view_detail(&mut self, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        match tab.view.clone() {
            ActiveView::LocalChanges => self.load_selected_working_detail(force_preview, cx),
            ActiveView::BranchDiff => self.load_selected_branch_diff_content(force_preview, cx),
            ActiveView::Commits => self.load_selected_commit_detail(force_preview, cx),
            ActiveView::Stash(ref_str) => self.load_stash_detail(ref_str, force_preview, cx),
        }
    }

    fn load_selected_working_detail(&mut self, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let Some(sel) = tab.selected_working_file.clone() else {
            tab.working_diff = None;
            tab.working_diff_loading = false;
            return;
        };
        tab.working_diff_loading = true;
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;
        cx.notify();

        cx.spawn(async move |this, cx| {
            enum DetailOut {
                Diff(String, Result<DiffResult, String>),
                Conflict(String, Result<crate::git::types::ConflictFileData, String>),
            }

            let out = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    match sel {
                        SelectedWorkingFile::Conflict(p) => {
                            let res = load_conflict_file(&runner, &p).map_err(|e| e.to_string());
                            DetailOut::Conflict(p, res)
                        }
                        SelectedWorkingFile::Staged(p) => {
                            let res = load_working_file_diff(
                                &runner,
                                &p,
                                true,
                                false,
                                diff_opts,
                                force_preview,
                            )
                            .map_err(|e| e.to_string());
                            DetailOut::Diff(p, res)
                        }
                        SelectedWorkingFile::Unstaged { path, untracked } => {
                            let res = load_working_file_diff(
                                &runner,
                                &path,
                                false,
                                untracked,
                                diff_opts,
                                force_preview,
                            )
                            .map_err(|e| e.to_string());
                            DetailOut::Diff(path, res)
                        }
                    }
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.working_diff_loading = false;
                    match out {
                        DetailOut::Diff(_, Ok(d)) => {
                            tab.working_diff = Some(d);
                            tab.active_conflict = None;
                        }
                        DetailOut::Diff(p, Err(e)) => {
                            tab.working_diff = Some(DiffResult::Error {
                                path: p,
                                message: e,
                            });
                            tab.active_conflict = None;
                        }
                        DetailOut::Conflict(_, Ok(cf)) => {
                            tab.active_conflict = Some(cf);
                            tab.working_diff = None;
                        }
                        DetailOut::Conflict(p, Err(e)) => {
                            tab.active_conflict = None;
                            tab.working_diff = Some(DiffResult::Error {
                                path: p,
                                message: e,
                            });
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_selected_branch_diff_content(&mut self, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Some(compare_ref) = tab.effective_compare_ref() else {
            return;
        };
        let Some(file_path) = tab.selected_branch_diff_path.clone() else {
            if let Some(t) = self.active_tab_mut() {
                t.branch_diff_content = None;
            }
            return;
        };
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let include_wt = tab.branch_diff_include_wt;
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_branch_diff_file_content(
                        &runner,
                        &compare_ref,
                        include_wt,
                        &file_path,
                        diff_opts,
                        force_preview,
                    )
                    .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    if let Ok(d) = res {
                        tab.branch_diff_content = Some(d);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn reload_branch_diff_list(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Some(compare_ref) = tab.effective_compare_ref() else {
            return;
        };
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let include_wt = tab.branch_diff_include_wt;
        let wt_paths: HashSet<String> = tab
            .status
            .staged
            .iter()
            .chain(tab.status.unstaged.iter())
            .map(|f| f.path.clone())
            .collect();
        let sink = self.log_sink.clone();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_branch_diff_files(&runner, &compare_ref, include_wt, &wt_paths)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    match res {
                        Ok(files) => {
                            tab.branch_diff_files = files;
                            tab.selected_branch_diff_path =
                                tab.branch_diff_files.first().map(|f| f.path.clone());
                            tab.branch_diff_content = None;
                            if app.active_tab().map(|t| t.id) == Some(tab_id) {
                                app.load_selected_branch_diff_content(false, cx);
                            }
                        }
                        Err(e) => app.show_toast(e, true, cx),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Loads either single-commit detail OR Fork-style 2-commit comparison when 2 commits are selected.
    fn load_selected_commit_detail(&mut self, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.selected_commit_shas.is_empty() {
            return;
        }
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let file_idx = tab.selected_commit_file_idx;
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();

        // Determine if 2-commit comparison mode is active
        let compare_pair = if tab.selected_commit_shas.len() == 2 {
            let ordered: Vec<&str> = if let Some(results) = &tab.full_repo_search_results {
                results.iter().map(|c| c.sha.as_str()).collect()
            } else if tab.viewing_branch.is_some() {
                tab.viewing_branch_commits
                    .iter()
                    .map(|c| c.sha.as_str())
                    .collect()
            } else {
                tab.local_commits
                    .iter()
                    .chain(tab.baseline_commits.iter())
                    .map(|c| c.sha.as_str())
                    .collect()
            };
            let s0 = tab.selected_commit_shas[0].as_str();
            let s1 = tab.selected_commit_shas[1].as_str();
            let i0 = ordered.iter().position(|&s| s == s0).unwrap_or(0);
            let i1 = ordered.iter().position(|&s| s == s1).unwrap_or(1);
            // Smaller index is newer in newest-first commit list
            let (newer, older) = if i0 <= i1 {
                (s0.to_string(), s1.to_string())
            } else {
                (s1.to_string(), s0.to_string())
            };
            Some((older, newer))
        } else {
            None
        };
        let single_sha = tab.selected_commit_shas[0].clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    if let Some((older, newer)) = compare_pair {
                        let files = load_compare_commits_files(&runner, &older, &newer)
                            .map_err(|e| e.to_string())?;
                        let chosen = files.get(file_idx).or_else(|| files.first());
                        let diff = if let Some(f) = chosen {
                            load_compare_commits_file_diff(
                                &runner,
                                &older,
                                &newer,
                                &f.path,
                                diff_opts,
                                force_preview,
                            )
                            .ok()
                        } else {
                            None
                        };
                        Ok::<_, String>((files, diff, None))
                    } else {
                        let meta = load_commit_detail_meta(&runner, &single_sha).ok();
                        let files =
                            load_commit_files(&runner, &single_sha).map_err(|e| e.to_string())?;
                        let chosen = files.get(file_idx).or_else(|| files.first());
                        let diff = if let Some(f) = chosen {
                            load_commit_file_diff(
                                &runner,
                                &single_sha,
                                &f.path,
                                diff_opts,
                                force_preview,
                            )
                            .ok()
                        } else {
                            None
                        };
                        Ok::<_, String>((files, diff, meta))
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    if let Ok((files, diff, meta)) = res {
                        tab.commit_files = files;
                        if tab.selected_commit_file_idx >= tab.commit_files.len() {
                            tab.selected_commit_file_idx = 0;
                        }
                        tab.commit_file_diff = diff;
                        tab.commit_detail_meta = meta;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Lightweight single-file diff reload when switching files inside the SAME commit/pair.
    /// Avoids redundantly re-running `git show -s` and `git diff-tree` on every file click.
    fn load_selected_commit_file_diff_only(&mut self, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.selected_commit_shas.is_empty() {
            return;
        }
        let Some(file) = tab
            .commit_files
            .get(tab.selected_commit_file_idx)
            .or_else(|| tab.commit_files.first())
        else {
            return;
        };
        let file_path = file.path.clone();
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();

        let compare_pair = if tab.selected_commit_shas.len() == 2 {
            let ordered: Vec<&str> = if let Some(results) = &tab.full_repo_search_results {
                results.iter().map(|c| c.sha.as_str()).collect()
            } else if tab.viewing_branch.is_some() {
                tab.viewing_branch_commits
                    .iter()
                    .map(|c| c.sha.as_str())
                    .collect()
            } else {
                tab.local_commits
                    .iter()
                    .chain(tab.baseline_commits.iter())
                    .map(|c| c.sha.as_str())
                    .collect()
            };
            let s0 = tab.selected_commit_shas[0].as_str();
            let s1 = tab.selected_commit_shas[1].as_str();
            let i0 = ordered.iter().position(|&s| s == s0).unwrap_or(0);
            let i1 = ordered.iter().position(|&s| s == s1).unwrap_or(1);
            let (newer, older) = if i0 <= i1 {
                (s0.to_string(), s1.to_string())
            } else {
                (s1.to_string(), s0.to_string())
            };
            Some((older, newer))
        } else {
            None
        };
        let single_sha = tab.selected_commit_shas[0].clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;

        cx.spawn(async move |this, cx| {
            let diff = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    if let Some((older, newer)) = compare_pair {
                        load_compare_commits_file_diff(
                            &runner,
                            &older,
                            &newer,
                            &file_path,
                            diff_opts,
                            force_preview,
                        )
                        .ok()
                    } else {
                        load_commit_file_diff(
                            &runner,
                            &single_sha,
                            &file_path,
                            diff_opts,
                            force_preview,
                        )
                        .ok()
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.commit_file_diff = diff;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_stash_detail(&mut self, stash_ref: String, force_preview: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let file_idx = tab.selected_stash_file_idx;
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    let files =
                        load_stash_files(&runner, &stash_ref).map_err(|e| e.to_string())?;
                    let chosen = files.get(file_idx).or_else(|| files.first());
                    let diff = if let Some(f) = chosen {
                        load_stash_file_diff(&runner, &stash_ref, &f.path, diff_opts, force_preview)
                            .ok()
                    } else {
                        None
                    };
                    Ok::<_, String>((files, diff))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    if let Ok((files, diff)) = res {
                        tab.selected_stash_files = files;
                        if tab.selected_stash_file_idx >= tab.selected_stash_files.len() {
                            tab.selected_stash_file_idx = 0;
                        }
                        tab.stash_file_diff = diff;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_selected_stash_file_diff_only(
        &mut self,
        stash_ref: String,
        force_preview: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let Some(file) = tab
            .selected_stash_files
            .get(tab.selected_stash_file_idx)
            .or_else(|| tab.selected_stash_files.first())
        else {
            return;
        };
        let file_path = file.path.clone();
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        self.diff_load_seq = self.diff_load_seq.wrapping_add(1);
        let seq = self.diff_load_seq;

        cx.spawn(async move |this, cx| {
            let diff = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_stash_file_diff(&runner, &stash_ref, &file_path, diff_opts, force_preview)
                        .ok()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.diff_load_seq != seq {
                    return;
                }
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.stash_file_diff = diff;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // =========================================================================
    // Sidebar Branch Selection (Fork-Consistent!)
    // =========================================================================
    pub fn view_head_commits(&mut self, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            tab.viewing_branch = None;
            tab.viewing_branch_commits.clear();
            tab.view = ActiveView::Commits;
            if let Some(first) = tab
                .local_commits
                .first()
                .or_else(|| tab.baseline_commits.first())
            {
                tab.selected_commit_shas = vec![first.sha.clone()];
            }
            tab.selected_commit_file_idx = 0;
        }
        self.load_selected_commit_detail(false, cx);
        cx.notify();
    }

    pub fn select_branch_in_sidebar(
        &mut self,
        _kind: BranchKind,
        name: String,
        is_head: bool,
        cx: &mut Context<Self>,
    ) {
        if is_head {
            self.view_head_commits(cx);
            return;
        }
        self.reset_diff_scroll();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        tab.view = ActiveView::Commits;
        tab.viewing_branch = Some(name.clone());
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_ref_commits(&runner, &name, 60).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    match res {
                        Ok(commits) => {
                            tab.selected_commit_shas =
                                commits.first().map(|c| vec![c.sha.clone()]).unwrap_or_default();
                            tab.selected_commit_file_idx = 0;
                            tab.viewing_branch_commits = commits;
                            if app.active_tab().map(|t| t.id) == Some(tab_id) {
                                app.load_selected_commit_detail(false, cx);
                            }
                        }
                        Err(e) => app.show_toast(e, true, cx),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // =========================================================================
    // UI State Mutations
    // =========================================================================
    pub fn open_or_focus_repo_tab(&mut self, raw_path: PathBuf, cx: &mut Context<Self>) {
        let root = match discover_repo_root(&raw_path) {
            Ok(r) => r,
            Err(e) => {
                self.show_toast(e.to_string(), true, cx);
                return;
            }
        };
        self.session.record_recent_repo(root.clone());
        if let Some(idx) = self.tabs.iter().position(|t| same_path(&t.repo_path, &root)) {
            self.active_tab_idx = idx;
            self.persist_session();
            self.refresh_active_tab(cx);
            return;
        }
        let key = SessionConfig::repo_key(&root);
        let prefs = self.session.repo_prefs.get(&key);
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(RepoTabState::new(id, root, prefs));
        self.active_tab_idx = self.tabs.len() - 1;
        self.persist_session();
        self.refresh_active_tab(cx);
    }

    fn switch_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.tabs.len() && idx != self.active_tab_idx {
            self.active_tab_idx = idx;
            self.hovered_tab_idx = None;
            self.context_menu = None;
            self.theme_menu_open = false;
            self.focused_inline_input = None;
            self.reset_diff_scroll();
            self.persist_session();
            self.refresh_active_tab(cx);
        }
    }

    fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.active_tab_idx = 0;
        } else if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len() - 1;
        }
        self.persist_session();
        if !self.tabs.is_empty() {
            self.refresh_active_tab(cx);
        }
        cx.notify();
    }

    pub fn set_active_view(&mut self, view: ActiveView, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        let switched_to_changes = view == ActiveView::LocalChanges;
        if let Some(tab) = self.active_tab_mut() {
            tab.view = view;
            tab.selected_diff_lines.clear();
        }
        self.focused_inline_input = None;
        if switched_to_changes {
            self.refresh_active_tab_status(cx);
        }
        self.load_active_view_detail(false, cx);
        cx.notify();
    }

    pub fn open_stash_view(&mut self, stash_ref: String, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_stash_file_idx = 0;
            tab.view = ActiveView::Stash(stash_ref.clone());
        }
        self.load_stash_detail(stash_ref, false, cx);
        cx.notify();
    }

    pub fn set_diff_split_mode(&mut self, split: bool, cx: &mut Context<Self>) {
        self.diff_split_mode = split;
        self.diff_hscroll_x = 0.0;
        self.persist_session();
        cx.notify();
    }

    pub fn toggle_amend_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.amend_mode = !tab.amend_mode;
        }
        cx.notify();
    }

    pub fn toggle_staged_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.staged_expanded = !tab.staged_expanded;
        }
        cx.notify();
    }

    pub fn toggle_unstaged_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.unstaged_expanded = !tab.unstaged_expanded;
        }
        cx.notify();
    }

    pub fn set_history_search_scope(&mut self, scope: HistorySearchScope, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.history_search_scope = scope;
        }
        cx.notify();
    }

    pub fn focus_inline_input(
        &mut self,
        target: InlineInputTarget,
        select_all: bool,
        cx: &mut Context<Self>,
    ) {
        self.focused_inline_input = Some(target);
        if select_all {
            if let Some(f) = self.inline_input_buf_mut(target) {
                f.select_all();
            }
        }
        cx.notify();
    }

    pub fn select_all_active_modal_text(&mut self, cx: &mut Context<Self>) {
        if let Some(f) = self.active_modal_text_mut() {
            f.select_all();
            cx.notify();
        }
    }

    pub fn run_full_repo_commit_search(&mut self, cx: &mut Context<Self>) {
        let sink = self.log_sink.clone();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let q = tab.history_filter.as_str().trim().to_string();
        if q.is_empty() {
            self.clear_full_repo_commit_search(cx);
            return;
        }
        let kind = tab.history_search_scope.to_repo_search_kind();
        let tab_id = tab.id;
        let repo_path = tab.repo_path.clone();
        tab.full_repo_search_query = Some(q.clone());
        tab.full_repo_search_loading = true;
        tab.full_repo_search_results = Some(Vec::new());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    search_repo_commits(&runner, &q, kind, 60).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(tab) = app.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.full_repo_search_loading = false;
                    match res {
                        Ok(commits) => {
                            tab.selected_commit_shas =
                                commits.first().map(|c| vec![c.sha.clone()]).unwrap_or_default();
                            tab.selected_commit_file_idx = 0;
                            tab.full_repo_search_results = Some(commits);
                            if app.active_tab().map(|t| t.id) == Some(tab_id) {
                                app.load_selected_commit_detail(false, cx);
                            }
                        }
                        Err(e) => {
                            tab.full_repo_search_results = None;
                            tab.full_repo_search_query = None;
                            app.show_toast(e, true, cx);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn clear_full_repo_commit_search(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.full_repo_search_results = None;
            tab.full_repo_search_query = None;
            tab.full_repo_search_loading = false;
            tab.history_filter.clear();
            tab.history_filter_applied.clear();
        }
        cx.notify();
    }

    pub fn open_history_search_scope_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let cur = self
            .active_tab()
            .map(|t| t.history_search_scope)
            .unwrap_or(HistorySearchScope::All);
        let scopes = [
            (HistorySearchScope::All, "全部（信息 / 作者 / SHA）"),
            (HistorySearchScope::Message, "仅提交信息"),
            (HistorySearchScope::Author, "仅作者"),
            (HistorySearchScope::Sha, "仅 SHA"),
            (HistorySearchScope::Content, "代码内容 (-S · 回车全库搜)"),
        ];
        let items = scopes
            .into_iter()
            .map(|(sc, text)| ContextMenuItem::Item {
                label: if sc == cur {
                    format!("✓ {text}")
                } else {
                    format!("   {text}")
                },
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::SetHistorySearchScope(sc),
            })
            .collect();

        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn toggle_local_branches_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.local_branches_expanded = !tab.local_branches_expanded;
        }
        cx.notify();
    }

    pub fn toggle_remote_branches_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.remote_branches_expanded = !tab.remote_branches_expanded;
        }
        cx.notify();
    }

    pub fn toggle_worktrees_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.worktrees_expanded = !tab.worktrees_expanded;
        }
        cx.notify();
    }

    pub fn toggle_stashes_expanded(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.stashes_expanded = !tab.stashes_expanded;
        }
        cx.notify();
    }

    pub fn toggle_pin_branch(&mut self, kind: BranchKind, name: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let list = match kind {
                BranchKind::Local => &mut tab.pinned_local,
                BranchKind::Remote => &mut tab.pinned_remote,
            };
            if let Some(pos) = list.iter().position(|x| x == &name) {
                list.remove(pos);
            } else {
                list.push(name);
            }
        }
        self.persist_session();
        cx.notify();
    }

    pub fn select_working_file(&mut self, sel: SelectedWorkingFile, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_working_file = Some(sel);
            tab.selected_diff_lines.clear();
        }
        self.load_selected_working_detail(false, cx);
        cx.notify();
    }

    pub fn is_dragging_diff_selection(&self) -> bool {
        self.diff_selecting
    }

    pub fn begin_diff_line_selection(
        &mut self,
        h_idx: usize,
        l_idx: usize,
        is_editable: bool,
        shift: bool,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) {
        self.diff_selecting = true;
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let key = (h_idx, l_idx);
        if shift {
            if let Some(anchor) = tab.diff_selection_anchor {
                select_diff_range_in_tab(tab, anchor, key, is_editable);
            } else {
                let set = if is_editable {
                    &mut tab.selected_diff_lines
                } else {
                    &mut tab.readonly_selected_lines
                };
                set.insert(key);
                tab.diff_selection_anchor = Some(key);
            }
        } else if ctrl {
            let set = if is_editable {
                &mut tab.selected_diff_lines
            } else {
                &mut tab.readonly_selected_lines
            };
            if !set.remove(&key) {
                set.insert(key);
            }
            tab.diff_selection_anchor = Some(key);
        } else {
            let set = if is_editable {
                &mut tab.selected_diff_lines
            } else {
                &mut tab.readonly_selected_lines
            };
            if set.len() == 1 && set.contains(&key) {
                set.clear();
                tab.diff_selection_anchor = None;
                self.diff_selecting = false;
            } else {
                set.clear();
                set.insert(key);
                tab.diff_selection_anchor = Some(key);
            }
        }
        cx.notify();
    }

    pub fn extend_diff_line_selection(
        &mut self,
        h_idx: usize,
        l_idx: usize,
        is_editable: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.diff_selecting || self.last_drag_diff_line == Some((h_idx, l_idx)) {
            return;
        }
        self.last_drag_diff_line = Some((h_idx, l_idx));
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if let Some(anchor) = tab.diff_selection_anchor {
            select_diff_range_in_tab(tab, anchor, (h_idx, l_idx), is_editable);
            cx.notify();
        }
    }

    pub fn open_diff_context_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let sel_count = self
            .active_tab()
            .map(|t| match &t.view {
                ActiveView::LocalChanges => t.selected_diff_lines.len(),
                _ => t.readonly_selected_lines.len(),
            })
            .unwrap_or(0);
        let mut items = Vec::new();
        if sel_count > 0 {
            items.push(ContextMenuItem::Item {
                label: format!("复制选中的 {sel_count} 行"),
                shortcut: Some(if cfg!(target_os = "macos") {
                    "⌘C"
                } else {
                    "Ctrl+C"
                }),
                danger: false,
                disabled: false,
                action: MenuAction::CopyDiffSelection,
            });
        }
        items.push(ContextMenuItem::Item {
            label: "复制整个文件 Diff 内容".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::CopyDiffAll,
        });
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn copy_active_diff_selection(&mut self, cx: &mut Context<Self>) {
        self.copy_active_diff(false, cx);
    }

    pub fn copy_active_diff(&mut self, copy_all: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let (diff, sel_set) = match &tab.view {
            ActiveView::LocalChanges => (tab.working_diff.as_ref(), &tab.selected_diff_lines),
            ActiveView::BranchDiff => (tab.branch_diff_content.as_ref(), &tab.readonly_selected_lines),
            ActiveView::Commits => (tab.commit_file_diff.as_ref(), &tab.readonly_selected_lines),
            ActiveView::Stash(_) => (tab.stash_file_diff.as_ref(), &tab.readonly_selected_lines),
        };
        let Some(DiffResult::Ready { hunks, .. }) = diff else {
            return;
        };

        let mut lines_out: Vec<String> = Vec::new();
        let copy_selected = !copy_all && !sel_set.is_empty();
        for (hi, h) in hunks.iter().enumerate() {
            for (li, l) in h.lines.iter().enumerate() {
                if !copy_selected || sel_set.contains(&(hi, li)) {
                    lines_out.push(l.text.clone());
                }
            }
        }
        if lines_out.is_empty() {
            return;
        }
        let count = lines_out.len();
        cx.write_to_clipboard(ClipboardItem::new_string(lines_out.join("\n")));
        if copy_selected {
            self.show_toast(format!("已复制 {count} 行代码"), false, cx);
        } else {
            self.show_toast(format!("已复制全部 {count} 行 Diff 内容"), false, cx);
        }
    }

    pub fn force_preview_active_diff(&mut self, _path: &str, cx: &mut Context<Self>) {
        self.load_active_view_detail(true, cx);
    }

    pub fn select_branch_diff_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_branch_diff_path = Some(path);
        }
        self.load_selected_branch_diff_content(false, cx);
        cx.notify();
    }

    pub fn set_branch_diff_base(&mut self, base: CompareBase, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.branch_diff_base = base;
            tab.view = ActiveView::BranchDiff;
        }
        self.reload_branch_diff_list(cx);
        cx.notify();
    }

    pub fn set_branch_diff_include_wt(&mut self, include_wt: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.branch_diff_include_wt = include_wt;
        }
        self.reload_branch_diff_list(cx);
        cx.notify();
    }

    pub fn select_commit_row(
        &mut self,
        sha: String,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            let ordered: Vec<String> = if tab.viewing_branch.is_some() {
                tab.viewing_branch_commits
                    .iter()
                    .map(|c| c.sha.clone())
                    .collect()
            } else {
                tab.local_commits
                    .iter()
                    .chain(tab.baseline_commits.iter())
                    .map(|c| c.sha.clone())
                    .collect()
            };

            if ctrl {
                if let Some(pos) = tab.selected_commit_shas.iter().position(|s| s == &sha) {
                    if tab.selected_commit_shas.len() > 1 {
                        tab.selected_commit_shas.remove(pos);
                    }
                } else {
                    tab.selected_commit_shas.push(sha);
                }
            } else if shift && !tab.selected_commit_shas.is_empty() {
                let anchor = &tab.selected_commit_shas[0];
                if let (Some(a), Some(b)) = (
                    ordered.iter().position(|s| s == anchor),
                    ordered.iter().position(|s| s == &sha),
                ) {
                    let (start, end) = if a < b { (a, b) } else { (b, a) };
                    tab.selected_commit_shas = ordered[start..=end].to_vec();
                }
            } else {
                tab.selected_commit_shas = vec![sha];
            }
            tab.selected_commit_file_idx = 0;
        }
        self.load_selected_commit_detail(false, cx);
        cx.notify();
    }

    pub fn select_commit_file(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_commit_file_idx = idx;
        }
        self.load_selected_commit_file_diff_only(false, cx);
        cx.notify();
    }

    pub fn select_stash_file(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.reset_diff_scroll();
        let stash_ref = self.active_tab_mut().and_then(|tab| {
            tab.selected_stash_file_idx = idx;
            match &tab.view {
                ActiveView::Stash(r) => Some(r.clone()),
                _ => None,
            }
        });
        if let Some(r) = stash_ref {
            self.load_selected_stash_file_diff_only(r, false, cx);
        }
        cx.notify();
    }

    pub fn resolve_conflict_block(
        &mut self,
        block_id: usize,
        res: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(cf) = tab.active_conflict.as_mut() {
                for seg in &mut cf.segments {
                    if let ConflictSegment::Conflict(blk) = seg {
                        if blk.id == block_id {
                            blk.resolution = Some(res.clone());
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn resolve_all_conflicts(&mut self, res: ConflictResolution, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(cf) = tab.active_conflict.as_mut() {
                for seg in &mut cf.segments {
                    if let ConflictSegment::Conflict(blk) = seg {
                        blk.resolution = Some(res.clone());
                    }
                }
            }
        }
        cx.notify();
    }

    // =========================================================================
    // Fork Batch Interactive Rebase Sheet Controls
    // =========================================================================
    pub fn open_interactive_rebase_modal(
        &mut self,
        onto_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.local_commits.is_empty() {
            self.show_toast("当前分支没有领先于基线的本地提交可编排", true, cx);
            return;
        }
        let base_label = onto_override
            .clone()
            .or_else(|| tab.baseline_ref.clone())
            .unwrap_or_else(|| "BASE".to_string());
        let oldest = tab.local_commits.last().unwrap().sha.clone();
        let base_target = onto_override.unwrap_or_else(|| format!("{oldest}^"));

        // Oldest -> Newest order matching git-rebase-todo execution order
        let entries: Vec<InteractiveRebaseEntry> = tab
            .local_commits
            .iter()
            .rev()
            .map(|c| InteractiveRebaseEntry {
                sha: c.sha.clone(),
                short_sha: c.short_sha.clone(),
                title: c.title.clone(),
                action: InteractiveRebaseAction::Pick,
                custom_message: None,
            })
            .collect();

        self.modal = Some(ActiveModal::InteractiveRebase {
            base_label,
            base_target,
            entries,
            selected_idx: 0,
            editing_message: false,
            message_field: TextField::default(),
        });
        cx.notify();
    }

    /// Fork-style Interactive Rebase starting from ANY historical commit on the current branch
    /// (works even when all commits are already pushed / `local_commits` is empty).
    pub fn open_interactive_rebase_from_commit(
        &mut self,
        target_sha: String,
        short_sha: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_rebase_entries_from_commit(&runner, &target_sha, &short_sha)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| match res {
                Ok((base_label, base_target, entries)) => {
                    app.modal = Some(ActiveModal::InteractiveRebase {
                        base_label,
                        base_target,
                        entries,
                        selected_idx: 0,
                        editing_message: false,
                        message_field: TextField::default(),
                    });
                    cx.notify();
                }
                Err(e) => app.show_toast(e, true, cx),
            });
        })
        .detach();
    }

    pub fn irebase_select(&mut self, idx: usize, edit_msg: bool, cx: &mut Context<Self>) {
        if let Some(ActiveModal::InteractiveRebase {
            selected_idx,
            editing_message,
            message_field,
            entries,
            ..
        }) = self.modal.as_mut()
        {
            if idx < entries.len() {
                *selected_idx = idx;
                *editing_message = edit_msg;
                let text = entries[idx]
                    .custom_message
                    .clone()
                    .unwrap_or_else(|| entries[idx].title.clone());
                if edit_msg && entries[idx].custom_message.is_none() {
                    entries[idx].custom_message = Some(text.clone());
                }
                message_field.set_text(text);
            }
        }
        cx.notify();
    }

    pub fn irebase_set_action(
        &mut self,
        idx: usize,
        action: InteractiveRebaseAction,
        cx: &mut Context<Self>,
    ) {
        if let Some(ActiveModal::InteractiveRebase {
            entries,
            selected_idx,
            editing_message,
            message_field,
            ..
        }) = self.modal.as_mut()
        {
            if let Some(e) = entries.get_mut(idx) {
                e.action = action;
                *selected_idx = idx;
                if matches!(
                    action,
                    InteractiveRebaseAction::Reword | InteractiveRebaseAction::Squash
                ) {
                    if e.custom_message.is_none() {
                        e.custom_message = Some(e.title.clone());
                    }
                    message_field.set_text(
                        e.custom_message
                            .clone()
                            .unwrap_or_else(|| e.title.clone()),
                    );
                } else {
                    *editing_message = false;
                }
            }
        }
        cx.notify();
    }

    pub fn irebase_cycle_action(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(ActiveModal::InteractiveRebase { entries, .. }) = self.modal.as_mut() {
            if let Some(e) = entries.get(idx) {
                let next = e.action.cycle();
                self.irebase_set_action(idx, next, cx);
            }
        }
    }

    pub fn irebase_move(&mut self, idx: usize, delta: isize, cx: &mut Context<Self>) {
        if let Some(ActiveModal::InteractiveRebase {
            entries,
            selected_idx,
            ..
        }) = self.modal.as_mut()
        {
            let target = idx as isize + delta;
            if target >= 0 && (target as usize) < entries.len() {
                entries.swap(idx, target as usize);
                *selected_idx = target as usize;
            }
        }
        cx.notify();
    }

    // =========================================================================
    // Context Menus & Modals
    // =========================================================================
    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        cx.notify();
    }

    pub fn open_command_palette(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.focused_inline_input = None;
        self.modal = Some(ActiveModal::CommandPalette {
            query: TextField::default(),
        });
        cx.notify();
    }

    pub fn open_repo_modal(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.focused_inline_input = None;
        self.modal = Some(ActiveModal::OpenRepo {
            filter: TextField::default(),
        });
        cx.notify();
    }

    pub fn open_branch_search_modal(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.modal = Some(ActiveModal::BranchSearch {
            query: TextField::default(),
        });
        cx.notify();
    }

    pub fn open_new_branch_modal(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        let default_base = base.unwrap_or_else(|| {
            self.active_tab()
                .and_then(|t| t.baseline_ref.clone())
                .unwrap_or_else(|| "HEAD".to_string())
        });
        self.modal = Some(ActiveModal::NewBranch {
            name: TextField::default(),
            base: TextField::new(default_base),
            pin: true,
            active_field: 0,
            popover_open: false,
        });
        cx.notify();
    }

    pub fn open_new_worktree_modal(&mut self, base: Option<String>, cx: &mut Context<Self>) {
        let default_base = base.unwrap_or_else(|| {
            self.active_tab()
                .and_then(|t| t.baseline_ref.clone())
                .unwrap_or_else(|| "HEAD".to_string())
        });
        self.modal = Some(ActiveModal::NewWorktree {
            branch: TextField::default(),
            base: TextField::new(default_base),
            active_field: 0,
            popover_open: false,
        });
        cx.notify();
    }

    pub fn open_rename_branch_modal(&mut self, old_name: String, cx: &mut Context<Self>) {
        let mut field = TextField::new(old_name.clone());
        field.select_all();
        self.modal = Some(ActiveModal::RenameBranch {
            old_name,
            new_name: field,
        });
        cx.notify();
    }

    pub fn open_create_tag_modal(&mut self, sha: String, short_sha: String, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::CreateTag {
            target_sha: sha,
            target_short: short_sha,
            name: TextField::default(),
            message: TextField::default(),
            active_field: 0,
        });
        cx.notify();
    }

    pub fn open_repo_health_modal(&mut self, cx: &mut Context<Self>) {
        let Some(health) = self.active_tab().map(|t| t.status.health.clone()) else {
            return;
        };
        self.modal = Some(ActiveModal::RepoHealth { health });
        cx.notify();
    }

    pub fn open_new_stash_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::NewStash {
            message: TextField::default(),
            keep_index: false,
        });
        cx.notify();
    }

    pub fn open_compare_base_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::CompareBasePicker {
            ref_input: TextField::default(),
        });
        cx.notify();
    }

    pub fn open_cherry_pick_modal(&mut self, cx: &mut Context<Self>) {
        self.modal = Some(ActiveModal::CherryPick {
            sha_input: TextField::default(),
            candidates: Vec::new(),
        });
        cx.notify();

        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_other_branch_commits(&runner, 25).unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(ActiveModal::CherryPick { candidates, .. }) = app.modal.as_mut() {
                    *candidates = list;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn prompt_confirm(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        danger: bool,
        action: MenuAction,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.modal = Some(ActiveModal::Confirm {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            danger,
            action,
        });
        cx.notify();
    }

    pub fn prompt_hard_reset(&mut self, target_ref: String, label: String, cx: &mut Context<Self>) {
        self.prompt_confirm(
            "确认执行 Hard Reset",
            format!(
                "确定要将当前分支 Hard Reset 到 {label} 吗？\n所有未提交的工作区与暂存区改动将被永久丢弃。"
            ),
            "确认 Hard Reset",
            true,
            MenuAction::ResetToCommit(target_ref, ResetMode::Hard),
            cx,
        );
    }

    pub fn open_reflog_modal(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        self.modal = Some(ActiveModal::Reflog {
            entries: Vec::new(),
            loading: true,
        });
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_reflog(&runner, 40).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(ActiveModal::Reflog { entries, loading }) = app.modal.as_mut() {
                    *loading = false;
                    match res {
                        Ok(list) => *entries = list,
                        Err(e) => app.show_toast(e, true, cx),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_file_history_modal(
        &mut self,
        file_path: String,
        initial_tab: FileInspectorTab,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        self.modal = Some(ActiveModal::FileHistory {
            path: file_path.clone(),
            mode: initial_tab,
            commits: Vec::new(),
            selected_idx: 0,
            diff: None,
            blame: Vec::new(),
            loading: true,
        });
        cx.notify();

        cx.spawn(async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    let commits = load_file_history(&runner, &file_path, 60).unwrap_or_default();
                    let first_diff = commits.first().and_then(|c| {
                        load_commit_file_diff(&runner, &c.sha, &file_path, diff_opts, false).ok()
                    });
                    let blame = if initial_tab == FileInspectorTab::Blame {
                        load_file_blame(&runner, &file_path, 1500).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (commits, first_diff, blame)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(ActiveModal::FileHistory {
                    commits,
                    diff,
                    blame,
                    loading,
                    ..
                }) = app.modal.as_mut()
                {
                    *commits = out.0;
                    *diff = out.1;
                    *blame = out.2;
                    *loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn switch_file_inspector_tab(&mut self, target: FileInspectorTab, cx: &mut Context<Self>) {
        let mut need_blame_path: Option<String> = None;
        if let Some(ActiveModal::FileHistory {
            path,
            mode,
            blame,
            loading,
            ..
        }) = self.modal.as_mut()
        {
            *mode = target;
            if target == FileInspectorTab::Blame && blame.is_empty() {
                *loading = true;
                need_blame_path = Some(path.clone());
            }
        }
        cx.notify();

        if let Some(file_path) = need_blame_path {
            let Some(tab) = self.active_tab() else {
                return;
            };
            let repo_path = tab.repo_path.clone();
            let sink = self.log_sink.clone();
            cx.spawn(async move |this, cx| {
                let rows = cx
                    .background_executor()
                    .spawn(async move {
                        let runner = GitRunner::new(&repo_path, Some(sink));
                        load_file_blame(&runner, &file_path, 1500).unwrap_or_default()
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if let Some(ActiveModal::FileHistory { blame, loading, .. }) =
                        app.modal.as_mut()
                    {
                        *blame = rows;
                        *loading = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub fn select_file_history_commit(&mut self, idx: usize, cx: &mut Context<Self>) {
        let target_info = match self.modal.as_mut() {
            Some(ActiveModal::FileHistory {
                path,
                commits,
                selected_idx,
                ..
            }) => {
                *selected_idx = idx;
                commits
                    .get(idx)
                    .map(|c| (path.clone(), c.sha.clone()))
            }
            _ => None,
        };
        cx.notify();
        let Some((file_path, sha)) = target_info else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let diff_opts = self.diff_options();
        let sink = self.log_sink.clone();
        cx.spawn(async move |this, cx| {
            let d = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink));
                    load_commit_file_diff(&runner, &sha, &file_path, diff_opts, false).ok()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(ActiveModal::FileHistory { diff, .. }) = app.modal.as_mut() {
                    *diff = d;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn set_modal_active_field(&mut self, idx: usize, cx: &mut Context<Self>) {
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch {
                active_field,
                popover_open,
                ..
            })
            | Some(ActiveModal::NewWorktree {
                active_field,
                popover_open,
                ..
            }) => {
                *active_field = idx;
                if idx != 1 {
                    *popover_open = false;
                }
            }
            Some(ActiveModal::CreateTag { active_field, .. }) => *active_field = idx,
            _ => {}
        }
        cx.notify();
    }

    pub fn open_or_toggle_modal_start_point_popover(
        &mut self,
        select_all: bool,
        cx: &mut Context<Self>,
    ) {
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch {
                base,
                active_field,
                popover_open,
                ..
            })
            | Some(ActiveModal::NewWorktree {
                base,
                active_field,
                popover_open,
                ..
            }) => {
                if select_all {
                    *active_field = 1;
                    *popover_open = true;
                    base.select_all();
                } else if *active_field == 1 {
                    *popover_open = !*popover_open;
                } else {
                    *active_field = 1;
                    *popover_open = true;
                }
                cx.notify();
            }
            _ => {}
        }
    }

    pub fn dismiss_modal_popovers(&mut self, cx: &mut Context<Self>) {
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch { popover_open, .. })
            | Some(ActiveModal::NewWorktree { popover_open, .. }) => {
                if *popover_open {
                    *popover_open = false;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub fn set_modal_base_ref(&mut self, ref_name: String, cx: &mut Context<Self>) {
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch {
                base,
                active_field,
                popover_open,
                ..
            })
            | Some(ActiveModal::NewWorktree {
                base,
                active_field,
                popover_open,
                ..
            }) => {
                base.set_text(ref_name);
                *active_field = 0;
                *popover_open = false;
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn toggle_modal_bool(&mut self, cx: &mut Context<Self>) {
        match self.modal.as_mut() {
            Some(ActiveModal::NewBranch { pin, .. }) => *pin = !*pin,
            Some(ActiveModal::NewStash { keep_index, .. }) => *keep_index = !*keep_index,
            _ => {}
        }
        cx.notify();
    }

    pub fn open_branch_context_menu(
        &mut self,
        pos: Point<Pixels>,
        kind: BranchKind,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let is_pinned = match kind {
            BranchKind::Local => tab.pinned_local.contains(&name),
            BranchKind::Remote => tab.pinned_remote.contains(&name),
        };
        let base_ref = tab.baseline_ref.clone();
        let cur_branch = tab.status.head_branch.clone().unwrap_or_default();
        let is_head = kind == BranchKind::Local && cur_branch == name;

        let mut items = Vec::new();
        match kind {
            BranchKind::Local => {
                if !is_head {
                    items.push(ContextMenuItem::Item {
                        label: format!("Checkout {name}"),
                        shortcut: Some("双击"),
                        danger: false,
                        disabled: false,
                        action: MenuAction::CheckoutBranch(name.clone()),
                    });
                    items.push(ContextMenuItem::Separator);
                }
                items.push(ContextMenuItem::Item {
                    label: format!("Push {name} (--force-with-lease)"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::PushBranch(name.clone()),
                });
                if is_head {
                    if let Some(base) = base_ref {
                        items.push(ContextMenuItem::Item {
                            label: format!("Rebase '{name}' onto {base}"),
                            shortcut: None,
                            danger: false,
                            disabled: false,
                            action: MenuAction::RebaseOnto(base.clone()),
                        });
                        items.push(ContextMenuItem::Item {
                            label: format!("Interactive Rebase onto {base}…"),
                            shortcut: None,
                            danger: false,
                            disabled: tab.local_commits.is_empty(),
                            action: MenuAction::OpenInteractiveRebase(Some(base)),
                        });
                    }
                } else {
                    items.push(ContextMenuItem::Item {
                        label: format!("Rebase '{cur_branch}' onto {name}"),
                        shortcut: None,
                        danger: false,
                        disabled: false,
                        action: MenuAction::RebaseOnto(name.clone()),
                    });
                    items.push(ContextMenuItem::Item {
                        label: format!("Merge '{name}' 到当前分支"),
                        shortcut: None,
                        danger: false,
                        disabled: false,
                        action: MenuAction::MergeBranch(name.clone(), false),
                    });
                    items.push(ContextMenuItem::Item {
                        label: format!("Fast-Forward Merge '{name}' (--ff-only)"),
                        shortcut: None,
                        danger: false,
                        disabled: false,
                        action: MenuAction::MergeBranch(name.clone(), true),
                    });
                    items.push(ContextMenuItem::Item {
                        label: format!("对比当前分支 vs {name} (Branch Diff)"),
                        shortcut: None,
                        danger: false,
                        disabled: false,
                        action: MenuAction::CompareBranchDiffAgainst(CompareBase::Custom {
                            ref_spec: name.clone(),
                            label: name.clone(),
                            title: Some(format!("Local branch {name}")),
                        }),
                    });
                }
                items.push(ContextMenuItem::Separator);
                items.push(ContextMenuItem::Item {
                    label: if is_pinned {
                        "取消 Pin".to_string()
                    } else {
                        "Pin 到 Branches 顶部".to_string()
                    },
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::TogglePinBranch(BranchKind::Local, name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("基于 {name} 新建分支…"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::OpenNewBranch(Some(name.clone())),
                });
                items.push(ContextMenuItem::Item {
                    label: "重命名分支…".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::OpenRenameBranch(name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: "复制分支名".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::CopyText(name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("删除本地分支 {name}"),
                    shortcut: None,
                    danger: true,
                    disabled: is_head,
                    action: MenuAction::DeleteLocalBranch(name),
                });
            }
            BranchKind::Remote => {
                items.push(ContextMenuItem::Item {
                    label: format!("Fetch {}", name.replace('/', " ")),
                    shortcut: Some("双击"),
                    danger: false,
                    disabled: false,
                    action: MenuAction::FetchRemoteRef(name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: "Fetch All & Prune (清理已删远端分支)".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::FetchPruneAll,
                });
                items.push(ContextMenuItem::Item {
                    label: format!("Rebase '{cur_branch}' onto {name}"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::RebaseOnto(name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("Interactive Rebase onto {name}…"),
                    shortcut: None,
                    danger: false,
                    disabled: tab.local_commits.is_empty(),
                    action: MenuAction::OpenInteractiveRebase(Some(name.clone())),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("Merge '{name}' 到当前分支"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::MergeBranch(name.clone(), false),
                });
                items.push(ContextMenuItem::Separator);
                let compare_action = if base_ref.as_deref() == Some(name.as_str()) {
                    CompareBase::DefaultBaseline
                } else {
                    CompareBase::Custom {
                        ref_spec: name.clone(),
                        label: name.clone(),
                        title: Some(format!("Remote branch {name}")),
                    }
                };
                items.push(ContextMenuItem::Item {
                    label: format!("查看相对 {name} 的 Branch Diff"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::CompareBranchDiffAgainst(compare_action),
                });
                if base_ref.as_deref() != Some(name.as_str()) {
                    items.push(ContextMenuItem::Item {
                        label: format!("设为默认基线 ({name})"),
                        shortcut: None,
                        danger: false,
                        disabled: false,
                        action: MenuAction::SetBaseline(name.clone()),
                    });
                }
                items.push(ContextMenuItem::Separator);
                items.push(ContextMenuItem::Item {
                    label: if is_pinned {
                        "取消 Pin".to_string()
                    } else {
                        "Pin 到 Branches 顶部".to_string()
                    },
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::TogglePinBranch(BranchKind::Remote, name.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("基于 {name} 新建分支…"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::OpenNewBranch(Some(name.clone())),
                });
                items.push(ContextMenuItem::Item {
                    label: format!("基于 {name} 新建 Worktree…"),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::OpenNewWorktree(Some(name.clone())),
                });
                items.push(ContextMenuItem::Item {
                    label: "复制分支名".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::CopyText(name),
                });
            }
        }

        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_commit_context_menu(
        &mut self,
        pos: Point<Pixels>,
        sha: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.active_tab_mut() {
            if !tab.selected_commit_shas.contains(&sha) {
                tab.selected_commit_shas = vec![sha.clone()];
            }
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let clicked = tab
            .full_repo_search_results
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .chain(tab.viewing_branch_commits.iter())
            .chain(tab.local_commits.iter())
            .chain(tab.baseline_commits.iter())
            .find(|c| c.sha == sha)
            .cloned();
        let Some(c) = clicked else {
            return;
        };

        let selected_local: Vec<usize> = tab
            .selected_commit_shas
            .iter()
            .filter_map(|s| tab.local_commits.iter().position(|lc| &lc.sha == s))
            .collect();
        let all_local = tab.viewing_branch.is_none()
            && !selected_local.is_empty()
            && selected_local.len() == tab.selected_commit_shas.len();

        let mut items = Vec::new();
        if all_local {
            items.push(ContextMenuItem::Item {
                label: "Interactive Rebase 批量编排…".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenInteractiveRebase(None),
            });
            items.push(ContextMenuItem::Separator);
            if selected_local.len() >= 2 {
                items.push(ContextMenuItem::Item {
                    label: format!("Squash 选中的 {} 条提交", selected_local.len()),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::SquashSelected,
                });
            } else if selected_local[0] + 1 < tab.local_commits.len() {
                items.push(ContextMenuItem::Item {
                    label: "Squash 合并到上一条提交".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::SquashSelected,
                });
            }
            if selected_local.len() == 1 {
                let idx = selected_local[0];
                items.push(ContextMenuItem::Item {
                    label: "Reword 修改提交信息…".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: false,
                    action: MenuAction::OpenReword(sha.clone()),
                });
                items.push(ContextMenuItem::Item {
                    label: "上移顺序 (Move Up)".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: idx == 0,
                    action: MenuAction::MoveCommit(sha.clone(), -1),
                });
                items.push(ContextMenuItem::Item {
                    label: "下移顺序 (Move Down)".to_string(),
                    shortcut: None,
                    danger: false,
                    disabled: idx + 1 >= tab.local_commits.len(),
                    action: MenuAction::MoveCommit(sha.clone(), 1),
                });
            }
            items.push(ContextMenuItem::Item {
                label: format!("Drop 丢弃 {} 条提交", selected_local.len()),
                shortcut: None,
                danger: true,
                disabled: false,
                action: MenuAction::DropSelected,
            });
            items.push(ContextMenuItem::Separator);
        }

        if !all_local && tab.viewing_branch.is_none() {
            items.push(ContextMenuItem::Item {
                label: format!("Interactive Rebase 从 {} 起批量编排…", c.short_sha),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenInteractiveRebaseFromCommit(
                    c.sha.clone(),
                    c.short_sha.clone(),
                ),
            });
            items.push(ContextMenuItem::Separator);
        }

        if !c.is_local {
            items.push(ContextMenuItem::Item {
                label: format!("Rebase 当前分支 onto {}", c.short_sha),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::RebaseOnto(c.sha.clone()),
            });
            items.push(ContextMenuItem::Item {
                label: format!("Cherry-pick {} 到当前分支", c.short_sha),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::CherryPickSha(c.sha.clone()),
            });
            items.push(ContextMenuItem::Separator);
        }

        items.push(ContextMenuItem::Item {
            label: format!("Revert 提交 {}", c.short_sha),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::RevertCommit(c.sha.clone()),
        });
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Item {
            label: format!("Reset 当前分支到 {} (Soft · 保留暂存)", c.short_sha),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::ResetToCommit(c.sha.clone(), ResetMode::Soft),
        });
        items.push(ContextMenuItem::Item {
            label: format!("Reset 当前分支到 {} (Mixed · 保留工作区)", c.short_sha),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::ResetToCommit(c.sha.clone(), ResetMode::Mixed),
        });
        items.push(ContextMenuItem::Item {
            label: format!("Reset 当前分支到 {} (Hard · 丢弃全部改动)…", c.short_sha),
            shortcut: None,
            danger: true,
            disabled: false,
            action: MenuAction::PromptHardReset(c.sha.clone(), c.short_sha.clone()),
        });
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Item {
            label: "以此提交为基准对比当前分支 (Branch Diff)".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::CompareBranchDiffAgainst(CompareBase::Custom {
                ref_spec: c.sha.clone(),
                label: c.short_sha.clone(),
                title: Some(c.title.clone()),
            }),
        });
        items.push(ContextMenuItem::Item {
            label: format!("在此提交创建 Tag…"),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::OpenCreateTag(c.sha.clone(), c.short_sha.clone()),
        });
        items.push(ContextMenuItem::Item {
            label: "导出为 .patch 文件…".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::ExportCommitPatch(c.sha.clone(), c.short_sha.clone()),
        });
        items.push(ContextMenuItem::Item {
            label: format!("复制 Commit SHA ({})", c.short_sha),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::CopyText(c.sha),
        });

        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_worktree_context_menu(
        &mut self,
        pos: Point<Pixels>,
        wt: WorktreeInfo,
        cx: &mut Context<Self>,
    ) {
        let is_current = self
            .active_tab()
            .map(|t| same_path(&t.repo_path, &wt.path))
            .unwrap_or(false);
        let items = vec![
            ContextMenuItem::Item {
                label: "在新 Tab 打开 / 切换".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenWorktreeTab(wt.path.clone()),
            },
            ContextMenuItem::Item {
                label: "复制目录路径".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::CopyText(wt.path.to_string_lossy().into_owned()),
            },
            ContextMenuItem::Separator,
            ContextMenuItem::Item {
                label: "移除 Worktree".to_string(),
                shortcut: None,
                danger: true,
                disabled: wt.is_main || wt.is_locked || is_current,
                action: MenuAction::RemoveWorktree(wt.path),
            },
        ];
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_stash_context_menu(
        &mut self,
        pos: Point<Pixels>,
        stash_ref: String,
        cx: &mut Context<Self>,
    ) {
        let items = vec![
            ContextMenuItem::Item {
                label: format!("Pop {stash_ref}"),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::StashApply(stash_ref.clone(), true),
            },
            ContextMenuItem::Item {
                label: format!("Apply {stash_ref}"),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::StashApply(stash_ref.clone(), false),
            },
            ContextMenuItem::Separator,
            ContextMenuItem::Item {
                label: format!("Drop {stash_ref}"),
                shortcut: None,
                danger: true,
                disabled: false,
                action: MenuAction::StashDrop(stash_ref),
            },
        ];
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_working_file_context_menu(
        &mut self,
        pos: Point<Pixels>,
        path: String,
        staged: bool,
        untracked: bool,
        cx: &mut Context<Self>,
    ) {
        let mut items = Vec::new();
        if staged {
            items.push(ContextMenuItem::Item {
                label: "Unstage 文件".to_string(),
                shortcut: Some("Space"),
                danger: false,
                disabled: false,
                action: MenuAction::UnstageFile(path.clone()),
            });
        } else {
            items.push(ContextMenuItem::Item {
                label: "Stage 文件".to_string(),
                shortcut: Some("Space"),
                danger: false,
                disabled: false,
                action: MenuAction::StageFile(path.clone()),
            });
            items.push(ContextMenuItem::Item {
                label: "Discard 丢弃此文件改动".to_string(),
                shortcut: None,
                danger: true,
                disabled: false,
                action: MenuAction::DiscardFile(path.clone(), untracked),
            });
        }
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Item {
            label: "在外部编辑器打开".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::OpenFileInEditor(path.clone()),
        });
        items.push(ContextMenuItem::Item {
            label: "在资源管理器中显示".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::RevealFile(path.clone()),
        });
        if !untracked {
            items.push(ContextMenuItem::Item {
                label: "查看文件提交历史 (File History)".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::History),
            });
            items.push(ContextMenuItem::Item {
                label: "查看文件 Blame".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::Blame),
            });
        }
        items.push(ContextMenuItem::Separator);
        items.push(ContextMenuItem::Item {
            label: "复制文件路径".to_string(),
            shortcut: None,
            danger: false,
            disabled: false,
            action: MenuAction::CopyText(path),
        });
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_branch_diff_file_context_menu(
        &mut self,
        pos: Point<Pixels>,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let base_ref = self
            .active_tab()
            .and_then(|t| t.effective_compare_ref())
            .unwrap_or_else(|| "HEAD".to_string());
        let items = vec![
            ContextMenuItem::Item {
                label: "在外部编辑器打开".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileInEditor(path.clone()),
            },
            ContextMenuItem::Item {
                label: "在资源管理器中显示".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::RevealFile(path.clone()),
            },
            ContextMenuItem::Item {
                label: "查看文件提交历史 (File History)".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::History),
            },
            ContextMenuItem::Item {
                label: "查看文件 Blame".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::Blame),
            },
            ContextMenuItem::Separator,
            ContextMenuItem::Item {
                label: "复制文件路径".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::CopyText(path.clone()),
            },
            ContextMenuItem::Item {
                label: format!("从 {base_ref} 恢复此文件"),
                shortcut: None,
                danger: true,
                disabled: false,
                action: MenuAction::RestoreFileFromRef(base_ref, path),
            },
        ];
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_commit_file_context_menu(
        &mut self,
        pos: Point<Pixels>,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let items = vec![
            ContextMenuItem::Item {
                label: "在外部编辑器打开".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileInEditor(path.clone()),
            },
            ContextMenuItem::Item {
                label: "在资源管理器中显示".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::RevealFile(path.clone()),
            },
            ContextMenuItem::Item {
                label: "查看文件提交历史 (File History)".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::History),
            },
            ContextMenuItem::Item {
                label: "查看文件 Blame".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenFileHistory(path.clone(), FileInspectorTab::Blame),
            },
            ContextMenuItem::Separator,
            ContextMenuItem::Item {
                label: "复制文件路径".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::CopyText(path),
            },
        ];
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn open_tab_context_menu(
        &mut self,
        pos: Point<Pixels>,
        tab_idx: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let items = vec![
            ContextMenuItem::Item {
                label: "在终端打开当前仓库".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::OpenInTerminal(repo_path.clone()),
            },
            ContextMenuItem::Item {
                label: "在资源管理器中打开".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::RevealPath(repo_path.clone()),
            },
            ContextMenuItem::Item {
                label: "复制仓库路径".to_string(),
                shortcut: None,
                danger: false,
                disabled: false,
                action: MenuAction::CopyText(repo_path.to_string_lossy().into_owned()),
            },
            ContextMenuItem::Separator,
            ContextMenuItem::Item {
                label: "关闭此 Tab".to_string(),
                shortcut: None,
                danger: true,
                disabled: false,
                action: MenuAction::CloseTab(tab_idx),
            },
        ];
        self.hovered_tab_idx = None;
        self.theme_menu_open = false;
        self.context_menu = Some(ContextMenuState {
            position: pos,
            items,
        });
        cx.notify();
    }

    pub fn palette_entries_for(
        tab: Option<&RepoTabState>,
        query: &str,
    ) -> Vec<(&'static str, String, MenuAction)> {
        let base = tab
            .and_then(|t| t.baseline_ref.clone())
            .unwrap_or_else(|| "origin/dev".to_string());
        let branch = tab
            .and_then(|t| t.status.display_branch_opt())
            .unwrap_or_else(|| "HEAD".to_string());
        let all = vec![
            (
                "Git",
                format!("Fetch {}", base.replace('/', " ")),
                MenuAction::FetchRemoteRef(base.clone()),
            ),
            (
                "Git",
                "Fetch All & Prune (清理已删远端分支)".to_string(),
                MenuAction::FetchPruneAll,
            ),
            (
                "Git",
                "Pull --rebase (拉取并变基当前分支)".to_string(),
                MenuAction::PullRebase,
            ),
            (
                "Git",
                format!("Rebase onto {base}"),
                MenuAction::RebaseOnto(base.clone()),
            ),
            (
                "Git",
                "Interactive Rebase 批量编排…".to_string(),
                MenuAction::OpenInteractiveRebase(None),
            ),
            (
                "Git",
                "Reflog / Undo 最近操作…".to_string(),
                MenuAction::OpenReflogModal,
            ),
            (
                "Git",
                format!("Push {branch} (--force-with-lease)"),
                MenuAction::PushBranch(branch),
            ),
            (
                "Git",
                "Cherry-pick commit…".to_string(),
                MenuAction::OpenCherryPickModal,
            ),
            (
                "Patch",
                "Apply Patch (.patch / .diff)…".to_string(),
                MenuAction::ApplyPatchPicker,
            ),
            (
                "Stash",
                "Stash current changes…".to_string(),
                MenuAction::OpenNewStash,
            ),
            (
                "Branch",
                "Search Branches…".to_string(),
                MenuAction::OpenBranchSearch,
            ),
            (
                "Branch",
                "New Branch…".to_string(),
                MenuAction::OpenNewBranch(None),
            ),
            (
                "Worktree",
                "New Worktree…".to_string(),
                MenuAction::OpenNewWorktree(None),
            ),
            (
                "Repo",
                "Open Repository / Worktree in New Tab…".to_string(),
                MenuAction::OpenRepoModal,
            ),
            (
                "Repo",
                "超大仓库性能体检与加速配置 (fsmonitor / commit-graph)…".to_string(),
                MenuAction::OpenRepoHealthModal,
            ),
            (
                "Repo",
                "在终端打开当前仓库 (Terminal)".to_string(),
                MenuAction::OpenInTerminal(
                    tab.map(|t| t.repo_path.clone()).unwrap_or_default(),
                ),
            ),
            (
                "Repo",
                "在资源管理器中打开当前仓库".to_string(),
                MenuAction::RevealPath(tab.map(|t| t.repo_path.clone()).unwrap_or_default()),
            ),
            (
                "Theme",
                "主题：柔纸浅色 (暖白护眼)".to_string(),
                MenuAction::SetTheme(ThemeId::SoftPaper),
            ),
            (
                "Theme",
                "主题：青瓷护眼 (柔绿舒缓)".to_string(),
                MenuAction::SetTheme(ThemeId::SageMist),
            ),
            (
                "Theme",
                "主题：清澈浅色 (极简白)".to_string(),
                MenuAction::SetTheme(ThemeId::ClassicLight),
            ),
            (
                "Theme",
                "主题：暮色柔灰 (低对比蓝灰)".to_string(),
                MenuAction::SetTheme(ThemeId::NordMist),
            ),
            (
                "Theme",
                "主题：暖棕护眼 (低蓝光夜读)".to_string(),
                MenuAction::SetTheme(ThemeId::WarmDusk),
            ),
            (
                "Theme",
                "主题：深邃暗夜 (经典深色)".to_string(),
                MenuAction::SetTheme(ThemeId::ClassicDark),
            ),
            (
                "View",
                format!("Switch to Local Changes ({})", Theme::shortcut("1")),
                MenuAction::SwitchView(ActiveView::LocalChanges),
            ),
            (
                "View",
                format!(
                    "Switch to Branch Diff vs {base} ({})",
                    Theme::shortcut("2")
                ),
                MenuAction::SwitchView(ActiveView::BranchDiff),
            ),
            (
                "View",
                format!("Switch to Commits History ({})", Theme::shortcut("3")),
                MenuAction::SwitchView(ActiveView::Commits),
            ),
            (
                "View",
                "Toggle Git Activity Log".to_string(),
                MenuAction::ToggleLogDrawer,
            ),
            (
                "Sync",
                "Refresh Active Tab (F5)".to_string(),
                MenuAction::RefreshActiveTab,
            ),
        ];
        let q = query.trim().to_lowercase();
        all.into_iter()
            .filter(|(g, l, _)| {
                q.is_empty() || g.to_lowercase().contains(&q) || l.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn dispatch_menu_action(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        match action {
            MenuAction::FetchRemoteRef(r) => self.action_fetch_remote_ref(r, cx),
            MenuAction::FetchPruneAll => self.action_fetch_prune_all(cx),
            MenuAction::PullRebase => self.action_pull_rebase(cx),
            MenuAction::MergeBranch(b, ff_only) => self.action_merge_branch(b, ff_only, cx),
            MenuAction::RebaseOnto(r) => self.action_rebase_onto(r, cx),
            MenuAction::OpenInteractiveRebase(onto) => {
                self.open_interactive_rebase_modal(onto, cx)
            }
            MenuAction::OpenInteractiveRebaseFromCommit(sha, short) => {
                self.open_interactive_rebase_from_commit(sha, short, cx)
            }
            MenuAction::PushBranch(b) => {
                self.prompt_confirm(
                    "确认推送分支 (--force-with-lease)",
                    format!(
                        "确定要将分支 '{b}' 以 --force-with-lease 推送到 origin 吗？\n如果远端分支已有改写，此操作将覆盖远端历史。"
                    ),
                    "确认 Push",
                    true,
                    MenuAction::PushBranch(b),
                    cx,
                );
            }
            MenuAction::CheckoutBranch(b) => self.action_checkout_branch(b, cx),
            MenuAction::TogglePinBranch(k, n) => self.toggle_pin_branch(k, n, cx),
            MenuAction::SetBaseline(r) => {
                if let Some(t) = self.active_tab_mut() {
                    t.baseline_ref = Some(r.clone());
                    t.branch_diff_base = CompareBase::DefaultBaseline;
                }
                self.persist_session();
                self.show_toast(format!("默认基线已设为 {r}"), false, cx);
                self.refresh_active_tab(cx);
            }
            MenuAction::OpenNewBranch(b) => self.open_new_branch_modal(b, cx),
            MenuAction::OpenRenameBranch(b) => self.open_rename_branch_modal(b, cx),
            MenuAction::DeleteLocalBranch(b) => {
                self.prompt_confirm(
                    "确认删除本地分支",
                    format!(
                        "确定要强制删除本地分支 '{b}'（git branch -D）吗？\n该分支上尚未合并的提交将失去分支引用。"
                    ),
                    "确认删除分支",
                    true,
                    MenuAction::DeleteLocalBranch(b),
                    cx,
                );
            }
            MenuAction::OpenNewWorktree(b) => self.open_new_worktree_modal(b, cx),
            MenuAction::SquashSelected => self.action_squash_selected(cx),
            MenuAction::DropSelected => {
                let cnt = self
                    .active_tab()
                    .map(|t| t.selected_commit_shas.len())
                    .unwrap_or(1);
                self.prompt_confirm(
                    "确认丢弃提交 (Drop)",
                    format!(
                        "确定要从当前分支历史中永久丢弃选中的 {cnt} 条提交吗？\n（如有误操作可通过 Reflog 找回）"
                    ),
                    format!("确认 Drop ({cnt})"),
                    true,
                    MenuAction::DropSelected,
                    cx,
                );
            }
            MenuAction::OpenReword(sha) => {
                let current_title = self
                    .active_tab()
                    .and_then(|t| t.local_commits.iter().find(|c| c.sha == sha))
                    .map(|c| c.title.clone())
                    .unwrap_or_default();
                let mut field = TextField::new(current_title);
                field.select_all();
                self.modal = Some(ActiveModal::RewordCommit {
                    sha,
                    message: field,
                });
                cx.notify();
            }
            MenuAction::OpenCreateTag(sha, short) => self.open_create_tag_modal(sha, short, cx),
            MenuAction::MoveCommit(sha, delta) => self.action_move_commit(sha, delta, cx),
            MenuAction::CherryPickSha(sha) => self.action_cherry_pick(sha, cx),
            MenuAction::OpenCherryPickModal => self.open_cherry_pick_modal(cx),
            MenuAction::RevertCommit(sha) => self.action_revert_commit(sha, cx),
            MenuAction::ResetToCommit(sha, ResetMode::Hard) => {
                let short = sha[..sha.len().min(7)].to_string();
                self.prompt_hard_reset(sha, short, cx);
            }
            MenuAction::ResetToCommit(sha, mode) => self.action_reset_to_commit(sha, mode, cx),
            MenuAction::PromptHardReset(sha, short) => self.prompt_hard_reset(sha, short, cx),
            MenuAction::ExportCommitPatch(sha, short) => {
                self.action_export_commit_patch(sha, short, cx)
            }
            MenuAction::ApplyPatchPicker => self.action_apply_patch_picker(cx),
            MenuAction::OpenReflogModal => self.open_reflog_modal(cx),
            MenuAction::OpenRepoHealthModal => self.open_repo_health_modal(cx),
            MenuAction::CompareBranchDiffAgainst(base) => self.set_branch_diff_base(base, cx),
            MenuAction::CopyText(txt) => {
                cx.write_to_clipboard(ClipboardItem::new_string(txt.clone()));
                self.show_toast(format!("已复制: {txt}"), false, cx);
            }
            MenuAction::OpenWorktreeTab(p) => self.open_or_focus_repo_tab(p, cx),
            MenuAction::RemoveWorktree(p) => {
                let display = p.display().to_string();
                self.prompt_confirm(
                    "确认移除 Worktree",
                    format!(
                        "确定要强制移除 Worktree 目录吗？\n{display}\n该目录中未提交的本地修改将被永久删除。"
                    ),
                    "确认移除 Worktree",
                    true,
                    MenuAction::RemoveWorktree(p),
                    cx,
                );
            }
            MenuAction::OpenInTerminal(p) => {
                if p.as_os_str().is_empty() {
                    return;
                }
                if let Err(e) = open_in_terminal(&p) {
                    self.show_toast(e.to_string(), true, cx);
                }
            }
            MenuAction::RevealPath(p) => {
                if p.as_os_str().is_empty() {
                    return;
                }
                if let Err(e) = reveal_in_explorer(&p) {
                    self.show_toast(e.to_string(), true, cx);
                }
            }
            MenuAction::CloseTab(idx) => self.close_tab(idx, cx),
            MenuAction::OpenNewStash => self.open_new_stash_modal(cx),
            MenuAction::StashApply(r, pop) => self.action_stash_apply(r, pop, cx),
            MenuAction::StashDrop(r) => {
                self.prompt_confirm(
                    "确认删除 Stash",
                    format!("确定要永久丢弃 {r} 吗？删除后其中的暂存改动将无法直接恢复。"),
                    "确认 Drop Stash",
                    true,
                    MenuAction::StashDrop(r),
                    cx,
                );
            }
            MenuAction::StageFile(p) => self.action_stage_file(p, cx),
            MenuAction::UnstageFile(p) => self.action_unstage_file(p, cx),
            MenuAction::DiscardFile(p, unt) => {
                let detail = if unt {
                    format!("确定要永久删除未跟踪文件吗？\n{p}\n此操作不可撤销！")
                } else {
                    format!("确定要丢弃文件的所有未暂存改动吗？\n{p}\n未保存的本地修改将永久丢失。")
                };
                self.prompt_confirm(
                    if unt { "确认删除未跟踪文件" } else { "确认丢弃文件改动 (Discard)" },
                    detail,
                    if unt { "确认删除" } else { "确认丢弃" },
                    true,
                    MenuAction::DiscardFile(p, unt),
                    cx,
                );
            }
            MenuAction::DiscardHunk(p, h_idx) => {
                self.prompt_confirm(
                    "确认丢弃代码块改动 (Discard Hunk)",
                    format!("确定要丢弃 {p} 中第 {} 处 Hunk 的所有工作区改动吗？\n此操作不可撤销。", h_idx + 1),
                    "确认丢弃 Hunk",
                    true,
                    MenuAction::DiscardHunk(p, h_idx),
                    cx,
                );
            }
            MenuAction::RestoreFileFromRef(r, p) => {
                self.prompt_confirm(
                    "确认覆盖本地文件",
                    format!("确定要使用 {r} 中的版本覆盖当前工作区文件吗？\n{p}\n本地未提交修改将被覆盖。"),
                    "确认恢复覆盖",
                    true,
                    MenuAction::RestoreFileFromRef(r, p),
                    cx,
                );
            }
            MenuAction::AbortOperation => {
                let op_name = self
                    .active_tab()
                    .and_then(|t| t.status.operation.as_ref())
                    .map(|o| o.kind.label())
                    .unwrap_or("当前操作");
                self.prompt_confirm(
                    format!("确认中止 {op_name} (Abort)"),
                    format!("确定要中止正在进行的 {op_name} 吗？\n已解决的冲突进度将被丢弃并回退到操作开始前的状态。"),
                    "确认 Abort",
                    true,
                    MenuAction::AbortOperation,
                    cx,
                );
            }
            MenuAction::OpenFileInEditor(rel) => {
                if let Some(root) = self.active_tab().map(|t| t.repo_path.clone()) {
                    if let Err(e) = open_in_external_editor(&root.join(rel)) {
                        self.show_toast(e.to_string(), true, cx);
                    }
                }
            }
            MenuAction::RevealFile(rel) => {
                if let Some(root) = self.active_tab().map(|t| t.repo_path.clone()) {
                    if let Err(e) = reveal_in_explorer(&root.join(rel)) {
                        self.show_toast(e.to_string(), true, cx);
                    }
                }
            }
            MenuAction::OpenFileHistory(rel, tab_kind) => {
                self.open_file_history_modal(rel, tab_kind, cx)
            }
            MenuAction::SwitchView(v) => self.set_active_view(v, cx),
            MenuAction::SetHistorySearchScope(sc) => self.set_history_search_scope(sc, cx),
            MenuAction::CopyDiffSelection => self.copy_active_diff(false, cx),
            MenuAction::CopyDiffAll => self.copy_active_diff(true, cx),
            MenuAction::SetTheme(t) => self.set_app_theme(t, cx),
            MenuAction::ToggleLogDrawer => {
                self.cmd_drawer_open = !self.cmd_drawer_open;
                cx.notify();
            }
            MenuAction::OpenRepoModal => self.open_repo_modal(cx),
            MenuAction::OpenBranchSearch => self.open_branch_search_modal(cx),
            MenuAction::RefreshActiveTab => self.refresh_active_tab(cx),
        }
    }

    /// Executes an already-confirmed dangerous action directly without re-prompting.
    fn execute_confirmed_action(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        match action {
            MenuAction::PushBranch(b) => self.action_push_branch(b, cx),
            MenuAction::DeleteLocalBranch(b) => self.action_delete_local_branch(b, cx),
            MenuAction::DropSelected => self.action_drop_selected(cx),
            MenuAction::ResetToCommit(sha, mode) => self.action_reset_to_commit(sha, mode, cx),
            MenuAction::RemoveWorktree(p) => self.action_remove_worktree(p, cx),
            MenuAction::StashDrop(r) => self.action_stash_drop(r, cx),
            MenuAction::DiscardFile(p, unt) => self.action_discard_file(p, unt, cx),
            MenuAction::DiscardHunk(p, h_idx) => self.action_hunk(p, h_idx, false, true, cx),
            MenuAction::RestoreFileFromRef(r, p) => self.action_restore_file_from_ref(r, p, cx),
            MenuAction::AbortOperation => self.action_operation_abort(cx),
            other => self.dispatch_menu_action(other, cx),
        }
    }

    // =========================================================================
    // Async Git Write Operations
    // =========================================================================
    fn spawn_git_write<F>(&mut self, success_msg: &'static str, op: F, cx: &mut Context<Self>)
    where
        F: FnOnce(GitRunner) -> anyhow::Result<Option<FlowOutcome>> + Send + 'static,
    {
        self.spawn_git_write_labeled("执行 Git 操作…", success_msg, op, cx);
    }

    fn spawn_git_write_labeled<F>(
        &mut self,
        running_label: impl Into<String>,
        success_msg: &'static str,
        op: F,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce(GitRunner) -> anyhow::Result<Option<FlowOutcome>> + Send + 'static,
    {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let repo_path = tab.repo_path.clone();
        let sink = self.log_sink.clone();
        let pid_slot = self.running_pid_slot.clone();
        self.running_task_label = Some(running_label.into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let runner = GitRunner::new(&repo_path, Some(sink)).with_pid_slot(pid_slot);
                    op(runner).map_err(|e| e.to_string())
                })
                .await;

            let _ = this.update(cx, |app, cx| {
                app.running_task_label = None;
                match res {
                    Ok(Some(FlowOutcome::Conflict(_))) => {
                        if let Some(t) = app.active_tab_mut() {
                            t.view = ActiveView::LocalChanges;
                        }
                        app.show_toast("遇到合并冲突，已切入 Local Changes 解决冲突", true, cx);
                        app.refresh_active_tab(cx);
                    }
                    Ok(Some(FlowOutcome::Success(msg))) => {
                        app.show_toast(msg, false, cx);
                        app.refresh_active_tab(cx);
                    }
                    Ok(None) => {
                        if !success_msg.is_empty() {
                            app.show_toast(success_msg, false, cx);
                        }
                        app.refresh_active_tab(cx);
                    }
                    Err(e) => {
                        app.show_toast(e, true, cx);
                        app.refresh_active_tab(cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn action_fetch_remote_ref(&mut self, remote_full: String, cx: &mut Context<Self>) {
        let (remote, branch) = match remote_full.split_once('/') {
            Some((r, b)) => (r.to_string(), b.to_string()),
            None => ("origin".to_string(), remote_full),
        };
        let lbl = format!("Fetch {remote} {branch}…");
        self.spawn_git_write_labeled(
            lbl,
            "",
            move |r| Ok(Some(FlowOutcome::Success(fetch_branch(&r, &remote, &branch)?))),
            cx,
        );
    }

    pub fn action_pull_rebase(&mut self, cx: &mut Context<Self>) {
        self.spawn_git_write_labeled(
            "Pull --rebase…",
            "",
            |r| Ok(Some(pull_rebase(&r)?)),
            cx,
        );
    }

    pub fn action_merge_branch(&mut self, branch: String, ff_only: bool, cx: &mut Context<Self>) {
        let lbl = format!("Merge {branch}…");
        self.spawn_git_write_labeled(
            lbl,
            "",
            move |r| Ok(Some(merge_branch(&r, &branch, ff_only)?)),
            cx,
        );
    }

    pub fn action_optimize_fsmonitor(&mut self, cx: &mut Context<Self>) {
        self.close_modal(cx);
        self.spawn_git_write_labeled(
            "启用 FSMonitor…",
            "已启用 core.fsmonitor",
            |r| {
                enable_fsmonitor(&r)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_optimize_untracked_cache(&mut self, cx: &mut Context<Self>) {
        self.close_modal(cx);
        self.spawn_git_write_labeled(
            "启用 Untracked Cache…",
            "已启用 core.untrackedCache",
            |r| {
                enable_untracked_cache(&r)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_optimize_commit_graph(&mut self, cx: &mut Context<Self>) {
        self.close_modal(cx);
        self.spawn_git_write_labeled(
            "构建 Commit-Graph 索引…",
            "Commit-Graph 构建完成",
            |r| {
                write_commit_graph(&r)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_optimize_all_repo_health(&mut self, cx: &mut Context<Self>) {
        self.spawn_git_write_labeled(
            "正在优化超大仓库性能配置…",
            "已全部启用 FSMonitor + Untracked Cache + Commit-Graph",
            |r| {
                let _ = enable_fsmonitor(&r);
                let _ = enable_untracked_cache(&r);
                write_commit_graph(&r)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_rebase_onto(&mut self, onto: String, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| Ok(Some(rebase_onto(&r, &onto)?)), cx);
    }

    pub fn action_operation_continue(&mut self, cx: &mut Context<Self>) {
        let kind = self
            .active_tab()
            .and_then(|t| t.status.operation.as_ref().map(|o| o.kind));
        let Some(kind) = kind else { return };
        self.spawn_git_write(
            "",
            move |r| match kind {
                OperationKind::Rebase => Ok(Some(rebase_continue(&r)?)),
                OperationKind::CherryPick => Ok(Some(cherry_pick_continue(&r)?)),
                OperationKind::Merge => {
                    commit_changes(&r, "Merge resolved", false)?;
                    Ok(Some(FlowOutcome::Success("Merge committed".to_string())))
                }
            },
            cx,
        );
    }

    pub fn action_operation_skip(&mut self, cx: &mut Context<Self>) {
        let kind = self
            .active_tab()
            .and_then(|t| t.status.operation.as_ref().map(|o| o.kind));
        let Some(kind) = kind else { return };
        self.spawn_git_write(
            "Skipped",
            move |r| match kind {
                OperationKind::Rebase => Ok(Some(rebase_skip(&r)?)),
                OperationKind::CherryPick => {
                    cherry_pick_skip(&r)?;
                    Ok(None)
                }
                OperationKind::Merge => Ok(None),
            },
            cx,
        );
    }

    pub fn action_operation_abort(&mut self, cx: &mut Context<Self>) {
        let kind = self
            .active_tab()
            .and_then(|t| t.status.operation.as_ref().map(|o| o.kind));
        let Some(kind) = kind else { return };
        self.spawn_git_write(
            "已中止操作",
            move |r| {
                match kind {
                    OperationKind::Rebase => rebase_abort(&r)?,
                    OperationKind::CherryPick => cherry_pick_abort(&r)?,
                    OperationKind::Merge => {
                        r.run_write_checked(&["merge", "--abort"])?;
                    }
                }
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_cherry_pick(&mut self, sha: String, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| Ok(Some(cherry_pick(&r, &sha)?)), cx);
    }

    pub fn action_stage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| { stage_file(&r, &path)?; Ok(None) }, cx);
    }

    pub fn action_unstage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| { unstage_file(&r, &path)?; Ok(None) }, cx);
    }

    pub fn action_stage_all(&mut self, cx: &mut Context<Self>) {
        self.spawn_git_write("已暂存全部文件", |r| { stage_all(&r)?; Ok(None) }, cx);
    }

    pub fn action_unstage_all(&mut self, cx: &mut Context<Self>) {
        self.spawn_git_write("已撤回全部暂存", |r| { unstage_all(&r)?; Ok(None) }, cx);
    }

    pub fn action_discard_file(&mut self, path: String, untracked: bool, cx: &mut Context<Self>) {
        self.spawn_git_write(
            "已丢弃文件改动",
            move |r| { discard_file(&r, &path, untracked)?; Ok(None) },
            cx,
        );
    }

    pub fn action_hunk(
        &mut self,
        file_path: String,
        h_idx: usize,
        cached: bool,
        reverse: bool,
        cx: &mut Context<Self>,
    ) {
        let hunk = self.active_tab().and_then(|t| match &t.working_diff {
            Some(DiffResult::Ready { hunks, .. }) => hunks.get(h_idx).cloned(),
            _ => None,
        });
        let Some(hunk) = hunk else { return };
        if let Some(t) = self.active_tab_mut() {
            t.selected_diff_lines.clear();
        }
        self.spawn_git_write(
            "",
            move |r| {
                apply_hunk_or_lines(&r, &file_path, &hunk, None, cached, reverse)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_stage_selected_lines(&mut self, is_unstaged: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let (file_path, hunks) = match &tab.working_diff {
            Some(DiffResult::Ready { path, hunks, .. }) => (path.clone(), hunks.clone()),
            _ => return,
        };
        let mut by_hunk: std::collections::BTreeMap<usize, HashSet<usize>> =
            std::collections::BTreeMap::new();
        for &(h, l) in &tab.selected_diff_lines {
            by_hunk.entry(h).or_default().insert(l);
        }
        if by_hunk.is_empty() {
            return;
        }
        if let Some(t) = self.active_tab_mut() {
            t.selected_diff_lines.clear();
        }
        let reverse = !is_unstaged;
        self.spawn_git_write(
            "已按行更新暂存区",
            move |r| {
                for (h_idx, line_set) in by_hunk.into_iter().rev() {
                    if let Some(h) = hunks.get(h_idx) {
                        apply_hunk_or_lines(&r, &file_path, h, Some(&line_set), true, reverse)?;
                    }
                }
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_commit(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let msg = tab.commit_message.text.clone();
        let amend = tab.amend_mode;
        if let Some(t) = self.active_tab_mut() {
            t.commit_message.clear();
            t.amend_mode = false;
        }
        self.spawn_git_write(
            "",
            move |r| Ok(Some(FlowOutcome::Success(commit_changes(&r, &msg, amend)?))),
            cx,
        );
    }

    pub fn action_fetch_prune_all(&mut self, cx: &mut Context<Self>) {
        self.spawn_git_write(
            "",
            |r| Ok(Some(FlowOutcome::Success(fetch_prune_all(&r)?))),
            cx,
        );
    }

    pub fn action_reset_to_commit(
        &mut self,
        target_ref: String,
        mode: ResetMode,
        cx: &mut Context<Self>,
    ) {
        self.spawn_git_write(
            "",
            move |r| Ok(Some(FlowOutcome::Success(reset_to_commit(&r, &target_ref, mode)?))),
            cx,
        );
    }

    pub fn action_revert_commit(&mut self, sha: String, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| Ok(Some(revert_commit(&r, &sha)?)), cx);
    }

    pub fn action_export_commit_patch(
        &mut self,
        sha: String,
        short_sha: String,
        cx: &mut Context<Self>,
    ) {
        let Some(repo_path) = self.active_tab().map(|t| t.repo_path.clone()) else {
            return;
        };
        let suggested = format!("{short_sha}.patch");
        let rx = cx.prompt_for_new_path(&repo_path, Some(&suggested));
        let sink = self.log_sink.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = rx.await {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let runner = GitRunner::new(&repo_path, Some(sink));
                        export_commit_patch(&runner, &sha, &dest)
                            .map(|_| dest)
                            .map_err(|e| e.to_string())
                    })
                    .await;
                let _ = this.update(cx, |app, cx| match res {
                    Ok(p) => app.show_toast(format!("已导出 Patch: {}", p.display()), false, cx),
                    Err(e) => app.show_toast(e, true, cx),
                });
            }
        })
        .detach();
    }

    pub fn action_apply_patch_picker(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要应用的 .patch / .diff 文件".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(patch_path) = paths.into_iter().next() {
                    let _ = this.update(cx, |app, cx| {
                        app.spawn_git_write(
                            "",
                            move |r| Ok(Some(apply_patch_file(&r, &patch_path)?)),
                            cx,
                        );
                    });
                }
            }
        })
        .detach();
    }

    pub fn action_push_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.spawn_git_write(
            "Pushed (--force-with-lease)",
            move |r| {
                push_branch(&r, "origin", &branch, true)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_checkout_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        if let Some(t) = self.active_tab_mut() {
            t.viewing_branch = None;
            t.viewing_branch_commits.clear();
        }
        self.spawn_git_write(
            "已切换分支",
            move |r| {
                checkout_branch(&r, &branch)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_delete_local_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        self.spawn_git_write(
            "已删除本地分支",
            move |r| {
                delete_branch(&r, &branch, true)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_squash_selected(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let stack: Vec<String> = tab.local_commits.iter().map(|c| c.sha.clone()).collect();
        let selected: HashSet<String> = tab.selected_commit_shas.iter().cloned().collect();
        self.spawn_git_write(
            "",
            move |r| Ok(Some(squash_commits(&r, &stack, &selected)?)),
            cx,
        );
    }

    pub fn action_drop_selected(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let stack: Vec<String> = tab.local_commits.iter().map(|c| c.sha.clone()).collect();
        let selected: HashSet<String> = tab.selected_commit_shas.iter().cloned().collect();
        self.spawn_git_write(
            "",
            move |r| Ok(Some(drop_commits(&r, &stack, &selected)?)),
            cx,
        );
    }

    pub fn action_move_commit(&mut self, sha: String, delta: isize, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let stack: Vec<String> = tab.local_commits.iter().map(|c| c.sha.clone()).collect();
        self.spawn_git_write(
            "",
            move |r| Ok(Some(reorder_commit(&r, &stack, &sha, delta)?)),
            cx,
        );
    }

    pub fn action_load_more_baseline_commits(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.baseline_limit += 50;
        }
        self.refresh_active_tab(cx);
    }

    pub fn action_remove_worktree(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.spawn_git_write(
            "已移除 Worktree",
            move |r| {
                remove_worktree(&r, &path, false)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_stash_apply(&mut self, stash_ref: String, pop: bool, cx: &mut Context<Self>) {
        self.spawn_git_write("", move |r| Ok(Some(stash_apply(&r, &stash_ref, pop)?)), cx);
    }

    pub fn action_stash_drop(&mut self, stash_ref: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.view == ActiveView::Stash(stash_ref.clone()) {
                tab.view = ActiveView::LocalChanges;
            }
        }
        self.spawn_git_write(
            "已丢弃 Stash",
            move |r| {
                stash_drop(&r, &stash_ref)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_save_resolved_conflict(&mut self, cx: &mut Context<Self>) {
        let Some(cf) = self.active_tab().and_then(|t| t.active_conflict.clone()) else {
            return;
        };
        if !cf.all_resolved() {
            self.show_toast("请先为所有冲突块选择方案", true, cx);
            return;
        }
        self.spawn_git_write(
            "冲突已保存并 Stage",
            move |r| {
                save_resolved_conflict(&r, &cf)?;
                Ok(None)
            },
            cx,
        );
    }

    pub fn action_open_external_merge(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let runner = GitRunner::new(&tab.repo_path, Some(self.log_sink.clone()));
        match open_external_merge_tool(&runner, &path) {
            Ok(()) => self.show_toast("已唤起外部合并工具", false, cx),
            Err(e) => self.show_toast(e.to_string(), true, cx),
        }
    }

    pub fn action_restore_file_from_ref(
        &mut self,
        target_ref: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.spawn_git_write(
            "已恢复文件",
            move |r| {
                restore_file_from_ref(&r, &target_ref, &path)?;
                Ok(None)
            },
            cx,
        );
    }

    // =========================================================================
    // Modal Submission & Global Keyboard Input Handling
    // =========================================================================
    pub fn submit_active_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            ActiveModal::CommandPalette { query } => {
                let entries = Self::palette_entries_for(self.active_tab(), query.as_str());
                if let Some((_, _, act)) = entries.into_iter().next() {
                    self.close_modal(cx);
                    self.dispatch_menu_action(act, cx);
                }
            }
            ActiveModal::OpenRepo { filter } => {
                let trimmed = filter.as_str().trim().trim_matches('"');
                if !trimmed.is_empty() {
                    let candidate = PathBuf::from(trimmed);
                    if candidate.exists() {
                        self.close_modal(cx);
                        self.open_or_focus_repo_tab(candidate, cx);
                    } else {
                        let q = trimmed.to_lowercase();
                        if let Some(found) = self
                            .session
                            .recent_repos
                            .iter()
                            .find(|p| p.to_string_lossy().to_lowercase().contains(&q))
                            .cloned()
                        {
                            self.close_modal(cx);
                            self.open_or_focus_repo_tab(found, cx);
                        }
                    }
                }
            }
            ActiveModal::InteractiveRebase {
                base_target,
                entries,
                ..
            } => {
                self.close_modal(cx);
                self.spawn_git_write(
                    "",
                    move |r| Ok(Some(execute_interactive_rebase_plan(&r, &base_target, &entries)?)),
                    cx,
                );
            }
            ActiveModal::BranchSearch { .. }
            | ActiveModal::Reflog { .. }
            | ActiveModal::FileHistory { .. }
            | ActiveModal::RepoHealth { .. } => {}
            ActiveModal::CreateTag {
                target_sha,
                name,
                message,
                ..
            } => {
                let tag_name = name.as_str().trim().to_string();
                let msg = message.as_str().trim().to_string();
                if tag_name.is_empty() {
                    return;
                }
                self.close_modal(cx);
                self.spawn_git_write(
                    "已创建 Tag",
                    move |r| {
                        create_tag(
                            &r,
                            &tag_name,
                            &target_sha,
                            if msg.is_empty() { None } else { Some(&msg) },
                        )?;
                        Ok(None)
                    },
                    cx,
                );
            }
            ActiveModal::Confirm { action, .. } => {
                self.close_modal(cx);
                self.execute_confirmed_action(action, cx);
            }
            ActiveModal::NewBranch { name, base, pin, .. } => {
                let n = name.as_str().trim().to_string();
                let b = base.as_str().trim().to_string();
                if n.is_empty() {
                    return;
                }
                if pin {
                    if let Some(tab) = self.active_tab_mut() {
                        if !tab.pinned_local.contains(&n) {
                            tab.pinned_local.push(n.clone());
                        }
                    }
                    self.persist_session();
                }
                self.close_modal(cx);
                self.spawn_git_write(
                    "已创建并切换分支",
                    move |r| {
                        create_branch(&r, &n, &b)?;
                        Ok(None)
                    },
                    cx,
                );
            }
            ActiveModal::RenameBranch { old_name, new_name } => {
                let new_n = new_name.as_str().trim().to_string();
                if new_n.is_empty() || new_n == old_name {
                    return;
                }
                self.close_modal(cx);
                self.spawn_git_write(
                    "已重命名分支",
                    move |r| {
                        rename_branch(&r, &old_name, &new_n)?;
                        Ok(None)
                    },
                    cx,
                );
            }
            ActiveModal::NewWorktree { branch, base, .. } => {
                let br = branch.as_str().trim().to_string();
                let st = base.as_str().trim().to_string();
                if br.is_empty() {
                    return;
                }
                let Some(repo_path) = self.active_tab().map(|t| t.repo_path.clone()) else {
                    return;
                };
                let slug: String = br
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                            c
                        } else {
                            '-'
                        }
                    })
                    .collect();
                let target_dir = repo_path
                    .parent()
                    .unwrap_or(&repo_path)
                    .join(format!("wt-{slug}"));
                let target_open = target_dir.clone();
                let sink = self.log_sink.clone();
                self.close_modal(cx);
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let runner = GitRunner::new(&repo_path, Some(sink));
                            add_worktree(&runner, &br, &target_dir, &st)
                                .map_err(|e| e.to_string())
                        })
                        .await;
                    let _ = this.update(cx, |app, cx| match res {
                        Ok(()) => {
                            app.show_toast("已创建 Worktree", false, cx);
                            app.open_or_focus_repo_tab(target_open, cx);
                        }
                        Err(e) => app.show_toast(e, true, cx),
                    });
                })
                .detach();
            }
            ActiveModal::NewStash {
                message,
                keep_index,
            } => {
                let msg = message.text;
                self.close_modal(cx);
                self.spawn_git_write(
                    "已保存至 Stash",
                    move |r| {
                        stash_push(&r, &msg, keep_index)?;
                        Ok(None)
                    },
                    cx,
                );
            }
            ActiveModal::CherryPick { sha_input, .. } => {
                let sha = sha_input.as_str().trim().to_string();
                if !sha.is_empty() {
                    self.close_modal(cx);
                    self.action_cherry_pick(sha, cx);
                }
            }
            ActiveModal::CompareBasePicker { ref_input } => {
                let r = ref_input.as_str().trim().to_string();
                if !r.is_empty() {
                    self.close_modal(cx);
                    self.set_branch_diff_base(
                        CompareBase::Custom {
                            ref_spec: r.clone(),
                            label: r,
                            title: Some("自定义引用".to_string()),
                        },
                        cx,
                    );
                }
            }
            ActiveModal::RewordCommit { sha, message } => {
                let msg = message.as_str().trim().to_string();
                if msg.is_empty() {
                    return;
                }
                let stack: Vec<String> = self
                    .active_tab()
                    .map(|t| t.local_commits.iter().map(|c| c.sha.clone()).collect())
                    .unwrap_or_default();
                self.close_modal(cx);
                self.spawn_git_write(
                    "",
                    move |r| Ok(Some(reword_commit(&r, &stack, &sha, &msg)?)),
                    cx,
                );
            }
        }
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let alt = ks.modifiers.alt;

        #[cfg(target_os = "macos")]
        if ks.modifiers.platform && ks.key.eq_ignore_ascii_case("m") {
            window.minimize_window();
            return;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;

        if ks.key == "escape" {
            self.context_menu = None;
            self.theme_menu_open = false;
            self.hovered_tab_idx = None;
            if let Some(ActiveModal::InteractiveRebase {
                editing_message: true,
                ..
            }) = self.modal.as_mut()
            {
                if let Some(ActiveModal::InteractiveRebase {
                    editing_message, ..
                }) = self.modal.as_mut()
                {
                    *editing_message = false;
                }
                cx.notify();
                return;
            }
            if let Some(ActiveModal::NewBranch {
                popover_open: true,
                ..
            })
            | Some(ActiveModal::NewWorktree {
                popover_open: true,
                ..
            }) = self.modal.as_mut()
            {
                self.dismiss_modal_popovers(cx);
                return;
            }
            if self.modal.is_some() {
                self.modal = None;
            } else if self.diff_search_open {
                self.close_diff_search(cx);
            } else {
                self.focused_inline_input = None;
            }
            cx.notify();
            return;
        }

        if ctrl && ks.key.eq_ignore_ascii_case("k") {
            self.open_command_palette(cx);
            return;
        }

        if ctrl && ks.key.eq_ignore_ascii_case("t") && self.modal.is_none() {
            self.open_repo_modal(cx);
            return;
        }

        if ctrl && ks.key.eq_ignore_ascii_case("w") && self.modal.is_none() && !self.tabs.is_empty()
        {
            self.close_tab(self.active_tab_idx, cx);
            return;
        }

        if ctrl && ks.key == "tab" && self.modal.is_none() && self.tabs.len() > 1 {
            let next = if ks.modifiers.shift {
                (self.active_tab_idx + self.tabs.len() - 1) % self.tabs.len()
            } else {
                (self.active_tab_idx + 1) % self.tabs.len()
            };
            self.switch_tab(next, cx);
            return;
        }

        if ctrl && ks.key.eq_ignore_ascii_case("f") && self.modal.is_none() {
            self.open_diff_search(cx);
            return;
        }

        if ks.key == "f7" && self.modal.is_none() {
            self.jump_diff_hunk(if ks.modifiers.shift { -1 } else { 1 }, cx);
            return;
        }

        if ks.key == "f5" || (ctrl && ks.key.eq_ignore_ascii_case("r") && self.modal.is_none()) {
            self.refresh_active_tab(cx);
            return;
        }

        if alt {
            if let Ok(n) = ks.key.parse::<usize>() {
                if (1..=9).contains(&n) {
                    self.switch_tab(n - 1, cx);
                    return;
                }
            }
        }

        // Special keyboard handling for Fork Interactive Rebase modal (p/f/s/r/d & ↑/↓)
        if let Some(ActiveModal::InteractiveRebase {
            entries,
            selected_idx,
            editing_message,
            message_field,
            ..
        }) = self.modal.as_mut()
        {
            let sel = *selected_idx;
            let len = entries.len();
            if *editing_message {
                if ks.key == "enter" {
                    *editing_message = false;
                    cx.notify();
                    return;
                }
                let outcome = message_field.handle_keystroke(ks, false, cx);
                if outcome != TextFieldKeyOutcome::Ignored {
                    if outcome == TextFieldKeyOutcome::TextChanged {
                        if let Some(e) = entries.get_mut(sel) {
                            e.custom_message = Some(message_field.text.clone());
                        }
                    }
                    cx.notify();
                }
                return;
            }

            match ks.key.as_str() {
                "up" if sel > 0 => {
                    *selected_idx -= 1;
                    if let Some(e) = entries.get(*selected_idx) {
                        message_field
                            .set_text(e.custom_message.clone().unwrap_or_else(|| e.title.clone()));
                    }
                    cx.notify();
                }
                "down" if sel + 1 < len => {
                    *selected_idx += 1;
                    if let Some(e) = entries.get(*selected_idx) {
                        message_field
                            .set_text(e.custom_message.clone().unwrap_or_else(|| e.title.clone()));
                    }
                    cx.notify();
                }
                "p" => self.irebase_set_action(sel, InteractiveRebaseAction::Pick, cx),
                "f" => self.irebase_set_action(sel, InteractiveRebaseAction::Fixup, cx),
                "s" => self.irebase_set_action(sel, InteractiveRebaseAction::Squash, cx),
                "r" => self.irebase_set_action(sel, InteractiveRebaseAction::Reword, cx),
                "d" => self.irebase_set_action(sel, InteractiveRebaseAction::Drop, cx),
                "enter" if ctrl => self.submit_active_modal(cx),
                _ => {}
            }
            return;
        }

        // Route editing & navigation to all other modals via unified TextField!
        if self.modal.is_some() {
            if ks.key == "enter" {
                self.submit_active_modal(cx);
                return;
            }
            if ks.key == "tab" {
                match self.modal.as_mut() {
                    Some(ActiveModal::NewBranch {
                        active_field,
                        popover_open,
                        ..
                    })
                    | Some(ActiveModal::NewWorktree {
                        active_field,
                        popover_open,
                        ..
                    }) => {
                        *active_field = (*active_field + 1) % 2;
                        *popover_open = *active_field == 1;
                        cx.notify();
                    }
                    Some(ActiveModal::CreateTag { active_field, .. }) => {
                        *active_field = (*active_field + 1) % 2;
                        cx.notify();
                    }
                    _ => {}
                }
                return;
            }
            if let Some(field) = self.active_modal_text_mut() {
                let outcome = field.handle_keystroke(ks, false, cx);
                if outcome != TextFieldKeyOutcome::Ignored {
                    if outcome == TextFieldKeyOutcome::TextChanged {
                        if let Some(ActiveModal::NewBranch {
                            active_field: 1,
                            popover_open,
                            ..
                        })
                        | Some(ActiveModal::NewWorktree {
                            active_field: 1,
                            popover_open,
                            ..
                        }) = self.modal.as_mut()
                        {
                            *popover_open = true;
                        }
                    }
                    cx.notify();
                }
            }
            return;
        }

        // Route editing & navigation to focused inline inputs via unified TextField!
        if let Some(target) = self.focused_inline_input {
            if target == InlineInputTarget::CommitMessage && ctrl && ks.key == "enter" {
                self.action_commit(cx);
                return;
            }
            if target == InlineInputTarget::HistoryFilter && ks.key == "enter" {
                self.run_full_repo_commit_search(cx);
                return;
            }
            if target == InlineInputTarget::DiffSearch && ks.key == "enter" {
                self.step_diff_search_match(if ks.modifiers.shift { -1 } else { 1 }, cx);
                return;
            }
            let multiline = target == InlineInputTarget::CommitMessage;
            if let Some(field) = self.inline_input_buf_mut(target) {
                let outcome = field.handle_keystroke(ks, multiline, cx);
                if outcome != TextFieldKeyOutcome::Ignored {
                    if outcome == TextFieldKeyOutcome::TextChanged {
                        if target == InlineInputTarget::HistoryFilter {
                            self.schedule_history_filter_debounce(cx);
                        } else if target == InlineInputTarget::DiffSearch {
                            self.diff_search_cur = 0;
                            let matches = self.compute_diff_search_matches();
                            if let Some(first) = matches.first() {
                                self.scroll_diff_to_visual_row(first.2);
                            }
                        }
                    }
                    cx.notify();
                }
            }
            return;
        }

        // Keyboard traversal (`↑` / `↓`) across active Commit list or File list!
        if !ctrl && !alt && (ks.key == "up" || ks.key == "down") {
            let delta: isize = if ks.key == "up" { -1 } else { 1 };
            self.step_active_list_selection(delta, cx);
            return;
        }

        // Ctrl+C copies selected diff lines (or active diff)
        if ctrl && ks.key.eq_ignore_ascii_case("c") {
            let has_sel = self.active_tab().is_some_and(|t| {
                !t.readonly_selected_lines.is_empty() || !t.selected_diff_lines.is_empty()
            });
            if has_sel {
                self.copy_active_diff_selection(cx);
                return;
            }
        }

        // Fork direct manipulation: Space toggles Stage/Unstage in Local Changes!
        if ks.key == "space" {
            if let Some(tab) = self.active_tab() {
                if tab.view == ActiveView::LocalChanges {
                    match tab.selected_working_file.clone() {
                        Some(SelectedWorkingFile::Unstaged { path, .. }) => {
                            self.action_stage_file(path, cx);
                            return;
                        }
                        Some(SelectedWorkingFile::Staged(path)) => {
                            self.action_unstage_file(path, cx);
                            return;
                        }
                        _ => {}
                    }
                }
            }
        }

        // Global view shortcuts
        if ctrl {
            match ks.key.as_str() {
                "1" => self.set_active_view(ActiveView::LocalChanges, cx),
                "2" => self.set_active_view(ActiveView::BranchDiff, cx),
                "3" => self.view_head_commits(cx),
                _ => {}
            }
        }
    }

    fn active_modal_text_mut(&mut self) -> Option<&mut TextField> {
        match self.modal.as_mut()? {
            ActiveModal::CommandPalette { query } => Some(query),
            ActiveModal::OpenRepo { filter } => Some(filter),
            ActiveModal::BranchSearch { query } => Some(query),
            ActiveModal::NewBranch {
                name,
                base,
                active_field,
                ..
            } => Some(if *active_field == 0 { name } else { base }),
            ActiveModal::NewWorktree {
                branch,
                base,
                active_field,
                ..
            } => Some(if *active_field == 0 { branch } else { base }),
            ActiveModal::RenameBranch { new_name, .. } => Some(new_name),
            ActiveModal::CreateTag {
                name,
                message,
                active_field,
                ..
            } => Some(if *active_field == 0 { name } else { message }),
            ActiveModal::NewStash { message, .. } => Some(message),
            ActiveModal::CherryPick { sha_input, .. } => Some(sha_input),
            ActiveModal::CompareBasePicker { ref_input } => Some(ref_input),
            ActiveModal::RewordCommit { message, .. } => Some(message),
            ActiveModal::InteractiveRebase {
                editing_message: true,
                message_field,
                ..
            } => Some(message_field),
            ActiveModal::InteractiveRebase { .. }
            | ActiveModal::Confirm { .. }
            | ActiveModal::Reflog { .. }
            | ActiveModal::FileHistory { .. }
            | ActiveModal::RepoHealth { .. } => None,
        }
    }

    fn inline_input_buf_mut(&mut self, target: InlineInputTarget) -> Option<&mut TextField> {
        if target == InlineInputTarget::DiffSearch {
            return Some(&mut self.diff_search);
        }
        let tab = self.active_tab_mut()?;
        match target {
            InlineInputTarget::CommitMessage => Some(&mut tab.commit_message),
            InlineInputTarget::HistoryFilter => Some(&mut tab.history_filter),
            InlineInputTarget::BranchDiffFilter => Some(&mut tab.branch_diff_filter),
            InlineInputTarget::CommitFilesFilter => Some(&mut tab.commit_files_filter),
            InlineInputTarget::DiffSearch => unreachable!(),
        }
    }

    fn step_active_list_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(view) = self.active_tab().map(|t| t.view.clone()) else {
            return;
        };
        match view {
            ActiveView::Commits => {
                let (commits, cur_sha) = match self.active_tab() {
                    Some(t) => (
                        visible_commits_for_tab(t),
                        t.selected_commit_shas.first().cloned(),
                    ),
                    None => return,
                };
                if commits.is_empty() {
                    return;
                }
                let cur_idx = cur_sha
                    .as_deref()
                    .and_then(|s| commits.iter().position(|c| c.sha == s))
                    .unwrap_or(0);
                let next_idx = (cur_idx as isize + delta).clamp(0, commits.len() as isize - 1) as usize;
                if next_idx != cur_idx || cur_sha.is_none() {
                    self.select_commit_row(commits[next_idx].sha.clone(), false, false, cx);
                }
            }
            ActiveView::LocalChanges => {
                let (all_items, cur) = match self.active_tab() {
                    Some(t) => {
                        let mut items = Vec::new();
                        for f in &t.status.conflicts {
                            items.push(SelectedWorkingFile::Conflict(f.path.clone()));
                        }
                        if t.staged_expanded {
                            for f in &t.status.staged {
                                items.push(SelectedWorkingFile::Staged(f.path.clone()));
                            }
                        }
                        if t.unstaged_expanded {
                            for f in &t.status.unstaged {
                                items.push(SelectedWorkingFile::Unstaged {
                                    path: f.path.clone(),
                                    untracked: f.kind == crate::git::types::FileChangeKind::Untracked,
                                });
                            }
                        }
                        (items, t.selected_working_file.clone())
                    }
                    None => return,
                };
                if all_items.is_empty() {
                    return;
                }
                let cur_idx = cur
                    .as_ref()
                    .and_then(|s| all_items.iter().position(|x| x == s))
                    .unwrap_or(0);
                let next_idx =
                    (cur_idx as isize + delta).clamp(0, all_items.len() as isize - 1) as usize;
                if next_idx != cur_idx || cur.is_none() {
                    self.select_working_file(all_items[next_idx].clone(), cx);
                }
            }
            ActiveView::BranchDiff => {
                let (files, cur) = match self.active_tab() {
                    Some(t) => {
                        let q = t.branch_diff_filter.as_str().trim().to_lowercase();
                        let list: Vec<String> = t
                            .branch_diff_files
                            .iter()
                            .filter(|f| q.is_empty() || f.path.to_lowercase().contains(&q))
                            .map(|f| f.path.clone())
                            .collect();
                        (list, t.selected_branch_diff_path.clone())
                    }
                    None => return,
                };
                if files.is_empty() {
                    return;
                }
                let cur_idx = cur
                    .as_deref()
                    .and_then(|p| files.iter().position(|x| x == p))
                    .unwrap_or(0);
                let next_idx = (cur_idx as isize + delta).clamp(0, files.len() as isize - 1) as usize;
                if next_idx != cur_idx || cur.is_none() {
                    self.select_branch_diff_file(files[next_idx].clone(), cx);
                }
            }
            ActiveView::Stash(_) => {
                let (len, cur_idx) = match self.active_tab() {
                    Some(t) => (t.selected_stash_files.len(), t.selected_stash_file_idx),
                    None => return,
                };
                if len == 0 {
                    return;
                }
                let next_idx = (cur_idx as isize + delta).clamp(0, len as isize - 1) as usize;
                if next_idx != cur_idx {
                    self.select_stash_file(next_idx, cx);
                }
            }
        }
    }

    fn latest_log(&self) -> Option<CommandLogEntry> {
        self.log_sink.lock().ok()?.front().cloned()
    }

    fn all_logs(&self) -> Vec<CommandLogEntry> {
        self.log_sink
            .lock()
            .ok()
            .map(|g| g.iter().take(40).cloned().collect())
            .unwrap_or_default()
    }
}

impl Render for MyGitApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.active_tab();
        let is_max = window.is_maximized();
        let is_macos = cfg!(target_os = "macos");
        let macos_left_pad = if is_macos && !window.is_fullscreen() {
            px(92.0)
        } else {
            px(8.0)
        };
        let light = is_light_mode();

        // 1. Custom Self-Drawn Titlebar + Multi-Tab Bar (macOS traffic-light safe + Windows controls)
        let tab_bar = div()
            .h(px(38.0))
            .flex_shrink_0()
            .pl(macos_left_pad)
            .bg(Theme::bg_sidebar())
            .border_b_1()
            .border_color(Theme::border())
            .flex()
            .items_stretch()
            .justify_between()
            .text_xs()
            // Tabs + draggable empty strip (clipped so tabs never overlap right controls)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .pt(px(6.0))
                    .flex()
                    .items_end()
                    .gap(px(2.0))
                    .children(self.tabs.iter().enumerate().map(|(i, t)| {
                        let is_active = i == self.active_tab_idx;
                        let dot_color = if t.status.operation.is_some() {
                            Some(Theme::error())
                        } else if t.status.total_changes() > 0 {
                            Some(Theme::warning())
                        } else {
                            None
                        };
                        let branch_opt = t.status.display_branch_opt();
                        let tip_title = t.title.clone();
                        let tip_branch = branch_opt.clone();
                        let tip_path = t.repo_path.display().to_string();
                        let tip_changes = t.status.total_changes();
                        let is_linked_wt = t
                            .worktrees
                            .iter()
                            .find(|w| same_path(&w.path, &t.repo_path))
                            .is_some_and(|w| !w.is_main);
                        let wt_count = t.worktrees.len();
                        let tip_wt = if is_linked_wt {
                            format!("Linked Worktree（共 {wt_count} 个 Worktree）")
                        } else if wt_count > 1 {
                            format!("主仓库（共 {wt_count} 个 Worktree）")
                        } else {
                            "Git 仓库".to_string()
                        };
                        let grp: SharedString = format!("tab-grp-{i}").into();
                        let is_hovered = self.hovered_tab_idx == Some(i)
                            && self.context_menu.is_none()
                            && self.modal.is_none()
                            && !self.theme_menu_open;
                        div()
                            .id(("repo-tab", i))
                            .relative()
                            .group(grp.clone())
                            .min_w(px(64.0))
                            .max_w(px(180.0))
                            .flex_shrink(1.0)
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded_t(px(6.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    if this.hovered_tab_idx != Some(i) {
                                        this.hovered_tab_idx = Some(i);
                                        cx.notify();
                                    }
                                } else if this.hovered_tab_idx == Some(i) {
                                    this.hovered_tab_idx = None;
                                    cx.notify();
                                }
                            }))
                            .when(is_active, |s| {
                                s.bg(Theme::bg_content())
                                    .border_t_1()
                                    .border_l_1()
                                    .border_r_1()
                                    .border_color(Theme::border())
                                    .text_color(Theme::text_primary())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                            })
                            .when(!is_active, |s| {
                                s.text_color(Theme::text_muted())
                                    .hover(|h| h.bg(Theme::bg_hover()))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.switch_tab(i, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Middle,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(i, cx);
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_tab_context_menu(ev.position, i, cx);
                                }),
                            )
                            .when_some(dot_color, |d, c| {
                                d.child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(c),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(t.title.clone())),
                            )
                            .child(
                                div()
                                    .id(("tab-close", i))
                                    .flex_shrink_0()
                                    .opacity(0.0)
                                    .group_hover(grp, |s| s.opacity(0.8))
                                    .px(px(3.0))
                                    .hover(|s| s.text_color(Theme::text_primary()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.close_tab(i, cx);
                                    }))
                                    .child("×"),
                            )
                            .when(is_hovered, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_full()
                                        .pt(px(4.0))
                                        .child(
                                            deferred(
                                                anchored()
                                                    .anchor(Anchor::TopLeft)
                                                    .child(
                                                        div()
                                                            .max_w(px(420.0))
                                                            .px(px(10.0))
                                                            .py(px(7.0))
                                                            .rounded(px(7.0))
                                                            .bg(Theme::bg_card())
                                                            .border_1()
                                                            .border_color(Theme::border())
                                                            .shadow_lg()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(3.0))
                                                            .text_xs()
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .child(
                                                                        div()
                                                                            .font_weight(
                                                                                gpui::FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(
                                                                                Theme::text_primary(),
                                                                            )
                                                                            .child(SharedString::from(
                                                                                tip_title.clone(),
                                                                            )),
                                                                    )
                                                                    .when_some(
                                                                        tip_branch.clone(),
                                                                        |d, br| {
                                                                            d.child(
                                                                                div()
                                                                                    .px(px(5.0))
                                                                                    .py(px(1.0))
                                                                                    .rounded(px(3.0))
                                                                                    .bg(Theme::accent_soft())
                                                                                    .text_color(
                                                                                        Theme::accent(),
                                                                                    )
                                                                                    .child(
                                                                                        SharedString::from(
                                                                                            br,
                                                                                        ),
                                                                                    ),
                                                                            )
                                                                        },
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_color(Theme::text_muted())
                                                                    .child(SharedString::from(
                                                                        if tip_changes > 0 {
                                                                            format!(
                                                                                "{} · {} 个未提交改动",
                                                                                tip_wt, tip_changes
                                                                            )
                                                                        } else {
                                                                            tip_wt.clone()
                                                                        },
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(Theme::mono_font())
                                                                    .text_color(Theme::text_subtle())
                                                                    .child(SharedString::from(
                                                                        tip_path.clone(),
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .with_priority(30),
                                        ),
                                )
                            })
                    }))
                    .child(
                        div()
                            .id("tab-add-btn")
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(4.0))
                            .mb(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .text_color(Theme::text_muted())
                            .hover(|h| h.bg(Theme::bg_hover()).text_color(Theme::text_primary()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch_menu_action(MenuAction::OpenRepoModal, cx);
                            }))
                            .child("+"),
                    )
                    // Draggable titlebar blank region (double-click maximizes/restores on macOS & Windows)
                    .child(
                        div()
                            .id("titlebar-drag-area")
                            .flex_1()
                            .min_w(px(24.0))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(
                                MouseButton::Left,
                                |ev: &MouseDownEvent, window, cx| {
                                    if ev.click_count >= 2 {
                                        cx.stop_propagation();
                                        #[cfg(target_os = "macos")]
                                        window.titlebar_double_click();
                                        #[cfg(not(target_os = "macos"))]
                                        window.zoom_window();
                                    }
                                },
                            ),
                    ),
            )
            // Right tools + custom window controls (Min / Max / Close)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .pr(px(8.0))
                            .child(
                                div()
                                    .id("top-theme-btn")
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .when(self.theme_menu_open, |s| {
                                        s.bg(Theme::accent_soft()).text_color(Theme::accent())
                                    })
                                    .when(!self.theme_menu_open, |s| {
                                        s.text_color(Theme::text_muted()).hover(|h| {
                                            h.bg(Theme::bg_hover())
                                                .text_color(Theme::text_primary())
                                        })
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.hovered_tab_idx = None;
                                            this.context_menu = None;
                                            this.theme_menu_open = !this.theme_menu_open;
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(9.0))
                                            .h(px(9.0))
                                            .rounded_full()
                                            .bg(Theme::accent())
                                            .border_1()
                                            .border_color(Theme::border()),
                                    )
                                    .child(if light { "浅" } else { "深" }),
                            )
                            .child(
                                div()
                                    .id("top-refresh-btn")
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .text_color(if active_tab.is_some_and(|t| t.is_refreshing()) {
                                        Theme::accent()
                                    } else {
                                        Theme::text_muted()
                                    })
                                    .hover(|h| {
                                        h.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_active_tab(cx);
                                    }))
                                    .child(if active_tab.is_some_and(|t| t.is_refreshing()) {
                                        "⟳ 刷新中"
                                    } else {
                                        "⟳"
                                    }),
                            )
                            .child(
                                div()
                                    .id("top-palette-btn")
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(Theme::bg_card())
                                    .border_1()
                                    .border_color(Theme::border())
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_color(Theme::text_muted())
                                    .hover(|h| {
                                        h.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_command_palette(cx);
                                    }))
                                    .child("命令面板")
                                    .child(
                                        div()
                                            .px(px(4.0))
                                            .rounded(px(3.0))
                                            .bg(Theme::bg_sidebar())
                                            .border_1()
                                            .border_color(Theme::border())
                                            .child(Theme::shortcut("K")),
                                    ),
                            ),
                    )
                    // Self-drawn Windows/Linux titlebar controls (macOS uses native traffic lights)
                    .when(!is_macos, |el| {
                        el.child(
                            div()
                                .id("win-min-btn")
                                .w(px(42.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Min)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(|_, window, _| window.minimize_window())
                                .child("─"),
                        )
                        .child(
                            div()
                                .id("win-max-btn")
                                .w(px(42.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Max)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(Theme::text_muted())
                                .hover(|s| {
                                    s.bg(Theme::bg_hover()).text_color(Theme::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(|_, window, _| window.zoom_window())
                                .child(if is_max { "❐" } else { "□" }),
                        )
                        .child(
                            div()
                                .id("win-close-btn")
                                .w(px(44.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Close)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(Theme::text_muted())
                                .hover(|s| s.bg(Theme::error()).text_color(Theme::accent_fg()))
                                .cursor_pointer()
                                .on_click(|_, window, _| window.remove_window())
                                .child("✕"),
                        )
                    }),
            );

        // 2. Main Body (Resizable Sidebar + Active Workspace View)
        let diff_scroll = self.diff_scroll_handle.clone();
        let diff_opts = self.diff_options();
        let search_matches = if self.diff_search_open {
            self.compute_diff_search_matches()
        } else {
            Vec::new()
        };
        let search_cur = self
            .diff_search_cur
            .min(search_matches.len().saturating_sub(1));
        let active_match = search_matches.get(search_cur).map(|&(h, l, _)| (h, l));
        let diff_search_view = DiffSearchView {
            open: self.diff_search_open,
            query: &self.diff_search,
            focused: self.focused_inline_input == Some(InlineInputTarget::DiffSearch),
            active_match,
            match_count: search_matches.len(),
            current_idx: search_cur,
        };
        let body = if let Some(tab) = active_tab {
            let diff_hscroll_x = self.diff_hscroll_x;
            let main_view = match &tab.view {
                ActiveView::LocalChanges => render_changes_view(
                    tab,
                    self.file_col_width,
                    self.diff_split_mode,
                    diff_opts,
                    diff_search_view,
                    self.focused_inline_input,
                    &diff_scroll,
                    diff_hscroll_x,
                    cx,
                )
                .into_any_element(),
                ActiveView::BranchDiff => render_branch_diff_view(
                    tab,
                    self.file_col_width,
                    self.diff_split_mode,
                    diff_opts,
                    diff_search_view,
                    self.focused_inline_input,
                    &diff_scroll,
                    diff_hscroll_x,
                    cx,
                )
                .into_any_element(),
                ActiveView::Commits => render_history_view(
                    tab,
                    self.commits_top_height,
                    self.commit_files_width,
                    self.author_col_width,
                    self.age_col_width,
                    self.sha_col_width,
                    self.diff_split_mode,
                    diff_opts,
                    diff_search_view,
                    self.focused_inline_input,
                    &diff_scroll,
                    diff_hscroll_x,
                    cx,
                )
                .into_any_element(),
                ActiveView::Stash(r) => render_stash_view(
                    tab,
                    r,
                    self.file_col_width,
                    self.diff_split_mode,
                    diff_opts,
                    diff_search_view,
                    &diff_scroll,
                    diff_hscroll_x,
                    cx,
                )
                .into_any_element(),
            };

            div()
                .flex_1()
                .min_h_0()
                .flex()
                .overflow_hidden()
                .child(render_sidebar(tab, self.sidebar_width, cx))
                .child(Self::render_v_splitter(
                    "sidebar-resizer",
                    DragTarget::Sidebar,
                    cx,
                ))
                .child(main_view)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("尚未打开任何 Git 仓库"),
                )
                .child(
                    div()
                        .id("empty-open-repo-btn")
                        .px(px(14.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(Theme::accent())
                        .text_color(Theme::accent_fg())
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dispatch_menu_action(MenuAction::OpenRepoModal, cx);
                        }))
                        .child("+ 打开仓库 / Worktree"),
                )
                .into_any_element()
        };

        // 3. Resizable Bottom Activity Log Drawer
        let drawer = if self.cmd_drawer_open {
            let logs = self.all_logs();
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(Self::render_h_splitter(
                        "drawer-resizer",
                        DragTarget::DrawerHeight,
                        cx,
                    ))
                    .child(
                        div()
                            .h(px(self.drawer_height))
                            .bg(Theme::bg_sidebar())
                            .flex()
                            .flex_col()
                            .text_xs()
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
                                    .child("Git Activity Log（所有 UI 操作对应的真实 Git 命令）")
                                    .child(
                                        div()
                                            .id("drawer-close-btn")
                                            .cursor_pointer()
                                            .text_color(Theme::text_muted())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cmd_drawer_open = false;
                                                cx.notify();
                                            }))
                                            .child("✕"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("activity-log-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .w_full()
                                            .p(px(8.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .children(logs.into_iter().map(|e| {
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(4.0))
                                                    .bg(Theme::bg_card())
                                                    .border_1()
                                                    .border_color(Theme::border_subtle())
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
                                                            .overflow_hidden()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_color(if e.ok {
                                                                        Theme::success()
                                                                    } else {
                                                                        Theme::error()
                                                                    })
                                                                    .child(if e.ok {
                                                                        "●"
                                                                    } else {
                                                                        "✕"
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .whitespace_nowrap()
                                                                    .text_color(Theme::text_subtle())
                                                                    .child(SharedString::from(
                                                                        format!(
                                                                            "[{} · {}]",
                                                                            e.timestamp,
                                                                            e.repo_label
                                                                        ),
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .font_family(Theme::mono_font())
                                                                    .child(SharedString::from(
                                                                        e.command,
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(280.0))
                                                            .flex_shrink_0()
                                                            .truncate()
                                                            .whitespace_nowrap()
                                                            .text_right()
                                                            .text_color(Theme::text_muted())
                                                            .child(format!(
                                                                "{} · {}ms",
                                                                e.output_preview, e.duration_ms
                                                            )),
                                                    )
                                            })),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        // 4. Calm Single-Line Status Bar
        let latest = self.latest_log();
        let right_status = if let Some(tab) = self.active_tab() {
            let h = &tab.status.health;
            let mut segs: Vec<String> = Vec::new();
            if let Some(br) = tab.status.display_branch_opt() {
                segs.push(format!(
                    "{br} ↑{}{}",
                    tab.baseline_ahead,
                    if tab.baseline_behind > 0 {
                        format!(" ↓{}", tab.baseline_behind)
                    } else {
                        String::new()
                    }
                ));
            }
            if h.fsmonitor_enabled {
                segs.push("fsmonitor".to_string());
            }
            if h.untracked_cache_enabled {
                segs.push("untracked-cache".to_string());
            }
            if h.commit_graph_exists {
                segs.push("commit-graph".to_string());
            }
            if segs.is_empty() {
                "Ready".to_string()
            } else {
                segs.join(" · ")
            }
        } else {
            "Ready".to_string()
        };

        let status_bar = div()
            .h(px(26.0))
            .flex_shrink_0()
            .px(px(12.0))
            .bg(Theme::bg_sidebar())
            .border_t_1()
            .border_color(Theme::border())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .text_xs()
            .text_color(Theme::text_muted())
            .child(
                div()
                    .id("status-log-toggle")
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .hover(|s| s.text_color(Theme::text_primary()))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cmd_drawer_open = !this.cmd_drawer_open;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(latest
                                .as_ref()
                                .map(|l| if l.ok { Theme::success() } else { Theme::error() })
                                .unwrap_or_else(Theme::success)),
                    )
                    .child(div().truncate().child(SharedString::from(
                        latest
                            .map(|l| format!("{} ({}ms)", l.command, l.duration_ms))
                            .unwrap_or_else(|| "Ready".to_string()),
                    ))),
            )
            .when_some(self.running_task_label.clone(), |el, label| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(Theme::accent_soft())
                        .text_color(Theme::accent())
                        .child(SharedString::from(format!("● {label}")))
                        .child(
                            div()
                                .id("status-cancel-task-btn")
                                .px(px(5.0))
                                .rounded(px(3.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .text_color(Theme::error())
                                .hover(|s| s.bg(Theme::error_soft()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_running_git_task(cx);
                                }))
                                .child("取消"),
                        ),
                )
            })
            .child(
                div()
                    .id("status-repo-health-btn")
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::bg_hover()).text_color(Theme::text_primary()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_repo_health_modal(cx);
                    }))
                    .child(SharedString::from(right_status)),
            );

        // Root shell: handles native menu bar actions, blur, drag resize, and overlays
        div()
            .size_full()
            .relative()
            .bg(Theme::bg_base())
            .text_color(Theme::text_primary())
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &crate::OpenRepo, _, cx| {
                this.open_repo_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CloseActiveTab, _, cx| {
                if !this.tabs.is_empty() {
                    this.close_tab(this.active_tab_idx, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::RefreshRepo, _, cx| {
                this.refresh_active_tab(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenInTerminal, _, cx| {
                if let Some(p) = this.active_tab().map(|t| t.repo_path.clone()) {
                    this.dispatch_menu_action(MenuAction::OpenInTerminal(p), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::RevealInFinder, _, cx| {
                if let Some(p) = this.active_tab().map(|t| t.repo_path.clone()) {
                    this.dispatch_menu_action(MenuAction::RevealPath(p), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::FindInDiff, _, cx| {
                this.open_diff_search(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::NextDiffHunk, _, cx| {
                this.jump_diff_hunk(1, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PrevDiffHunk, _, cx| {
                this.jump_diff_hunk(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CopyDiffSelection, _, cx| {
                this.copy_active_diff(false, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CopyDiffAll, _, cx| {
                this.copy_active_diff(true, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::SwitchLocalChanges, _, cx| {
                this.set_active_view(ActiveView::LocalChanges, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::SwitchBranchDiff, _, cx| {
                this.set_active_view(ActiveView::BranchDiff, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::SwitchCommits, _, cx| {
                this.view_head_commits(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleDiffSplit, _, cx| {
                this.set_diff_split_mode(!this.diff_split_mode, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleIgnoreWhitespace, _, cx| {
                this.toggle_diff_ignore_whitespace(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleFullContext, _, cx| {
                this.toggle_diff_full_context(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleLogDrawer, _, cx| {
                this.cmd_drawer_open = !this.cmd_drawer_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::ToggleTheme, _, cx| {
                this.toggle_theme(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeSoftPaper, _, cx| {
                this.set_app_theme(ThemeId::SoftPaper, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeSageMist, _, cx| {
                this.set_app_theme(ThemeId::SageMist, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeClassicLight, _, cx| {
                this.set_app_theme(ThemeId::ClassicLight, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeNordMist, _, cx| {
                this.set_app_theme(ThemeId::NordMist, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeWarmDusk, _, cx| {
                this.set_app_theme(ThemeId::WarmDusk, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::ThemeClassicDark, _, cx| {
                this.set_app_theme(ThemeId::ClassicDark, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenCommandPalette, _, cx| {
                this.open_command_palette(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::FetchPruneAll, _, cx| {
                this.action_fetch_prune_all(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PullRebase, _, cx| {
                this.action_pull_rebase(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::NewBranch, _, cx| {
                this.open_new_branch_modal(None, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::NewWorktree, _, cx| {
                this.open_new_worktree_modal(None, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::SearchBranches, _, cx| {
                this.open_branch_search_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::NewStash, _, cx| {
                this.open_new_stash_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenReflog, _, cx| {
                this.open_reflog_modal(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::OpenRepoHealth, _, cx| {
                this.open_repo_health_modal(cx);
            }))
            .on_action(cx.listener(|_, _: &crate::MinimizeWindow, window, _| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_, _: &crate::ZoomWindow, window, _| {
                window.zoom_window();
            }))
            .on_action(cx.listener(|this, _: &crate::PrevTab, _, cx| {
                if this.tabs.len() > 1 {
                    let prev = (this.active_tab_idx + this.tabs.len() - 1) % this.tabs.len();
                    this.switch_tab(prev, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::NextTab, _, cx| {
                if this.tabs.len() > 1 {
                    let next = (this.active_tab_idx + 1) % this.tabs.len();
                    this.switch_tab(next, cx);
                }
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.focused_inline_input.is_some() {
                        this.focused_inline_input = None;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_drag(cx);
                }),
            )
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(tab_bar)
            .child(body)
            .when_some(drawer, |el, d| el.child(d))
            .child(status_bar)
            .when(self.theme_menu_open, |el| {
                let active_t = current_theme();
                let right_offset = if is_macos { px(120.0) } else { px(250.0) };
                el.child(
                    div()
                        .id("theme-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.theme_menu_open = false;
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.theme_menu_open = false;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("theme-menu-card")
                                .absolute()
                                .top(px(40.0))
                                .right(right_offset)
                                .w(px(236.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .bg(Theme::bg_card())
                                .border_1()
                                .border_color(Theme::border())
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .text_xs()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .px(px(12.0))
                                        .py(px(4.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::text_muted())
                                        .child("外观主题（温和护眼色系）"),
                                )
                                .children(ThemeId::ALL.into_iter().enumerate().map(|(idx, tid)| {
                                    let is_cur = tid == active_t;
                                    div()
                                        .flex()
                                        .flex_col()
                                        .when(idx == 3, |d| {
                                            d.child(
                                                div()
                                                    .my(px(4.0))
                                                    .h(px(1.0))
                                                    .bg(Theme::border_subtle()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id(("theme-opt", idx))
                                                .px(px(12.0))
                                                .py(px(6.0))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .when(is_cur, |s| {
                                                    s.bg(Theme::accent_soft())
                                                        .text_color(Theme::accent())
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                })
                                                .when(!is_cur, |s| {
                                                    s.text_color(Theme::text_primary())
                                                        .hover(|h| h.bg(Theme::bg_hover()))
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.set_app_theme(tid, cx);
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .w(px(14.0))
                                                                .h(px(14.0))
                                                                .rounded_full()
                                                                .bg(tid.swatch_bg())
                                                                .border_1()
                                                                .border_color(Theme::border())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    div()
                                                                        .w(px(6.0))
                                                                        .h(px(6.0))
                                                                        .rounded_full()
                                                                        .bg(tid.swatch_accent()),
                                                                ),
                                                        )
                                                        .child(tid.label()),
                                                )
                                                .when(is_cur, |s| s.child("✓")),
                                        )
                                })),
                        ),
                )
            })
            .when_some(self.context_menu.clone(), |el, menu| {
                el.child(render_context_menu(&menu, cx))
            })
            .when_some(self.modal.clone(), |el, modal| {
                el.child(render_modal(
                    &modal,
                    self.active_tab(),
                    &self.session.recent_repos,
                    cx,
                ))
            })
            .when_some(self.toast.clone(), |el, t| {
                el.child(
                    div()
                        .id("toast-pill")
                        .absolute()
                        .bottom(px(34.0))
                        .right(px(14.0))
                        .max_w(px(420.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(Theme::bg_card())
                        .border_1()
                        .border_color(if t.is_error {
                            Theme::error()
                        } else {
                            Theme::border()
                        })
                        .shadow_md()
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toast = None;
                            cx.notify();
                        }))
                        .child(SharedString::from(t.message)),
                )
            })
    }
}

fn select_diff_range_in_tab(
    tab: &mut RepoTabState,
    anchor: (usize, usize),
    target: (usize, usize),
    is_editable: bool,
) {
    let diff_hunks = match &tab.view {
        ActiveView::LocalChanges => match &tab.working_diff {
            Some(DiffResult::Ready { hunks, .. }) => Some(hunks.iter().map(|h| h.lines.len()).collect::<Vec<_>>()),
            _ => None,
        },
        ActiveView::BranchDiff => match &tab.branch_diff_content {
            Some(DiffResult::Ready { hunks, .. }) => Some(hunks.iter().map(|h| h.lines.len()).collect::<Vec<_>>()),
            _ => None,
        },
        ActiveView::Commits => match &tab.commit_file_diff {
            Some(DiffResult::Ready { hunks, .. }) => Some(hunks.iter().map(|h| h.lines.len()).collect::<Vec<_>>()),
            _ => None,
        },
        ActiveView::Stash(_) => match &tab.stash_file_diff {
            Some(DiffResult::Ready { hunks, .. }) => Some(hunks.iter().map(|h| h.lines.len()).collect::<Vec<_>>()),
            _ => None,
        },
    };
    let Some(hunk_lens) = diff_hunks else {
        return;
    };
    let (start, end) = if anchor <= target {
        (anchor, target)
    } else {
        (target, anchor)
    };
    let set = if is_editable {
        &mut tab.selected_diff_lines
    } else {
        &mut tab.readonly_selected_lines
    };
    set.clear();
    for (hi, len) in hunk_lens.into_iter().enumerate() {
        for li in 0..len {
            if (hi, li) >= start && (hi, li) <= end {
                set.insert((hi, li));
            }
        }
    }
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    a.to_string_lossy()
        .replace('\\', "/")
        .eq_ignore_ascii_case(&b.to_string_lossy().replace('\\', "/"))
}
