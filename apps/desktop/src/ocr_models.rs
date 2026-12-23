//! 扫描页的识别模型：下载到哪了。遇到扫描页时在工具栏提示，设置里也能下载；用户点了才联网。

use crate::doc_view::blocking;
use crate::shell::Shell;
use gpui_kit::{App, Global};
use transpaper_engine::recognizer;
use transpaper_library::config;

#[derive(Clone, PartialEq)]
pub enum State {
    Missing,
    /// 百分之几。
    Downloading(usize),
    Failed(String),
    Ready,
}

impl Global for State {}

pub fn init(cx: &mut App) {
    cx.set_global(if recognizer::ready(&config::cache_dir()) { State::Ready } else { State::Missing });
}

pub fn state(cx: &App) -> State {
    cx.global::<State>().clone()
}

/// 如“19 MB”。
pub fn size() -> String {
    format!("{} MB", recognizer::total().div_ceil(1_000_000))
}

/// 开始下载；正在下载或已经有了就不动。
pub fn start(cx: &mut App) {
    if matches!(state(cx), State::Downloading(_) | State::Ready) {
        return;
    }
    set(State::Downloading(0), cx);
    let (tx, rx) = async_channel::unbounded();
    let done = blocking("ocr-models", move || {
        let mut last = 0;
        recognizer::download(&config::cache_dir(), |n| {
            let percent = n * 100 / recognizer::total();
            if percent != last {
                last = percent;
                let _ = tx.send_blocking(percent);
            }
        })
    });
    cx.spawn(async move |cx| {
        // 下载结束时发送端释放，循环跟着结束。
        while let Ok(percent) = rx.recv().await {
            cx.update(|cx| set(State::Downloading(percent), cx));
        }
        let done = done.recv().await.unwrap_or_else(|_| Err("下载时出错".into()));
        cx.update(|cx| match done {
            Ok(()) => {
                set(State::Ready, cx);
                Shell::rescan(cx);
            }
            Err(e) => set(State::Failed(e), cx),
        });
    })
    .detach();
}

fn set(s: State, cx: &mut App) {
    cx.set_global(s);
    cx.refresh_windows();
}
