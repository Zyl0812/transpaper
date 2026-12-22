//! 给正在运行的窗口捎话：打开文件，或者数据改了要重读。窗口那头是桌面端的 `inbox`。

use crate::brand;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// 只重读批注和生词本，不把窗口提到前面。
pub const RELOAD: &str = "--reload";
/// 跟在文件后面：`--page=3`，从 1 开始。
pub const PAGE: &str = "--page=";

pub fn pipe() -> String {
    // 验证用的隔离环境自成一套，不和真正在用的那个窗口串话。
    let home = std::env::var("BILINGUAL_HOME").map(|h| format!("-{:x}", h.bytes().fold(5381u64, |a, b| a.wrapping_mul(33) ^ u64::from(b)))).unwrap_or_default();
    format!(r"\\.\pipe\{}{home}", brand::ID)
}

/// 没有窗口在运行时返回 `false`。
pub fn send(args: &[String]) -> bool {
    // 对方可能正忙着收上一条，稍等再试。
    for _ in 0..20 {
        match std::fs::OpenOptions::new().write(true).open(pipe()) {
            Ok(mut pipe) => return pipe.write_all(&serde_json::to_vec(args).unwrap_or_default()).is_ok(),
            Err(e) if e.kind() == ErrorKind::NotFound => return false,
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    false
}

pub fn reload() {
    send(&[RELOAD.into()]);
}

/// 在窗口里打开；没有运行就启动同目录下的桌面程序。
pub fn open(path: &Path, page: Option<usize>) -> Result<(), String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let args: Vec<String> = [path.to_string_lossy().into_owned()].into_iter().chain(page.map(|p| format!("{PAGE}{p}"))).collect();
    if send(&args) {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(format!("bilingual-desktop{}", std::env::consts::EXE_SUFFIX));
    // 断开标准输入输出：MCP 的消息就走在上面，不能让窗口占着。
    Command::new(&exe).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop).map_err(|e| format!("启动不了 {}：{e}", exe.display()))
}
