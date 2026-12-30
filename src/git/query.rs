use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::git::parser::{
    parse_conflict_file, parse_log_lines, parse_numstat_and_status, parse_stash_list,
    parse_status_v2, parse_unified_diff, parse_worktree_porcelain,
};
use crate::git::runner::GitRunner;
use crate::git::types::{
    BlameLine, BranchDiffFile, BranchInfo, BranchKind, BranchList, CommitDetailMeta,
    CommitFileStat, CommitInfo, ConflictFileData, DiffOptions, DiffResult, InteractiveRebaseAction,
    InteractiveRebaseEntry, OperationKind, OperationState, ReflogEntry, RepoHealth, RepoSearchKind,
    StashEntry, StatusSnapshot, WorktreeInfo,
};

/// Resolves the canonical toplevel working tree path for any path inside a Git repo/worktree.
pub fn discover_repo_root(path: &Path) -> Result<PathBuf> {
    let runner = GitRunner::new(path, None);
    let out = runner.run_readonly(&["rev-parse", "--show-toplevel"])?;
    if !out.success() {
        bail!(
            "{} is not a Git repository: {}",
            path.display(),
            out.combined_error()
        );
    }
    Ok(PathBuf::from(out.stdout.trim()))
}

/// Resolves the gitdir quickly via `.git` filesystem lookup (0 subprocesses), falling back to `git rev-parse --git-dir`.
pub fn resolve_git_dir(runner: &GitRunner) -> Option<PathBuf> {
    let dot_git = runner.repo_path().join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file() {
        if let Ok(content) = fs::read_to_string(&dot_git) {
            if let Some(rest) = content
                .lines()
                .next()
                .and_then(|l| l.trim().strip_prefix("gitdir:"))
            {
                let raw = PathBuf::from(rest.trim());
                return Some(if raw.is_absolute() {
                    raw
                } else {
                    runner.repo_path().join(raw)
                });
            }
        }
    }
    let out = runner.run_readonly(&["rev-parse", "--git-dir"]).ok()?;
    if !out.success() {
        return None;
    }
    let raw = PathBuf::from(out.stdout.trim());
    if raw.is_absolute() {
        Some(raw)
    } else {
        Some(runner.repo_path().join(raw))
    }
}

/// Detects the most natural default baseline ref (`@{u}`, `origin/dev`, `origin/main`, `origin/master`).
pub fn detect_default_baseline(runner: &GitRunner, branches: &BranchList) -> Option<String> {
    if let Ok(out) = runner.run_readonly(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{u}",
    ]) {
        if out.success() {
            let s = out.stdout.trim();
            if !s.is_empty() && s != "@{u}" {
                return Some(s.to_string());
            }
        }
    }

    for candidate in ["origin/dev", "origin/main", "origin/master", "upstream/dev", "upstream/main"] {
        if branches.remote.iter().any(|b| b.name == candidate) {
            return Some(candidate.to_string());
        }
    }

    branches.remote.first().map(|b| b.name.clone())
}

/// Fast critical-path status query for huge repos: runs ONLY a single `git status` command
/// with `--untracked-files=normal` (avoids recursing into huge untracked build directories)
/// and checks `.git` operation markers directly on disk without extra `git config` spawns.
pub fn load_status_fast(runner: &GitRunner) -> Result<StatusSnapshot> {
    let out = runner.run_readonly(&[
        "status",
        "--porcelain=v2",
        "--branch",
        "--untracked-files=normal",
    ])?;
    if !out.success() {
        bail!("git status failed: {}", out.combined_error());
    }

    let parsed = parse_status_v2(&out.stdout);
    let git_dir = resolve_git_dir(runner);
    let operation = git_dir.as_deref().and_then(detect_operation_state);

    Ok(StatusSnapshot {
        head_branch: parsed.head_branch,
        detached_sha: parsed.detached_sha,
        upstream: parsed.upstream,
        ahead: parsed.ahead,
        behind: parsed.behind,
        conflicts: parsed.conflicts,
        staged: parsed.staged,
        unstaged: parsed.unstaged,
        operation,
        health: RepoHealth::default(),
    })
}

/// Loads working tree status, active rebase/cherry-pick state, and huge-repo health indicators.
#[cfg(test)]
pub fn load_status(runner: &GitRunner) -> Result<StatusSnapshot> {
    let mut snap = load_status_fast(runner)?;
    let git_dir = resolve_git_dir(runner);
    snap.health = detect_repo_health(runner, git_dir.as_deref());
    Ok(snap)
}

fn detect_operation_state(git_dir: &Path) -> Option<OperationState> {
    let rebase_merge = git_dir.join("rebase-merge");
    if rebase_merge.is_dir() {
        let step = read_trimmed(&rebase_merge.join("msgnum")).and_then(|s| s.parse().ok());
        let total = read_trimmed(&rebase_merge.join("end")).and_then(|s| s.parse().ok());
        let onto = read_trimmed(&rebase_merge.join("onto"));
        let current_sha = read_trimmed(&rebase_merge.join("stopped-sha"));
        let current_msg = read_trimmed(&rebase_merge.join("message"))
            .and_then(|s| s.lines().next().map(ToString::to_string));
        return Some(OperationState {
            kind: OperationKind::Rebase,
            onto,
            step,
            total,
            current_sha,
            current_msg,
        });
    }

    let rebase_apply = git_dir.join("rebase-apply");
    if rebase_apply.is_dir() {
        let step = read_trimmed(&rebase_apply.join("next")).and_then(|s| s.parse().ok());
        let total = read_trimmed(&rebase_apply.join("last")).and_then(|s| s.parse().ok());
        let onto = read_trimmed(&rebase_apply.join("onto"));
        return Some(OperationState {
            kind: OperationKind::Rebase,
            onto,
            step,
            total,
            current_sha: None,
            current_msg: None,
        });
    }

    let cp_head = git_dir.join("CHERRY_PICK_HEAD");
    if cp_head.is_file() {
        let sha = read_trimmed(&cp_head);
        let msg = read_trimmed(&git_dir.join("MERGE_MSG"))
            .and_then(|s| s.lines().next().map(ToString::to_string));
        return Some(OperationState {
            kind: OperationKind::CherryPick,
            onto: None,
            step: Some(1),
            total: Some(1),
            current_sha: sha,
            current_msg: msg,
        });
    }

    let merge_head = git_dir.join("MERGE_HEAD");
    if merge_head.is_file() {
        return Some(OperationState {
            kind: OperationKind::Merge,
            onto: None,
            step: None,
            total: None,
            current_sha: read_trimmed(&merge_head),
            current_msg: read_trimmed(&git_dir.join("MERGE_MSG"))
                .and_then(|s| s.lines().next().map(ToString::to_string)),
        });
    }

    None
}

pub fn detect_repo_health(runner: &GitRunner, git_dir: Option<&Path>) -> RepoHealth {
    let fsmonitor_enabled = runner
        .run_readonly(&["config", "--bool", "--get", "core.fsmonitor"])
        .ok()
        .map(|o| o.success() && o.stdout.trim() == "true")
        .unwrap_or(false);

    let untracked_cache_enabled = runner
        .run_readonly(&["config", "--get", "core.untrackedCache"])
        .ok()
        .map(|o| o.success() && matches!(o.stdout.trim(), "true" | "keep"))
        .unwrap_or(false);

    let commit_graph_exists = git_dir
        .map(|d| {
            let common = read_trimmed(&d.join("commondir"))
                .map(|rel| d.join(rel))
                .unwrap_or_else(|| d.to_path_buf());
            common.join("objects/info/commit-graph").exists()
                || common
                    .join("objects/info/commit-graphs/commit-graph-chain")
                    .exists()
        })
        .unwrap_or(false);

    RepoHealth {
        fsmonitor_enabled,
        untracked_cache_enabled,
        commit_graph_exists,
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// Loads local commits ahead of `baseline_ref` plus a paged slice of baseline commits,
/// along with an exact `has_more_baseline` flag so "加载更多" only appears when more history exists.
pub fn load_commit_stack(
    runner: &GitRunner,
    baseline_ref: Option<&str>,
    baseline_limit: usize,
) -> Result<(Vec<CommitInfo>, Vec<CommitInfo>, bool)> {
    const FMT: &str = "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cd%x1f%D";
    const DATE_FMT: &str = "--date=format:%Y-%m-%d %H:%M";
    let fetch_limit = baseline_limit.saturating_add(1).to_string();

    if let Some(base) = baseline_ref {
        let verify = runner.run_readonly(&["rev-parse", "--verify", "--quiet", base])?;
        if verify.success() {
            let range = format!("{base}..HEAD");
            let local_out =
                runner.run_readonly(&["log", DATE_FMT, FMT, "-n", "100", &range])?;
            let local_commits = if local_out.success() {
                parse_log_lines(&local_out.stdout, true)
            } else {
                Vec::new()
            };

            let base_out =
                runner.run_readonly(&["log", DATE_FMT, FMT, "-n", &fetch_limit, base])?;
            let mut baseline_commits = if base_out.success() {
                parse_log_lines(&base_out.stdout, false)
            } else {
                Vec::new()
            };
            let has_more = baseline_commits.len() > baseline_limit;
            baseline_commits.truncate(baseline_limit);

            return Ok((local_commits, baseline_commits, has_more));
        }
    }

    let head_out = runner.run_readonly(&["log", DATE_FMT, FMT, "-n", &fetch_limit, "HEAD"])?;
    let mut commits = if head_out.success() {
        parse_log_lines(&head_out.stdout, true)
    } else {
        Vec::new()
    };
    let has_more = commits.len() > baseline_limit;
    commits.truncate(baseline_limit);
    Ok((commits, Vec::new(), has_more))
}

/// Computes `(ahead, behind)` of `HEAD` relative to `base_ref`.
pub fn load_ahead_behind(runner: &GitRunner, base_ref: &str) -> (usize, usize) {
    let range = format!("{base_ref}...HEAD");
    let Ok(out) = runner.run_readonly(&["rev-list", "--left-right", "--count", &range]) else {
        return (0, 0);
    };
    if !out.success() {
        return (0, 0);
    }
    let mut parts = out.stdout.split_whitespace();
    let behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

/// Loads full commit metadata (parents, author email, full date, subject, multi-line body).
pub fn load_commit_detail_meta(runner: &GitRunner, sha: &str) -> Result<CommitDetailMeta> {
    let out = runner.run_readonly(&[
        "show",
        "-s",
        "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%ai%x1f%s%x1f%b",
        sha,
    ])?;
    if !out.success() {
        bail!("git show -s failed: {}", out.combined_error());
    }
    let mut parts = out.stdout.splitn(7, '\x1f');
    let sha = parts.next().unwrap_or("").trim().to_string();
    let parents = parts
        .next()
        .unwrap_or("")
        .split_whitespace()
        .map(ToString::to_string)
        .collect();
    let author = parts.next().unwrap_or("").trim().to_string();
    let email = parts.next().unwrap_or("").trim().to_string();
    let date = parts.next().unwrap_or("").trim().to_string();
    let subject = parts.next().unwrap_or("").trim().to_string();
    let body = parts.next().unwrap_or("").trim().to_string();
    Ok(CommitDetailMeta {
        sha,
        parents,
        author,
        email,
        date,
        subject,
        body,
    })
}

/// Loads changed files list for a specific commit.
pub fn load_commit_files(runner: &GitRunner, sha: &str) -> Result<Vec<CommitFileStat>> {
    let ns = runner.run_readonly(&["diff-tree", "--no-commit-id", "--name-status", "-r", "--root", sha])?;
    let num = runner.run_readonly(&["diff-tree", "--no-commit-id", "--numstat", "-r", "--root", sha])?;
    Ok(parse_numstat_and_status(&ns.stdout, &num.stdout))
}

/// Loads single-file diff for a specific commit.
pub fn load_commit_file_diff(
    runner: &GitRunner,
    sha: &str,
    file_path: &str,
    opts: DiffOptions,
    force_preview: bool,
) -> Result<DiffResult> {
    let mut args = vec!["show", "--format=", opts.context_arg()];
    if opts.ignore_whitespace {
        args.push("-w");
    }
    args.extend_from_slice(&[sha, "--", file_path]);
    let out = runner.run_readonly(&args)?;
    Ok(parse_unified_diff(file_path, &out.stdout, force_preview))
}

/// Loads commits for an arbitrary branch/ref selected in the sidebar.
pub fn load_ref_commits(
    runner: &GitRunner,
    ref_name: &str,
    limit: usize,
) -> Result<Vec<CommitInfo>> {
    const FMT: &str = "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cd%x1f%D";
    const DATE_FMT: &str = "--date=format:%Y-%m-%d %H:%M";
    let limit_str = limit.to_string();
    let out = runner.run_readonly(&["log", DATE_FMT, FMT, "-n", &limit_str, ref_name])?;
    if !out.success() {
        bail!("git log {ref_name} failed: {}", out.combined_error());
    }
    Ok(parse_log_lines(&out.stdout, false))
}

/// Loads changed files between two commits (`old_sha..new_sha`) for Fork-style 2-commit comparison.
pub fn load_compare_commits_files(
    runner: &GitRunner,
    old_sha: &str,
    new_sha: &str,
) -> Result<Vec<CommitFileStat>> {
    let range = format!("{old_sha}..{new_sha}");
    let ns = runner.run_readonly(&["diff", "--name-status", &range])?;
    let num = runner.run_readonly(&["diff", "--numstat", &range])?;
    Ok(parse_numstat_and_status(&ns.stdout, &num.stdout))
}

/// Loads single-file diff between two commits (`old_sha..new_sha`).
pub fn load_compare_commits_file_diff(
    runner: &GitRunner,
    old_sha: &str,
    new_sha: &str,
    file_path: &str,
    opts: DiffOptions,
    force_preview: bool,
) -> Result<DiffResult> {
    let range = format!("{old_sha}..{new_sha}");
    let mut args = vec!["diff", opts.context_arg()];
    if opts.ignore_whitespace {
        args.push("-w");
    }
    args.extend_from_slice(&[&range, "--", file_path]);
    let out = runner.run_readonly(&args)?;
    Ok(parse_unified_diff(file_path, &out.stdout, force_preview))
}

/// Loads single-file diff for a staged or unstaged working tree file.
pub fn load_working_file_diff(
    runner: &GitRunner,
    file_path: &str,
    staged: bool,
    untracked: bool,
    opts: DiffOptions,
    force_preview: bool,
) -> Result<DiffResult> {
    let clean_path = file_path.trim_end_matches('/');
    let full = runner.repo_path().join(clean_path);

    if untracked && !staged {
        if file_path.ends_with('/') || full.is_dir() {
            return Ok(DiffResult::Directory {
                path: file_path.to_string(),
                hint: "未跟踪目录或嵌套子仓库（在 Windows 上不可直接按文件读取；可直接 Stage 或在终端查看）"
                    .to_string(),
            });
        }
        let meta = match fs::metadata(&full) {
            Ok(m) => m,
            Err(e) => {
                return Ok(DiffResult::Error {
                    path: file_path.to_string(),
                    message: format!("无法读取文件元信息: {e}"),
                });
            }
        };
        if meta.is_dir() {
            return Ok(DiffResult::Directory {
                path: file_path.to_string(),
                hint: "目录或子模块，不支持直接文本 Diff".to_string(),
            });
        }
        let bytes = meta.len() as usize;
        if !force_preview && bytes > crate::git::parser::MAX_DIFF_BYTES {
            return Ok(DiffResult::TooLarge {
                path: file_path.to_string(),
                bytes,
                line_count: 0,
            });
        }
        let raw_bytes = match fs::read(&full) {
            Ok(b) => b,
            Err(e) => {
                return Ok(DiffResult::Error {
                    path: file_path.to_string(),
                    message: format!("读取文件失败: {e}"),
                });
            }
        };
        if raw_bytes.iter().take(4096).any(|&b| b == 0) {
            return Ok(DiffResult::Ready {
                path: file_path.to_string(),
                add: 0,
                del: 0,
                is_binary: true,
                truncated: false,
                hunks: Vec::new(),
            });
        }
        let text = String::from_utf8_lossy(&raw_bytes);
        let line_count = text.lines().count();
        let mut fake_diff = format!("@@ -0,0 +1,{line_count} @@ (untracked file)\n");
        for l in text.lines() {
            fake_diff.push('+');
            fake_diff.push_str(l);
            fake_diff.push('\n');
        }
        return Ok(parse_unified_diff(file_path, &fake_diff, force_preview));
    }

    let mut args = vec!["diff"];
    if staged {
        args.push("--cached");
    }
    args.push(opts.context_arg());
    if opts.ignore_whitespace {
        args.push("-w");
    }
    args.extend_from_slice(&["--", clean_path]);
    let out = runner.run_readonly(&args)?;
    if !out.success() {
        return Ok(DiffResult::Error {
            path: file_path.to_string(),
            message: out.combined_error(),
        });
    }
    if out.stdout.trim().is_empty() && full.is_dir() {
        return Ok(DiffResult::Directory {
            path: file_path.to_string(),
            hint: "子模块目录存在工作区改动（可在新 Tab 中直接打开该子模块查看详细改动）"
                .to_string(),
        });
    }
    Ok(parse_unified_diff(file_path, &out.stdout, force_preview))
}

/// Loads aggregated Branch Diff files relative to `compare_ref`.
/// - When `include_working_tree == false`: `git diff <compare_ref>...HEAD` (merge-base to HEAD).
/// - When `include_working_tree == true`: `git diff $(git merge-base <compare_ref> HEAD)` (includes staged + unstaged).
pub fn load_branch_diff_files(
    runner: &GitRunner,
    compare_ref: &str,
    include_working_tree: bool,
    working_tree_paths: &HashSet<String>,
) -> Result<Vec<BranchDiffFile>> {
    let range = resolve_branch_diff_range(runner, compare_ref, include_working_tree)?;
    let (ns_res, num_res) = std::thread::scope(|s| {
        let r1 = runner.clone();
        let r2 = runner.clone();
        let rng1 = range.as_str();
        let rng2 = range.as_str();
        let h1 = s.spawn(move || r1.run_readonly(&["diff", "--name-status", rng1]));
        let h2 = s.spawn(move || r2.run_readonly(&["diff", "--numstat", rng2]));
        (
            h1.join().expect("diff --name-status thread panicked"),
            h2.join().expect("diff --numstat thread panicked"),
        )
    });
    let ns = ns_res?;
    if !ns.success() {
        bail!("git diff --name-status {range} failed: {}", ns.combined_error());
    }
    let num = num_res?;
    let stats = parse_numstat_and_status(&ns.stdout, &num.stdout);
    Ok(stats
        .into_iter()
        .map(|s| BranchDiffFile {
            in_working_tree: working_tree_paths.contains(&s.path),
            path: s.path,
            status: s.status,
            add: s.add,
            del: s.del,
        })
        .collect())
}

/// Loads single-file diff in Branch Diff view.
pub fn load_branch_diff_file_content(
    runner: &GitRunner,
    compare_ref: &str,
    include_working_tree: bool,
    file_path: &str,
    opts: DiffOptions,
    force_preview: bool,
) -> Result<DiffResult> {
    let range = resolve_branch_diff_range(runner, compare_ref, include_working_tree)?;
    let mut args = vec!["diff", opts.context_arg()];
    if opts.ignore_whitespace {
        args.push("-w");
    }
    args.extend_from_slice(&[&range, "--", file_path]);
    let out = runner.run_readonly(&args)?;
    Ok(parse_unified_diff(file_path, &out.stdout, force_preview))
}

fn resolve_branch_diff_range(
    runner: &GitRunner,
    compare_ref: &str,
    include_working_tree: bool,
) -> Result<String> {
    if !include_working_tree {
        return Ok(format!("{compare_ref}...HEAD"));
    }
    let mb = runner.run_readonly(&["merge-base", compare_ref, "HEAD"])?;
    if mb.success() && !mb.stdout.trim().is_empty() {
        Ok(mb.stdout.trim().to_string())
    } else {
        Ok(compare_ref.to_string())
    }
}

/// Loads local and remote branch metadata sorted by most recent committer date (in parallel).
pub fn load_branches(runner: &GitRunner) -> Result<BranchList> {
    const FMT: &str = "%(refname:short)%09%(HEAD)%09%(upstream:short)%09%(objectname:short)";
    let fmt_arg = format!("--format={FMT}");
    let (local_res, remote_res) = std::thread::scope(|s| {
        let r1 = runner.clone();
        let r2 = runner.clone();
        let f1 = fmt_arg.as_str();
        let f2 = fmt_arg.as_str();
        let h1 = s.spawn(move || {
            r1.run_readonly(&["for-each-ref", "--sort=-committerdate", f1, "refs/heads"])
        });
        let h2 = s.spawn(move || {
            r2.run_readonly(&["for-each-ref", "--sort=-committerdate", f2, "refs/remotes"])
        });
        (
            h1.join().expect("local branches thread panicked"),
            h2.join().expect("remote branches thread panicked"),
        )
    });
    let local_out = local_res?;
    let remote_out = remote_res?;

    let parse_refs = |raw: &str, kind: BranchKind| -> Vec<BranchInfo> {
        raw.lines()
            .filter_map(|line| {
                let mut parts = line.split('\t');
                let name = parts.next()?.trim().to_string();
                let head_mark = parts.next().unwrap_or("");
                let upstream = parts.next().unwrap_or("").trim().to_string();
                let short_sha = parts.next().unwrap_or("").trim().to_string();
                if name.is_empty()
                    || name.ends_with("/HEAD")
                    || (kind == BranchKind::Remote && !name.contains('/'))
                {
                    return None;
                }
                Some(BranchInfo {
                    name,
                    kind,
                    is_head: head_mark.trim() == "*",
                    upstream: if upstream.is_empty() {
                        None
                    } else {
                        Some(upstream)
                    },
                    short_sha,
                })
            })
            .collect()
    };

    Ok(BranchList {
        local: parse_refs(&local_out.stdout, BranchKind::Local),
        remote: parse_refs(&remote_out.stdout, BranchKind::Remote),
    })
}

/// Loads all worktrees for the current repository.
pub fn load_worktrees(runner: &GitRunner) -> Result<Vec<WorktreeInfo>> {
    let out = runner.run_readonly(&["worktree", "list", "--porcelain"])?;
    if !out.success() {
        return Ok(Vec::new());
    }
    Ok(parse_worktree_porcelain(&out.stdout))
}

/// Loads repository stash entries.
pub fn load_stashes(runner: &GitRunner) -> Result<Vec<StashEntry>> {
    let out = runner.run_readonly(&[
        "stash",
        "list",
        "--date=format:%Y-%m-%d %H:%M",
        "--format=%gd%x1f%cd%x1f%gs",
    ])?;
    if !out.success() {
        return Ok(Vec::new());
    }
    Ok(parse_stash_list(&out.stdout))
}

/// Loads changed files inside a stash entry.
pub fn load_stash_files(runner: &GitRunner, stash_ref: &str) -> Result<Vec<CommitFileStat>> {
    let ns = runner.run_readonly(&["stash", "show", "--name-status", stash_ref])?;
    let num = runner.run_readonly(&["stash", "show", "--numstat", stash_ref])?;
    Ok(parse_numstat_and_status(&ns.stdout, &num.stdout))
}

/// Loads single-file diff inside a stash entry.
pub fn load_stash_file_diff(
    runner: &GitRunner,
    stash_ref: &str,
    file_path: &str,
    opts: DiffOptions,
    force_preview: bool,
) -> Result<DiffResult> {
    let mut args = vec!["stash", "show", "-p", opts.context_arg()];
    if opts.ignore_whitespace {
        args.push("-w");
    }
    args.extend_from_slice(&[stash_ref, "--", file_path]);
    let out = runner.run_readonly(&args)?;
    Ok(parse_unified_diff(file_path, &out.stdout, force_preview))
}

/// Reads and parses conflict markers from an unmerged working tree file.
pub fn load_conflict_file(runner: &GitRunner, file_path: &str) -> Result<ConflictFileData> {
    let full = runner.repo_path().join(file_path);
    let content = fs::read_to_string(&full)
        .with_context(|| format!("failed to read conflicted file {}", full.display()))?;
    Ok(parse_conflict_file(file_path, &content))
}

/// Lists recent commits from other local/remote branches for the Cherry-pick picker.
pub fn load_other_branch_commits(
    runner: &GitRunner,
    limit: usize,
) -> Result<Vec<(String, String, String, String, String)>> {
    let limit_str = limit.to_string();
    let out = runner.run_readonly(&[
        "log",
        "--all",
        "--not",
        "HEAD",
        "-n",
        &limit_str,
        "--date=format:%Y-%m-%d %H:%M",
        "--format=%h%x1f%D%x1f%s%x1f%an%x1f%cd",
    ])?;
    if !out.success() {
        return Ok(Vec::new());
    }
    Ok(out
        .stdout
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\x1f');
            let sha = p.next()?.to_string();
            let refs = p.next()?.to_string();
            let title = p.next()?.to_string();
            let author = p.next()?.to_string();
            let age = p.next()?.to_string();
            if sha.is_empty() {
                None
            } else {
                Some((sha, refs, title, author, age))
            }
        })
        .collect())
}

/// Loads recent commit history for a specific file (`git log --follow`).
pub fn load_file_history(
    runner: &GitRunner,
    file_path: &str,
    limit: usize,
) -> Result<Vec<CommitInfo>> {
    const FMT: &str = "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cd%x1f%D";
    const DATE_FMT: &str = "--date=format:%Y-%m-%d %H:%M";
    let lim = limit.to_string();
    let out = runner.run_readonly(&["log", "--follow", DATE_FMT, FMT, "-n", &lim, "--", file_path])?;
    if !out.success() {
        bail!("git log --follow failed: {}", out.combined_error());
    }
    Ok(parse_log_lines(&out.stdout, false))
}

/// Loads line-by-line blame metadata (`git blame --line-porcelain`) capped for huge-file safety.
pub fn load_file_blame(
    runner: &GitRunner,
    file_path: &str,
    max_lines: usize,
) -> Result<Vec<BlameLine>> {
    let range_arg = format!("1,{max_lines}");
    let out = runner.run_readonly(&["blame", "--line-porcelain", "-L", &range_arg, "--", file_path])?;
    if !out.success() {
        // Fallback without -L if file has fewer lines than max_lines (git errors when end > EOF)
        let full_out = runner.run_readonly(&["blame", "--line-porcelain", "--", file_path])?;
        if !full_out.success() {
            bail!("git blame failed: {}", full_out.combined_error());
        }
        return Ok(parse_blame_porcelain(&full_out.stdout, max_lines));
    }
    Ok(parse_blame_porcelain(&out.stdout, max_lines))
}

fn parse_blame_porcelain(raw: &str, max_lines: usize) -> Vec<BlameLine> {
    let mut result = Vec::new();
    let mut sha = String::new();
    let mut line_no = 0usize;
    let mut author = String::new();
    let mut date = String::new();
    let mut summary = String::new();

    for line in raw.lines() {
        if let Some(code) = line.strip_prefix('\t') {
            let short_sha = sha[..sha.len().min(7)].to_string();
            result.push(BlameLine {
                line_no,
                sha: sha.clone(),
                short_sha,
                author: author.clone(),
                date: date.clone(),
                summary: summary.clone(),
                text: code.to_string(),
            });
            if result.len() >= max_lines {
                break;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("author ") {
            author = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            if let Ok(ts) = rest.trim().parse::<i64>() {
                date = chrono::DateTime::from_timestamp(ts, 0)
                    .map(|dt| dt.format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
            }
        } else if let Some(rest) = line.strip_prefix("summary ") {
            summary = rest.to_string();
        } else {
            let mut parts = line.split_whitespace();
            if let (Some(h), Some(_orig), Some(fin)) = (parts.next(), parts.next(), parts.next()) {
                if h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) {
                    sha = h.to_string();
                    line_no = fin.parse().unwrap_or(result.len() + 1);
                }
            }
        }
    }
    result
}

/// Loads recent reflog entries (`git reflog`) for Undo / Recovery.
pub fn load_reflog(runner: &GitRunner, limit: usize) -> Result<Vec<ReflogEntry>> {
    let lim = limit.to_string();
    let out = runner.run_readonly(&[
        "reflog",
        "-n",
        &lim,
        "--date=format:%Y-%m-%d %H:%M",
        "--format=%H%x1f%h%x1f%gd%x1f%gs%x1f%cd",
    ])?;
    if !out.success() {
        bail!("git reflog failed: {}", out.combined_error());
    }
    Ok(out
        .stdout
        .lines()
        .filter_map(|line| {
            let mut p = line.split('\x1f');
            let sha = p.next()?.trim().to_string();
            let short_sha = p.next()?.trim().to_string();
            let selector = p.next()?.trim().to_string();
            let action_msg = p.next()?.trim().to_string();
            let relative_date = p.next()?.trim().to_string();
            if sha.is_empty() {
                None
            } else {
                Some(ReflogEntry {
                    sha,
                    short_sha,
                    selector,
                    action_msg,
                    relative_date,
                })
            }
        })
        .collect())
}

/// On-demand full-repository commit search (`git log --grep / --author / -S / SHA`).
pub fn search_repo_commits(
    runner: &GitRunner,
    query: &str,
    kind: RepoSearchKind,
    limit: usize,
) -> Result<Vec<CommitInfo>> {
    const FMT: &str = "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cd%x1f%D";
    const DATE_FMT: &str = "--date=format:%Y-%m-%d %H:%M";
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let lim = limit.to_string();

    match kind {
        RepoSearchKind::Message => {
            let grep_arg = format!("--grep={q}");
            let out = runner.run_readonly(&["log", DATE_FMT, FMT, "-i", &grep_arg, "-n", &lim])?;
            Ok(parse_log_lines(&out.stdout, false))
        }
        RepoSearchKind::Author => {
            let author_arg = format!("--author={q}");
            let out = runner.run_readonly(&["log", DATE_FMT, FMT, "-i", &author_arg, "-n", &lim])?;
            Ok(parse_log_lines(&out.stdout, false))
        }
        RepoSearchKind::Sha => {
            let out = runner.run_readonly(&["log", DATE_FMT, FMT, "-n", "1", q])?;
            if out.success() {
                Ok(parse_log_lines(&out.stdout, false))
            } else {
                Ok(Vec::new())
            }
        }
        RepoSearchKind::Content => {
            let pickaxe = format!("-S{q}");
            let out = runner.run_readonly(&["log", DATE_FMT, FMT, &pickaxe, "-n", &lim])?;
            Ok(parse_log_lines(&out.stdout, false))
        }
        RepoSearchKind::All => {
            let mut merged = Vec::new();
            let mut seen = HashSet::new();
            // If looks like hex SHA prefix (>= 4 chars), try direct lookup first
            if q.len() >= 4 && q.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Ok(o) = runner.run_readonly(&["log", DATE_FMT, FMT, "-n", "1", q]) {
                    if o.success() {
                        for c in parse_log_lines(&o.stdout, false) {
                            if seen.insert(c.sha.clone()) {
                                merged.push(c);
                            }
                        }
                    }
                }
            }
            let grep_arg = format!("--grep={q}");
            if let Ok(o) = runner.run_readonly(&["log", DATE_FMT, FMT, "-i", &grep_arg, "-n", &lim])
            {
                for c in parse_log_lines(&o.stdout, false) {
                    if seen.insert(c.sha.clone()) {
                        merged.push(c);
                    }
                }
            }
            let author_arg = format!("--author={q}");
            if let Ok(o) =
                runner.run_readonly(&["log", DATE_FMT, FMT, "-i", &author_arg, "-n", &lim])
            {
                for c in parse_log_lines(&o.stdout, false) {
                    if seen.insert(c.sha.clone()) {
                        merged.push(c);
                    }
                }
            }
            merged.truncate(limit);
            Ok(merged)
        }
    }
}

/// Loads `(base_label, base_target, entries)` for Fork-style Interactive Rebase starting from
/// any ancestor commit `target_sha` (inclusive, oldest -> newest up to `HEAD`).
pub fn load_rebase_entries_from_commit(
    runner: &GitRunner,
    target_sha: &str,
    short_sha: &str,
) -> Result<(String, String, Vec<InteractiveRebaseEntry>)> {
    let anc = runner.run_readonly(&["merge-base", "--is-ancestor", target_sha, "HEAD"])?;
    if !anc.success() {
        bail!("提交 {short_sha} 不在当前分支历史中，无法执行 Interactive Rebase");
    }

    let parent_spec = format!("{target_sha}^");
    let parent_out = runner.run_readonly(&["rev-parse", "--verify", "--quiet", &parent_spec])?;
    let (base_label, base_target, range_args): (String, String, Vec<String>) =
        if parent_out.success() && !parent_out.stdout.trim().is_empty() {
            let parent_sha = parent_out.stdout.trim().to_string();
            let range = format!("{parent_sha}..HEAD");
            (
                format!("{short_sha}^"),
                parent_sha,
                vec![
                    "log".to_string(),
                    "--reverse".to_string(),
                    "--format=%H%x1f%h%x1f%s".to_string(),
                    "-n".to_string(),
                    "100".to_string(),
                    range,
                ],
            )
        } else {
            (
                "--root".to_string(),
                "--root".to_string(),
                vec![
                    "log".to_string(),
                    "--reverse".to_string(),
                    "--format=%H%x1f%h%x1f%s".to_string(),
                    "-n".to_string(),
                    "100".to_string(),
                    "HEAD".to_string(),
                ],
            )
        };

    let arg_refs: Vec<&str> = range_args.iter().map(String::as_str).collect();
    let out = runner.run_readonly(&arg_refs)?;
    if !out.success() {
        bail!("加载 Interactive Rebase 提交列表失败: {}", out.combined_error());
    }
    let entries: Vec<InteractiveRebaseEntry> = out
        .stdout
        .lines()
        .filter_map(|line| {
            let mut p = line.splitn(3, '\x1f');
            let sha = p.next()?.trim().to_string();
            let s_sha = p.next()?.trim().to_string();
            let title = p.next().unwrap_or("").trim().to_string();
            if sha.is_empty() {
                None
            } else {
                Some(InteractiveRebaseEntry {
                    sha,
                    short_sha: s_sha,
                    title,
                    action: InteractiveRebaseAction::Pick,
                    custom_message: None,
                })
            }
        })
        .collect();
    if entries.is_empty() {
        bail!("没有可编排的提交");
    }
    Ok((base_label, base_target, entries))
}
