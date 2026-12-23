//! 扫描页的文字识别：找识别引擎，按需下载模型。
//!
//! 模型是 PP-OCR（中英文都认，约 19 MB），不随安装程序带，用户同意后才下载。没有模型时由 Windows 自带的
//! 识别顶上：只在系统装了英文识别包时能用，对歪斜、低清的扫描件也明显差一些。

use reader_core::OcrEngine;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 模型单独放在一个发布页里，程序升级时不用重新下载。
const BASE: &str = "https://github.com/Zyl0812/transpaper/releases/download/ocr-models-1";

struct File {
    /// `模型.扩展名`；存到 `模型/inference.扩展名`，识别引擎按这个找。
    name: &'static str,
    size: usize,
    /// BLAKE3。
    hash: &'static str,
}

const FILES: [File; 6] = [
    File { name: "PP-LCNet_x1_0_doc_ori.onnx", size: 3_413_141, hash: "5916e465dc7545efe64e2802d1ba050e5d61348fa29c8b608a7fbe86e20d2e0d" },
    File { name: "PP-OCRv6_small_det.onnx", size: 4_977_468, hash: "2b2c557bfbaf7af29642cdd21652251e58876eb5ccad9a51bbd651aaf10dd11b" },
    File { name: "PP-OCRv6_small_rec.onnx", size: 10_624_362, hash: "3806e962c61fbee564367bb185b6241de316449c7d7532baf5db36445e750ac2" },
    File { name: "PP-LCNet_x1_0_doc_ori.yml", size: 766, hash: "e25e4ecb3325875181fc314fb95c9cfb340f66e0c348580ace93130f46251dd3" },
    File { name: "PP-OCRv6_small_det.yml", size: 885, hash: "03aa49f52bf3582f973c3933412b4f6429c3858237e3fb8816554b69287950d4" },
    File { name: "PP-OCRv6_small_rec.yml", size: 150_579, hash: "d06c15fa167fee69d912cdd4a99c7d6325bb57bec49fe7496723779ee3321071" },
];

impl File {
    fn path(&self, dir: &Path) -> PathBuf {
        let (model, ext) = self.name.rsplit_once('.').expect("文件名带扩展名");
        dir.join(model).join(format!("inference.{ext}"))
    }

    /// 核对过才改成正式的名字，所以大小对就是下好了。
    fn here(&self, dir: &Path) -> bool {
        std::fs::metadata(self.path(dir)).is_ok_and(|m| m.len() == self.size as u64)
    }
}

/// 要下载多少字节。
pub fn total() -> usize {
    FILES.iter().map(|f| f.size).sum()
}

/// 装载一次要几十兆内存，所有文档共用一份。
static ENGINE: Mutex<Option<Arc<OcrEngine>>> = Mutex::new(None);

pub(crate) fn engine(cache_root: &Path) -> Option<Arc<OcrEngine>> {
    let mut known = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if known.is_none() {
        let engine = OcrEngine::platform_default(models(cache_root).as_deref(), vec!["en-US".into()], false);
        *known = engine.map_err(|e| tracing::warn!("文字识别不可用：{e}")).ok().map(Arc::new);
    }
    known.clone()
}

/// 有没有识别模型。
pub fn ready(cache_root: &Path) -> bool {
    models(cache_root).is_some()
}

fn own(cache_root: &Path) -> PathBuf {
    cache_root.join("ocr-models")
}

/// 模型的位置：指定的目录、自己下载的，或者本机 Darkline 的。
fn models(cache_root: &Path) -> Option<PathBuf> {
    let own = Some(own(cache_root)).filter(|d| FILES.iter().all(|f| f.here(d)));
    let home = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cache/reader-ocr/models"));
    let installed = std::env::var_os("LOCALAPPDATA").map(|h| PathBuf::from(h).join("Programs/Darkline/ocr-models"));
    let set = std::env::var_os("READER_OCR_MODELS").map(PathBuf::from);
    [set, own, home, installed].into_iter().flatten().find(|d| std::fs::read_dir(d).is_ok_and(|mut f| f.next().is_some()))
}

/// 下载模型，`progress` 收到已经有了多少字节。阻塞，放在后台线程调用。中途失败的，已经下好的文件下次不再下。
pub fn download(cache_root: &Path, mut progress: impl FnMut(usize)) -> Result<(), String> {
    let dir = own(cache_root);
    // 网速慢也要能下完，所以只限制连接和每个文件的时间。
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(1200)))
        .build()
        .into();
    let mut done = 0;
    for f in &FILES {
        if !f.here(&dir) {
            let bytes = fetch(&agent, f, |n| progress(done + n))?;
            let path = f.path(&dir);
            let write = || -> std::io::Result<()> {
                std::fs::create_dir_all(path.parent().unwrap_or(&dir))?;
                let part = path.with_extension("part");
                std::fs::write(&part, &bytes)?;
                std::fs::rename(&part, &path)
            };
            write().map_err(|e| format!("保存失败：{e}"))?;
        }
        done += f.size;
        progress(done);
    }
    // 下一次识别换用新模型。
    *ENGINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

fn fetch(agent: &ureq::Agent, f: &File, mut progress: impl FnMut(usize)) -> Result<Vec<u8>, String> {
    let broken = |e: &dyn std::fmt::Display| format!("下载中断，请重试：{e}");
    let mut res = agent.get(format!("{BASE}/{}", f.name)).call().map_err(|e| format!("连不上下载地址：{e}"))?;
    let mut body = res.body_mut().as_reader();
    let (mut bytes, mut chunk) = (Vec::with_capacity(f.size), vec![0; 64 << 10]);
    loop {
        let n = body.read(&mut chunk).map_err(|e| broken(&e))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > f.size {
            break;
        }
        progress(bytes.len());
    }
    if bytes.len() < f.size {
        return Err(broken(&"文件不完整"));
    }
    if blake3::hash(&bytes).to_hex().as_str() != f.hash {
        return Err("下载的文件和预期的不一致，没有使用，请重试".into());
    }
    Ok(bytes)
}
