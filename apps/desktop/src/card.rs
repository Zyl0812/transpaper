//! 划词之后的释义卡片、点开高亮后的批注卡片，以及译文被截断时的悬停展开。

use crate::doc_view::{Answer, DocView, Editing, Picked, Side, tint};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Disableable, IconName, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Bounds, Context, Div, MouseButton, Pixels, SharedString, Window, anchored, deferred, div, point, px, rgb};
use transpaper_engine::provider::Failure;
use transpaper_library::notebook::Color;

/// 挂在 `at` 下方，下面放不下就翻到上方，不盖住 `at` 本身。
fn float(at: Bounds<Pixels>, body: impl IntoElement) -> AnyElement {
    deferred(anchored().attach(at, Anchor::BottomLeft).offset(point(px(0.0), px(8.0))).snap_to_window_with_margin(px(8.0)).child(body)).with_priority(1).into_any_element()
}

fn panel(cx: &App) -> Div {
    let t = cx.theme();
    div().bg(t.popover).text_color(t.popover_foreground).border_1().border_color(t.border).rounded(t.radius).shadow_lg().occlude()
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
        .pt_2()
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
            .w(px(320.0))
            .p_3()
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

fn line(label: &'static str, value: impl Into<SharedString>, cx: &App) -> Div {
    v_flex().gap_0p5().child(div().text_xs().text_color(cx.theme().muted_foreground).child(label)).child(div().text_sm().child(value.into()))
}

pub fn card(v: &DocView, cx: &mut Context<DocView>) -> Option<AnyElement> {
    if let Some(p) = &v.picked {
        let body = v_flex().w(px(320.0)).p_3().gap_2p5().children(content(p, cx)).child(actions(v, cx));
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
            vec![h_flex().gap_2().child(Spinner::new().small()).child(div().text_sm().text_color(cx.theme().muted_foreground).child("正在查词……")).into_any_element()]
        }
        // 不能查词的地方，只有高亮可用。
        Answer::Idle if p.source.is_empty() => vec![line("选中", p.text.chars().take(160).collect::<String>(), cx).into_any_element()],
        Answer::Idle => vec![line("原文", p.source.clone(), cx).into_any_element(), ask(if p.spot.is_some() { "解释这一段" } else { "翻译这一段" }, cx)],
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
            // 标题总是英文：左栏划的就是它，右栏划的是模型对上的那个。
            let (word, other) = if p.side == Side::Left { (&p.text, &c.counterpart) } else { (&c.counterpart, &p.text) };
            let (word, other) = if word.is_empty() { (other, word) } else { (word, other) };
            let mut out = vec![div().text_base().font_semibold().child(word.clone()).into_any_element()];
            let sound = format!("{}  {}", c.phonetic, c.class).trim().to_string();
            if !sound.is_empty() {
                out.push(div().text_xs().text_color(cx.theme().muted_foreground).child(sound).into_any_element());
            }
            for (label, value) in [("对应", other), ("释义", &c.meaning), ("在这句话里", &c.context)] {
                if !value.is_empty() && !(label == "释义" && value == other) {
                    out.push(line(label, value.clone(), cx).into_any_element());
                }
            }
            out
        }
    }
}
