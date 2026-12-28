use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::git::types::{
    CommitFileStat, CommitInfo, ConflictBlock, ConflictFileData, ConflictResolution,
    ConflictSegment, DiffHunk, DiffLine, DiffLineKind, DiffResult, FileChangeKind, FileStatusItem,
    StashEntry, WorktreeInfo,
};

pub const MAX_DIFF_BYTES: usize = 1_500_000;
pub const MAX_DIFF_LINES: usize = 12_000;
pub const PREVIEW_LINE_CAP: usize = 500;
/// Cap untracked file entries for huge-repo protection when `--untracked-files=all` is enabled.
pub const MAX_UNTRACKED_ITEMS: usize = 2_000;

pub struct ParsedStatusV2 {
    pub head_branch: Option<String>,
    pub detached_sha: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub conflicts: Vec<FileStatusItem>,
    pub staged: Vec<FileStatusItem>,
    pub unstaged: Vec<FileStatusItem>,
}

/// Parses `git status --porcelain=v2 --branch`.
pub fn parse_status_v2(stdout: &str) -> ParsedStatusV2 {
    let mut res = ParsedStatusV2 {
        head_branch: None,
        detached_sha: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        conflicts: Vec::new(),
        staged: Vec::new(),
        unstaged: Vec::new(),
    };

    let mut head_oid: Option<String> = None;
    let mut untracked_count: usize = 0;

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("# branch.oid ") {
            if rest != "(initial)" {
                head_oid = Some(rest.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.head ") {
            if rest == "(detached)" {
                res.head_branch = None;
            } else {
                res.head_branch = Some(rest.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            res.upstream = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for token in rest.split_whitespace() {
                if let Some(a) = token.strip_prefix('+') {
                    res.ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = token.strip_prefix('-') {
                    res.behind = b.parse().unwrap_or(0);
                }
            }
        } else if let Some(rest) = line.strip_prefix("1 ") {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            let parts: Vec<&str> = rest.splitn(8, ' ').collect();
            if parts.len() == 8 {
                let xy = parts[0].as_bytes();
                let path = parts[7].to_string();
                if xy.len() >= 2 {
                    if let Some(kind) = char_to_kind(xy[0] as char) {
                        res.staged.push(FileStatusItem {
                            path: path.clone(),
                            orig_path: None,
                            kind,
                        });
                    }
                    if let Some(kind) = char_to_kind(xy[1] as char) {
                        res.unstaged.push(FileStatusItem {
                            path,
                            orig_path: None,
                            kind,
                        });
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\t<origPath>
            let parts: Vec<&str> = rest.splitn(9, ' ').collect();
            if parts.len() == 9 {
                let xy = parts[0].as_bytes();
                let (path, orig) = match parts[8].split_once('\t') {
                    Some((p, o)) => (p.to_string(), Some(o.to_string())),
                    None => (parts[8].to_string(), None),
                };
                if xy.len() >= 2 {
                    if let Some(kind) = char_to_kind(xy[0] as char) {
                        res.staged.push(FileStatusItem {
                            path: path.clone(),
                            orig_path: orig.clone(),
                            kind,
                        });
                    }
                    if let Some(kind) = char_to_kind(xy[1] as char) {
                        res.unstaged.push(FileStatusItem {
                            path,
                            orig_path: orig,
                            kind,
                        });
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            let parts: Vec<&str> = rest.splitn(10, ' ').collect();
            if parts.len() == 10 {
                res.conflicts.push(FileStatusItem {
                    path: parts[9].to_string(),
                    orig_path: None,
                    kind: FileChangeKind::Unmerged,
                });
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            if untracked_count < MAX_UNTRACKED_ITEMS {
                untracked_count += 1;
                res.unstaged.push(FileStatusItem {
                    path: path.to_string(),
                    orig_path: None,
                    kind: FileChangeKind::Untracked,
                });
            }
        }
    }

    if res.head_branch.is_none() {
        res.detached_sha = head_oid;
    }

    res
}

fn char_to_kind(c: char) -> Option<FileChangeKind> {
    match c {
        'M' => Some(FileChangeKind::Modified),
        'A' => Some(FileChangeKind::Added),
        'D' => Some(FileChangeKind::Deleted),
        'R' => Some(FileChangeKind::Renamed),
        'C' => Some(FileChangeKind::Copied),
        'U' => Some(FileChangeKind::Unmerged),
        '?' => Some(FileChangeKind::Untracked),
        _ => None,
    }
}

/// Parses unified diff output with built-in huge-file protection.
pub fn parse_unified_diff(path: &str, raw: &str, force_preview: bool) -> DiffResult {
    let bytes = raw.len();
    let total_lines = raw.lines().count();

    if !force_preview && (bytes > MAX_DIFF_BYTES || total_lines > MAX_DIFF_LINES) {
        return DiffResult::TooLarge {
            path: path.to_string(),
            bytes,
            line_count: total_lines,
        };
    }

    let mut is_binary = false;
    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut current_hunk: Option<DiffHunk> = None;
    let mut old_ln = 0usize;
    let mut new_ln = 0usize;
    let mut add = 0usize;
    let mut del = 0usize;
    let mut rendered_lines = 0usize;
    let mut truncated = false;

    for line in raw.lines() {
        if line.starts_with("Binary files ") || line == "GIT binary patch" {
            is_binary = true;
            break;
        }
        if line.starts_with("@@ ") {
            if let Some(h) = current_hunk.take() {
                hunks.push(h);
            }
            if let Some((os, oc, ns, nc)) = parse_hunk_header(line) {
                old_ln = os;
                new_ln = ns;
                current_hunk = Some(DiffHunk {
                    header: line.to_string(),
                    old_start: os,
                    old_count: oc,
                    new_start: ns,
                    new_count: nc,
                    lines: Vec::new(),
                });
            }
            continue;
        }

        if let Some(h) = current_hunk.as_mut() {
            if force_preview && rendered_lines >= PREVIEW_LINE_CAP {
                truncated = true;
                break;
            }
            if let Some(text) = line.strip_prefix('+') {
                add += 1;
                rendered_lines += 1;
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Add,
                    old_line: None,
                    new_line: Some(new_ln),
                    text: text.to_string(),
                });
                new_ln += 1;
            } else if let Some(text) = line.strip_prefix('-') {
                del += 1;
                rendered_lines += 1;
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Del,
                    old_line: Some(old_ln),
                    new_line: None,
                    text: text.to_string(),
                });
                old_ln += 1;
            } else if let Some(text) = line.strip_prefix(' ') {
                rendered_lines += 1;
                h.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(old_ln),
                    new_line: Some(new_ln),
                    text: text.to_string(),
                });
                old_ln += 1;
                new_ln += 1;
            } else if line.starts_with("\\ No newline") {
                // ignore marker in line list
            }
        }
    }

    if let Some(h) = current_hunk.take() {
        hunks.push(h);
    }

    DiffResult::Ready {
        path: path.to_string(),
        add,
        del,
        is_binary,
        truncated,
        hunks,
    }
}

fn parse_hunk_header(header: &str) -> Option<(usize, usize, usize, usize)> {
    // Format: @@ -a,b +c,d @@ optional context
    let inner = header.strip_prefix("@@ ")?;
    let end = inner.find(" @@")?;
    let range_part = &inner[..end];
    let mut parts = range_part.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (os, oc) = parse_range_pair(old_part)?;
    let (ns, nc) = parse_range_pair(new_part)?;
    Some((os, oc, ns, nc))
}

fn parse_range_pair(s: &str) -> Option<(usize, usize)> {
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

/// Builds a valid unified diff patch for either a full hunk (`selected_lines == None`)
/// or a line-level subset (`selected_lines == Some(&set)`).
///
/// When `reverse == true` (unstage / discard), `selected_lines` filters which lines of the hunk
/// should be reverted.
pub fn build_hunk_patch(
    file_path: &str,
    hunk: &DiffHunk,
    selected_lines: Option<&HashSet<usize>>,
    reverse: bool,
) -> Option<String> {
    let mut out_lines: Vec<String> = Vec::new();
    let mut old_count = 0usize;
    let mut new_count = 0usize;
    let mut has_change = false;

    for (idx, line) in hunk.lines.iter().enumerate() {
        let is_selected = selected_lines.map_or(true, |set| set.contains(&idx));
        match line.kind {
            DiffLineKind::Context => {
                out_lines.push(format!(" {}", line.text));
                old_count += 1;
                new_count += 1;
            }
            DiffLineKind::Add => {
                if is_selected {
                    out_lines.push(format!("+{}", line.text));
                    new_count += 1;
                    has_change = true;
                } else if reverse {
                    // For reverse-applying (unstage/discard) only selected lines,
                    // unselected '+' lines remain present in both pre-image and post-image.
                    out_lines.push(format!(" {}", line.text));
                    old_count += 1;
                    new_count += 1;
                }
                // For forward staging, unselected '+' lines are omitted completely.
            }
            DiffLineKind::Del => {
                if is_selected {
                    out_lines.push(format!("-{}", line.text));
                    old_count += 1;
                    has_change = true;
                } else if !reverse {
                    // For forward staging, unselected '-' lines stay intact as context.
                    out_lines.push(format!(" {}", line.text));
                    old_count += 1;
                    new_count += 1;
                }
                // For reverse-applying, unselected '-' lines are omitted.
            }
        }
    }

    if !has_change {
        return None;
    }

    let mut patch = String::new();
    patch.push_str(&format!("--- a/{file_path}\n"));
    patch.push_str(&format!("+++ b/{file_path}\n"));
    patch.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        hunk.old_start, old_count, hunk.new_start, new_count
    ));
    for l in out_lines {
        patch.push_str(&l);
        patch.push('\n');
    }
    Some(patch)
}

/// Parses `git log --format=%H%x1f%h%x1f%s%x1f%an%x1f%cr[%x1f%D]`.
pub fn parse_log_lines(stdout: &str, is_local: bool) -> Vec<CommitInfo> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\x1f');
            let sha = parts.next()?.to_string();
            let short_sha = parts.next()?.to_string();
            let title = parts.next()?.to_string();
            let author = parts.next()?.to_string();
            let relative_date = parts.next()?.to_string();
            let refs_raw = parts.next().unwrap_or("");
            if sha.is_empty() {
                return None;
            }
            let tags: Vec<String> = refs_raw
                .split(',')
                .filter_map(|tok| tok.trim().strip_prefix("tag: ").map(|t| t.trim().to_string()))
                .filter(|t| !t.is_empty())
                .collect();
            Some(CommitInfo {
                sha,
                short_sha,
                title,
                author,
                relative_date,
                is_local,
                tags,
            })
        })
        .collect()
}

/// Combines `--name-status` and `--numstat` outputs into `CommitFileStat`.
pub fn parse_numstat_and_status(name_status: &str, numstat: &str) -> Vec<CommitFileStat> {
    let mut stats_map: HashMap<String, (usize, usize)> = HashMap::new();
    for line in numstat.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 3 {
            let add = parts[0].parse().unwrap_or(0);
            let del = parts[1].parse().unwrap_or(0);
            let path = parts.last().unwrap().to_string();
            stats_map.insert(path, (add, del));
        }
    }

    let mut out = Vec::new();
    for line in name_status.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let code = parts[0].chars().next().unwrap_or('M');
            let status = char_to_kind(code).unwrap_or(FileChangeKind::Modified);
            let path = parts.last().unwrap().to_string();
            let (add, del) = stats_map.get(&path).copied().unwrap_or((0, 0));
            out.push(CommitFileStat {
                path,
                status,
                add,
                del,
            });
        }
    }
    out
}

/// Parses `git worktree list --porcelain`.
pub fn parse_worktree_porcelain(stdout: &str) -> Vec<WorktreeInfo> {
    let mut out = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut head_sha = String::new();
    let mut branch: Option<String> = None;
    let mut is_bare = false;
    let mut is_detached = false;
    let mut is_locked = false;

    let flush = |out: &mut Vec<WorktreeInfo>,
                 cur_path: &mut Option<PathBuf>,
                 head_sha: &mut String,
                 branch: &mut Option<String>,
                 is_bare: &mut bool,
                 is_detached: &mut bool,
                 is_locked: &mut bool| {
        if let Some(path) = cur_path.take() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("worktree")
                .to_string();
            let is_main = out.is_empty();
            out.push(WorktreeInfo {
                path,
                name,
                head_sha: std::mem::take(head_sha),
                branch: branch.take(),
                is_bare: *is_bare,
                is_detached: *is_detached,
                is_locked: *is_locked,
                is_main,
            });
            *is_bare = false;
            *is_detached = false;
            *is_locked = false;
        }
    };

    for line in stdout.lines() {
        if line.trim().is_empty() {
            flush(
                &mut out,
                &mut cur_path,
                &mut head_sha,
                &mut branch,
                &mut is_bare,
                &mut is_detached,
                &mut is_locked,
            );
        } else if let Some(p) = line.strip_prefix("worktree ") {
            flush(
                &mut out,
                &mut cur_path,
                &mut head_sha,
                &mut branch,
                &mut is_bare,
                &mut is_detached,
                &mut is_locked,
            );
            cur_path = Some(PathBuf::from(p));
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            head_sha = h.to_string();
        } else if let Some(b) = line.strip_prefix("branch ") {
            branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
        } else if line == "bare" {
            is_bare = true;
        } else if line == "detached" {
            is_detached = true;
        } else if line.starts_with("locked") {
            is_locked = true;
        }
    }

    flush(
        &mut out,
        &mut cur_path,
        &mut head_sha,
        &mut branch,
        &mut is_bare,
        &mut is_detached,
        &mut is_locked,
    );

    out
}

/// Parses `git stash list --format=%gd%x1f%cr%x1f%gs`.
pub fn parse_stash_list(stdout: &str) -> Vec<StashEntry> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\x1f');
            let reference = parts.next()?.to_string();
            let age = parts.next()?.to_string();
            let message = parts.next()?.to_string();
            if reference.is_empty() {
                return None;
            }
            Some(StashEntry {
                reference,
                age,
                message,
            })
        })
        .collect()
}

/// Parses standard 2-way and diff3 conflict markers into lossless segments.
pub fn parse_conflict_file(path: &str, content: &str) -> ConflictFileData {
    enum Mode {
        Normal,
        Ours,
        Base,
        Theirs,
    }

    let mut segments = Vec::new();
    let mut normal_buf: Vec<String> = Vec::new();
    let mut mode = Mode::Normal;
    let mut next_id = 0usize;

    let mut ours_label = String::new();
    let mut base_label: Option<String> = None;
    let mut ours: Vec<String> = Vec::new();
    let mut base: Option<Vec<String>> = None;
    let mut theirs: Vec<String> = Vec::new();

    for line in content.lines() {
        match mode {
            Mode::Normal => {
                if let Some(lbl) = line.strip_prefix("<<<<<<<") {
                    if !normal_buf.is_empty() {
                        segments.push(ConflictSegment::Normal(std::mem::take(&mut normal_buf)));
                    }
                    ours_label = lbl.trim().to_string();
                    base_label = None;
                    ours.clear();
                    base = None;
                    theirs.clear();
                    mode = Mode::Ours;
                } else {
                    normal_buf.push(line.to_string());
                }
            }
            Mode::Ours => {
                if let Some(lbl) = line.strip_prefix("|||||||") {
                    base_label = Some(lbl.trim().to_string());
                    base = Some(Vec::new());
                    mode = Mode::Base;
                } else if line.starts_with("=======") {
                    mode = Mode::Theirs;
                } else {
                    ours.push(line.to_string());
                }
            }
            Mode::Base => {
                if line.starts_with("=======") {
                    mode = Mode::Theirs;
                } else if let Some(b) = base.as_mut() {
                    b.push(line.to_string());
                }
            }
            Mode::Theirs => {
                if let Some(lbl) = line.strip_prefix(">>>>>>>") {
                    segments.push(ConflictSegment::Conflict(ConflictBlock {
                        id: next_id,
                        ours_label: std::mem::take(&mut ours_label),
                        base_label: base_label.take(),
                        theirs_label: lbl.trim().to_string(),
                        ours: std::mem::take(&mut ours),
                        base: base.take(),
                        theirs: std::mem::take(&mut theirs),
                        resolution: None,
                    }));
                    next_id += 1;
                    mode = Mode::Normal;
                } else {
                    theirs.push(line.to_string());
                }
            }
        }
    }

    if !normal_buf.is_empty() {
        segments.push(ConflictSegment::Normal(normal_buf));
    }

    ConflictFileData {
        path: path.to_string(),
        segments,
    }
}

/// Reassembles a conflict file once all conflict blocks have been decided.
pub fn render_resolved_conflict(data: &ConflictFileData) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for seg in &data.segments {
        match seg {
            ConflictSegment::Normal(normal) => lines.extend(normal.iter().cloned()),
            ConflictSegment::Conflict(blk) => match blk.resolution.as_ref()? {
                ConflictResolution::Ours => lines.extend(blk.ours.iter().cloned()),
                ConflictResolution::Theirs => lines.extend(blk.theirs.iter().cloned()),
                ConflictResolution::Both => {
                    lines.extend(blk.ours.iter().cloned());
                    lines.extend(blk.theirs.iter().cloned());
                }
                ConflictResolution::Custom(text) => {
                    lines.extend(text.lines().map(ToString::to_string));
                }
            },
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Some(out)
}
