//! 放在左侧栏的标签：竖排能看全论文名，开得多也不挤。
//!
//! 收起来只剩一列小方标，停在方标上显示论文名。设置里可以改成指针停上去整栏浮出来：盖在正文上，
//! 方标的位置不动，看清名字直接点。

use super::Shell;
use super::mark::mark;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString, Window, div, px};
use std::time::Duration;

const WIDTH: f32 = 240.0;
/// 收起后：方标加两边的留白。
const RAIL: f32 = 60.0;
const TILE: f32 = 32.0;
/// 指针停这么久才浮出来，路过不算。
const PAUSE: Duration = Duration::from_millis(160);

/// 正在拖的标签，也是跟着指针走的那个影子。
#[derive(Clone)]
struct Dragged(usize, SharedString);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .max_w(px(WIDTH))
            .px_3()
            .py_1p5()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_sm()
            .text_color(theme.foreground)
            .truncate()
            .child(self.1.clone())
    }
}

/// 收起时的浮出状态。
#[derive(Default)]
pub(super) struct Peek {
    open: bool,
    /// 每次进出加一，过期的计时不算数。
    round: u64,
}

impl Shell {
    /// 侧栏在布局里占的宽度；浮出来的部分不占。
    pub(super) fn side_width(folded: bool) -> f32 {
        if folded { RAIL } else { WIDTH }
    }

    pub(super) fn fold(&mut self, cx: &mut Context<Self>) {
        self.peek.open = false;
        self.peek.round += 1;
        Self::flip_fold(cx);
        cx.notify();
    }

    fn hover_side(&mut self, on: bool, cx: &mut Context<Self>) {
        self.peek.round += 1;
        let round = self.peek.round;
        if !on {
            if std::mem::take(&mut self.peek.open) {
                cx.notify();
            }
            return;
        }
        if !Self::config(cx).side_hover {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = this.update(cx, |s, cx| {
                if s.peek.round == round && Self::config(cx).side_folded {
                    s.peek.open = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn side(&self, folded: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (hover, on, line, accent) = (theme.sidebar_accent, theme.sidebar_accent, theme.sidebar_border, theme.primary);
        // 展开、收起、浮出三种样子里每行的高和方标的位置都一样，指针下面的标签不会跑掉。
        let named = !folded || self.peek.open;
        // 不会浮出来时，名字放在提示里。
        let hint = folded && !Self::config(cx).side_hover;
        let row = |tall: f32| h_flex().w_full().h(px(tall)).px(px(6.0)).gap_2p5().rounded_md().text_sm().cursor_pointer().hover(move |s| s.bg(hover));
        let home = row(36.0)
            .id("side-home")
            .when(self.at_home(), |s| s.bg(on))
            .child(h_flex().w(px(TILE)).flex_shrink_0().justify_center().child(Icon::default().data(include_bytes!("../../icons/house.svg"))))
            .children(named.then_some("首页"))
            .when(hint, |s| s.tooltip(|window, cx| Tooltip::new("首页").build(window, cx)))
            .on_click(cx.listener(|s, _, window, cx| s.go_home(window, cx)));
        let tabs: Vec<_> = self
            .docs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let d = d.read(cx);
                let (name, here) = (d.name.clone(), !self.at_home() && i == self.active);
                let tile = mark(&name, &d.path, TILE, cx);
                let text = named.then(|| {
                    let close = Button::new(("side-close", i)).ghost().xsmall().icon(IconName::Close).tooltip("关闭").on_click(cx.listener(move |s, _, window, cx| {
                        cx.stop_propagation();
                        s.close(i, window, cx);
                    }));
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(div().flex_1().min_w_0().line_clamp(2).text_ellipsis().child(name.clone()))
                        // 浮在文字上面，平时不占名字的地方。
                        .child(div().absolute().top_1().right_1().rounded_md().bg(hover).invisible().group_hover("side-tab", |s| s.visible()).child(close))
                });
                row(46.0)
                    .id(("side-tab", i))
                    .group("side-tab")
                    .relative()
                    .when(here, |s| s.bg(on))
                    // 收起时方标占满整行，正在看的那篇靠左边一道竖线标出来。
                    .children(here.then(|| div().absolute().left(px(-5.0)).top(px(12.0)).w(px(3.0)).h(px(22.0)).rounded_full().bg(accent)))
                    .child(tile)
                    .children(text)
                    .when(hint, |s| {
                        let name = name.clone();
                        s.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(move |s, _, window, cx| s.activate(i, window, cx)))
                    .on_drag(Dragged(i, name), |d, _, _, cx| cx.new(|_| d.clone()))
                    // 从上往下拖落在它后面，从下往上拖落在它前面，线画在对应的一侧。
                    .drag_over::<Dragged>(move |s, d, _, _| if d.0 < i { s.border_b_2().border_color(accent) } else { s.border_t_2().border_color(accent) })
                    .on_drop(cx.listener(move |s, d: &Dragged, _, cx| s.reorder(d.0, i, cx)))
            })
            .collect();
        v_flex()
            .id("side")
            .absolute()
            .top_0()
            .left_0()
            .h_full()
            .w(px(if named { WIDTH } else { RAIL }))
            .overflow_hidden()
            .occlude()
            .border_r_1()
            .border_color(line)
            .bg(cx.theme().sidebar)
            .when(folded && named, |s| s.shadow_lg())
            .on_hover(cx.listener(|s, on: &bool, _, cx| s.hover_side(*on, cx)))
            .child(div().px_2().py_1p5().child(home))
            .child(div().mx_3().h(px(1.0)).flex_shrink_0().bg(line))
            .child(v_flex().id("side-tabs").flex_1().min_h_0().px_2().py_1p5().gap_1().overflow_y_scroll().children(tabs))
    }
}
