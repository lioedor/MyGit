pub mod ops;
pub mod parser;
pub mod query;
pub mod rebase_seq;
pub mod runner;
pub mod types;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::ops::{
        FlowOutcome, add_worktree, apply_hunk_or_lines, apply_patch_file, cherry_pick,
        commit_changes, create_branch, create_tag, delete_branch, enable_untracked_cache,
        export_commit_patch, merge_branch, rebase_continue, rebase_onto, remove_worktree,
        rename_branch, reset_to_commit, revert_commit, save_resolved_conflict, stage_all,
        stage_file, stash_apply, stash_push, write_commit_graph,
    };
    use super::parser::{parse_conflict_file, render_resolved_conflict};
    use super::query::{
        load_branch_diff_files, load_branches, load_commit_detail_meta, load_commit_stack,
        load_compare_commits_files, load_conflict_file, load_file_blame, load_file_history,
        load_reflog, load_stashes, load_status, load_working_file_diff, load_worktrees,
        search_repo_commits,
    };
    use super::rebase_seq::{
        drop_commits, execute_interactive_rebase_plan, reorder_commit, reword_commit,
        squash_commits,
    };
    use super::runner::GitRunner;
    use super::types::{
        ConflictResolution, ConflictSegment, DiffOptions, DiffResult, InteractiveRebaseAction,
        InteractiveRebaseEntry, RepoSearchKind, ResetMode,
    };

    fn init_temp_repo() -> (TempDir, GitRunner) {
        let dir = TempDir::new().unwrap();
        let runner = GitRunner::new(dir.path(), None);
        runner.run_write_checked(&["init", "-b", "dev"]).unwrap();
        runner
            .run_write_checked(&["config", "user.name", "Test User"])
            .unwrap();
        runner
            .run_write_checked(&["config", "user.email", "test@example.com"])
            .unwrap();
        runner
            .run_write_checked(&["config", "core.autocrlf", "false"])
            .unwrap();
        fs::write(dir.path().join("alpha.txt"), "line1\nline2\nline3\nline4\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "init: base file", false).unwrap();
        (dir, runner)
    }

    #[test]
    fn status_hunk_stage_and_branch_diff_work_end_to_end() {
        let (dir, runner) = init_temp_repo();

        // Create feature branch from dev
        create_branch(&runner, "feat/demo", "dev").unwrap();

        // Make a committed change on feat/demo
        fs::write(
            dir.path().join("alpha.txt"),
            "line1\nline2-mod\nline3\nline4\n",
        )
        .unwrap();
        stage_file(&runner, "alpha.txt").unwrap();
        commit_changes(&runner, "feat: modify line2", false).unwrap();

        // Check commit stack relative to dev
        let (local, base, has_more) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].title, "feat: modify line2");
        assert_eq!(base.len(), 1);
        assert!(!has_more);

        // Add another unstaged change (2 lines) and stage only 1 line via line-level patch
        fs::write(
            dir.path().join("alpha.txt"),
            "line1\nline2-mod\nline3\nline4\nline5\nline6\n",
        )
        .unwrap();
        let diff = load_working_file_diff(
            &runner,
            "alpha.txt",
            false,
            false,
            DiffOptions::default(),
            false,
        )
        .unwrap();
        let hunks = match diff {
            DiffResult::Ready { hunks, .. } => hunks,
            _ => panic!("expected Ready diff"),
        };
        assert_eq!(hunks.len(), 1);
        // Find index of "line5" addition
        let line5_idx = hunks[0]
            .lines
            .iter()
            .position(|l| l.text == "line5")
            .unwrap();
        let mut selected = HashSet::new();
        selected.insert(line5_idx);
        apply_hunk_or_lines(&runner, "alpha.txt", &hunks[0], Some(&selected), true, false)
            .unwrap();

        let status = load_status(&runner).unwrap();
        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.unstaged.len(), 1);

        // Branch Diff (committed only vs + working tree)
        let wt_paths: HashSet<String> = ["alpha.txt".to_string()].into_iter().collect();
        let bd_committed = load_branch_diff_files(&runner, "dev", false, &wt_paths).unwrap();
        assert_eq!(bd_committed.len(), 1);
        assert_eq!(bd_committed[0].path, "alpha.txt");

        // Stash push & pop
        stash_push(&runner, "save wip", false).unwrap();
        let stashes = load_stashes(&runner).unwrap();
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.contains("save wip"));
        let pop_res = stash_apply(&runner, "stash@{0}", true).unwrap();
        assert!(matches!(pop_res, FlowOutcome::Success(_)));
        assert!(load_stashes(&runner).unwrap().is_empty());
    }

    #[test]
    fn rebase_conflict_resolution_and_worktree_lifecycle() {
        let (dir, runner) = init_temp_repo();

        // Advance dev
        fs::write(dir.path().join("alpha.txt"), "line1\ndev-change\nline3\nline4\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "dev: update line2", false).unwrap();

        // Branch from dev~1 with conflicting change
        create_branch(&runner, "feat/conflict", "dev~1").unwrap();
        fs::write(dir.path().join("alpha.txt"), "line1\nfeat-change\nline3\nline4\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "feat: conflicting line2", false).unwrap();

        // Rebase onto dev -> expect conflict
        let outcome = rebase_onto(&runner, "dev").unwrap();
        assert!(matches!(outcome, FlowOutcome::Conflict(_)));

        let status = load_status(&runner).unwrap();
        assert!(status.operation.is_some());
        assert_eq!(status.conflicts.len(), 1);

        // Parse & resolve conflict choosing Both
        let mut cf = load_conflict_file(&runner, "alpha.txt").unwrap();
        assert_eq!(cf.conflict_count(), 1);
        for seg in &mut cf.segments {
            if let ConflictSegment::Conflict(blk) = seg {
                blk.resolution = Some(ConflictResolution::Both);
            }
        }
        save_resolved_conflict(&runner, &cf).unwrap();

        let cont = rebase_continue(&runner).unwrap();
        assert!(matches!(cont, FlowOutcome::Success(_)));
        let status_after = load_status(&runner).unwrap();
        assert!(status_after.operation.is_none());

        // Worktree add & remove
        let wt_parent = TempDir::new().unwrap();
        let wt_path = wt_parent.path().join("wt-extra");
        add_worktree(&runner, "feat/wt-test", &wt_path, "dev").unwrap();
        let wts = load_worktrees(&runner).unwrap();
        assert_eq!(wts.len(), 2);
        assert!(Path::new(&wt_path).exists());
        remove_worktree(&runner, &wt_path, false).unwrap();
        assert_eq!(load_worktrees(&runner).unwrap().len(), 1);

        // Cherry-pick sanity & branch list
        let branches = load_branches(&runner).unwrap();
        assert!(branches.local.iter().any(|b| b.name == "feat/conflict"));
        let _ = cherry_pick; // verified available
    }

    #[test]
    fn conflict_parser_supports_diff3_and_lossless_reassembly() {
        let sample = "top\n<<<<<<< HEAD\nours_line\n||||||| base\nbase_line\n=======\ntheirs_line\n>>>>>>> feat\nbottom\n";
        let mut data = parse_conflict_file("demo.rs", sample);
        assert_eq!(data.conflict_count(), 1);
        for seg in &mut data.segments {
            if let ConflictSegment::Conflict(b) = seg {
                assert_eq!(b.base.as_deref(), Some(&["base_line".to_string()][..]));
                b.resolution = Some(ConflictResolution::Theirs);
            }
        }
        let rendered = render_resolved_conflict(&data).unwrap();
        assert_eq!(rendered, "top\ntheirs_line\nbottom\n");
    }

    #[test]
    fn interactive_rebase_drop_squash_reword_reorder_end_to_end() {
        let (dir, runner) = init_temp_repo();
        create_branch(&runner, "feat/stack", "dev").unwrap();

        fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "c1: add a", false).unwrap();

        fs::write(dir.path().join("b.txt"), "b\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "c2: add b", false).unwrap();

        fs::write(dir.path().join("c.txt"), "c\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "c3: add c", false).unwrap();

        // 1. Reorder c3 (HEAD, idx 0) down by 1 -> order becomes c2, c3, c1
        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local.len(), 3);
        let shas: Vec<String> = local.iter().map(|c| c.sha.clone()).collect();
        let res = reorder_commit(&runner, &shas, &shas[0], 1).unwrap();
        assert!(matches!(res, FlowOutcome::Success(_)));

        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local[0].title, "c2: add b");
        assert_eq!(local[1].title, "c3: add c");

        // 2. Reword HEAD ("c2: add b" -> "c2: renamed")
        let shas: Vec<String> = local.iter().map(|c| c.sha.clone()).collect();
        let res = reword_commit(&runner, &shas, &shas[0], "c2: renamed").unwrap();
        assert!(matches!(res, FlowOutcome::Success(_)));
        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local[0].title, "c2: renamed");

        // 3. Squash HEAD into parent ("c2: renamed" + "c3: add c" -> 2 commits left)
        let shas: Vec<String> = local.iter().map(|c| c.sha.clone()).collect();
        let mut to_squash = HashSet::new();
        to_squash.insert(shas[0].clone());
        to_squash.insert(shas[1].clone());
        let res = squash_commits(&runner, &shas, &to_squash).unwrap();
        assert!(matches!(res, FlowOutcome::Success(_)));
        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local.len(), 2);

        // 4. Drop HEAD -> 1 commit left ("c1: add a")
        let shas: Vec<String> = local.iter().map(|c| c.sha.clone()).collect();
        let mut to_drop = HashSet::new();
        to_drop.insert(shas[0].clone());
        let res = drop_commits(&runner, &shas, &to_drop).unwrap();
        assert!(matches!(res, FlowOutcome::Success(_)));
        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].title, "c1: add a");
    }

    #[test]
    fn untracked_directory_never_returns_os_error_5_and_batch_irebase_works() {
        let (dir, runner) = init_temp_repo();

        // Untracked directory (triggers Windows Os Error 5 if fs::read is called blindly!)
        let sub = dir.path().join("untracked_sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("inside.txt"), "hello\n").unwrap();
        // Individual untracked file at repo root should still appear directly
        fs::write(dir.path().join("loose_untracked.txt"), "hi\n").unwrap();

        let status = load_status(&runner).unwrap();
        // `--untracked-files=normal` keeps brand-new untracked dirs collapsed (huge-repo safe)
        // while still listing loose untracked files individually
        assert!(status.unstaged.iter().any(|f| f.path == "untracked_sub/"));
        assert!(status.unstaged.iter().any(|f| f.path == "loose_untracked.txt"));
        // Clicking an untracked directory never triggers Windows Os Error 5
        let diff = load_working_file_diff(
            &runner,
            "untracked_sub/",
            false,
            true,
            DiffOptions::default(),
            false,
        )
        .unwrap();
        assert!(matches!(diff, DiffResult::Directory { .. }));

        // Clean untracked entries and test Fork batch interactive rebase plan + 2-commit compare
        fs::remove_dir_all(&sub).unwrap();
        fs::remove_file(dir.path().join("loose_untracked.txt")).unwrap();
        create_branch(&runner, "feat/batch", "dev").unwrap();

        fs::write(dir.path().join("f1.txt"), "1\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "first", false).unwrap();

        fs::write(dir.path().join("f2.txt"), "2\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "second", false).unwrap();

        fs::write(dir.path().join("f3.txt"), "3\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "third", false).unwrap();

        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        // Compare oldest (idx 2) to newest (idx 0)
        let cmp_files = load_compare_commits_files(&runner, &local[2].sha, &local[0].sha).unwrap();
        assert_eq!(cmp_files.len(), 2);

        // Single batched plan (oldest -> newest): Reword first, Fixup second into first, Drop third
        let plan = vec![
            InteractiveRebaseEntry {
                sha: local[2].sha.clone(),
                short_sha: local[2].short_sha.clone(),
                title: local[2].title.clone(),
                action: InteractiveRebaseAction::Reword,
                custom_message: Some("batched: first + second".to_string()),
            },
            InteractiveRebaseEntry {
                sha: local[1].sha.clone(),
                short_sha: local[1].short_sha.clone(),
                title: local[1].title.clone(),
                action: InteractiveRebaseAction::Fixup,
                custom_message: None,
            },
            InteractiveRebaseEntry {
                sha: local[0].sha.clone(),
                short_sha: local[0].short_sha.clone(),
                title: local[0].title.clone(),
                action: InteractiveRebaseAction::Drop,
                custom_message: None,
            },
        ];
        let base_parent = format!("{}^", local[2].sha);
        let res = execute_interactive_rebase_plan(&runner, &base_parent, &plan).unwrap();
        assert!(matches!(res, FlowOutcome::Success(_)));

        let (after, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].title, "batched: first + second");
    }

    #[test]
    fn p0_p1_p2_reset_revert_rename_history_blame_reflog_search_patch_work() {
        let (dir, runner) = init_temp_repo();
        create_branch(&runner, "feat/old-name", "dev").unwrap();
        rename_branch(&runner, "feat/old-name", "feat/new-name").unwrap();
        assert!(
            load_branches(&runner)
                .unwrap()
                .local
                .iter()
                .any(|b| b.name == "feat/new-name")
        );

        fs::write(dir.path().join("alpha.txt"), "line1\nline2\nline3\nline4\nadded\n").unwrap();
        stage_all(&runner).unwrap();
        commit_changes(&runner, "feat: add fifth line", false).unwrap();

        // File history + Blame + Reflog + Full-repo search
        let hist = load_file_history(&runner, "alpha.txt", 10).unwrap();
        assert_eq!(hist.len(), 2);
        let blame = load_file_blame(&runner, "alpha.txt", 100).unwrap();
        assert_eq!(blame.len(), 5);
        assert_eq!(blame[4].text, "added");

        let reflog = load_reflog(&runner, 10).unwrap();
        assert!(!reflog.is_empty());

        let found = search_repo_commits(&runner, "fifth", RepoSearchKind::Message, 10).unwrap();
        assert_eq!(found.len(), 1);
        let found_code = search_repo_commits(&runner, "added", RepoSearchKind::Content, 10).unwrap();
        assert_eq!(found_code.len(), 1);

        // Export patch, reset --hard back to dev, then re-apply patch!
        let patch_dir = TempDir::new().unwrap();
        let patch_file = patch_dir.path().join("c.patch");
        export_commit_patch(&runner, &hist[0].sha, &patch_file).unwrap();
        assert!(patch_file.exists());

        // Revert commit
        let rev = revert_commit(&runner, &hist[0].sha).unwrap();
        assert!(matches!(rev, FlowOutcome::Success(_)));

        // Reset --hard back to dev
        reset_to_commit(&runner, "dev", ResetMode::Hard).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("alpha.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "line1\nline2\nline3\nline4\n"
        );

        // Apply exported patch
        let ap = apply_patch_file(&runner, &patch_file).unwrap();
        assert!(matches!(ap, FlowOutcome::Success(_)));
        assert!(
            fs::read_to_string(dir.path().join("alpha.txt"))
                .unwrap()
                .contains("added")
        );

        // Multi-line commit body + Tag creation + Merge + Repo health optimizer
        stage_all(&runner).unwrap();
        commit_changes(
            &runner,
            "feat: multi-line subject\n\nBug: webrtc:12345\nChange-Id: Iabcdef",
            false,
        )
        .unwrap();
        create_tag(&runner, "v1.0.0-test", "HEAD", Some("release tag")).unwrap();
        let (local, _, _) = load_commit_stack(&runner, Some("dev"), 20).unwrap();
        assert!(local[0].tags.contains(&"v1.0.0-test".to_string()));
        let meta = load_commit_detail_meta(&runner, &local[0].sha).unwrap();
        assert!(meta.body.contains("Bug: webrtc:12345"));

        // Merge into dev (--ff-only) & optimize repo
        runner.run_write_checked(&["switch", "dev"]).unwrap();
        let m = merge_branch(&runner, "feat/new-name", true).unwrap();
        assert!(matches!(m, FlowOutcome::Success(_)));
        let _ = delete_branch(&runner, "feat/new-name", true);
        enable_untracked_cache(&runner).unwrap();
        write_commit_graph(&runner).unwrap();
        let st = load_status(&runner).unwrap();
        assert!(st.health.untracked_cache_enabled);
        assert!(st.health.commit_graph_exists);

        #[cfg(windows)]
        {
            let mixed = dir.path().join("alpha.txt");
            let norm = super::ops::normalize_windows_path(&mixed);
            assert!(!norm.contains('/'));
            assert!(!norm.starts_with(r"\\?\"));
            assert!(norm.ends_with(r"\alpha.txt"));
        }
    }
}
