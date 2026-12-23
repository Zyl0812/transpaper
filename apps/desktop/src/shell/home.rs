//! 首页：接着读上次那篇；打开过的论文各自读了多少、译了多少。

mod parts;

use super::Shell;
use crate::doc_view::{Refs, Shelf, blocking};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Window, div, px, uniform_list};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use transpaper_engine::progress::{self, Progress};
use transpaper_engine::provider::Provider;
use transpaper_engine::session::Session;
use transpaper_library::meta::Meta;
use transpaper_library::papers::{Paper, Papers};
use transpaper_library::{brand, config};

const WIDTH: f32 = 960.0;
/// 首页开着时隔多久看一次后台的翻译进度。
const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    None,
    Part,
    Done,
}

impl Filter {
    const ALL: [Filter; 4] = [Filter::All, Filter::None, Filter::Part, Filter::Done];

    fn name(self) -> &'static str {
        ["全部", "未翻译", "部分翻译", "已完成"][self as usize]
    }

    fn keeps(self, p: Progress) -> bool {
        match self {
            Filter::All => true,
            Filter::None => p == Progress::None,
            Filter::Part => matches!(p, Progress::Part(_)),
            Filter::Done => p == Progress::Done,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Found {
    progress: Progress,
    /// 文件被移走或删掉了。
    missing: bool,
}

pub(super) struct Home {
    query: Entity<InputState>,
    filter: Filter,
    /// 按内容哈希；还没算出来的论文不在里面。
    found: HashMap<String, Found>,
    /// 上一轮刷新还在进行时，新的一轮接替它。
    round: u64,
}

#[derive(Clone)]
struct Row {
    paper: Paper,
    meta: Option<Meta>,
    found: Option<Found>,
    open: bool,
}

impl Home {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Home {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索标题、作者或文件名"));
        cx.subscribe(&query, |_, _, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        })
        .detach();
        Home { query, filter: Filter::All, found: HashMap::new(), round: 0 }
    }
}

impl Shell {
    /// 正在看首页：点了加号，或者一份文档都没开。
    pub(super) fn at_home(&self) -> bool {
        self.away || self.docs.is_empty()
    }

    pub(super) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.park(cx);
        self.away = true;
        window.focus(&self.focus, cx);
        self.survey(cx);
        cx.notify();
    }

    pub(super) fn search_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.query.update(cx, |q, cx| q.focus(window, cx));
    }

    /// 在后台算每篇的进度；首页开着、又有文档在翻译时，过一会儿再算一次。
    pub(super) fn survey(&mut self, cx: &mut Context<Self>) {
        self.home.round += 1;
        let round = self.home.round;
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((papers, model))) = this.update(cx, |s, cx| {
                    let current = s.home.round == round && s.at_home();
                    current.then(|| (cx.global::<Shelf>().0.list(), Self::config(cx).provider.model.clone()))
                }) else {
                    return;
                };
                let done = blocking("progress", move || {
                    let root = config::cache_dir();
                    let look = |p: Paper| (p.hash.clone(), Found { progress: progress::of(&root, &p.hash, &model, p.pages), missing: !p.path.is_file() });
                    papers.into_iter().map(look).collect::<HashMap<_, _>>()
                });
                let Ok(found) = done.recv().await else { return };
                let again = this.update(cx, |s, cx| {
                    if s.home.found != found {
                        s.home.found = found;
                        cx.notify();
                    }
                    s.docs.iter().any(|d| d.read(cx).translating())
                });
                if !again.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        })
        .detach();
    }

    /// 第一次用带列表的版本：把旧的“最近打开”导进来。
    pub(super) fn import(&self, cx: &mut Context<Self>) {
        let recent = Self::config(cx).recent.clone();
        if !Papers::fresh() || recent.is_empty() {
            return;
        }
        let read = blocking("import", move || {
            // 先导最早的：没有打开时间，靠加入的先后排序。
            let read = |path: PathBuf| {
                let s = Session::open(&path, None, &config::cache_dir(), Provider::default()).ok()?;
                Some(Paper { hash: s.hash().into(), title: s.title().unwrap_or_default(), pages: s.left().page_count(), path, ..Default::default() })
            };
            recent.into_iter().rev().filter_map(read).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let Ok(papers) = read.recv().await else { return };
            let _ = this.update(cx, |s, cx| {
                Shelf::change(cx, |b| papers.into_iter().try_for_each(|p| b.import(p)));
                s.survey(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_paper(&mut self, p: &Paper, window: &mut Window, cx: &mut Context<Self>) {
        if p.path.is_file() {
            self.open(p.path.clone(), window, cx);
        } else {
            window.push_notification(Notification::warning(format!("找不到文件：{}。移动过的话，重新打开一次就会更新位置。", p.path.display())), cx);
            self.survey(cx);
        }
    }

    fn remove_paper(&mut self, p: &Paper, cx: &mut Context<Self>) {
        Shelf::change(cx, |b| b.remove(&p.hash));
        Self::forget(&p.path, cx);
        cx.notify();
    }

    pub(super) fn start(&self, cx: &mut Context<Self>) -> AnyElement {
        let papers = cx.global::<Shelf>().0.list();
        if papers.is_empty() {
            return self.welcome(cx).into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let query = self.home.query.read(cx).value().trim().to_lowercase();
        let found = |p: &Paper| self.home.found.get(&p.hash).copied();
        let progress = |p: &Paper| found(p).map(|f| f.progress).unwrap_or_default();
        let count = |f: Filter| papers.iter().filter(|p| f.keeps(progress(p))).count();
        let filter = parts::filters(self.home.filter, count, cx);
        let open = |hash: &str| self.docs.iter().any(|d| d.read(cx).session().is_some_and(|s| s.hash() == hash));
        let meta = |p: &Paper| cx.global::<Refs>().0.get(&p.hash).cloned();
        let row = |paper: Paper| Row { found: found(&paper), meta: meta(&paper), open: open(&paper.hash), paper };
        // 继续阅读：最近打开、还没读完的那篇；都读完了就是最近打开的那篇。文件不见的不算，也不跟着搜索和筛选变。
        let here = |p: &&Paper| !found(p).is_some_and(|f| f.missing);
        let last = papers.iter().filter(here).find(|p| p.page > 0 && p.read() < 100).or_else(|| papers.iter().find(here)).cloned().map(row);
        let rows: Rc<[Row]> = papers
            .into_iter()
            .filter(|p| self.home.filter.keeps(progress(p)))
            .filter(|p| {
                let named = |p: &Paper| p.title.to_lowercase().contains(&query) || p.file_name().to_lowercase().contains(&query);
                query.is_empty() || named(p) || cx.global::<Refs>().0.get(&p.hash).is_some_and(|m| m.mentions(&query))
            })
            .map(row)
            .collect();
        let shell = cx.entity();
        // 侧栏标签占掉的宽度：行里放不放得下进度条，看的是剩下的地方。
        let config = Self::config(cx);
        let side = if config.side_tabs && !self.docs.is_empty() { Self::side_width(config.side_folded) } else { 0.0 };
        let list = if rows.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .pt(px(64.0))
                .gap_3()
                .text_sm()
                .text_color(muted)
                .child(Icon::new(IconName::Search).size(px(28.0)))
                .child("没有符合条件的论文")
                .into_any_element()
        } else {
            let shell = shell.clone();
            uniform_list("papers", rows.len(), move |range, window, cx| {
                let room = parts::room(window, side);
                range.map(|i| parts::paper_row(i, &rows[i], room, &shell, cx)).collect::<Vec<_>>()
            })
            .flex_1()
            .w_full()
            .into_any_element()
        };
        let head = h_flex()
            .gap_3()
            .child(Icon::default().data(include_bytes!("../../icons/logo.svg")).size(px(36.0)))
            .child(div().flex_1().text_xl().font_semibold().child(brand::NAME))
            .child(settings_button(false))
            .child(open_button(cx));
        let search = Input::new(&self.home.query).small().cleanable(true).prefix(Icon::new(IconName::Search).small().text_color(muted));
        let tools = parts::Tools { filter, search, side };
        let body = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(WIDTH))
            .px_6()
            .pt_7()
            .child(head)
            .children(last.map(|row| div().pt_5().child(parts::Resume { row, side, shell })))
            .child(div().pt_3().child(tools))
            .child(list);
        v_flex().size_full().items_center().child(body).into_any_element()
    }

    /// 还没打开过任何论文。
    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, line, soft) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().muted);
        let configured = Self::config(cx).provider.configured();
        // 虚线框：拖进来也行。
        let drop = v_flex()
            .w_full()
            .items_center()
            .gap_3()
            .py_8()
            .rounded_lg()
            .border_1()
            .border_dashed()
            .border_color(line)
            .bg(soft.opacity(0.4))
            .child(h_flex().gap_2().child(open_button(cx)).child(settings_button(!configured)))
            .child(div().text_xs().text_color(muted).child("也可以把 PDF 拖进来"));
        v_flex().size_full().items_center().justify_center().child(
            v_flex()
                .w_full()
                .max_w(px(520.0))
                .px_6()
                .items_center()
                .child(Icon::default().data(include_bytes!("../../icons/logo.svg")).size(px(96.0)))
                .child(div().pt_4().text_xl().font_semibold().child("从第一篇论文开始"))
                .child(div().pt_2().pb_6().text_sm().text_color(muted).text_center().child("打开 PDF 即读；切到「双栏对照」，右栏显示保留版式的中文译文"))
                .child(drop)
                .child(div().pt_4().text_xs().text_color(muted).text_center().child(format!("打开过的论文会列在这里，关掉 {} 也不会丢。", brand::NAME))),
        )
    }
}

fn open_button(cx: &mut Context<Shell>) -> Button {
    Button::new("start-open").primary().icon(IconName::Plus).label("打开 PDF").on_click(cx.listener(|s, _, window, cx| s.pick_files(window, cx)))
}

fn settings_button(setup: bool) -> Button {
    let b = Button::new("start-setup").outline().icon(IconName::Settings).label(if setup { "配置翻译模型" } else { "设置" });
    b.on_click(|_, window, cx| crate::settings::open(window, cx))
}
