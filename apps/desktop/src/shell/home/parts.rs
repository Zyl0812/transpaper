//! 首页的部件：继续阅读卡、筛选标签、列表行，以及“读了多少、译了多少”的画法。
//!
//! 两种进度各用一种形状，扫一眼不会混：阅读是横条（按页往前走），翻译是圆环（一种状态）。

use super::{Filter, Found, Row};
use crate::shell::Shell;
use crate::shell::mark::mark;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::progress::ProgressCircle;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, FontWeight, SharedString, Window, div, px, relative};
use transpaper_engine::progress::Progress;
use transpaper_library::meta::State;
use transpaper_library::papers::Paper;

/// 每行一样高，几百篇也只画看得见的。
pub(super) const ROW: f32 = 64.0;
/// 内容区窄于这个宽度：行里省掉阅读进度条，只留数字。
const NARROW: f32 = 800.0;
/// 再窄（最小窗口又展开了侧栏）：两种进度叠成两行，搜索框另起一行。
const TIGHT: f32 = 560.0;
/// 窗口矮于这个高度：继续阅读卡收掉页码条，把地方让给列表。
const SHORT: f32 = 640.0;
/// 页码条最多画这么多格，页数更多时几页并一格。
const CELLS: usize = 60;

/// 翻译状态的三种说法。
fn said(p: Progress) -> (&'static str, Option<u8>) {
    match p {
        Progress::None => ("未翻译", None),
        Progress::Part(n) => ("已翻译", Some(n)),
        Progress::Done => ("已完成翻译", None),
    }
}

/// 翻译状态的小圆环：空环、走了一段的环、绿色的对勾。筛选标签和每一行用的是同一个。
fn ring(id: impl Into<ElementId>, p: Progress, size: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match p {
        Progress::None => ProgressCircle::new(id).value(0.0).color(theme.muted_foreground).size(px(size)).into_any_element(),
        Progress::Part(n) => ProgressCircle::new(id).value(f32::from(n)).color(theme.foreground).size(px(size)).into_any_element(),
        Progress::Done => Icon::new(IconName::CircleCheck).size(px(size)).text_color(theme.success).into_any_element(),
    }
}

/// 阅读进度的横条。读过一点也看得出来。
fn bar(read: u8, width: f32, cx: &App) -> Div {
    let ink = cx.theme().foreground;
    let filled = if read == 0 { 0.0 } else { f32::from(read.max(6)) / 100.0 };
    div().w(px(width)).h(px(4.0)).flex_shrink_0().rounded_full().bg(ink.opacity(0.1)).child(div().h_full().w(relative(filled)).rounded_full().bg(ink.opacity(0.8)))
}

/// 小标签，如“已在标签中”。
fn tag(text: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    div().flex_shrink_0().h(px(16.0)).px_1p5().rounded_sm().border_1().border_color(theme.border).text_xs().line_height(px(14.0)).text_color(theme.muted_foreground).child(text)
}

// ---- 筛选 ----

/// 一排带下划线的标签，底下那条线同时是列表的上沿。
pub(super) fn filters(current: Filter, count: impl Fn(Filter) -> usize, cx: &mut Context<Shell>) -> Div {
    let theme = cx.theme();
    let (ink, muted, paper, soft) = (theme.foreground, theme.muted_foreground, theme.background, theme.muted);
    let glyph = |f: Filter, cx: &App| match f {
        Filter::All => None,
        Filter::None => Some(ring("filter-none", Progress::None, 12.0, cx)),
        Filter::Part => Some(ring("filter-part", Progress::Part(50), 12.0, cx)),
        Filter::Done => Some(ring("filter-done", Progress::Done, 13.0, cx)),
    };
    let tabs = Filter::ALL.map(|f| {
        let on = f == current;
        // 选中的那个数字反白，其余只是淡淡一粒。
        let number = div().min_w(px(20.0)).h(px(18.0)).px_1p5().flex().items_center().justify_center().rounded_full().text_xs().child(count(f).to_string());
        h_flex()
            .id(("filter", f as usize))
            .relative()
            .h(px(40.0))
            .flex_shrink_0()
            .gap_1p5()
            .cursor_pointer()
            .text_sm()
            .text_color(if on { ink } else { muted })
            .hover(move |s| s.text_color(ink))
            .children(glyph(f, cx))
            .child(f.name())
            .child(if on { number.bg(ink).text_color(paper) } else { number.bg(soft).text_color(muted) })
            .when(on, |s| s.child(div().absolute().left_0().right_0().bottom(px(-1.0)).h(px(2.0)).bg(ink)))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.home.filter = f;
                cx.notify();
            }))
    });
    h_flex().gap_5().children(tabs)
}

/// 筛选标签和搜索框：放得下就同一行；放不下，搜索框另起一行在上。
#[derive(IntoElement)]
pub(super) struct Tools {
    pub filter: Div,
    pub search: Input,
    /// 侧栏标签占掉的宽度。
    pub side: f32,
}

impl RenderOnce for Tools {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = cx.theme().border;
        if room(window, self.side) < TIGHT {
            v_flex().gap_1().child(self.search).child(h_flex().border_b_1().border_color(line).child(self.filter))
        } else {
            h_flex().gap_4().border_b_1().border_color(line).child(self.filter).child(div().flex_1()).child(div().w(px(240.0)).child(self.search))
        }
    }
}

// ---- 继续阅读 ----

/// 最近打开的那篇：大一号，点一下接着读。底下一条页码条，读过哪些页一格一格看得见。
#[derive(IntoElement)]
pub(super) struct Resume {
    pub row: Row,
    /// 侧栏标签占掉的宽度。
    pub side: f32,
    pub shell: Entity<Shell>,
}

impl RenderOnce for Resume {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (ink, muted, line, soft) = (theme.foreground, theme.muted_foreground, theme.border, theme.muted);
        let short = window.viewport_size().height < px(SHORT);
        let tight = room(window, self.side) < TIGHT;
        let Row { paper, found, open, .. } = self.row;
        let name: SharedString = paper.name().into();
        let place = if paper.page == 0 { format!("共 {} 页，还没开始读", paper.pages) } else { format!("读到第 {} 页，共 {} 页", paper.page, paper.pages) };
        let place = Some(paper.when()).filter(|w| !w.is_empty()).map(|w| format!("{place} · {w}")).unwrap_or(place);
        let going = paper.page > 0 && paper.read() < 100;
        let lead = h_flex()
            .gap_2()
            .text_xs()
            .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(if going { "继续阅读" } else { "最近打开" }))
            .child(div().w(px(1.0)).h(px(10.0)).flex_shrink_0().bg(line))
            .child(div().text_color(muted).truncate().child(place))
            .children((open && !tight).then(|| tag("已在标签中", cx)));
        let title = div().id("resume-name").text_lg().font_semibold().truncate().child(name.clone()).tooltip({
            let name = name.clone();
            move |window, cx| Tooltip::new(name.clone()).build(window, cx)
        });
        let text = v_flex().flex_1().min_w_0().gap_1().child(lead).child(title);
        let wide = if tight { 64.0 } else { 76.0 };
        let read = paper.read();
        let stats = h_flex()
            .flex_shrink_0()
            .border_l_1()
            .border_color(line)
            .map(|s| if tight { s.pl_3().gap_3() } else { s.pl_5().gap_5() })
            .child(stat(Some(read), read == 0, "已阅读", None, wide, cx))
            .child(match found.map(|f| f.progress) {
                // 还没算出来：位置留着，免得算完后跳一下。
                None => stat(None, true, "", None, wide, cx),
                Some(Progress::None) => stat(Some(0), true, "未翻译", None, wide, cx),
                Some(Progress::Part(n)) => stat(Some(n), false, "已翻译", None, wide, cx),
                Some(Progress::Done) => stat(Some(100), false, "已完成翻译", (!tight).then(|| ring("resume-done", Progress::Done, 12.0, cx)), wide, cx),
            });
        let top =
            h_flex().gap_4().child(mark(&name, &paper.path, if short { 40.0 } else { 48.0 }, cx)).child(text).child(stats).when(!tight, |s| {
                s.child(div().flex_shrink_0().text_color(muted).group_hover("resume", move |s| s.text_color(ink)).child(Icon::new(IconName::ArrowRight).small()))
            });
        let shell = self.shell;
        v_flex()
            .id("resume")
            .group("resume")
            .w_full()
            .flex_shrink_0()
            .px_5()
            .py(px(if short { 12.0 } else { 18.0 }))
            .gap_4()
            .rounded_lg()
            .border_1()
            .border_color(line)
            .bg(soft.opacity(0.4))
            .cursor_pointer()
            .hover(move |s| s.bg(soft.opacity(0.8)).border_color(ink.opacity(0.25)))
            .child(top)
            .when(!short, |s| s.child(strip(&paper, cx)))
            .on_click(move |_, window, cx| shell.update(cx, |s, cx| s.open_paper(&paper, window, cx)))
    }
}

/// 卡片右侧的一个大数字，底下一行说明。
fn stat(number: Option<u8>, dim: bool, label: &'static str, glyph: Option<AnyElement>, width: f32, cx: &App) -> Div {
    let theme = cx.theme();
    let (ink, muted) = (theme.foreground, theme.muted_foreground);
    let digits = h_flex()
        .h(px(26.0))
        .items_baseline()
        .gap(px(1.0))
        .text_color(if dim { muted } else { ink })
        .children(number.map(|n| div().text_size(px(24.0)).line_height(px(26.0)).font_semibold().child(n.to_string())))
        .children(number.map(|_| div().text_xs().text_color(muted).child("%")));
    v_flex().w(px(width)).gap_0p5().child(digits).child(h_flex().h(px(16.0)).gap_1().text_xs().text_color(muted).children(glyph).child(label))
}

/// 页码条：一页一格（页数多时几页并一格），读过的填实，上次读到的那格高出一截。
fn strip(p: &Paper, cx: &App) -> Div {
    let ink = cx.theme().foreground;
    let seen = p.seen();
    let n = p.pages.clamp(1, CELLS);
    let cells = (0..n).map(|i| {
        let from = i * p.pages / n;
        let to = ((i + 1) * p.pages / n).max(from + 1);
        let read = seen.range(from..to).count() as f32 / (to - from) as f32;
        let here = p.page > 0 && (from..to).contains(&(p.page - 1));
        let color = if here {
            ink
        } else if read > 0.0 {
            ink.opacity(0.25 + 0.4 * read)
        } else {
            ink.opacity(0.1)
        };
        div().flex_1().h(px(if here { 8.0 } else { 4.0 })).rounded(px(1.5)).bg(color)
    });
    h_flex().w_full().h(px(10.0)).gap(px(if n > 30 { 2.0 } else { 3.0 })).children(cells)
}

// ---- 列表 ----

/// 内容区的宽度：窗口去掉侧栏标签。
pub(super) fn room(window: &Window, side: f32) -> f32 {
    f32::from(window.viewport_size().width) - side
}

/// `room` 是内容区的宽度。
pub(super) fn paper_row(i: usize, r: &Row, room: f32, shell: &Entity<Shell>, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (ink, muted, hover, line, warning) = (theme.foreground, theme.muted_foreground, theme.accent, theme.border, theme.warning);
    let (narrow, tight) = (room < NARROW, room < TIGHT);
    let missing = r.found.is_some_and(|f| f.missing);
    let name: SharedString = r.paper.name().into();
    // 作者、年份、刊物在前：比文件名更认得出是哪篇。
    let mut about: Vec<String> = r.meta.iter().map(|m| m.brief()).filter(|b| !b.is_empty()).collect();
    // 认出了作者，文件名就只在悬停时显示。
    let known = r.meta.as_ref().is_some_and(|m| !m.authors.is_empty());
    let full: SharedString = if known { format!("{name}\n{}", r.paper.file_name()).into() } else { name.clone() };
    about.extend((!known).then(|| r.paper.file_name()));
    about.push(format!("{} 页", r.paper.pages));
    about.extend(Some(r.paper.when()).filter(|w| !w.is_empty()).map(|w| format!("{w} 打开")));
    let note = if missing {
        Some(h_flex().flex_shrink_0().gap_1().text_color(warning).child(Icon::new(IconName::TriangleAlert).xsmall()).child("文件已移动或删除"))
    } else if r.open {
        Some(tag("已在标签中", cx))
    } else {
        None
    };
    let pending = r.meta.as_ref().is_some_and(|m| m.state == State::Pending).then(|| {
        let info = info(r);
        tag("待确认", cx).id(("pending", i)).hover(move |s| s.text_color(ink)).tooltip(|window, cx| Tooltip::new("文献信息还没有核实，点击查看").build(window, cx)).on_click(info)
    });
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(
            div()
                .id(("name", i))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .when(missing, |s| s.text_color(muted))
                .child(name.clone())
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx)),
        )
        .child(h_flex().gap_2().text_xs().text_color(muted).child(div().truncate().child(about.join(" · "))).children(pending).children(note));
    let button = |id: &'static str, icon: IconName, tip: &'static str| Button::new((id, i)).ghost().xsmall().icon(icon).tooltip(tip);
    let (path, gone, opened) = (r.paper.path.clone(), r.paper.clone(), r.paper.clone());
    let (remove, show) = (shell.clone(), shell.clone());
    // 平时不占眼，指针移上来才出现。
    let actions = h_flex()
        .flex_shrink_0()
        .gap_0p5()
        .invisible()
        .group_hover("paper", |s| s.visible())
        .child(button("info", IconName::Info, "文献信息").on_click(info(r)))
        .children((!missing).then(|| {
            button("reveal", IconName::FolderOpen, "打开所在文件夹").on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.reveal_path(&path);
            })
        }))
        .child(button("remove", IconName::Close, "从列表移除（不删除文件、译文和批注）").on_click(move |_, _, cx| {
            cx.stop_propagation();
            remove.update(cx, |s, cx| s.remove_paper(&gone, cx));
        }));
    div().h(px(ROW)).w_full().border_b_1().border_color(line).child(
        h_flex()
            .id(("paper", i))
            .group("paper")
            .size_full()
            .px_3()
            .gap_3()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(mark(&name, &r.paper.path, 36.0, cx).when(missing, |s| s.opacity(0.45)))
            .child(text)
            .child(actions)
            .map(|s| {
                let (read, translated) = (reading(r.paper.read(), narrow, cx), translation(i, r.found, cx));
                // 太窄：两种进度叠成两行，把宽度让给标题；上一行缩进一个圆环的宽度，两行字对齐。
                if tight { s.child(v_flex().flex_shrink_0().gap_1().child(read.w(px(92.0)).pl(px(20.0))).child(translated)) } else { s.child(read).child(translated) }
            })
            .on_click(move |_, window, cx| show.update(cx, |s, cx| s.open_paper(&opened, window, cx))),
    )
}

/// 打开这一篇的文献信息。
fn info(r: &Row) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
    let (paper, meta) = (r.paper.clone(), r.meta.clone());
    move |_, window, cx| {
        cx.stop_propagation();
        crate::paper_info::open(paper.clone(), meta.clone(), window, cx);
    }
}

/// 读了多少：横条加数字。各行的条和数字分别对齐成一列。
fn reading(read: u8, narrow: bool, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let cell = h_flex().w(px(if narrow { 60.0 } else { 116.0 })).flex_shrink_0().gap_2().text_xs().when(!narrow, |s| s.child(bar(read, 48.0, cx)));
    if read == 0 { cell.text_color(muted).child("未读") } else { cell.child(h_flex().gap_1().child(div().text_color(muted).child("已读")).child(format!("{read}%"))) }
}

/// 译了多少：圆环加一句话。
fn translation(i: usize, found: Option<Found>, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let cell = h_flex().w(px(92.0)).flex_shrink_0().gap_1p5().text_xs();
    // 还没算出来，先空着，免得闪一下“未翻译”。
    let Some(p) = found.map(|f| f.progress) else { return cell };
    let (words, number) = said(p);
    cell.child(ring(("translated", i), p, 14.0, cx))
        .child(h_flex().gap_1().child(div().when(p != Progress::Done, |s| s.text_color(muted)).child(words)).children(number.map(|n| format!("{n}%"))))
}
