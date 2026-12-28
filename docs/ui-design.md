# UI 交互与 GPUI 实现设计（UI Design）

## 1. 窗口结构（Fork × Sublime Merge × Zed 克制风格）

整个窗口去除冗余的二级工具栏，保持极高信息密度与安静的中性视觉层次：

```text
+------------------------------------------------------------------------------+
| [● chromium feat/gpu-cache] [● wt-perf perf/scroll] [+]       [⟳] [Ctrl+K]  |  <- 单层多 Tab 栏
+-------------------+----------------------------------------------------------+
| Local Changes [4] |                                                          |
| Branch Diff   [3] |  主工作区（随左侧导航切换，绝不互相挤压）：               |
| Commits      [+4] |                                                          |
|                   |  · Local Changes : 文件清单 + Commit框 | Diff / 冲突解决 |
| BRANCHES   [🔍][+]|  · Branch Diff   : vs 基准选择器 + 清单 | 只读汇总 Diff  |
|   Pin (2)         |  · Commits       : 上半提交表（右键整理）| 下半文件&Diff |
|   ▸ Local (5)     |  · Stash         : Pop/Apply/Drop+清单  | 只读 Diff     |
|   ▸ Remote (184)  |                                                          |
|                   |                                                          |
| WORKTREES     [+] |                                                          |
| STASHES (2)   [+] |                                                          |
+-------------------+----------------------------------------------------------+
| ● git --no-optional-locks status --porcelain=v2 (18ms)   feat ↑4 · fsmonitor |  <- 单行状态栏/日志抽屉
+------------------------------------------------------------------------------+
```

## 2. 交互与职责约定

### 2.1 BRANCHES 分组与大仓库防拥挤
- **标题栏 Hover**：鼠标悬停到 `BRANCHES` 标题行时，右侧才显示 `🔍 搜索` 与 `+ 新建` 两个轻量图标按钮。
- **三段区分**：
  - `Pin`：默认展开，只放用户常驻关注的核心分支（如当前功能分支 + `origin/dev` 基线）；
  - `Local`：默认折叠，仅展示总数，点击展开；
  - `Remote`：默认折叠，仅展示总数，点击展开仅展示前 8 条并提供“搜索其余 N 个远程分支…”入口。
- **右键上下文菜单**（承载原工具栏动作）：
  - Local 分支：`Checkout`、`Push (--force-with-lease)`、`Rebase onto <baseline>`、`Branch Diff`、`Pin/Unpin`、`基于此新建分支`、`删除`；
  - Remote 分支：`Fetch <remote> <branch>`、`Rebase current onto <remote/branch>`、`Branch Diff`、`设为默认基线`、`Pin/Unpin`、`新建分支`、`新建 Worktree`。

### 2.2 Local Changes 与冲突解决
- 当检测到 `OperationState`（正在 Rebase 或 Cherry-pick）时，在 `Local Changes` 文件列表顶部展示内敛的进度控制条（`Continue`、`Skip`、`Abort`），`Unmerged` 分组自动置顶。
- Diff 视图支持 **Inline / Split** 切换、Hunk 级 `Stage / Unstage / Discard`，点击 `+`/`-` 行高亮选中后右上角出现 `Stage N Lines` 按钮。
- 冲突文件在右侧直接进入块级解决视图（`Ours` / `Theirs` / `Both` / `External Tool` / `Mark Resolved`），解决完自动跳转下一个冲突文件。

### 2.3 Branch Diff
- 默认对比当前 Tab 的基线分支（如 `origin/dev...HEAD`）。
- 顶部 `vs <ref> ▾` 按钮可切换为任意本地提交、基线提交或自定义 SHA/引用；非默认基线时提供一键 `重置`。
- 支持 `HEAD`（仅已提交）与 `+ Working Tree`（含未提交改动）一键切换；右键文件支持复制路径或从对比基准恢复文件。

### 2.4 Commits
- 顶部内嵌轻量过滤框（按标题、SHA、作者实时筛选）。
- 提交行保持极简（轨道圆点 + 分支胶囊 + 标题 + 作者 + 时间 + 短 SHA），无复选框与喧闹悬浮按钮。
- 支持 `Click` 单选、`Ctrl+Click` / `Shift+Click` 多选；**右键**弹出上下文菜单执行：`Squash`、`Reword`、`Move Up / Down`、`Drop`、`Rebase onto`、`Cherry-pick`、`以此提交为基准对比当前分支 (Branch Diff)`、`Copy SHA`。

### 2.5 快捷键与直接操作
| 操作 / 快捷键 | 动作 |
|---|---|
| `Ctrl+K` | 打开命令面板（支持 Fetch / Rebase / Interactive Rebase / Push / Cherry-pick / Stash / Branch / Worktree / 主题切换） |
| `F5` | 手动轻量刷新当前激活 Tab |
| `Alt+1..9` | 秒切已打开的仓库 / Worktree Tab |
| `Ctrl+1 / 2 / 3` | 切换 `Local Changes` / `Branch Diff` / `Commits` |
| `Space` / 文件双击 / 左侧勾选框 | 在 `Local Changes` 中秒切当前文件 Stage / Unstage |
| 单击分支 / 双击分支 | 单击统一在 `Commits` 预览该分支历史；双击 Local 分支 Checkout，双击 Remote 分支 Fetch |
| `Ctrl+Click` 选中 2 条提交 | `Commits` 底部自动切换为 `Compare 2 Commits` 对比净差异 |
| `p / f / s / r / d`（编排面板内） | 在批量 Interactive Rebase 面板中单键切换 Pick / Fixup / Squash / Reword / Drop |
| `Esc` | 关闭当前右键菜单、弹窗或清除输入框焦点 |

### 2.6 自绘标题栏、亮暗双主题、语法高亮与拖拽分栏
- **自绘标题栏**：通过 GPUI `TitlebarOptions { appears_transparent: true }` + `WindowControlArea::{Drag, Min, Max, Close}` 将顶部 Tab 栏与窗口标题栏融为一体，支持原生拖拽与 Win11 贴靠，右侧集成 `☀/☾` 亮暗主题切换、刷新、命令面板与自绘最小化/最大化/关闭按钮。
- **全区域拖拽分栏**：侧栏宽度、文件列宽度、Commits 上下分割高度、Commit 详情文件列宽度、底部 Activity Log 抽屉高度均支持拖拽调整并自动持久化到 `session.json`。
- **轻量多语言语法高亮**：`src/ui/syntax.rs` 基于单遍扫描与 GPUI `StyledText` 实现零外部依赖高亮（覆盖 C/C++、Rust、Python/GN/DEPS、JS/TS、JSON、Go、Shell），自动适配亮/暗双主题。

## 3. GPUI 渲染与状态同步策略

- **异步不阻塞**：所有 `git` 调用通过 `cx.background_executor().spawn(...)` 在后台线程池执行，完成后切回 UI 线程更新对应 `TabId` 的状态快照并调用 `cx.notify()`。
- **防竞态（Generation Counter）**：每个 Tab 维护单调递增的 `refresh_seq`，若在快速切换分支或连续点击期间有旧请求晚返回，直接丢弃过期结果。
- **零外部 UI 框架依赖**：直接使用 `gpui 0.3` + `gpui_platform 0.3`，自主封装精简的 `TextInput`、右键浮层定位、弹窗遮罩与语义主题色，编译链路简洁、可控性强。
