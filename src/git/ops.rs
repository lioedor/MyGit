use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::git::parser::{build_hunk_patch, render_resolved_conflict};
use crate::git::runner::GitRunner;
use crate::git::types::{ConflictFileData, DiffHunk, ResetMode};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Outcome of operations that may stop on merge conflicts (rebase / cherry-pick).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowOutcome {
    Success(String),
    Conflict(String),
}

pub fn fetch_branch(runner: &GitRunner, remote: &str, branch: &str) -> Result<String> {
    let out = runner.run_write_checked(&["fetch", remote, branch])?;
    Ok(if out.stderr.trim().is_empty() {
        format!("Fetched {remote} {branch}")
    } else {
        out.stderr.trim().lines().last().unwrap_or("Fetched").to_string()
    })
}

pub fn rebase_onto(runner: &GitRunner, onto_ref: &str) -> Result<FlowOutcome> {
    let out = runner.run_write(&["rebase", onto_ref])?;
    if out.success() {
        Ok(FlowOutcome::Success(format!("Rebased onto {onto_ref}")))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git rebase {onto_ref} failed: {err}")
        }
    }
}

/// Git's built-in C-level no-op editor (`:` skips spawning any subprocess or shell).
pub(crate) fn noop_editor_cmd() -> &'static str {
    ":"
}

pub fn rebase_continue(runner: &GitRunner) -> Result<FlowOutcome> {
    // Use native no-op editor so continuing doesn't open an external editor or MSYS2 shim.
    let out = runner.run_write_with_env(
        &["rebase", "--continue"],
        &[("GIT_EDITOR", noop_editor_cmd())],
    )?;
    if out.success() {
        Ok(FlowOutcome::Success("Rebase continued".to_string()))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git rebase --continue failed: {err}")
        }
    }
}

pub fn rebase_skip(runner: &GitRunner) -> Result<FlowOutcome> {
    let out = runner.run_write(&["rebase", "--skip"])?;
    if out.success() {
        Ok(FlowOutcome::Success("Skipped rebase step".to_string()))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git rebase --skip failed: {err}")
        }
    }
}

pub fn rebase_abort(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["rebase", "--abort"])?;
    Ok(())
}

pub fn cherry_pick(runner: &GitRunner, commit_ref: &str) -> Result<FlowOutcome> {
    let out = runner.run_write(&["cherry-pick", commit_ref])?;
    if out.success() {
        Ok(FlowOutcome::Success(format!("Cherry-picked {commit_ref}")))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git cherry-pick {commit_ref} failed: {err}")
        }
    }
}

pub fn cherry_pick_continue(runner: &GitRunner) -> Result<FlowOutcome> {
    let out = runner.run_write_with_env(
        &["cherry-pick", "--continue"],
        &[("GIT_EDITOR", noop_editor_cmd())],
    )?;
    if out.success() {
        Ok(FlowOutcome::Success("Cherry-pick completed".to_string()))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git cherry-pick --continue failed: {err}")
        }
    }
}

pub fn cherry_pick_skip(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["cherry-pick", "--skip"])?;
    Ok(())
}

pub fn cherry_pick_abort(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["cherry-pick", "--abort"])?;
    Ok(())
}

pub fn stage_file(runner: &GitRunner, path: &str) -> Result<()> {
    runner.run_write_checked(&["add", "--", path])?;
    Ok(())
}

pub fn unstage_file(runner: &GitRunner, path: &str) -> Result<()> {
    let out = runner.run_write(&["restore", "--staged", "--", path])?;
    if !out.success() {
        // Fallback for unborn HEAD (initial commit)
        runner.run_write_checked(&["rm", "--cached", "--", path])?;
    }
    Ok(())
}

pub fn stage_all(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["add", "-A"])?;
    Ok(())
}

pub fn unstage_all(runner: &GitRunner) -> Result<()> {
    let out = runner.run_write(&["restore", "--staged", "."])?;
    if !out.success() {
        runner.run_write_checked(&["reset"])?;
    }
    Ok(())
}

pub fn discard_file(runner: &GitRunner, path: &str, untracked: bool) -> Result<()> {
    if untracked {
        let full = runner.repo_path().join(path);
        if full.is_dir() {
            fs::remove_dir_all(&full)?;
        } else if full.exists() {
            fs::remove_file(&full)?;
        }
        return Ok(());
    }
    runner.run_write_checked(&["restore", "--worktree", "--", path])?;
    Ok(())
}

/// Applies hunk-level or line-level stage, unstage, or discard via `git apply`.
pub fn apply_hunk_or_lines(
    runner: &GitRunner,
    file_path: &str,
    hunk: &DiffHunk,
    selected_lines: Option<&HashSet<usize>>,
    cached: bool,
    reverse: bool,
) -> Result<()> {
    let Some(patch) = build_hunk_patch(file_path, hunk, selected_lines, reverse) else {
        bail!("no changed lines selected in hunk");
    };
    let mut args = vec!["apply", "--unidiff-zero"];
    if cached {
        args.push("--cached");
    }
    if reverse {
        args.push("-R");
    }
    args.push("-");
    let out = runner.run_write_with_stdin(&args, &patch)?;
    if !out.success() {
        bail!("git apply failed: {}", out.combined_error());
    }
    Ok(())
}

pub fn commit_changes(runner: &GitRunner, message: &str, amend: bool) -> Result<String> {
    let trimmed = message.trim();
    if amend {
        let out = if trimmed.is_empty() {
            runner.run_write_checked(&["commit", "--amend", "--no-edit"])?
        } else {
            runner.run_write_checked(&["commit", "--amend", "-m", trimmed])?
        };
        Ok(out.stdout.lines().next().unwrap_or("Amended").to_string())
    } else {
        if trimmed.is_empty() {
            bail!("commit message cannot be empty");
        }
        let out = runner.run_write_checked(&["commit", "-m", trimmed])?;
        Ok(out.stdout.lines().next().unwrap_or("Committed").to_string())
    }
}

pub fn push_branch(runner: &GitRunner, remote: &str, branch: &str, force_with_lease: bool) -> Result<String> {
    let mut args = vec!["push", remote, branch];
    if force_with_lease {
        args.push("--force-with-lease");
    }
    let out = runner.run_write_checked(&args)?;
    Ok(out.combined_error())
}

pub fn checkout_branch(runner: &GitRunner, branch: &str) -> Result<()> {
    runner.run_write_checked(&["switch", branch])?;
    Ok(())
}

pub fn create_branch(runner: &GitRunner, branch: &str, start_point: &str) -> Result<()> {
    runner.run_write_checked(&["switch", "-c", branch, start_point])?;
    Ok(())
}

pub fn delete_branch(runner: &GitRunner, branch: &str, force: bool) -> Result<()> {
    let flag = if force { "-D" } else { "-d" };
    runner.run_write_checked(&["branch", flag, branch])?;
    Ok(())
}

pub fn add_worktree(
    runner: &GitRunner,
    branch: &str,
    target_path: &Path,
    start_point: &str,
) -> Result<()> {
    let path_str = target_path
        .to_str()
        .context("invalid UTF-8 worktree target path")?;
    runner.run_write_checked(&["worktree", "add", "-b", branch, path_str, start_point])?;
    Ok(())
}

pub fn remove_worktree(runner: &GitRunner, target_path: &Path, force: bool) -> Result<()> {
    let path_str = target_path
        .to_str()
        .context("invalid UTF-8 worktree path")?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(path_str);
    runner.run_write_checked(&args)?;
    Ok(())
}

pub fn stash_push(runner: &GitRunner, message: &str, keep_index: bool) -> Result<()> {
    let mut args = vec!["stash", "push"];
    if keep_index {
        args.push("--keep-index");
    }
    let trimmed = message.trim();
    if !trimmed.is_empty() {
        args.push("-m");
        args.push(trimmed);
    }
    runner.run_write_checked(&args)?;
    Ok(())
}

pub fn stash_apply(runner: &GitRunner, stash_ref: &str, pop: bool) -> Result<FlowOutcome> {
    let sub = if pop { "pop" } else { "apply" };
    let out = runner.run_write(&["stash", sub, stash_ref])?;
    if out.success() {
        Ok(FlowOutcome::Success(format!("git stash {sub} {stash_ref}")))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git stash {sub} failed: {err}")
        }
    }
}

pub fn stash_drop(runner: &GitRunner, stash_ref: &str) -> Result<()> {
    runner.run_write_checked(&["stash", "drop", stash_ref])?;
    Ok(())
}

/// Writes the fully resolved conflict file to disk and stages it (`git add`).
pub fn save_resolved_conflict(runner: &GitRunner, data: &ConflictFileData) -> Result<()> {
    let Some(content) = render_resolved_conflict(data) else {
        bail!("not all conflict blocks are resolved yet");
    };
    let full = runner.repo_path().join(&data.path);
    fs::write(&full, content)
        .with_context(|| format!("failed to write resolved conflict {}", full.display()))?;
    stage_file(runner, &data.path)?;
    Ok(())
}

/// Restores a single file to its state at `target_ref` (used from Branch Diff context menu).
pub fn restore_file_from_ref(runner: &GitRunner, target_ref: &str, file_path: &str) -> Result<()> {
    runner.run_write_checked(&["checkout", target_ref, "--", file_path])?;
    Ok(())
}

/// Launches VS Code merge editor (or falls back to `git mergetool`) in detached mode.
pub fn open_external_merge_tool(runner: &GitRunner, file_path: &str) -> Result<()> {
    let full = runner.repo_path().join(file_path);
    let mut cmd = Command::new("code");
    cmd.arg("--merge").arg(&full);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(target_os = "macos")]
    cmd.env("PATH", crate::git::runner::macos_augmented_path());
    if cmd.spawn().is_ok() {
        return Ok(());
    }
    let mut fallback = Command::new("git");
    fallback
        .current_dir(runner.repo_path())
        .args(["mergetool", "--no-prompt", file_path]);
    #[cfg(windows)]
    fallback.creation_flags(CREATE_NO_WINDOW);
    #[cfg(target_os = "macos")]
    fallback.env("PATH", crate::git::runner::macos_augmented_path());
    fallback
        .spawn()
        .context("failed to launch VS Code or git mergetool")?;
    Ok(())
}

/// Resets the current branch (`--soft`, `--mixed`, or `--hard`) to `target_ref`.
pub fn reset_to_commit(runner: &GitRunner, target_ref: &str, mode: ResetMode) -> Result<String> {
    runner.run_write_checked(&["reset", mode.flag(), target_ref])?;
    let short = &target_ref[..target_ref.len().min(9)];
    Ok(format!("Reset ({}) → {short}", mode.label()))
}

/// Reverts a commit by creating a new inverse commit (`git revert --no-edit`).
pub fn revert_commit(runner: &GitRunner, sha: &str) -> Result<FlowOutcome> {
    let out = runner.run_write(&["revert", "--no-edit", sha])?;
    if out.success() {
        let short = &sha[..sha.len().min(7)];
        Ok(FlowOutcome::Success(format!("Reverted {short}")))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not revert") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git revert failed: {err}")
        }
    }
}

/// Renames a local branch (`git branch -m <old> <new>`).
pub fn rename_branch(runner: &GitRunner, old_name: &str, new_name: &str) -> Result<()> {
    runner.run_write_checked(&["branch", "-m", old_name, new_name])?;
    Ok(())
}

/// Fetches all remotes and prunes stale remote-tracking branches (`git fetch --all --prune`).
pub fn fetch_prune_all(runner: &GitRunner) -> Result<String> {
    let out = runner.run_write_checked(&["fetch", "--all", "--prune"])?;
    Ok(if out.stderr.trim().is_empty() {
        "Fetched all & pruned stale branches".to_string()
    } else {
        out.stderr
            .trim()
            .lines()
            .last()
            .unwrap_or("Fetch --all --prune 完成")
            .to_string()
    })
}

/// Exports a single commit as a standard `.patch` file (`git format-patch -1 --stdout`).
pub fn export_commit_patch(runner: &GitRunner, sha: &str, dest_path: &Path) -> Result<()> {
    let out = runner.run_readonly(&["format-patch", "-1", "--stdout", sha])?;
    if !out.success() {
        bail!("git format-patch failed: {}", out.combined_error());
    }
    fs::write(dest_path, out.stdout)
        .with_context(|| format!("failed to write patch to {}", dest_path.display()))?;
    Ok(())
}

/// Applies a `.patch` / `.diff` file onto the working tree (`git apply --3way`).
pub fn apply_patch_file(runner: &GitRunner, patch_path: &Path) -> Result<FlowOutcome> {
    let path_str = patch_path
        .to_str()
        .context("invalid UTF-8 patch file path")?;
    let out = runner.run_write(&["apply", "--3way", path_str])?;
    if out.success() {
        Ok(FlowOutcome::Success(format!(
            "Applied patch {}",
            patch_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("patch")
        )))
    } else {
        let err = out.combined_error();
        if err.contains("conflict") || err.contains("CONFLICT") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git apply failed: {err}")
        }
    }
}

#[cfg(windows)]
pub(crate) fn normalize_windows_path(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = raw.strip_prefix(r"\\?\") {
        local.to_string()
    } else {
        raw.into_owned()
    };
    stripped.replace('/', r"\")
}

/// Reveals a file or directory in Windows Explorer, macOS Finder, or Linux file manager.
pub fn reveal_in_explorer(abs_path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("explorer.exe");
        if abs_path.is_file() {
            let win_path = normalize_windows_path(abs_path);
            cmd.raw_arg(format!("/select,\"{win_path}\""));
        } else if abs_path.is_dir() {
            let win_path = normalize_windows_path(abs_path);
            cmd.arg(win_path);
        } else {
            // Deleted or missing file: walk up to the nearest existing parent directory.
            let mut cur = abs_path.parent();
            while let Some(p) = cur {
                if p.exists() {
                    cmd.arg(normalize_windows_path(p));
                    cmd.spawn().context("failed to launch explorer.exe")?;
                    return Ok(());
                }
                cur = p.parent();
            }
            bail!("目标路径不存在: {}", abs_path.display());
        }
        cmd.spawn().context("failed to launch explorer.exe")?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if abs_path.is_file() {
            cmd.arg("-R").arg(abs_path);
        } else if abs_path.is_dir() {
            cmd.arg(abs_path);
        } else {
            let mut cur = abs_path.parent();
            while let Some(p) = cur {
                if p.exists() {
                    cmd.arg(p);
                    cmd.spawn().context("failed to launch Finder")?;
                    return Ok(());
                }
                cur = p.parent();
            }
            bail!("目标路径不存在: {}", abs_path.display());
        }
        cmd.spawn().context("failed to launch Finder")?;
        return Ok(());
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let target = if abs_path.is_dir() {
            abs_path.to_path_buf()
        } else {
            abs_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| abs_path.to_path_buf())
        };
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .context("failed to launch xdg-open")?;
        Ok(())
    }
}

/// Opens a file in VS Code if available, otherwise uses the OS default file association.
pub fn open_in_external_editor(abs_path: &Path) -> Result<()> {
    #[cfg(windows)]
    let target = normalize_windows_path(abs_path);
    #[cfg(not(windows))]
    let target = abs_path.to_path_buf();

    let mut vscode = Command::new("code");
    vscode.arg(&target);
    #[cfg(windows)]
    vscode.creation_flags(CREATE_NO_WINDOW);
    #[cfg(target_os = "macos")]
    vscode.env("PATH", crate::git::runner::macos_augmented_path());
    if vscode.spawn().is_ok() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "start", ""])
            .arg(&target)
            .creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().context("failed to open file in default app")?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&target)
            .spawn()
            .context("failed to open file in default app")?;
        return Ok(());
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .context("failed to open file in default app")?;
        Ok(())
    }
}

/// Opens a terminal window rooted at `repo_dir` (Windows Terminal/PowerShell, macOS iTerm/Terminal).
pub fn open_in_terminal(repo_dir: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let win_dir = normalize_windows_path(repo_dir);
        if Command::new("wt.exe").arg("-d").arg(&win_dir).spawn().is_ok() {
            return Ok(());
        }
        let dir_str = win_dir.replace('\'', "''");
        let mut ps = Command::new("cmd");
        ps.args([
            "/c",
            "start",
            "",
            "powershell",
            "-NoExit",
            "-Command",
            &format!("Set-Location -LiteralPath '{dir_str}'"),
        ])
        .creation_flags(CREATE_NO_WINDOW);
        ps.spawn().context("failed to launch terminal")?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        for app in ["Ghostty", "iTerm", "Warp"] {
            if Path::new(&format!("/Applications/{app}.app")).exists()
                && Command::new("open")
                    .args(["-a", app])
                    .arg(repo_dir)
                    .spawn()
                    .is_ok()
            {
                return Ok(());
            }
        }
        Command::new("open")
            .args(["-a", "Terminal"])
            .arg(repo_dir)
            .spawn()
            .context("failed to launch Terminal.app")?;
        return Ok(());
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = repo_dir;
        Ok(())
    }
}

/// Creates a lightweight or annotated tag at `target_ref`.
pub fn create_tag(
    runner: &GitRunner,
    tag_name: &str,
    target_ref: &str,
    message: Option<&str>,
) -> Result<()> {
    let trimmed_msg = message.map(str::trim).filter(|m| !m.is_empty());
    if let Some(m) = trimmed_msg {
        runner.run_write_checked(&["tag", "-a", tag_name, target_ref, "-m", m])?;
    } else {
        runner.run_write_checked(&["tag", tag_name, target_ref])?;
    }
    Ok(())
}

/// Merges `branch` into the current branch (`--ff-only` optional), detecting conflicts.
pub fn merge_branch(runner: &GitRunner, branch: &str, ff_only: bool) -> Result<FlowOutcome> {
    let mut args = vec!["merge"];
    if ff_only {
        args.push("--ff-only");
    }
    args.push(branch);
    let out = runner.run_write(&args)?;
    if out.success() {
        let summary = out
            .stdout
            .lines()
            .next()
            .unwrap_or("Merged")
            .trim()
            .to_string();
        Ok(FlowOutcome::Success(if summary.is_empty() {
            format!("Merged {branch}")
        } else {
            summary
        }))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("Automatic merge failed") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git merge {branch} failed: {err}")
        }
    }
}

/// Runs `git pull --rebase`, detecting rebase conflicts cleanly.
pub fn pull_rebase(runner: &GitRunner) -> Result<FlowOutcome> {
    let out = runner.run_write(&["pull", "--rebase"])?;
    if out.success() {
        Ok(FlowOutcome::Success("Pull --rebase 完成".to_string()))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git pull --rebase failed: {err}")
        }
    }
}

/// Huge-repo performance accelerators.
pub fn enable_fsmonitor(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["config", "core.fsmonitor", "true"])?;
    Ok(())
}

pub fn enable_untracked_cache(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["config", "core.untrackedCache", "true"])?;
    Ok(())
}

pub fn write_commit_graph(runner: &GitRunner) -> Result<()> {
    runner.run_write_checked(&["commit-graph", "write", "--reachable", "--changed-paths"])?;
    Ok(())
}
