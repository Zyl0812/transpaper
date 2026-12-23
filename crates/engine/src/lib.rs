//! 双语对照阅读器的无界面内核。
//!
//! 一页的流程：`segment` 把页面切成段落、句子和公式占位 → `translate` 逐句取得译文 →
//! `typeset` 把译文排回原段落的位置 → `compose` 在内存叠加层里隐藏原文字形并画上译文
//! （不写盘、不改 Darkline 内核）→ `align` 回答左右两栏之间的对应关系。

pub mod align;
pub mod cache;
pub mod compose;
mod context;
pub mod formula;
pub mod glyphs;
pub mod language;
pub mod progress;
pub mod provider;
mod queue;
pub mod recognizer;
pub mod rewrite;
pub mod right;
pub mod segment;
pub mod session;
pub mod translate;
pub mod typeset;

pub use reader_core;
