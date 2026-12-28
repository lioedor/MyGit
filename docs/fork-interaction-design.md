# Fork 风格操作理念重设计（Fork-Aligned Interaction Philosophy）

本文档以 **Fork（git-fork.com）** 的核心交互逻辑为蓝本，结合 **超大仓库（Huge Repo）性能约束** 与 **个人高频线性工作流**，重新梳理 MyGit 的操作心智模型、手势映射与核心流程。

---

## 1. Fork 操作哲学的 4 条底层原则

Fork 之所以让重度 Git 用户感到“不用动脑、顺手到像肌肉记忆”，核心不是功能多，而是四条高度一致的交互原则：

1. **直接操作优先（Direct Manipulation）**：高频动作绑定在最自然的物理动作上——**单击查看、双击执行默认动作、空格切换状态、右键展开完整上下文菜单**；命令面板（`Ctrl+K`）退居为键盘极客的快捷通道，而不是主路径。
2. **先编排、再一次性执行（Plan Then Execute）**：历史重写类操作（`Squash / Fixup / Drop / Reword / 排序`）通过 **Interactive Rebase 批量编排面板** 一次排好计划，只执行 **1 次** `git rebase -i`。这在几十 GB 的超大仓库中价值巨大——避免每点一次 Drop/Squash 就重放一次工作树。
3. **所见即对比（Selection-Driven Diff）**：
   - 在 `Local Changes` 中点文件看工作区改动；
   - 在 `Commits` 中**单选 1 条**看单提交改动，**`Ctrl+Click` 选任意 2 条**底部直接切换为「这两条提交之间的对比 Diff」；
   - 在 `Branch Diff` 中默认看当前分支相对基线（`origin/dev...HEAD`）的全量改动，且可随时切换对比基准。
4. **空间记忆稳定（Spatial Consistency）**：所有列表+Diff 视图保持统一节奏（左侧精简清单，右侧/下方大面积 Diff），文件状态色、按钮位置、右键菜单分组顺序在全应用保持一致。

---

## 2. 完整操作手势映射表（统一心智模型）

| 区域 / 对象 | 单击（Left Click） | 双击（Double Click） | 键盘快捷键 | 右键菜单（Context Menu） |
|---|---|---|---|---|
| **Local 分支** | 高亮并定位到 Commits | **Checkout 切换分支** | `Enter` | Checkout · Push (`--force-with-lease`) · Rebase onto 基线 · **Interactive Rebase…** · Branch Diff · Pin/Unpin · 新建分支 · 删除 |
| **Remote 分支** | 定位 / 预览 | **Fetch 该远程分支** | — | **Fetch** · Rebase 当前分支 onto 此分支 · **Interactive Rebase onto…** · Branch Diff · 设为默认基线 · Pin/Unpin · 新建分支 / Worktree |
| **Worktree** | 选中 | **在新 Tab 打开 / 聚焦** | `Enter` | 新 Tab 打开 · 复制路径 · 在终端/资源管理器打开 · 移除 Worktree |
| **Stash** | 右侧查看 Stash Diff | **弹出 Apply / Pop 确认** | `Enter` | Pop · Apply · 基于此新建分支 · Drop |
| **Unstaged / Staged 文件** | 右侧查看 Diff | **直接 Stage / Unstage** | `Space` 切换暂存 · `Del` Discard | Stage / Unstage · Discard · Open File · 复制路径 |
| **Conflict 文件** | 打开三区冲突视图 | — | — | Use Ours · Use Theirs · External Tool · Mark Resolved |
| **Commit 行（单选）** | 下方查看 Commit Diff | — | `↑/↓` 切换 | **Interactive Rebase from here…** · Squash into parent · Reword · Drop · Cherry-pick · Rebase onto · Branch Diff 基准 · Copy SHA |
| **Commit 行（多选 2 条）** | 下方自动切换为 **Compare A..B Diff** | — | `Ctrl/Shift+Click` | Squash 选中提交 · Drop 选中提交 · Cherry-pick 选中提交 · Copy SHAs |
| **Diff Hunk / Line** | 点击行号/内容选中行 | — | — | Stage Hunk/Lines · Unstage Hunk/Lines · Discard Hunk/Lines |

---

## 3. 五大核心工作流的 Fork 化设计

### 3.1 批量 Interactive Rebase 面板（Fork 标志性体验，超大仓库刚需）
- **触发入口**：
  - 在 `Commits` 中右键某条本地提交或基线提交 → **`Interactive Rebase…`**；
  - 或在左侧 `BRANCHES` 右键当前分支 / `origin/dev` → **`Interactive Rebase onto origin/dev…`**。
- **面板形态**：弹出清晰的线性提交编排表（从旧到新或从新到旧，标注清晰方向）：
  - 每条提交左侧有直观动作切换胶囊：**`Pick`** / **`Squash`** / **`Fixup`** / **`Reword`** / **`Drop`**（支持键盘单键 `p` / `s` / `f` / `r` / `d` 秒切！）；
  - 右侧有 `↑` / `↓` 调整顺序按钮（后续可叠加强拖拽排序）；
  - 选为 `Reword` 或 `Squash` 时可在行内直接修改目标 Commit Message；
  - 底部汇总本次计划（例如 `2 pick · 1 fixup · 1 drop · 1 reword`），点击 **`Start Rebase`** 一次性生成 todo 并执行 **单次 `git rebase -i`**。
- **收益**：在 40 GB 大仓库中把原本 4 次串行 rebase 合并成 1 次，耗时降低 70%+，且心理负担极低（执行前一目了然，不会误删提交）。

### 3.2 Fork 经典三区冲突解决视图（Ours | Theirs → Live Result）
在现有左右对照基础上升级为 Fork 风格的 **上二下一三区结构**：
- **左上（Ours / Local）**：当前基线侧代码，冲突块带一键 `Use Ours` 按钮；
- **右上（Theirs / Incoming）**：待重放提交侧代码，冲突块带一键 `Use Theirs` 按钮；
- **底部全宽（Resolved Result）**：实时拼装最终输出文件，支持：
  - 每个冲突块点选 `Ours` / `Theirs` / `Ours + Theirs` / `Theirs + Ours`；
  - 切换到手动微调（直接编辑最终结果文本）；
  - 顶部带 `Prev / Next Conflict` 快速跳转、`External Merge Tool` 兜底、以及 **`Save & Stage`**（保存后自动跳转下一个冲突文件；全部解决后高亮 `Continue`）。

### 3.3 `Local Changes` 的肌肉记忆流
- **复选框 + 双击 + `Space`**：每行文件左侧带极简勾选框（或直接双击/按空格），无需精准瞄准右侧悬浮小 `+`/`-` 按钮即可极速 Stage/Unstage。
- **文件树 / 平铺切换**（可选）：改动文件多时一键切换平铺列表与目录树视图。
- **Diff 头部与 Hunk 对齐 Fork**：文件头放 `Stage File` / `Discard`、`Inline / Split`；Hunk 头右侧静置 `Stage Hunk` / `Discard Hunk`；选中行后自动切换为 `Stage N Lines` / `Discard N Lines`。

### 3.4 `Commits` 双模式底部详情（Single Commit vs Compare 2 Commits）
- **选中 1 条 Commit**：底部展示该提交元信息（SHA、作者、时间、完整 Message）+ 改动文件列表 + Diff。
- **`Ctrl+Click` 选中 2 条 Commit**：底部自动进入 **Compare Mode**（显示 `Comparing <old>.. <new> · N files`），展示两条提交之间的净差异！
- **与 `Branch Diff` 互补**：
  - `Branch Diff` = 随时一键看「当前分支相对基线（默认 `origin/dev`）的全部改动」，可包含未提交 Working Tree；
  - `Commits` 双选对比 = 临时比较任意两个历史提交之间的差异。

### 3.5 新 Tab 页：Repository Manager（Fork 风格的 `+` 页签）
点击顶部 Tab 栏 `+` 不再只是弹出一个空白路径输入框，而是像 Fork 一样在当前新 Tab 内呈现 **Repository Manager**：
- 顶部快速搜索过滤 + `Open Local Repo…` 路径输入；
- 按**主仓库分组**展示历史打开过的仓库及其所有关联 **Worktree**（显示分支名与路径）；
- 单击或双击直接将该工作区加载到当前 Tab，极大提升多仓库、多 Worktree 切换效率。

---

## 4. Fork 逻辑在超大仓库下的“克制边界”

学习 Fork 的交互逻辑，但明确**不照搬**以下在大仓库下会拖慢体验的行为：
1. **不自动后台轮询/自动 Fetch**：保持后台 Tab 零 I/O，只读查询强制 `--no-optional-locks`，由显式操作或 `F5` 触发刷新。
2. **不默认平铺全部分支**：保留已确认的 `BRANCHES` 三段结构——`Pin` 默认展开，`Local` / `Remote` 默认折叠，Hover 标题显搜索与新建。
3. **不默认绘制全仓库多分支 DAG 拓扑**：`Commits` 默认聚焦「当前分支领先基线的提交 + 分页基线历史」，避免大仓库启动遍历数万个 ref。
4. **不自动渲染超大单文件 Diff**：保持 `1.5 MB / 12,000 行` 保护阈值，按需预览前 500 行。

---

## 5. 建议的分阶段改造路线

1. **阶段 A（核心 Fork 手感升级）**：
   - 落地 **Interactive Rebase 批量编排面板**（`Pick / Squash / Fixup / Reword / Drop / ↑↓` 单次执行）；
   - `Local Changes` 加入**文件勾选框 + 双击 + `Space` 快捷 Stage/Unstage**；
   - `BRANCHES` / `WORKTREES` 接入**双击默认动作**（分支双击 Checkout/Fetch，Worktree 双击开 Tab）；
   - `Commits` 支持 **`Ctrl+Click` 选中 2 条提交自动对比 Diff**。
2. **阶段 B（冲突与多仓库体验补完）**：
   - 升级冲突视图为 **Ours | Theirs + 下方实时 Result 合并区**（支持 `Ours+Theirs` / `Theirs+Ours` / 手动编辑）；
   - 新 Tab `+` 升级为 **Repository Manager** 页签（历史仓库与 Worktree 分组快选）；
   - 补充分支/提交的轻量拖拽交互（如把分支拖到 `origin/dev` 触发 Rebase）。
