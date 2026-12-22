//! 双栏对照阅读器。这里只接线：窗口外壳在 `shell`，每个文档在 `doc_view`。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod brand;
mod camera;
mod card;
mod config;
mod doc_view;
mod settings;
mod shell;
mod tiles;

use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::prelude::*;
use gpui_kit::{Bounds, KeyBinding, WindowBounds, WindowOptions, px, size};
use shell::Shell;
use std::path::PathBuf;

/// 命令行里的文件；`--` 之后一律按文件算（资源管理器这样传）。
fn files(args: &[String]) -> Vec<PathBuf> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    args[..end].iter().filter(|a| !a.starts_with('-')).chain(args.iter().skip(end + 1)).map(PathBuf::from).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        Theme::sync_system_appearance(None, cx);
        // 只在阅读界面生效的键：在输入框里按 Ctrl+C 仍是复制输入框的字。
        let reader = Some("Reader");
        cx.bind_keys([
            KeyBinding::new("ctrl-o", shell::Open, reader),
            KeyBinding::new("ctrl-w", shell::CloseTab, reader),
            KeyBinding::new("ctrl-f", shell::Search, reader),
            KeyBinding::new("ctrl-,", shell::Settings, reader),
            KeyBinding::new("ctrl-=", shell::ZoomIn, reader),
            KeyBinding::new("ctrl-+", shell::ZoomIn, reader),
            KeyBinding::new("ctrl--", shell::ZoomOut, reader),
            KeyBinding::new("ctrl-0", shell::FitWidth, reader),
            KeyBinding::new("ctrl-c", shell::Copy, reader),
            KeyBinding::new("f3", shell::NextHit, reader),
            KeyBinding::new("shift-f3", shell::PrevHit, reader),
        ]);
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit() }).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1360.0), px(900.0)), cx))),
            window_min_size: Some(size(px(720.0), px(480.0))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(brand::NAME);
            window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
            cx.new(|cx| {
                let mut s = Shell::new(window, cx);
                for f in files(&args) {
                    s.open(f, window, cx);
                }
                s
            })
        })
        .detach();
    });
}
