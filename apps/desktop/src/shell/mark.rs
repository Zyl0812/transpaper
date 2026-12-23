//! 论文的小方标：几个字母加一种颜色。图标都长一样，侧栏收起来时靠它认是哪篇。

use gpui_kit::component::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, div, hsla, px};
use std::path::Path;

/// 虚词不进缩写。
const SKIP: [&str; 20] = ["a", "an", "the", "of", "for", "in", "on", "and", "or", "with", "to", "by", "is", "are", "from", "via", "using", "as", "at", "all"];

/// 色相（度）。按看起来的差别挑的：绿色一带不同角度几乎一个样，等分会撞色。
const HUES: [f32; 8] = [2.0, 32.0, 52.0, 140.0, 186.0, 216.0, 266.0, 322.0];

/// 边长 `size`；颜色只看文件路径，认出文献名前后不变。
pub fn mark(name: &str, path: &Path, size: f32, cx: &App) -> Div {
    let text = letters(name);
    let hash = path.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    // 只差一两个字的路径也要散开。
    let hash = (hash ^ (hash >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    let hue = HUES[((hash >> 33) % HUES.len() as u64) as usize] / 360.0;
    let (back, ink) = if cx.theme().is_dark() { (hsla(hue, 0.32, 0.25, 1.0), hsla(hue, 0.60, 0.82, 1.0)) } else { (hsla(hue, 0.60, 0.91, 1.0), hsla(hue, 0.55, 0.32, 1.0)) };
    let font = match text.chars().count() {
        0..=2 => 0.40,
        3 => 0.36,
        4 => 0.31,
        _ => 0.27,
    };
    let wide = !text.is_ascii();
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.2))
        .bg(back)
        .text_color(ink)
        .text_size(px(size * if wide { 0.36 } else { font }))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// “BERT: …”取冒号前的简称；别的取实词首字母；中文取头两个字；纯编号取末四位。
fn letters(name: &str) -> String {
    let name = name.trim();
    let han = |c: &char| matches!(*c as u32, 0x3400..=0x9fff);
    if name.chars().take(4).any(|c| han(&c)) {
        return name.chars().filter(han).take(2).collect();
    }
    if let Some((short, _)) = name.split_once([':', '：'])
        && (2..=5).contains(&short.chars().count())
        && !short.contains(' ')
    {
        return short.into();
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        let all: Vec<char> = name.chars().filter(|c| c.is_alphanumeric()).collect();
        return all[all.len().saturating_sub(4)..].iter().collect();
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !SKIP.iter().any(|s| w.eq_ignore_ascii_case(s))).collect();
    match words.as_slice() {
        [] => name.chars().take(2).collect(),
        [one] => one.chars().take(4).collect(),
        many => many.iter().take(3).filter_map(|w| w.chars().next()).flat_map(char::to_uppercase).collect(),
    }
}
