//! 划词之后的释义卡片、点开高亮后的批注卡片，以及译文被截断时的悬停展开。

use crate::doc_view::{Answer, DocView, Editing, Picked, Side, tint};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Disableable, IconName, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Bounds, Context, Div, MouseButton, Pixels, SharedString, Window, anchored, deferred, div, point, px, rgb};
use transpaper_engine::provider::Failure;
use transpaper_library::notebook::{Color, key};

/// 挂在 `at` 下方，下面放不下就翻到上方，不盖住 `at` 本身。
fn float(at: Bounds<Pixels>, body: impl IntoElement) -> AnyElement {
    deferred(anchored().attach(at, Anchor::BottomLeft).offset(point(px(0.0), px(8.0))).snap_to_window_with_margin(px(8.0)).child(body)).with_priority(1).into_any_element()
}

fn panel(cx: &App) -> Div {
    let t = cx.theme();
    div().bg(t.popover).text_color(t.popover_foreground).border_1().border_color(t.border).rounded(px(10.0)).shadow_lg().occlude()
}

/// 卡片里的点击不能落到下面的页面上，否则一点就清掉选区。
fn solid(cx: &App) -> gpui_kit::Stateful<Div> {
    let stop = |_: &_, _: &mut Window, cx: &mut App| cx.stop_propagation();
    panel(cx).id("card").on_mouse_down(MouseButton::Left, stop).on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_scroll(|_, _, cx| cx.stop_propagation())
}

/// 四个颜色圆点；`current` 是已经选中的那个。
fn palette(current: Option<Color>, cx: &mut Context<DocView>, pick: fn(&mut DocView, Color, &mut Window, &mut Context<DocView>)) -> Div {
    let ring = cx.theme().foreground;
    h_flex().gap_1p5().children(Color::ALL.map(|c| {
        div()
            .id(c.name())
            .size(px(18.0))
            .rounded_full()
            .border_2()
            .border_color(if current == Some(c) { ring } else { gpui_kit::transparent_black() })
            .bg(rgb(tint(c)))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, window, cx| pick(v, c, window, cx)))
    }))
}

/// 选区能做的事：高亮、写批注、收进生词本。
fn actions(v: &DocView, cx: &mut Context<DocView>) -> Div {
    let word = v.collected(cx).map(|done| {
        let b = Button::new("collect").ghost().small().icon(if done { IconName::StarFill } else { IconName::Star }).label(if done { "已在生词本" } else { "加入生词本" });
        b.disabled(done).on_click(cx.listener(|v, _, window, cx| v.collect(window, cx)))
    });
    h_flex()
        .px_4()
        .py_2()
        .gap_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(palette(None, cx, |v, c, window, cx| drop(v.highlight(c, window, cx))))
        .child(Button::new("note").ghost().small().label("批注").on_click(cx.listener(|v, _, window, cx| {
            let side = v.picked.as_ref().map_or(Side::Left, |p| p.side);
            if let Some(id) = v.highlight(Color::default(), window, cx) {
                v.open_note(&id, side, window, cx);
            }
        })))
        .child(div().flex_1())
        .children(word)
}

/// 点开一处高亮：原文、批注、换色、删除。
fn note(v: &DocView, e: &Editing, cx: &mut Context<DocView>) -> Option<Div> {
    let a = v.notes.iter().find(|a| a.id == e.id)?;
    let id = e.id.clone();
    let recolor = |v: &mut DocView, c: Color, window: &mut Window, cx: &mut Context<DocView>| {
        if let Some(id) = v.editing.as_ref().map(|e| e.id.clone()) {
            v.edit_note(&id, window, cx, |a| a.color = c);
        }
    };
    Some(
        v_flex()
            .w(px(340.0))
            .p_4()
            .gap_2p5()
            .child(div().text_sm().line_clamp(3).text_ellipsis().text_color(cx.theme().muted_foreground).child(a.quote.clone()))
            .child(Textarea::new(&e.input).h(px(84.0)))
            .child(
                h_flex()
                    .gap_2()
                    .child(palette(Some(a.color), cx, recolor))
                    .child(div().flex_1())
                    .child(Button::new("remove").ghost().small().label("删除").on_click(cx.listener(move |v, _, window, cx| v.remove_note(&id, window, cx))))
                    .child(Button::new("done").small().primary().label("完成").on_click(cx.listener(|v, _, window, cx| {
                        v.close_note(window, cx);
                    }))),
            ),
    )
}

/// 一项：左边是标签，右边是内容，各项的内容对齐。
fn entry(label: &'static str, value: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap_2()
        .items_start()
        .text_sm()
        .child(div().w(px(32.0)).flex_shrink_0().text_color(cx.theme().muted_foreground).child(label))
        .child(div().flex_1().min_w_0().child(value.into()))
}

/// 引用的原文：左边一道竖线，太长时截断。
fn quote(text: &str, cx: &App) -> Div {
    let t = cx.theme();
    div().pl_2p5().border_l_2().border_color(t.primary.opacity(0.5)).text_sm().text_color(t.muted_foreground).line_clamp(6).text_ellipsis().child(text.to_string())
}

fn headline(text: &str) -> Div {
    div().min_w_0().text_lg().font_semibold().line_clamp(2).text_ellipsis().child(text.to_string())
}

pub fn card(v: &DocView, cx: &mut Context<DocView>) -> Option<AnyElement> {
    if let Some(p) = &v.picked {
        let body = v_flex().w(px(340.0)).child(v_flex().px_4().pt_3().pb_3p5().gap_2p5().children(content(p, cx))).child(actions(v, cx));
        return Some(float(v.window_rect(p.side, p.page, p.at)?, solid(cx).child(body)));
    }
    if let Some(e) = &v.editing {
        return Some(float(v.note_bounds(&e.id, e.side)?, solid(cx).child(note(v, e, cx)?)));
    }
    let (page, rect, full) = v.cut()?;
    let at = v.window_rect(Side::Right, page, rect)?;
    Some(float(at, panel(cx).max_w(at.size.width.max(px(360.0))).p_3().text_sm().child(full)))
}

fn content(p: &Picked, cx: &mut Context<DocView>) -> Vec<AnyElement> {
    let ask = |label: &'static str, cx: &mut Context<DocView>| {
        h_flex().child(Button::new("ask").small().outline().label(label).on_click(cx.listener(|v, _, _, cx| v.ask(cx)))).into_any_element()
    };
    match &p.answer {
        Answer::Waiting => {
            let wait = h_flex().gap_2().child(Spinner::new().small()).child(div().text_sm().text_color(cx.theme().muted_foreground).child("正在查词……"));
            vec![headline(&p.text).into_any_element(), wait.into_any_element()]
        }
        // 不能查词的地方，只有高亮可用。
        Answer::Idle if p.source.is_empty() => vec![quote(&p.text, cx).into_any_element()],
        Answer::Idle => vec![quote(&p.source, cx).into_any_element(), ask(if p.spot.is_some() { "解释这一段" } else { "翻译这一段" }, cx)],
        Answer::Failed(f) => {
            let text = div().text_sm().text_color(cx.theme().danger).child(f.to_string()).into_any_element();
            let action = if *f == Failure::Unconfigured {
                h_flex().child(Button::new("setup").small().outline().label("配置模型").on_click(|_, window, cx| crate::settings::open(window, cx))).into_any_element()
            } else {
                ask("重试", cx)
            };
            vec![text, action]
        }
        Answer::Ready(c) => {
            let t = cx.theme();
            // 标题总是英文原形，和收进生词本的一致；右栏划词时是模型对上的那个词。
            let (word, seen) = c.entry(&p.text, p.side == Side::Left);
            let mut head = v_flex().gap_1().child(headline(word));
            if !c.phonetic.is_empty() || !c.class.is_empty() {
                let class = (!c.class.is_empty()).then(|| div().px_1p5().rounded_sm().bg(t.secondary).text_color(t.secondary_foreground).child(c.class.clone()));
                head = head.child(h_flex().gap_2().text_xs().text_color(t.muted_foreground).children((!c.phonetic.is_empty()).then(|| c.phonetic.clone())).children(class));
            }
            if key(word) != key(seen) {
                let form = if c.form.is_empty() { String::new() } else { format!("（{}）", c.form) };
                head = head.child(div().text_xs().text_color(t.muted_foreground).child(format!("文中为 {seen}{form}")));
            }
            let other = if p.side == Side::Left { &c.counterpart } else { &p.text };
            let mut out = vec![head.into_any_element()];
            for (label, value) in [("释义", &c.meaning), ("译作", other), ("语境", &c.context)] {
                let repeated = label == "译作" && (value == &c.meaning || value == seen);
                if !value.is_empty() && !repeated {
                    out.push(entry(label, value.clone(), cx).into_any_element());
                }
            }
            out
        }
    }
}
