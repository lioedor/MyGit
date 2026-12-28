# 架构设计与职责划分（Architecture & Responsibilities）

## 1. 分层总览

MyGit 采用严格的单向数据流与三层解耦架构，确保 Git 逻辑完全独立于 GPUI 渲染层，既便于用真实临时 Git 仓库做自动化测试，也保证大仓库 I/O 绝不阻塞 UI 线程。

```text
+-----------------------------------------------------------------------+
|  Presentation Layer (src/ui/)                                         |
|  GPUI App / Window / Multi-Tab Shell / Sidebar / Views / Modals       |
|  - 纯声明式 Render + 事件分发 + 轻量 UI 局部状态（弹窗、焦点、右键菜单） |
+----------------------------------┬------------------------------------+
                                   │ 触发异步任务 / 读取快照
                                   ▼
+-----------------------------------------------------------------------+
|  Application State & Persistence Layer (src/state/)                   |
|  WorkspaceSession / RepoTabState / PinnedBranches / ActivityLog       |
|  - 多 Tab 生命周期管理、活跃 Tab 刷新策略、session.json 持久化          |
+----------------------------------┬------------------------------------+
                                   │ 调用命令与只读查询（后台线程池）
                                   ▼
+-----------------------------------------------------------------------+
|  Git Engine Layer (src/git/)                                          |
|  GitRunner / Parsers / Operations (Rebase, Patch, Worktree, Stash)    |
|  - 零 UI 依赖，封装系统 git CLI、输出解析、大文件阈值保护与命令审计     |
+-----------------------------------------------------------------------+
```

## 2. 目录结构与模块职责

```text
f:\Codes\MyGit\
├── Cargo.toml                  # 依赖声明：gpui 0.3, gpui_platform 0.3, serde, anyhow 等
├── README.md                   # 项目说明与快速上手
├── docs/
│   ├── architecture.md         # 本文档：整体架构与职责划分
│   ├── git-engine.md           # Git 引擎实现方案与超大仓库优化细节
│   └── ui-design.md            # GPUI 交互方案、布局结构与快捷键定义
└── src/
    ├── main.rs                 # 程序入口：初始化 GPUI 平台、加载会话、打开主窗口
    ├── git/
    │   ├── mod.rs              # 模块导出与统一领域类型（RepoHealth, GitError）
    │   ├── runner.rs           # 系统 git 子进程执行器（无弹窗、UTF-8、--no-optional-locks、日志审计）
    │   ├── types.rs            # 核心数据模型：FileStatus, DiffFile, DiffHunk, CommitInfo, BranchInfo, WorktreeInfo, StashEntry, ConflictFile, OperationState
    │   ├── parser.rs           # 高性能流式/零拷贝友好解析器：porcelain=v2, unified diff, log, worktree porcelain, conflict markers
    │   ├── query.rs            # 只读查询层：status, diff, branch_diff, log, branches, worktrees, stashes, repo_health
    │   ├── ops.rs              # 写操作层：fetch, rebase, continue/skip/abort, cherry-pick, commit/amend, stage/unstage(file/hunk/lines), push, checkout, branch create/delete, worktree add/remove, stash push/apply/pop/drop, conflict save
    │   └── rebase_seq.rs       # 非交互式 git rebase -i 序列编排器（Squash / Drop / Reword / Reorder）
    ├── state/
    │   ├── mod.rs              # 应用级状态导出
    │   ├── session.rs          # SessionConfig 持久化（打开的 Tab、每个仓库的 Pinned 分支、默认基线）
    │   └── workspace.rs        # RepoTabState（单 Tab 状态）与 WorkspaceModel（多 Tab 协调、日志环形缓冲）
    └── ui/
        ├── mod.rs              # UI 模块导出
        ├── theme.rs            # 语义化配色体系（克制中性灰阶 + 状态语义色）
        ├── text_input.rs       # 轻量原生 GPUI 键盘输入组件（单行/多行、光标、退格、粘贴、Ctrl+Enter）
        ├── app_view.rs         # 顶层主窗口：Tab 栏、状态栏、日志抽屉、模态框、右键菜单与全局快捷键分发
        ├── sidebar.rs          # 左侧导航：Local Changes / Branch Diff / Commits / Branches(Pin+Local+Remote) / Worktrees / Stashes
        ├── changes_view.rs     # Local Changes 视图：Rebase 进度条、文件分组、Commit/Amend 框、Inline/Split Diff、冲突解决器
        ├── branch_diff_view.rs # Branch Diff 视图：可切换对比基准（默认基线）、HEAD/+Working Tree 切换、聚合 Diff
        ├── history_view.rs     # Commits 视图：提交过滤、SVG/线性轨道、多选、右键整理菜单、底部文件与 Diff 详情
        ├── stash_view.rs       # Stash 详情视图：Pop / Apply / Drop + 文件 Diff
        └── overlays.rs         # 右键上下文菜单、Ctrl+K 命令面板、分支搜索/新建、Worktree/Stash/CompareBase/Reword 弹窗
```

## 3. 核心架构决策（ADRs）

### ADR-01：使用系统 `git` CLI 替代 `libgit2`（`git2-rs`）
- **背景**：超大仓库（如 Chromium / LLVM，几十 GB、数十万文件）严重依赖 Git 2.37+ 的 `core.fsmonitor`、`core.untrackedCache`、`multi-pack-index`、`commit-graph`、`sparse-checkout` 与 Windows 凭据管理器（GCM）。
- **决策**：核心读写均通过 `std::process::Command` 调用系统 `git.exe`（Windows 下附带 `CREATE_NO_WINDOW` 避免黑框闪烁）。
- **收益**：
  1. 100% 兼容用户现有的 SSH / GCM 认证、hooks、worktree 扩展、fsmonitor 守护进程与大仓库配置；
  2. 所有命令可原样输出到 **Git Activity Log**，彻底消除黑盒排错成本；
  3. 避免 `libgit2` 在大仓库下忽略 fsmonitor 导致 `status` 退化为全盘扫描的问题。

### ADR-02：后台 Tab 零轮询（Active-Tab-Only Refresh）
- **背景**：同时打开 5~10 个超大仓库 Tab 时，若采用文件系统监听或定时轮询所有 Tab，会造成严重的磁盘 I/O 争用。
- **决策**：
  - 后台非激活 Tab 完全静默，不做任何定时轮询；
  - 仅在 **切换 Tab**、**执行写操作完成**、或用户手动按下 **刷新（`F5` / `⟳`）** 时，对当前激活 Tab 异步刷新轻量快照（`status` + `commit stack` + `worktree/stash` 摘要）；
  - 所有只读刷新命令统一注入 `--no-optional-locks`，避免在用户命令行执行 `git` 时触发 `index.lock` 冲突。

### ADR-03：Diff 懒加载与大文件阈值保护
- **决策**：`status`、`branch-diff`、`commit` 仅先拉取文件清单与 `--numstat` 统计；只有当用户选中某个具体文件时才异步拉取该单文件 Diff。若单文件 Diff 超过阈值（默认 `1.5 MB` 或 `12,000` 行），默认拦截渲染并展示“大文件保护卡片”，用户可选择直接 Stage 或按前 500 行截断预览。

### ADR-04：非交互式 Rebase 序列编排（Zero External Editor & Zero MSYS2）
- **背景**：在 GUI 中做 `Drop`、`Squash`、`Reword`、`Reorder` 若直接启动 `git rebase -i` 会弹出记事本/Vim；而在 Windows 上设置 `GIT_EDITOR=true` 或带空格/引号的命令会拉起 Git-for-Windows 的 MSYS2 `sh.exe` / `true.exe`，既慢又容易在受限 Token 下报 `NtCreateDirectoryObject` 错误。
- **决策**：由 `src/git/rebase_seq.rs` 与 `src/git/ops.rs` 使用零 MSYS2 方案：
  - 静默空编辑器使用 Git 内置的 C 层快路径 `GIT_EDITOR=:`（不拉起任何子进程或 Shell，零耗时）；
  - 非交互式 `GIT_SEQUENCE_EDITOR` / `GIT_EDITOR`（Reword 时）在 Windows 下直接传入无空格/无引号的临时 `.cmd` 路径（`@copy /y "%MYGIT_SEQ_PLAN_PATH%" "%~1" >nul`），触发 Git 直接走原生 Win32 `CreateProcess` 无损写入 UTF-8 计划与提交信息，执行完毕立即清理临时文件，在生产二进制与 `cargo test` 环境下行为完全一致。
