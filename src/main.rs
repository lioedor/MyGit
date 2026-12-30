mod git;
mod ipc;
mod state;
mod ui;

use std::path::PathBuf;

use gpui::{
    App, Bounds, Focusable, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions,
    WindowBounds, WindowOptions, point, prelude::*, px, size,
};

use crate::git::rebase_seq::handle_internal_editor_if_requested;
use crate::ui::app_view::MyGitApp;

gpui::actions!(
    mygit,
    [
        Quit,
        OpenRepo,
        CloseActiveTab,
        RefreshRepo,
        OpenInTerminal,
        RevealInFinder,
        CopyDiffSelection,
        CopyDiffAll,
        FindInDiff,
        NextDiffHunk,
        PrevDiffHunk,
        SwitchLocalChanges,
        SwitchBranchDiff,
        SwitchCommits,
        ToggleDiffSplit,
        ToggleIgnoreWhitespace,
        ToggleFullContext,
        ToggleLogDrawer,
        ToggleTheme,
        ThemeSoftPaper,
        ThemeSageMist,
        ThemeClassicLight,
        ThemeNordMist,
        ThemeWarmDusk,
        ThemeClassicDark,
        OpenCommandPalette,
        FetchPruneAll,
        PullRebase,
        NewBranch,
        NewWorktree,
        SearchBranches,
        NewStash,
        OpenReflog,
        OpenRepoHealth,
        MinimizeWindow,
        ZoomWindow,
        PrevTab,
        NextTab,
    ]
);

fn main() {
    handle_internal_editor_if_requested();

    let initial_paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();

    // Single-instance check: if MyGit is already open, forward paths to open as new Tabs and exit.
    if ipc::try_forward_to_existing_instance(&initial_paths) {
        return;
    }

    let ipc_rx = ipc::start_ipc_server();

    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_action(|_: &Quit, cx: &mut App| {
            cx.quit();
        });
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-o", OpenRepo, None),
            KeyBinding::new("cmd-r", RefreshRepo, None),
            KeyBinding::new("cmd-k", OpenCommandPalette, None),
            KeyBinding::new("cmd-1", SwitchLocalChanges, None),
            KeyBinding::new("cmd-2", SwitchBranchDiff, None),
            KeyBinding::new("cmd-3", SwitchCommits, None),
            KeyBinding::new("cmd-m", MinimizeWindow, None),
            KeyBinding::new("f7", NextDiffHunk, None),
            KeyBinding::new("shift-f7", PrevDiffHunk, None),
        ]);
        cx.set_menus(vec![
            Menu::new("MyGit").items(vec![
                MenuItem::submenu(Menu::new("外观主题").items(vec![
                    MenuItem::action("柔纸浅色 (暖白护眼)", ThemeSoftPaper),
                    MenuItem::action("青瓷护眼 (柔绿舒缓)", ThemeSageMist),
                    MenuItem::action("清澈浅色 (极简白)", ThemeClassicLight),
                    MenuItem::separator(),
                    MenuItem::action("暮色柔灰 (低对比蓝灰)", ThemeNordMist),
                    MenuItem::action("暖棕护眼 (低蓝光夜读)", ThemeWarmDusk),
                    MenuItem::action("深邃暗夜 (经典深色)", ThemeClassicDark),
                ])),
                MenuItem::action("快速切换深浅色主题", ToggleTheme),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("退出 MyGit", Quit),
            ]),
            Menu::new("文件").items(vec![
                MenuItem::action("打开仓库 / Worktree…", OpenRepo),
                MenuItem::action("关闭当前 Tab", CloseActiveTab),
                MenuItem::separator(),
                MenuItem::action("刷新当前仓库", RefreshRepo),
                MenuItem::separator(),
                MenuItem::action("在终端中打开当前仓库", OpenInTerminal),
                MenuItem::action("在 Finder 中显示当前仓库", RevealInFinder),
            ]),
            Menu::new("编辑").items(vec![
                MenuItem::action("在 Diff 中搜索…", FindInDiff),
                MenuItem::action("下一处 Diff Hunk", NextDiffHunk),
                MenuItem::action("上一处 Diff Hunk", PrevDiffHunk),
                MenuItem::separator(),
                MenuItem::action("复制选中 Diff 行", CopyDiffSelection),
                MenuItem::action("复制全部 Diff 内容", CopyDiffAll),
            ]),
            Menu::new("视图").items(vec![
                MenuItem::action("Local Changes", SwitchLocalChanges),
                MenuItem::action("Branch Diff", SwitchBranchDiff),
                MenuItem::action("Commits", SwitchCommits),
                MenuItem::separator(),
                MenuItem::action("切换 Inline / Split Diff", ToggleDiffSplit),
                MenuItem::action("忽略空白差异 (-w)", ToggleIgnoreWhitespace),
                MenuItem::action("切换完整上下文全览", ToggleFullContext),
                MenuItem::separator(),
                MenuItem::action("显示 / 隐藏 Git 命令日志", ToggleLogDrawer),
                MenuItem::action("命令面板…", OpenCommandPalette),
            ]),
            Menu::new("仓库").items(vec![
                MenuItem::action("Fetch All & Prune", FetchPruneAll),
                MenuItem::action("Pull --rebase", PullRebase),
                MenuItem::separator(),
                MenuItem::action("新建分支…", NewBranch),
                MenuItem::action("新建 Worktree…", NewWorktree),
                MenuItem::action("搜索分支…", SearchBranches),
                MenuItem::separator(),
                MenuItem::action("Stash 当前改动…", NewStash),
                MenuItem::action("Reflog / 撤销操作…", OpenReflog),
                MenuItem::action("超大仓库性能体检…", OpenRepoHealth),
            ]),
            Menu::new("窗口").items(vec![
                MenuItem::action("最小化", MinimizeWindow),
                MenuItem::action("缩放 / 最大化", ZoomWindow),
                MenuItem::separator(),
                MenuItem::action("上一个 Tab", PrevTab),
                MenuItem::action("下一个 Tab", NextTab),
            ]),
        ]);

        let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(900.0), px(560.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("MyGit".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.0), px(12.0))),
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| {
                    // Auto-refresh ONLY the active tab when window regains foreground focus,
                    // and dismiss transient floating overlays when window loses focus!
                    cx.observe_window_activation(window, |app: &mut MyGitApp, window, cx| {
                        if window.is_window_active() {
                            app.on_window_activated(cx);
                        } else {
                            app.on_window_deactivated(cx);
                        }
                    })
                    .detach();
                    MyGitApp::new(initial_paths, cx)
                });
                let fh = view.read(cx).focus_handle(cx);
                window.focus(&fh, cx);
                view
            },
        );

        // Zero-polling IPC listener: awaits the window handle, then blocks off-thread until
        // another `mygit <path>` connects.
        cx.spawn(async move |cx| {
            let Ok(win_handle) = open_task.await else {
                return;
            };
            let Some(mut rx) = ipc_rx else {
                return;
            };
            loop {
                let (next_rx, msg) = cx
                    .background_executor()
                    .spawn(async move {
                        let res = rx.recv().ok();
                        (rx, res)
                    })
                    .await;
                rx = next_rx;
                let Some(paths) = msg else {
                    break;
                };
                let _ = win_handle.update(cx, |app, window, cx| {
                    for p in paths {
                        app.open_or_focus_repo_tab(p, cx);
                    }
                    window.activate_window();
                });
            }
        })
        .detach();

        cx.activate(true);
    });
}
