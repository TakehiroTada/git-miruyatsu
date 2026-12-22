// Components' macros refer to `gpui`; route that name through the Kit.
extern crate gpui_kit as gpui;

mod actions;
mod assets;
mod format;
mod graph;
mod repo_state;
mod repo_view;
mod settings;
mod watcher;
mod workspace;

use std::path::PathBuf;

use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, component::TitleBar, px,
    size,
};

use workspace::Workspace;

const USAGE: &str = "\
Gitみるやつ — a GitKraken-like Git client

Usage: gitmiru [REPOSITORY...]

Opens each REPOSITORY (any directory inside a working tree) in a tab.
With no argument, reopens the repositories from the last session.

Environment:
  GITMIRU_GIT   path of the git executable (default: git on PATH)";

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let mut paths = Vec::new();
    for argument in std::env::args_os().skip(1) {
        let text = argument.to_string_lossy();
        if text == "-h" || text == "--help" {
            println!("{USAGE}");
            return;
        }
        if text == "-V" || text == "--version" {
            println!("gitmiru {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        if text.starts_with('-') {
            eprintln!("unknown option {text}\n\n{USAGE}");
            std::process::exit(2);
        }
        paths.push(PathBuf::from(argument));
    }

    if let Err(error) = miru_git::git_version() {
        eprintln!("gitmiru: {error}");
    }

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            actions::init(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(900.)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.), px(560.))),
                app_id: Some("git-miruyatsu".into()),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Workspace::new(paths, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
