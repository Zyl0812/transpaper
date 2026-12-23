//! 用户自己的数据：设置、打开过的论文、批注、生词本，以及导出。
//!
//! 界面、命令行和 MCP 是不同的进程，都经过这里读写同一份文件；改完用 `app::reload` 告诉窗口。

pub mod app;
pub mod brand;
pub mod config;
pub mod export;
pub mod log;
pub mod meta;
pub mod notebook;
pub mod papers;

/// 本地时间，如 `2026-12-22T15:04:05+08:00`。同一时区里按字符串就能比先后。
pub fn now() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}
