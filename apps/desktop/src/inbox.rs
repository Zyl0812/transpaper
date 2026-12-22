//! 单实例：已经开着时，新进程把参数交给它就退出。
//!
//! 用命名管道。`FILE_FLAG_FIRST_PIPE_INSTANCE` 让“谁是第一个”由系统裁决，不会有两个进程同时
//! 以为自己是第一个；管道只接本机、只许当前用户写。

use crate::brand;
use std::io::{Read, Write};

/// 单条消息的上限：几十个文件路径绰绰有余，又不至于被塞满内存。
const LIMIT: u64 = 64 << 10;

fn name() -> String {
    // 验证用的隔离环境自成一套，不和真正在用的那个窗口串话。
    let home = std::env::var("BILINGUAL_HOME").map(|h| format!("-{:x}", h.bytes().fold(5381u64, |a, b| a.wrapping_mul(33) ^ u64::from(b)))).unwrap_or_default();
    format!(r"\\.\pipe\{}{home}", brand::ID)
}

/// 第一个实例返回收件信道；否则把 `args` 交给已在运行的实例，返回 `None`。
#[cfg(windows)]
pub fn claim(args: &[String]) -> Option<async_channel::Receiver<Vec<String>>> {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    let wide: Vec<u16> = name().encode_utf16().chain([0]).collect();
    let create = move |first: bool| -> Option<usize> {
        let open = PIPE_ACCESS_INBOUND | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        // SAFETY: `wide` 以 0 结尾且在调用期间有效；默认安全描述符只给当前用户写权限。
        let h = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                0,
                4096,
                0,
                std::ptr::null(),
            )
        };
        (h != INVALID_HANDLE_VALUE).then_some(h as usize)
    };
    let Some(first) = create(true) else {
        // 对方可能正忙着收上一条，稍等再试。
        for _ in 0..20 {
            if let Ok(mut pipe) = std::fs::OpenOptions::new().write(true).open(name()) {
                let _ = pipe.write_all(&serde_json::to_vec(args).unwrap_or_default());
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        return None;
    };
    let (tx, rx) = async_channel::unbounded();
    let _ = std::thread::Builder::new().name("inbox".into()).spawn(move || {
        let mut next = Some(first);
        while let Some(h) = next {
            // SAFETY: `h` 是本线程独占的管道句柄，交给 `File` 后由它关闭，且只关闭一次。
            let (ok, mut pipe) = unsafe {
                let ok = ConnectNamedPipe(h as HANDLE, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED;
                (ok, std::fs::File::from_raw_handle(h as _))
            };
            // 先备好下一个再读，期间来的连接不会落空。
            next = create(false);
            let mut message = Vec::new();
            if ok
                && (&mut pipe).take(LIMIT).read_to_end(&mut message).is_ok()
                && let Ok(args) = serde_json::from_slice::<Vec<String>>(&message)
                && tx.send_blocking(args).is_err()
            {
                break;
            }
        }
    });
    Some(rx)
}

#[cfg(not(windows))]
pub fn claim(_: &[String]) -> Option<async_channel::Receiver<Vec<String>>> {
    Some(async_channel::unbounded().1)
}
