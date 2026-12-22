//! 划词之后的释义卡片，以及译文被截断时的悬停展开。

use crate::doc_view::{Answer, DocView, Picked, Side};
use bilingual_engine::provider::Failure;
use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Bounds, Context, Div, Pixels, SharedString, anchored, deferred, div, point, px};

/// 挂在 `at` 下方，下面放不下就翻到上方，不盖住 `at` 本身。
fn float(at: Bounds<Pixels>, body: impl IntoElement) -> AnyElement {
    deferred(anchored().attach(at, Anchor::BottomLeft).offset(point(px(0.0), px(8.0))).snap_to_window_with_margin(px(8.0)).child(body)).with_priority(1).into_any_element()
}

fn panel(cx: &App) -> Div {
    let t = cx.theme();
    div().bg(t.popover).text_color(t.popover_foreground).border_1().border_color(t.border).rounded(t.radius).shadow_lg().occlude()
}

fn line(label: &'static str, value: impl Into<SharedString>, cx: &App) -> Div {
    v_flex().gap_0p5().child(div().text_xs().text_color(cx.theme().muted_foreground).child(label)).child(div().text_sm().child(value.into()))
}

pub fn card(v: &DocView, cx: &mut Context<DocView>) -> Option<AnyElement> {
    if let Some(p) = &v.picked {
        let body = v_flex().w(px(320.0)).p_3().gap_2p5().children(content(p, cx));
        // 卡片里的点击不能落到下面的页面上，否则一点就清掉选区。
        return Some(float(v.window_rect(p.side, p.page, p.at)?, panel(cx).id("card").on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(body)));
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
        Answer::Idle => vec![line("原文", p.source.clone(), cx).into_any_element(), ask("解释这一段", cx)],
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
