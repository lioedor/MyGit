# Git 引擎实现细节与超大仓库优化方案（Git Engine）

## 1. 子进程执行层（`src/git/runner.rs`）

### 1.1 安全与性能参数
每次执行 `git` 子进程均遵守以下约束：
- **静默执行**：Windows 下通过 `CommandExt::creation_flags(CREATE_NO_WINDOW)`（`0x0800_0000`）防止弹出控制台窗口。
- **确定性输出**：统一设置 `GIT_OPTIONAL_LOCKS=0`（只读查询额外传 `--no-optional-locks`）、`LC_ALL=C`（确保状态文本和冲突提示格式稳定）、`GIT_TERMINAL_PROMPT=0`（禁止挂起等待 stdin 密码输入），以及 `-c core.quotepath=false`（保证中文路径原样 UTF-8 输出而非八进制转义）。
- **透明审计**：每次调用均记录 `CommandLogEntry { timestamp, repo_label, command_line, duration_ms, success, output_preview }`，写回全局环形缓冲区（保留最近 100 条），供底部状态栏和 Activity Log 抽屉展示。

## 2. 只读查询与大仓库保护（`src/git/query.rs` & `src/git/parser.rs`）

### 2.1 工作区状态（`status --porcelain=v2`）
执行：
```text
git --no-optional-locks -c core.quotepath=false status --porcelain=v2 --branch --untracked-files=normal
```
- 解析 `# branch.head`、`# branch.upstream`、`# branch.ab +ahead -behind`；
- 分类输出为三组：
  1. `Unmerged`（`u ` 记录）：正在冲突中的文件，自动置顶；
  2. `Staged`（`1`/`2` 记录中 index 状态位非 `.`）；
  3. `Unstaged`（`1`/`2` 记录中 worktree 状态位非 `.` + `?` untracked 文件）。
- 同时探测 `.git/rebase-merge`、`.git/rebase-apply`、`.git/CHERRY_PICK_HEAD`、`MERGE_HEAD`，识别是否处于 Rebase / Cherry-pick 进行中，读取 `msgnum`、`end`、`onto`、`stopped-sha` 构造 `OperationState`。

### 2.2 线性提交栈增量加载（`log`）
不扫描全仓库所有分支，只加载两条轻量流：
1. **本地领先提交**：`git --no-optional-locks log <base_ref>..HEAD --format=... -n 100`
2. **基线上下文提交**：`git --no-optional-locks log <base_ref> --format=... -n 50 --skip=<offset>`（支持滚底分页加载更多）

若仓库尚无基线引用（例如全新仓库或尚未设置 remote），优雅降级为加载 `HEAD` 最近 50 条提交。

### 2.3 海量分支防膨胀策略（`for-each-ref`）
- **Local 分支**：`git --no-optional-locks for-each-ref --sort=-committerdate refs/heads --format=...`
- **Remote 分支**：`git --no-optional-locks for-each-ref --sort=-committerdate refs/remotes --format=...`
  - 内存中可缓存分支名列表（仅字符串，1000 个分支 < 100 KB），但 **UI 侧默认折叠 Local 和 Remote**，展开 Remote 时仅渲染前 8 条并提示使用搜索框模糊筛选；只有用户手动 **Pin** 的分支常驻顶部。

### 2.4 Branch Diff（当前分支 vs 基线或任意提交）
- **Committed 模式**：`git --no-optional-locks diff --numstat --name-status <base_ref>...HEAD`（三点语法，对比 merge-base 到 HEAD，避免上游新提交干扰你的改动视角！）
- **+ Working Tree 模式**：先求 `merge_base = git merge-base <base_ref> HEAD`，再执行 `git --no-optional-locks diff --numstat --name-status <merge_base>`，完整包含已提交 + Staged + Unstaged 改动，同时依然排除基线之后别人合入的无关改动！
- 选中单个文件时才按需执行 `git --no-optional-locks diff -U3 <range> -- <path>` 解析 Hunk。

### 2.5 大文件保护阈值
拉取单文件 Diff 时先检查 `--numstat` 或输出字节长度：
- 超过 `1.5 MB` 或 `12,000` 行时，默认返回 `DiffContent::TooLarge { bytes, lines }`，前端呈现轻量保护卡片，用户点击“加载前 500 行”才截断展示，绝不卡死 GPUI 布局。

## 3. 核心写操作实现方案（`src/git/ops.rs` & `src/git/rebase_seq.rs`）

### 3.1 Hunk 级与单行级 Stage / Unstage / Discard
通过精准构造标准 Unified Patch，管道送入 `git apply`：
- **Stage Hunk**：构造仅含该 Hunk 的 patch，`git apply --cached --unidiff-zero -`
- **Unstage Hunk**：构造仅含该 Hunk 的 patch，`git apply --cached -R --unidiff-zero -`
- **Discard Hunk**：构造仅含该 Hunk 的 patch，`git apply -R --unidiff-zero -`
- **单行级 Stage / Unstage**：
  - 在目标 Hunk 中，仅保留用户选中的 `+` / `-` 行：
    - 未被选中的 `+` 行在 Stage 时**直接丢弃**（不写入 index）；
    - 未被选中的 `-` 行在 Stage 时**转为上下文行**（`' '` 前缀，保留在 index 中）；
  - 重新计算新旧 hunk 行数 `@@ -old_start,old_count +new_start,new_count @@` 后送入 `git apply --cached --unidiff-zero -`。

### 3.2 非交互式 `Squash` / `Drop` / `Reword` / `Reorder`
`src/git/rebase_seq.rs` 采用 **纯原生 Win32 字节拷贝 Shim 方案**（完全避免拉起外部编辑器或 MSYS2 子进程）：
1. 收集当前基线到 `HEAD` 的提交列表（按从旧到新排列），在内存中生成目标 `git-rebase-todo` 内容（如 `drop <sha>`、`fixup <sha>`、`reword <sha>` 或交换顺序后的 `pick` 列表）；
2. 将 todo 计划（以及 Reword 时的提交信息）写入系统临时文件，并生成一个 1 行原生 `.cmd` 垫片（`@copy /y "%MYGIT_SEQ_PLAN_PATH%" "%~1" >nul`），直接把无空格/无引号的 `.cmd` 路径传给 `GIT_SEQUENCE_EDITOR`（避免触发 `sh.exe`）；静默空编辑器统一使用 Git 内置快路径 `GIT_EDITOR=:`（Unix 平台下序列编辑对应 `sh -c 'cp ...'`）；
3. 通过环境变量注入 `GIT_SEQUENCE_EDITOR`、`GIT_EDITOR`、`MYGIT_SEQ_PLAN_PATH` 后执行 `git rebase -i <base_parent>`（若重写包含根提交则自动传 `--root`），结束后立即删除临时文件；
4. 若返回冲突退出码，立即刷新 `status` 与 `OperationState`，无缝切入冲突解决流。

### 3.3 内置冲突解析与回写（`src/git/parser.rs` & `ops.rs`）
- 解析标准冲突标记（兼容 2-way `<<<<<<< / ======= / >>>>>>>` 与 diff3 `<<<<<<< / ||||||| / ======= / >>>>>>>`），将文件拆分为有序的 `NormalLines` 与 `ConflictBlock { ours_label, ours, base, theirs_label, theirs }` 片段；
- 用户逐块选择 `Ours` / `Theirs` / `Both` / `Custom` 后，无损重组整个文件内容写回磁盘，并执行 `git add -- <path>` 标记已解决；
- 同时支持一键唤起外部工具（`git mergetool` 或 `code --wait --merge <path>`）。

### 3.4 Worktree 与 Stash
- **Worktree**：`git worktree list --porcelain` 解析路径、HEAD、分支、bare/detached/locked 状态；支持 `git worktree add -b <branch> <path> <start_point>` 与 `git worktree remove <path>`。
- **Stash**：`git stash list --format=%gd%x1f%cr%x1f%gs`；展开详情用 `git stash show --numstat` + 按文件懒加载 `git stash show -p <ref> -- <path>`；写操作支持 `stash push [-m] [--keep-index]`、`apply`、`pop`、`drop`。
