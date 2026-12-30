use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;

use crate::git::query::{
    detect_default_baseline, detect_repo_health, load_ahead_behind, load_branch_diff_files,
    load_branches, load_commit_stack, load_stashes, load_status_fast, load_worktrees,
    resolve_git_dir,
};
use crate::git::runner::{CommandLogSink, GitRunner};
use crate::git::types::{
    BranchDiffFile, BranchList, CommitDetailMeta, CommitFileStat, CommitInfo, ConflictFileData,
    DiffResult, RepoHealth, RepoSearchKind, StashEntry, StatusSnapshot, WorktreeInfo,
};
use crate::state::session::RepoPrefs;
use crate::ui::text_input::TextField;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveView {
    LocalChanges,
    BranchDiff,
    Commits,
    Stash(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectedWorkingFile {
    Conflict(String),
    Staged(String),
    Unstaged { path: String, untracked: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistorySearchScope {
    All,
    Message,
    Author,
    Sha,
    Content,
}

impl HistorySearchScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Message => "提交信息",
            Self::Author => "作者",
            Self::Sha => "SHA",
            Self::Content => "代码 -S",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::All => "过滤提交（回车全库搜索）…",
            Self::Message => "搜索提交信息（回车全库）…",
            Self::Author => "搜索作者名（回车全库）…",
            Self::Sha => "搜索 Commit SHA（回车全库）…",
            Self::Content => "按代码内容 -S 回车搜索…",
        }
    }

    pub fn to_repo_search_kind(self) -> RepoSearchKind {
        match self {
            Self::All => RepoSearchKind::All,
            Self::Message => RepoSearchKind::Message,
            Self::Author => RepoSearchKind::Author,
            Self::Sha => RepoSearchKind::Sha,
            Self::Content => RepoSearchKind::Content,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareBase {
    DefaultBaseline,
    Custom {
        ref_spec: String,
        label: String,
        title: Option<String>,
    },
}

/// Secondary metadata snapshot loaded in parallel off the UI thread (Phase 2),
/// so `Local Changes` updates immediately from `load_status_fast` without waiting.
pub struct TabSecondaryPayload {
    pub health: RepoHealth,
    pub branches: BranchList,
    pub worktrees: Vec<WorktreeInfo>,
    pub stashes: Vec<StashEntry>,
    pub baseline_ref: Option<String>,
    pub baseline_ahead: usize,
    pub baseline_behind: usize,
    pub local_commits: Vec<CommitInfo>,
    pub baseline_commits: Vec<CommitInfo>,
    pub has_more_baseline: bool,
    pub branch_diff_files: Vec<BranchDiffFile>,
}

/// Complete live state for a single open repository / worktree Tab.
pub struct RepoTabState {
    pub id: u64,
    pub repo_path: PathBuf,
    pub title: String,
    pub loading: bool,
    pub status_refresh_in_flight: bool,
    pub status_refresh_pending: bool,
    pub full_refresh_in_flight: bool,
    pub full_refresh_pending: bool,

    pub status: StatusSnapshot,
    pub branches: BranchList,
    pub worktrees: Vec<WorktreeInfo>,
    pub stashes: Vec<StashEntry>,

    pub baseline_ref: Option<String>,
    pub baseline_ahead: usize,
    pub baseline_behind: usize,
    pub local_commits: Vec<CommitInfo>,
    pub baseline_commits: Vec<CommitInfo>,
    pub baseline_limit: usize,
    pub has_more_baseline: bool,

    pub view: ActiveView,

    // Local Changes state
    pub selected_working_file: Option<SelectedWorkingFile>,
    pub working_diff: Option<DiffResult>,
    pub working_diff_loading: bool,
    pub selected_diff_lines: HashSet<(usize, usize)>,
    pub active_conflict: Option<ConflictFileData>,
    pub commit_message: TextField,
    pub amend_mode: bool,
    pub staged_expanded: bool,
    pub unstaged_expanded: bool,

    // Branch Diff state
    pub branch_diff_base: CompareBase,
    pub branch_diff_include_wt: bool,
    pub branch_diff_files: Vec<BranchDiffFile>,
    pub branch_diff_filter: TextField,
    pub selected_branch_diff_path: Option<String>,
    pub branch_diff_content: Option<DiffResult>,

    // Commits view state
    pub viewing_branch: Option<String>,
    pub viewing_branch_commits: Vec<CommitInfo>,
    pub history_filter: TextField,
    pub history_filter_applied: String,
    pub history_search_scope: HistorySearchScope,
    pub full_repo_search_results: Option<Vec<CommitInfo>>,
    pub full_repo_search_query: Option<String>,
    pub full_repo_search_loading: bool,
    pub selected_commit_shas: Vec<String>,
    pub commit_detail_meta: Option<CommitDetailMeta>,
    pub commit_body_expanded: bool,
    pub commit_files_filter: TextField,
    pub commit_files: Vec<CommitFileStat>,
    pub selected_commit_file_idx: usize,
    pub commit_file_diff: Option<DiffResult>,
    pub readonly_selected_lines: HashSet<(usize, usize)>,
    pub diff_selection_anchor: Option<(usize, usize)>,

    // Stash view state
    pub selected_stash_files: Vec<CommitFileStat>,
    pub selected_stash_file_idx: usize,
    pub stash_file_diff: Option<DiffResult>,

    // Sidebar per-tab expansion & pins (Local/Remote collapsed by default for huge repos!)
    pub local_branches_expanded: bool,
    pub remote_branches_expanded: bool,
    pub worktrees_expanded: bool,
    pub stashes_expanded: bool,
    pub pinned_local: Vec<String>,
    pub pinned_remote: Vec<String>,

    pub last_error: Option<String>,
}

impl RepoTabState {
    pub fn new(id: u64, repo_path: PathBuf, prefs: Option<&RepoPrefs>) -> Self {
        let title = repo_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo")
            .to_string();

        Self {
            id,
            repo_path,
            title,
            loading: true,
            status_refresh_in_flight: false,
            status_refresh_pending: false,
            full_refresh_in_flight: false,
            full_refresh_pending: false,
            status: StatusSnapshot::default(),
            branches: BranchList::default(),
            worktrees: Vec::new(),
            stashes: Vec::new(),
            baseline_ref: prefs.and_then(|p| p.default_baseline.clone()),
            baseline_ahead: 0,
            baseline_behind: 0,
            local_commits: Vec::new(),
            baseline_commits: Vec::new(),
            baseline_limit: 40,
            has_more_baseline: false,
            view: ActiveView::Commits,
            selected_working_file: None,
            working_diff: None,
            working_diff_loading: false,
            selected_diff_lines: HashSet::new(),
            active_conflict: None,
            commit_message: TextField::default(),
            amend_mode: false,
            staged_expanded: true,
            unstaged_expanded: true,
            branch_diff_base: CompareBase::DefaultBaseline,
            branch_diff_include_wt: false,
            branch_diff_files: Vec::new(),
            branch_diff_filter: TextField::default(),
            selected_branch_diff_path: None,
            branch_diff_content: None,
            viewing_branch: None,
            viewing_branch_commits: Vec::new(),
            history_filter: TextField::default(),
            history_filter_applied: String::new(),
            history_search_scope: HistorySearchScope::All,
            full_repo_search_results: None,
            full_repo_search_query: None,
            full_repo_search_loading: false,
            selected_commit_shas: Vec::new(),
            commit_detail_meta: None,
            commit_body_expanded: false,
            commit_files_filter: TextField::default(),
            commit_files: Vec::new(),
            selected_commit_file_idx: 0,
            commit_file_diff: None,
            readonly_selected_lines: HashSet::new(),
            diff_selection_anchor: None,
            selected_stash_files: Vec::new(),
            selected_stash_file_idx: 0,
            stash_file_diff: None,
            local_branches_expanded: false,
            remote_branches_expanded: false,
            worktrees_expanded: true,
            stashes_expanded: true,
            pinned_local: prefs.map(|p| p.pinned_local.clone()).unwrap_or_default(),
            pinned_remote: prefs.map(|p| p.pinned_remote.clone()).unwrap_or_default(),
            last_error: None,
        }
    }

    pub fn effective_compare_ref(&self) -> Option<String> {
        match &self.branch_diff_base {
            CompareBase::DefaultBaseline => self.baseline_ref.clone(),
            CompareBase::Custom { ref_spec, .. } => Some(ref_spec.clone()),
        }
    }

    pub fn effective_compare_label(&self) -> String {
        match &self.branch_diff_base {
            CompareBase::DefaultBaseline => self
                .baseline_ref
                .clone()
                .unwrap_or_else(|| "HEAD~1".to_string()),
            CompareBase::Custom { label, .. } => label.clone(),
        }
    }

    pub fn ensure_default_pins(&mut self) {
        if self.pinned_local.is_empty() {
            if let Some(head) = &self.status.head_branch {
                self.pinned_local.push(head.clone());
            }
        }
        if self.pinned_remote.is_empty() {
            if let Some(base) = &self.baseline_ref {
                if self.branches.remote.iter().any(|b| &b.name == base) {
                    self.pinned_remote.push(base.clone());
                }
            }
        }
    }

    pub fn to_prefs(&self) -> RepoPrefs {
        RepoPrefs {
            pinned_local: self.pinned_local.clone(),
            pinned_remote: self.pinned_remote.clone(),
            default_baseline: self.baseline_ref.clone(),
        }
    }

    pub fn is_refreshing(&self) -> bool {
        self.status_refresh_in_flight || self.full_refresh_in_flight
    }

    /// Applies Phase 1 fast working-tree status immediately so Local Changes never waits
    /// on branches / commits / branch diff queries.
    pub fn apply_status_update(&mut self, mut status: StatusSnapshot) {
        self.loading = false;
        self.last_error = None;
        // Preserve previously detected repo health until Phase 2 refreshes it
        status.health = self.status.health.clone();
        self.status = status;

        // Keep Branch Diff working-tree dirty indicators in sync immediately
        if !self.branch_diff_files.is_empty() {
            let wt_paths: HashSet<&str> = self
                .status
                .staged
                .iter()
                .chain(self.status.unstaged.iter())
                .map(|f| f.path.as_str())
                .collect();
            for f in &mut self.branch_diff_files {
                f.in_working_tree = wt_paths.contains(f.path.as_str());
            }
        }

        // Validate current working file selection against fresh status
        let selection_still_valid = match &self.selected_working_file {
            Some(SelectedWorkingFile::Conflict(p)) => {
                self.status.conflicts.iter().any(|c| &c.path == p)
            }
            Some(SelectedWorkingFile::Staged(p)) => {
                self.status.conflicts.is_empty() && self.status.staged.iter().any(|f| &f.path == p)
            }
            Some(SelectedWorkingFile::Unstaged { path, .. }) => {
                self.status.conflicts.is_empty()
                    && self.status.unstaged.iter().any(|f| &f.path == path)
            }
            None => false,
        };

        if !selection_still_valid {
            if let Some(c) = self.status.conflicts.first() {
                self.selected_working_file = Some(SelectedWorkingFile::Conflict(c.path.clone()));
            } else if let Some(f) = self.status.unstaged.first() {
                self.selected_working_file = Some(SelectedWorkingFile::Unstaged {
                    path: f.path.clone(),
                    untracked: f.kind == crate::git::types::FileChangeKind::Untracked,
                });
            } else if let Some(f) = self.status.staged.first() {
                self.selected_working_file = Some(SelectedWorkingFile::Staged(f.path.clone()));
            } else {
                self.selected_working_file = None;
                self.working_diff = None;
                self.active_conflict = None;
            }
        }
        self.ensure_default_pins();
    }

    /// Applies Phase 2 secondary metadata (branches, worktrees, stashes, commits, branch diff).
    pub fn apply_secondary_refresh(&mut self, payload: TabSecondaryPayload) {
        self.loading = false;
        self.last_error = None;
        self.status.health = payload.health;
        self.branches = payload.branches;
        self.worktrees = payload.worktrees;
        self.stashes = payload.stashes;
        self.baseline_ref = payload.baseline_ref;
        if self.baseline_ref.is_some() {
            self.baseline_ahead = payload.baseline_ahead;
            self.baseline_behind = payload.baseline_behind;
        } else {
            self.baseline_ahead = self.status.ahead;
            self.baseline_behind = self.status.behind;
        }
        self.local_commits = payload.local_commits;
        self.baseline_commits = payload.baseline_commits;
        self.has_more_baseline = payload.has_more_baseline;
        self.branch_diff_files = payload.branch_diff_files;
        self.ensure_default_pins();

        // Ensure valid commit selection
        let all_shas: HashSet<&str> = self
            .local_commits
            .iter()
            .chain(self.baseline_commits.iter())
            .map(|c| c.sha.as_str())
            .collect();
        self.selected_commit_shas
            .retain(|s| all_shas.contains(s.as_str()));
        if self.selected_commit_shas.is_empty() {
            if let Some(first) = self
                .local_commits
                .first()
                .or_else(|| self.baseline_commits.first())
            {
                self.selected_commit_shas.push(first.sha.clone());
            }
        }

        // Ensure valid branch diff selection
        if let Some(sel) = &self.selected_branch_diff_path {
            if !self.branch_diff_files.iter().any(|f| &f.path == sel) {
                self.selected_branch_diff_path =
                    self.branch_diff_files.first().map(|f| f.path.clone());
            }
        } else {
            self.selected_branch_diff_path = self.branch_diff_files.first().map(|f| f.path.clone());
        }
    }
}

/// Phase 1: Ultra-fast working tree status refresh (single `git status` command).
pub fn fetch_tab_status(repo_path: PathBuf, log_sink: CommandLogSink) -> Result<StatusSnapshot> {
    let runner = GitRunner::new(&repo_path, Some(log_sink));
    load_status_fast(&runner)
}

/// Phase 2: Runs secondary read-only refresh queries IN PARALLEL off the UI thread.
pub fn fetch_tab_secondary_refresh(
    repo_path: PathBuf,
    preferred_baseline: Option<String>,
    compare_override: Option<String>,
    include_wt_in_branch_diff: bool,
    baseline_limit: usize,
    wt_paths: HashSet<String>,
    log_sink: CommandLogSink,
) -> Result<TabSecondaryPayload> {
    let runner = GitRunner::new(&repo_path, Some(log_sink));

    // Step A: Run branches, worktrees, stashes, and repo health in parallel.
    // If preferred_baseline is already known, also run commits + ahead/behind + branch_diff right away!
    let (branches_res, worktrees, stashes, health) = std::thread::scope(|s| {
        let r_br = runner.clone();
        let r_wt = runner.clone();
        let r_st = runner.clone();
        let r_hl = runner.clone();

        let h_br = s.spawn(move || load_branches(&r_br));
        let h_wt = s.spawn(move || load_worktrees(&r_wt).unwrap_or_default());
        let h_st = s.spawn(move || load_stashes(&r_st).unwrap_or_default());
        let h_hl = s.spawn(move || {
            let gd = resolve_git_dir(&r_hl);
            detect_repo_health(&r_hl, gd.as_deref())
        });

        (
            h_br.join().expect("branches thread panicked"),
            h_wt.join().expect("worktrees thread panicked"),
            h_st.join().expect("stashes thread panicked"),
            h_hl.join().expect("health thread panicked"),
        )
    });
    let branches = branches_res?;

    let baseline_ref = preferred_baseline
        .filter(|b| {
            branches.remote.iter().any(|r| &r.name == b)
                || branches.local.iter().any(|l| &l.name == b)
        })
        .or_else(|| detect_default_baseline(&runner, &branches));

    let effective_compare = compare_override.or_else(|| baseline_ref.clone());

    // Step B: Run ahead/behind, commit stack, and branch diff files in parallel!
    let ((baseline_ahead, baseline_behind), commits_res, branch_diff_files) =
        std::thread::scope(|s| {
            let r_ab = runner.clone();
            let r_cm = runner.clone();
            let r_bd = runner.clone();
            let base_ab = baseline_ref.clone();
            let base_cm = baseline_ref.clone();
            let cmp_bd = effective_compare.clone();
            let wt_ref = &wt_paths;

            let h_ab = s.spawn(move || {
                base_ab
                    .as_deref()
                    .map(|b| load_ahead_behind(&r_ab, b))
                    .unwrap_or((0, 0))
            });
            let h_cm = s.spawn(move || load_commit_stack(&r_cm, base_cm.as_deref(), baseline_limit));
            let h_bd = s.spawn(move || {
                if let Some(cmp) = cmp_bd.as_deref() {
                    load_branch_diff_files(&r_bd, cmp, include_wt_in_branch_diff, wt_ref)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            });

            (
                h_ab.join().expect("ahead/behind thread panicked"),
                h_cm.join().expect("commits thread panicked"),
                h_bd.join().expect("branch_diff thread panicked"),
            )
        });

    let (local_commits, baseline_commits, has_more_baseline) = commits_res?;

    Ok(TabSecondaryPayload {
        health,
        branches,
        worktrees,
        stashes,
        baseline_ref,
        baseline_ahead,
        baseline_behind,
        local_commits,
        baseline_commits,
        has_more_baseline,
        branch_diff_files,
    })
}
