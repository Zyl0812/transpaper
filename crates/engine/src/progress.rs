//! 一份文档翻译到哪了。只看缓存，不打开 PDF，所以首页能一次列出所有论文。

use crate::cache;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Progress {
    #[default]
    None,
    /// 百分之几，1 到 99。
    Part(u8),
    Done,
}

/// `model` 是现在用的模型：换了模型，旧译文不再使用，也就不算数。
pub fn of(root: &Path, hash: &str, model: &str, pages: usize) -> Progress {
    let (done, cuts) = cache::survey(root, hash);
    if done.is_empty() {
        return Progress::None;
    }
    let (mut all, mut sum) = (0usize, 0.0f64);
    for page in 0..pages {
        match cuts.get(&cache::cut_key(page)) {
            // 没有可译的文字（整页图表、参考文献）。
            Some(units) if units.is_empty() => {}
            Some(units) => {
                all += 1;
                sum += units.iter().filter(|u| done.contains(&cache::unit_key(model, u))).count() as f64 / units.len() as f64;
            }
            // 还没切分过，或是没识别的扫描页：当作要译但没译。
            None => all += 1,
        }
    }
    if sum == 0.0 {
        Progress::None
    } else if sum >= all as f64 - 1e-6 {
        Progress::Done
    } else {
        Progress::Part((sum / all as f64 * 100.0).clamp(1.0, 99.0) as u8)
    }
}
