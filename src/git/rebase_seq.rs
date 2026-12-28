use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::git::ops::{FlowOutcome, noop_editor_cmd};
use crate::git::runner::GitRunner;
use crate::git::types::{InteractiveRebaseAction, InteractiveRebaseEntry};

const ENV_SEQ_PLAN_PATH: &str = "MYGIT_SEQ_PLAN_PATH";
const ENV_COMMIT_MSG_PATH: &str = "MYGIT_COMMIT_MSG_PATH";

/// Reserved hook at startup if internal editor args are passed directly.
pub fn handle_internal_editor_if_requested() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--internal-seq-editor" {
        let target = &args[2];
        let plan_path = std::env::var(ENV_SEQ_PLAN_PATH).expect("missing MYGIT_SEQ_PLAN_PATH");
        let content = fs::read(&plan_path).expect("failed to read seq plan");
        fs::write(target, content).expect("failed to write rebase todo");
        std::process::exit(0);
    }
    if args.len() >= 3 && args[1] == "--internal-msg-editor" {
        let target = &args[2];
        let msg_path = std::env::var(ENV_COMMIT_MSG_PATH).expect("missing MYGIT_COMMIT_MSG_PATH");
        let content = fs::read(&msg_path).expect("failed to read commit msg");
        fs::write(target, content).expect("failed to write commit msg");
        std::process::exit(0);
    }
}

/// Drops one or more commits from the linear local commit stack (`local_newest_first`).
pub fn drop_commits(
    runner: &GitRunner,
    local_newest_first: &[String],
    drop_shas: &HashSet<String>,
) -> Result<FlowOutcome> {
    if drop_shas.is_empty() || local_newest_first.is_empty() {
        bail!("no commits selected to drop");
    }
    let oldest_first: Vec<&String> = local_newest_first.iter().rev().collect();
    let base_arg = resolve_rebase_base_arg(runner, oldest_first[0])?;

    let mut todo = String::new();
    for sha in oldest_first {
        if drop_shas.contains(sha) {
            todo.push_str(&format!("drop {sha}\n"));
        } else {
            todo.push_str(&format!("pick {sha}\n"));
        }
    }

    run_sequence_rebase(runner, &base_arg, &todo, &[])
}

/// Squashes selected commits (at least 2, or 1 commit folded into its older parent)
/// into the oldest selected commit using `fixup` (keeping the oldest commit's message).
pub fn squash_commits(
    runner: &GitRunner,
    local_newest_first: &[String],
    selected_shas: &HashSet<String>,
) -> Result<FlowOutcome> {
    if local_newest_first.len() < 2 || selected_shas.is_empty() {
        bail!("need at least 2 commits in stack to squash");
    }
    let oldest_first: Vec<&String> = local_newest_first.iter().rev().collect();
    let base_arg = resolve_rebase_base_arg(runner, oldest_first[0])?;

    let selected_indices: Vec<usize> = oldest_first
        .iter()
        .enumerate()
        .filter_map(|(i, s)| selected_shas.contains(*s).then_some(i))
        .collect();

    if selected_indices.is_empty() {
        bail!("selected commits not found in local stack");
    }

    let (target_idx, folded_set): (usize, HashSet<usize>) = if selected_indices.len() == 1 {
        let i = selected_indices[0];
        if i == 0 {
            bail!("cannot squash the oldest commit in stack downward");
        }
        let mut set = HashSet::new();
        set.insert(i);
        (i - 1, set)
    } else {
        let base_i = selected_indices[0];
        let set: HashSet<usize> = selected_indices[1..].iter().copied().collect();
        (base_i, set)
    };

    let mut todo = String::new();
    for (i, sha) in oldest_first.iter().enumerate() {
        if folded_set.contains(&i) {
            continue;
        }
        todo.push_str(&format!("pick {sha}\n"));
        if i == target_idx {
            for &fi in &selected_indices {
                if folded_set.contains(&fi) {
                    todo.push_str(&format!("fixup {}\n", oldest_first[fi]));
                }
            }
        }
    }

    run_sequence_rebase(runner, &base_arg, &todo, &[])
}

/// Rewords a single commit's message cleanly without launching any external editor.
pub fn reword_commit(
    runner: &GitRunner,
    local_newest_first: &[String],
    target_sha: &str,
    new_message: &str,
) -> Result<FlowOutcome> {
    if local_newest_first.is_empty() || new_message.trim().is_empty() {
        bail!("invalid reword request");
    }
    let oldest_first: Vec<&String> = local_newest_first.iter().rev().collect();
    let base_arg = resolve_rebase_base_arg(runner, oldest_first[0])?;

    let mut todo = String::new();
    for sha in oldest_first {
        if sha == target_sha {
            todo.push_str(&format!("reword {sha}\n"));
        } else {
            todo.push_str(&format!("pick {sha}\n"));
        }
    }

    run_sequence_rebase(runner, &base_arg, &todo, &[new_message.trim().to_string()])
}

/// Moves `target_sha` up (`delta = -1` towards HEAD) or down (`delta = 1` towards base)
/// in `local_newest_first`.
pub fn reorder_commit(
    runner: &GitRunner,
    local_newest_first: &[String],
    target_sha: &str,
    delta: isize,
) -> Result<FlowOutcome> {
    let mut order = local_newest_first.to_vec();
    let Some(idx) = order.iter().position(|s| s == target_sha) else {
        bail!("commit {target_sha} not in local stack");
    };
    let new_idx = idx as isize + delta;
    if new_idx < 0 || (new_idx as usize) >= order.len() {
        bail!("cannot move commit further in that direction");
    }
    order.swap(idx, new_idx as usize);

    let oldest_original = local_newest_first.last().context("empty stack")?;
    let base_arg = resolve_rebase_base_arg(runner, oldest_original)?;

    let mut todo = String::new();
    for sha in order.iter().rev() {
        todo.push_str(&format!("pick {sha}\n"));
    }

    run_sequence_rebase(runner, &base_arg, &todo, &[])
}

/// Executes a Fork-style batched Interactive Rebase plan in ONE single `git rebase -i` pass.
/// `entries` are ordered oldest-first (matching `git-rebase-todo` execution order).
pub fn execute_interactive_rebase_plan(
    runner: &GitRunner,
    base_target: &str,
    entries: &[InteractiveRebaseEntry],
) -> Result<FlowOutcome> {
    if entries.is_empty() {
        bail!("interactive rebase plan is empty");
    }
    let mut todo = String::new();
    let mut queued_messages: Vec<String> = Vec::new();
    for entry in entries {
        todo.push_str(&format!("{} {}\n", entry.action.git_verb(), entry.sha));
        if matches!(
            entry.action,
            InteractiveRebaseAction::Reword | InteractiveRebaseAction::Squash
        ) {
            if let Some(custom) = &entry.custom_message {
                if !custom.trim().is_empty() {
                    queued_messages.push(custom.trim().to_string());
                } else {
                    queued_messages.push(entry.title.clone());
                }
            } else {
                queued_messages.push(entry.title.clone());
            }
        }
    }
    run_sequence_rebase(runner, base_target, &todo, &queued_messages)
}

fn resolve_rebase_base_arg(runner: &GitRunner, oldest_local_sha: &str) -> Result<String> {
    let parent_spec = format!("{oldest_local_sha}^");
    let check = runner.run_readonly(&["rev-parse", "--verify", "--quiet", &parent_spec])?;
    if check.success() && !check.stdout.trim().is_empty() {
        Ok(check.stdout.trim().to_string())
    } else {
        Ok("--root".to_string())
    }
}

/// Executes `git rebase -i` completely silently using native byte-exact copy shims
/// (zero MSYS2 dependency on Windows, works identically in GUI binary and unit tests).
fn run_sequence_rebase(
    runner: &GitRunner,
    base_arg: &str,
    todo_content: &str,
    reword_messages: &[String],
) -> Result<FlowOutcome> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_dir = std::env::temp_dir();
    let plan_file: PathBuf = tmp_dir.join(format!("mygit_seq_{stamp}.todo"));
    fs::write(&plan_file, todo_content).context("failed to write temp rebase todo")?;

    let mut cleanup_files = vec![plan_file.clone()];

    #[cfg(windows)]
    let seq_editor_cmd = {
        let shim = tmp_dir.join(format!("mygit_seq_{stamp}.cmd"));
        fs::write(&shim, "@copy /y \"%MYGIT_SEQ_PLAN_PATH%\" \"%~1\" >nul\r\n")
            .context("failed to write seq editor shim")?;
        cleanup_files.push(shim.clone());
        shim.to_string_lossy().replace('\\', "/")
    };

    #[cfg(not(windows))]
    let seq_editor_cmd = "sh -c 'cp \"$MYGIT_SEQ_PLAN_PATH\" \"$1\"' _".to_string();

    let plan_str = plan_file.to_string_lossy().into_owned();
    let mut envs: Vec<(&str, &str)> = vec![
        ("GIT_SEQUENCE_EDITOR", &seq_editor_cmd),
        (ENV_SEQ_PLAN_PATH, &plan_str),
    ];

    let msg_editor_cmd;
    if !reword_messages.is_empty() {
        #[cfg(windows)]
        {
            let mut script = String::from("@echo off\r\n");
            for (idx, msg) in reword_messages.iter().enumerate() {
                let mf = tmp_dir.join(format!("mygit_msg_{stamp}_{idx}.txt"));
                fs::write(&mf, format!("{msg}\n")).context("failed to write temp commit msg")?;
                cleanup_files.push(mf.clone());
                let mf_win = mf.to_string_lossy().into_owned();
                script.push_str(&format!(
                    "if exist \"{mf_win}\" (\r\n  copy /y \"{mf_win}\" \"%~1\" >nul\r\n  del /q \"{mf_win}\" >nul\r\n  exit /b 0\r\n)\r\n"
                ));
            }
            script.push_str("exit /b 0\r\n");
            let shim = tmp_dir.join(format!("mygit_msg_{stamp}.cmd"));
            fs::write(&shim, script).context("failed to write msg editor shim")?;
            cleanup_files.push(shim.clone());
            msg_editor_cmd = shim.to_string_lossy().replace('\\', "/");
        }

        #[cfg(not(windows))]
        {
            let mut script = String::from("#!/bin/sh\n");
            for (idx, msg) in reword_messages.iter().enumerate() {
                let mf = tmp_dir.join(format!("mygit_msg_{stamp}_{idx}.txt"));
                fs::write(&mf, format!("{msg}\n")).context("failed to write temp commit msg")?;
                cleanup_files.push(mf.clone());
                let mf_s = mf.to_string_lossy().into_owned();
                script.push_str(&format!(
                    "if [ -f \"{mf_s}\" ]; then cp \"{mf_s}\" \"$1\" && rm -f \"{mf_s}\" && exit 0; fi\n"
                ));
            }
            let shim = tmp_dir.join(format!("mygit_msg_{stamp}.sh"));
            fs::write(&shim, script).context("failed to write msg editor shim")?;
            cleanup_files.push(shim.clone());
            msg_editor_cmd = format!("sh \"{}\"", shim.to_string_lossy());
        }

        envs.push(("GIT_EDITOR", &msg_editor_cmd));
    } else {
        envs.push(("GIT_EDITOR", noop_editor_cmd()));
    }

    let out = runner.run_write_with_env(&["rebase", "-i", base_arg], &envs)?;

    for f in cleanup_files {
        let _ = fs::remove_file(f);
    }

    if out.success() {
        Ok(FlowOutcome::Success("Interactive rebase completed".to_string()))
    } else {
        let err = out.combined_error();
        if err.contains("CONFLICT") || err.contains("could not apply") {
            Ok(FlowOutcome::Conflict(err))
        } else {
            bail!("git rebase -i failed: {err}")
        }
    }
}
