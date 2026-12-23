//! 文献信息对话框：核对、修改自动识别的结果，或者粘贴编号重新查。保存过的不再自动改动。

use crate::doc_view::blocking;
use crate::shell::Shell;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme, Disableable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Window, div, px};
use transpaper_engine::provider::Provider;
use transpaper_engine::session::Session;
use transpaper_library::config;
use transpaper_library::meta::{self, Id, Meta, State};
use transpaper_library::papers::Paper;

enum Said {
    Nothing,
    Good(&'static str),
    Bad(String),
}

struct Form {
    paper: Paper,
    /// 对话框里不显示的字段从这里带过去。
    base: Meta,
    id: Entity<InputState>,
    title: Entity<InputState>,
    authors: Entity<TextareaState>,
    venue: Entity<InputState>,
    /// 年份、卷、期、页码。
    numbers: [Entity<InputState>; 4],
    asking: bool,
    said: Said,
}

pub fn open(paper: Paper, known: Option<Meta>, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let base = known.unwrap_or_else(|| Meta { hash: paper.hash.clone(), ..Default::default() });
    let form = cx.new(|cx| {
        let mut input = |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let mut f = Form {
            id: input("DOI 或 arXiv 编号，也可以粘贴网址"),
            title: input(""),
            venue: input("期刊、会议或出版者"),
            numbers: ["", "", "", "如 770-778"].map(&mut input),
            authors: cx.new(|cx| TextareaState::new(window, cx).placeholder("每行一个，西文名写作：姓, 名")),
            paper,
            base: Meta::default(),
            asking: false,
            said: Said::Nothing,
        };
        // 没认出标题时，先填上列表里显示的名字。
        let title = if base.title.is_empty() { f.paper.name() } else { base.title.clone() };
        f.fill(Meta { title, ..base }, window, cx);
        f
    });
    window.open_dialog(cx, move |d, _, _| d.title("文献信息").w(px(600.0)).child(form.clone()));
}

impl Form {
    fn fill(&mut self, m: Meta, window: &mut Window, cx: &mut Context<Self>) {
        let id = if m.doi.is_empty() && !m.arxiv.is_empty() { format!("arXiv:{}", m.arxiv) } else { m.doi.clone() };
        let [year, volume, issue, pages] = &self.numbers;
        for (input, text) in [(&self.id, &id), (&self.title, &m.title), (&self.venue, &m.venue), (year, &m.year), (volume, &m.volume), (issue, &m.issue), (pages, &m.pages)] {
            input.update(cx, |i, cx| i.set_value(text.clone(), window, cx));
        }
        self.authors.update(cx, |i, cx| i.set_value(m.authors.join("\n"), window, cx));
        self.base = m;
    }

    /// 表单里现在的内容；编号看不懂时返回 `None`。
    fn read(&self, cx: &App) -> Option<Meta> {
        let text = |s: &Entity<InputState>| s.read(cx).value().trim().to_string();
        let (doi, arxiv) = match (text(&self.id), Id::parse(&text(&self.id))) {
            (t, _) if t.is_empty() => Default::default(),
            (_, Some(Id::Doi(d))) => (d, self.base.arxiv.clone()),
            (_, Some(Id::Arxiv(a))) => (String::new(), a),
            (_, None) => return None,
        };
        let [year, volume, issue, pages] = self.numbers.each_ref().map(text);
        let authors = self.authors.read(cx).value().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        Some(Meta { title: text(&self.title), authors, venue: text(&self.venue), year, volume, issue, pages, doi, arxiv, ..self.base.clone() })
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = Id::parse(&self.id.read(cx).value()) else {
            self.said = Said::Bad("看不懂这个编号。DOI 以 10. 开头，arXiv 编号形如 1706.03762".into());
            return cx.notify();
        };
        (self.asking, self.said) = (true, Said::Nothing);
        let path = self.paper.path.clone();
        let answer = blocking("look-up", move || {
            let s = Session::open(&path, None, &config::cache_dir(), Provider::default()).map_err(|e| format!("打不开这份 PDF：{e}"))?;
            meta::look_up(&s, &id)
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = answer.recv().await.unwrap_or_else(|_| Err("查询时出错".into()));
            let _ = this.update_in(cx, |f, window, cx| {
                f.asking = false;
                f.said = match done {
                    Ok((m, same)) => {
                        f.fill(Meta { hash: f.paper.hash.clone(), ..m }, window, cx);
                        if same {
                            Said::Good("查到了，和这份 PDF 的标题一致")
                        } else {
                            Said::Bad("查到的标题在这份 PDF 的首页上没有找到，请确认是同一篇再保存".into())
                        }
                    }
                    Err(e) => Said::Bad(e),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.read(cx) else {
            self.said = Said::Bad("看不懂这个编号，请改正或清空后再保存".into());
            return cx.notify();
        };
        window.close_dialog(cx);
        Shell::confirm(m, window, cx);
    }
}

/// 标签在左、控件在右的一行。
fn field(label: &'static str, control: impl IntoElement) -> Div {
    h_flex().gap_3().items_start().child(h_flex().w(px(48.0)).h(px(32.0)).flex_shrink_0().text_sm().child(label)).child(div().flex_1().min_w_0().child(control))
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning, danger, success) = (theme.muted_foreground, theme.warning, theme.danger, theme.success);
        let (text, color) = match (&self.said, self.base.state) {
            (Said::Good(t), _) => (t.to_string(), success),
            (Said::Bad(t), _) => (t.clone(), danger),
            (_, State::Verified) => ("已核实：登记机构的记录和首页一致".into(), success),
            (_, State::Manual) => ("你确认过的内容，不会再自动改动".into(), muted),
            (_, State::Pending) if self.base.retry => ("待确认：还没有联网核对，下次打开这篇时再查".into(), warning),
            (_, State::Pending) => ("待确认：来自 PDF 自身，可能不全或有误，请核对后保存".into(), warning),
            (_, State::Unknown) => ("没有认出文献信息。可以粘贴编号查询，或者手动填写".into(), muted),
        };
        let [year, volume, issue, pages] = &self.numbers;
        let number =
            |label: &'static str, input: &Entity<InputState>| h_flex().flex_1().min_w_0().gap_2().child(div().flex_shrink_0().text_sm().child(label)).child(Input::new(input));
        v_flex()
            .gap_3()
            .child(div().text_xs().text_color(color).child(text))
            .child(field(
                "编号",
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.id)))
                    .child(Button::new("ask").outline().label("查询").loading(self.asking).disabled(self.asking).on_click(cx.listener(|f, _, window, cx| f.ask(window, cx)))),
            ))
            .child(field("标题", Input::new(&self.title)))
            .child(field("作者", Textarea::new(&self.authors).h(px(92.0))))
            .child(field("刊物", Input::new(&self.venue)))
            .child(field("年份", h_flex().gap_3().child(div().w(px(80.0)).child(Input::new(year))).child(number("卷", volume)).child(number("期", issue))))
            .child(field("页码", Input::new(pages)))
            .child(
                h_flex()
                    .pt_1()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("cancel").ghost().label("取消").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("save").primary().label("保存").disabled(self.asking).on_click(cx.listener(|f, _, window, cx| f.save(window, cx)))),
            )
    }
}
