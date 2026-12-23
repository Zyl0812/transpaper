//! 双栏对照阅读器。这里只接线：窗口外壳在 `shell`，每个文档在 `doc_view`。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod camera;
mod card;
mod default_app;
mod doc_view;
mod inbox;
mod link;
mod ocr_models;
mod paper_info;
mod settings;
mod shell;
mod tiles;
mod update;

use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::prelude::*;
use gpui_kit::{Bounds, Context, KeyBinding, Window, WindowBounds, WindowOptions, px, size};
use shell::Shell;
use std::path::PathBuf;
use transpaper_library::{app, brand};

/// 命令行里的文件（换成绝对路径，因为可能要交给另一个进程）、跟在后面的页码和深链接；`--` 之后不再有选项。
fn targets(args: &[String]) -> Vec<String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let page = |a: &String| a.starts_with(app::PAGE);
    let absolute =
        |a: &String| if a.starts_with(brand::ID) || page(a) { a.clone() } else { std::path::absolute(a).map_or_else(|_| a.clone(), |p| p.to_string_lossy().into_owned()) };
    args[..end].iter().filter(|a| !a.starts_with('-') || page(a)).chain(args.iter().skip(end + 1)).map(absolute).collect()
}

fn open(s: &mut Shell, targets: &[String], window: &mut Window, cx: &mut Context<Shell>) {
    for t in targets {
        if let Some(page) = t.strip_prefix(app::PAGE) {
            s.go_to(page, cx);
            continue;
        }
        match link::parse(t) {
            Some(url) => s.open_url(url, window, cx),
            None if t.starts_with(brand::ID) => {}
            None => s.open(PathBuf::from(t), window, cx),
        }
    }
}

fn main() {
    let args = targets(&std::env::args().skip(1).collect::<Vec<_>>());
    // 已经开着就把文件交给那个窗口，自己退出。
    let Some(inbox) = inbox::claim(&args) else { return };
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
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1360.0), px(900.0)), cx))),
            window_min_size: Some(size(px(720.0), px(480.0))),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title(brand::NAME);
            window.observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx)).detach();
            cx.new(|cx| {
                cx.spawn_in(window, async move |this, cx| {
                    while let Ok(args) = inbox.recv().await {
                        let shown = this.update_in(cx, |s, window, cx| {
                            if args == [app::RELOAD] {
                                return Shell::reload(cx);
                            }
                            window.activate_window();
                            open(s, &args, window, cx);
                        });
                        if shown.is_err() {
                            break;
                        }
                    }
                })
                .detach();
                // 这时窗口的通知层还没建好，弹通知会崩溃；等窗口建完再打开。
                cx.defer_in(window, move |s, window, cx| open(s, &args, window, cx));
                Shell::new(window, cx)
            })
        })
        .detach();
    });
}
