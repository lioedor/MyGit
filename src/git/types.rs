use std::path::PathBuf;

/// Single audited entry in the transparent Git Activity Log.
#[derive(Debug, Clone)]
pub struct CommandLogEntry {
    pub timestamp: String,
    pub repo_label: String,
    pub command: String,
    pub duration_ms: u64,
    pub ok: bool,
    pub output_preview: String,
}

/// Huge-repo configuration health indicators.
#[derive(Debug, Clone, Default)]
pub struct RepoHealth {
    pub fsmonitor_enabled: bool,
    pub untracked_cache_enabled: bool,
    pub commit_graph_exists: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Unmerged,
}

impl FileChangeKind {
    pub fn short_code(self) -> &'static str {
        match self {
            FileChangeKind::Modified => "M",
            FileChangeKind::Added => "A",
            FileChangeKind::Deleted => "D",
            FileChangeKind::Renamed => "R",
            FileChangeKind::Copied => "C",
            FileChangeKind::Untracked => "?",
            FileChangeKind::Unmerged => "U",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatusItem {
    pub path: String,
    pub orig_path: Option<String>,
    pub kind: FileChangeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    Rebase,
    CherryPick,
    Merge,
}

impl OperationKind {
    pub fn label(self) -> &'static str {
        match self {
            OperationKind::Rebase => "Rebase",
            OperationKind::CherryPick => "Cherry-pick",
            OperationKind::Merge => "Merge",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationState {
    pub kind: OperationKind,
    pub onto: Option<String>,
    pub step: Option<usize>,
    pub total: Option<usize>,
    pub current_sha: Option<String>,
    pub current_msg: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct StatusSnapshot {
    pub head_branch: Option<String>,
    pub detached_sha: Option<String>,
    #[allow(dead_code)]
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub conflicts: Vec<FileStatusItem>,
    pub staged: Vec<FileStatusItem>,
    pub unstaged: Vec<FileStatusItem>,
    pub operation: Option<OperationState>,
    pub health: RepoHealth,
}

impl StatusSnapshot {
    pub fn display_branch_opt(&self) -> Option<String> {
        if let Some(b) = &self.head_branch {
            Some(b.clone())
        } else if let Some(sha) = &self.detached_sha {
            Some(format!("detached@{}", &sha[..sha.len().min(7)]))
        } else {
            None
        }
    }

    pub fn display_branch(&self) -> String {
        self.display_branch_opt().unwrap_or_default()
    }

    pub fn total_changes(&self) -> usize {
        self.conflicts.len() + self.staged.len() + self.unstaged.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone)]
pub enum DiffResult {
    Ready {
        path: String,
        add: usize,
        del: usize,
        is_binary: bool,
        truncated: bool,
        hunks: Vec<DiffHunk>,
    },
    TooLarge {
        path: String,
        bytes: usize,
        line_count: usize,
    },
    Directory {
        path: String,
        hint: String,
    },
    Error {
        path: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractiveRebaseAction {
    Pick,
    Squash,
    Fixup,
    Reword,
    Drop,
}

impl InteractiveRebaseAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pick => "Pick",
            Self::Squash => "Squash",
            Self::Fixup => "Fixup",
            Self::Reword => "Reword",
            Self::Drop => "Drop",
        }
    }

    pub fn git_verb(self) -> &'static str {
        match self {
            Self::Pick => "pick",
            Self::Squash => "squash",
            Self::Fixup => "fixup",
            Self::Reword => "reword",
            Self::Drop => "drop",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Pick => Self::Fixup,
            Self::Fixup => Self::Squash,
            Self::Squash => Self::Reword,
            Self::Reword => Self::Drop,
            Self::Drop => Self::Pick,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveRebaseEntry {
    pub sha: String,
    pub short_sha: String,
    pub title: String,
    pub action: InteractiveRebaseAction,
    pub custom_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub title: String,
    pub author: String,
    pub relative_date: String,
    pub is_local: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDetailMeta {
    pub sha: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFileStat {
    pub path: String,
    pub status: FileChangeKind,
    pub add: usize,
    pub del: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BranchKind {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchInfo {
    pub name: String,
    pub kind: BranchKind,
    pub is_head: bool,
    pub upstream: Option<String>,
    pub short_sha: String,
}

#[derive(Debug, Clone, Default)]
pub struct BranchList {
    pub local: Vec<BranchInfo>,
    pub remote: Vec<BranchInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub name: String,
    pub head_sha: String,
    pub branch: Option<String>,
    pub is_bare: bool,
    pub is_detached: bool,
    pub is_locked: bool,
    pub is_main: bool,
}

impl WorktreeInfo {
    pub fn branch_display(&self) -> String {
        if let Some(b) = &self.branch {
            b.clone()
        } else if self.is_detached {
            format!(
                "detached@{}",
                &self.head_sha[..self.head_sha.len().min(7)]
            )
        } else if self.is_bare {
            "(bare)".to_string()
        } else {
            "(unknown)".to_string()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub reference: String,
    pub age: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictResolution {
    Ours,
    Theirs,
    Both,
    #[allow(dead_code)]
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictBlock {
    pub id: usize,
    pub ours_label: String,
    pub base_label: Option<String>,
    pub theirs_label: String,
    pub ours: Vec<String>,
    pub base: Option<Vec<String>>,
    pub theirs: Vec<String>,
    pub resolution: Option<ConflictResolution>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictSegment {
    Normal(Vec<String>),
    Conflict(ConflictBlock),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictFileData {
    pub path: String,
    pub segments: Vec<ConflictSegment>,
}

impl ConflictFileData {
    pub fn conflict_count(&self) -> usize {
        self.segments
            .iter()
            .filter(|s| matches!(s, ConflictSegment::Conflict(_)))
            .count()
    }

    pub fn resolved_count(&self) -> usize {
        self.segments
            .iter()
            .filter(|s| matches!(s, ConflictSegment::Conflict(b) if b.resolution.is_some()))
            .count()
    }

    pub fn all_resolved(&self) -> bool {
        self.conflict_count() > 0 && self.resolved_count() == self.conflict_count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchDiffFile {
    pub path: String,
    pub status: FileChangeKind,
    pub add: usize,
    pub del: usize,
    pub in_working_tree: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Mixed => "Mixed",
            Self::Hard => "Hard",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffOptions {
    pub ignore_whitespace: bool,
    pub full_context: bool,
}

impl DiffOptions {
    pub fn context_arg(self) -> &'static str {
        if self.full_context {
            "-U99999"
        } else {
            "-U3"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogEntry {
    pub sha: String,
    pub short_sha: String,
    pub selector: String,
    pub action_msg: String,
    pub relative_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    pub line_no: usize,
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub date: String,
    pub summary: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoSearchKind {
    All,
    Message,
    Author,
    Sha,
    Content,
}
