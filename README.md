# MyGit

面向**超大仓库（Chromium / WebRTC / LLVM 级）**与**线性历史 / Multi-Worktree 高频工作流**的极简、多 Tab 桌面端 Git 工作台，基于 **Rust + GPUI 0.3** 原生 GPU 渲染构建。

## 核心能力一览

- **多 Tab 与单实例工作台**：每个 Tab 独立绑定一个本地仓库或 Worktree；支持**最近打开仓库 + 原生文件夹选择器**；命令行再次执行 `mygit <path>` 通过本地回环 IPC 自动转发到已有窗口新开 Tab 并置顶激活。
- **零后台轮询 + 前台自动刷新**：后台 Tab 零轮询不争抢 `index.lock`；窗口切回前台时仅静默刷新当前 Active Tab。
- **超大仓库一等公民**：
  - 全部只读查询强制 `--no-optional-locks`
  - `BRANCHES` 默认仅展开 `Pin`，`Local` / `Remote` 默认折叠并限制预览数量
  - Commit 列表与 Blame 视图采用 GPUI `uniform_list` 虚拟化渲染（恒定 120fps）
  - 底部状态栏一键**超大仓库性能体检**，可一键启用 `core.fsmonitor`、`core.untrackedCache` 并构建 `commit-graph`
  - 长耗时命令（`Fetch` / `Push` / `Rebase` / `Commit-Graph`）在状态栏显示实时运行态并支持一键 **`取消`** 中断子进程
- **Fork 风格直接操纵与批量编排**：
  - **Local Changes**：可折叠 `Staged` / `Unstaged` 分组、双击/`Space` 快捷暂存、Hunk / 行级 Stage & Unstage、`Amend`、内置 2-way/diff3 冲突解决器 + 外部合并工具
  - **Branch Diff**：默认对比当前分支相对基线的汇总改动（`origin/dev...HEAD`），支持自由选择任意历史提交/分支对比以及 `HEAD` / `+ Working Tree` 切换
  - **Commits**：本地提交栈 + 增量基线加载、单点分支查看历史、`Ctrl+Click` 双提交自动对比、批量 **Interactive Rebase**（Pick / Fixup / Squash / Reword / Drop / 排序）、`Reset`（Soft / Mixed / Hard）、`Revert`、`Cherry-pick`、Tag 显示与创建、完整 Commit Body/Parents 展开、提交内文件过滤
  - **全仓库按需检索**：支持按 `全部` / `提交信息` / `作者` / `SHA` / `代码 -S` 进行防抖过滤，按 **`Enter`** 直接触发全仓库 `git log` 检索
  - **File History / Blame / Reflog / Patch**：任意文件右键查看 `--follow` 提交历史与虚拟化 Blame；`Ctrl+K` 打开 Reflog 后悔药一键回滚；支持 `.patch` 导出与 `--3way` 导入；支持 `Merge`（含 `--ff-only`）、`Pull --rebase`、`Fetch --all --prune`、重命名分支
- **原生编辑器级 Diff 体验**：等宽字体 + 语法高亮 + 连续代码视图 + 鼠标拖选多行复制（`Ctrl+C`）+ 拖拽滚动条 + `-w` 忽略空白 + `全览` 完整上下文 + `Ctrl+F` Diff 内搜索 + `F7` / `Shift+F7` Hunk 跳转 + 深浅色主题 + 全区域可拖拽调宽 + 统一 `TextField` 光标/选区编辑。

## 常用快捷键

| 快捷键（Windows / macOS） | 功能 |
| :--- | :--- |
| `Ctrl+K` / `⌘K` | 打开命令面板 |
| `Ctrl+1..3` / `⌘1..3` | 切换 Local Changes / Branch Diff / Commits |
| `Ctrl+T` / `⌘T` | 打开仓库 / 最近工作区弹窗 |
| `Ctrl+W` / `⌘W` | 关闭当前仓库 Tab（也支持鼠标中键关闭） |
| `Ctrl+Tab` / `Alt+1..9` | 循环切换或按序号直达顶部仓库 Tab |
| `↑` / `↓` | 遍历提交列表或文件列表 |
| `Space` | Local Changes 快捷 Stage / Unstage 当前选中文件 |
| `Ctrl+F` / `⌘F` | Diff 内搜索（`Enter` / `Shift+Enter` 上下定位） |
| `F7` / `Shift+F7` | 跳转到下一处 / 上一处 Diff Hunk |
| `Ctrl+C` / `⌘C` | 复制 Diff 选中代码行 |
| `Ctrl+Enter` / `⌘Enter` | 在 Commit 编辑框提交 / Amend |
| `F5` | 手动刷新当前 Tab |

## 文档索引

- [docs/architecture.md](docs/architecture.md) — 整体架构设计、分层模型与模块职责划分
- [docs/git-engine.md](docs/git-engine.md) — Git 引擎实现细节、非交互式 Rebase、Hunk/行级 Stage 与大仓库优化方案
- [docs/ui-design.md](docs/ui-design.md) — GPUI 视图层次、交互规范、快捷键与状态流转
- [docs/fork-interaction-design.md](docs/fork-interaction-design.md) — Fork 风格交互与操作理念说明

## 构建与运行

支持 **Windows（DirectX 11 + DirectWrite）** 与 **macOS（Metal + AppKit + CoreText）**，需要 Rust 工具链（1.85+，Edition 2024）与系统 `git`（建议 2.40+）。

### Windows

```powershell
# 运行 Git 引擎单元与集成测试（基于真实临时 Git 仓库）
cargo test

# 编译优化后的 Release 桌面程序（内嵌 Windows 图标，性能比 Debug 快 5~10×）
cargo build --release

# 启动或向已运行的 MyGit 实例追加新 Tab
.\target\release\mygit.exe F:\path\to\repo1 F:\path\to\repo2
```

### macOS

```bash
# 运行测试并构建 Release
cargo test
cargo build --release

# 打包为原生 MyGit.app（含 .icns 图标）和 MyGit-macos-<arch>.dmg
chmod +x scripts/package-macos.sh
./scripts/package-macos.sh
```

### 自动构建与发布（GitHub Actions）

仓库已配置 [.github/workflows/ci-release.yml](.github/workflows/ci-release.yml)，每次推送 `main` 会自动在 **macOS Apple Silicon (`macos-latest`)** 与 **Windows (`windows-latest`)** 双平台运行测试并打包产物；推送 `v*` 标签（如 `git tag v0.1.0 && git push --tags`）会自动发布 GitHub Release 并附带 `.dmg` 与 Windows `.zip`。

如果不传命令行参数，启动时会自动恢复上次会话打开的 Tab（Windows 位于 `%APPDATA%\MyGit\session.json`，macOS 位于 `~/Library/Application Support/MyGit/session.json`）；首次启动若当前目录是 Git 仓库则自动打开当前目录。
