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

gpui::actions!(mygit, [Quit]);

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
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu::new("MyGit").items(vec![
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit MyGit", Quit),
        ])]);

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
