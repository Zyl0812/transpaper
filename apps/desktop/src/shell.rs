//! 窗口外壳：标签、工具栏、目录与搜索抽屉、首页。

mod home;
mod mark;
mod panels;
mod side;

use crate::doc_view::{Book, Columns, DocView, Refs, Shelf, Side, State};
use crate::ocr_models::{self, State as Models};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Selectable, Sizable, TitleBar, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, ExternalPaths, Global, MouseButton, PathPromptOptions, SharedString, WeakEntity, Window, actions, div, px};
use std::path::{Path, PathBuf};
use transpaper_engine::provider::Failure;
use transpaper_engine::session::Status;
use transpaper_library::config::Config;
use transpaper_library::meta::{Meta, Metas};
use transpaper_library::notebook::Notebook;
use transpaper_library::papers::Papers;

actions!(reader, [Open, CloseTab, Search, Settings, ZoomIn, ZoomOut, FitWidth, Copy, NextHit, PrevHit]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawer {
    Outline,
    Find,
    Notes,
    Words,
}

pub struct Shell {
    docs: Vec<Entity<DocView>>,
    active: usize,
    /// 开着文档时回到了首页。
    away: bool,
    home: home::Home,
    peek: side::Peek,
    drawer: Option<Drawer>,
    find: Entity<InputState>,
    focus: gpui_kit::FocusHandle,
}

/// 整个应用只有一份的东西。
struct Shared {
    config: Config,
    shell: WeakEntity<Shell>,
}

impl Global for Shared {}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Shell {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("在文档中搜索"));
        cx.subscribe_in(&find, window, |s, input, e: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { shift, .. } = e
                && let Some(doc) = s.doc()
            {
                let query = input.read(cx).value();
                // 同一个词再按回车就跳到下一处。
                doc.update(cx, |d, cx| if d.find.query == query.trim() { d.step_hit(!shift, cx) } else { d.search(&query, cx) });
            }
        })
        .detach();
        cx.set_global(Book(Notebook::open()));
        cx.set_global(Shared { config: Config::load(), shell: cx.weak_entity() });
        cx.set_global(Shelf(Papers::open()));
        cx.set_global(Refs(Metas::open()));
        ocr_models::init(cx);
        let home = home::Home::new(window, cx);
        let mut s = Shell { docs: Vec::new(), active: 0, away: false, home, peek: Default::default(), drawer: None, find, focus: cx.focus_handle() };
        // 关窗口时文档不会逐个关闭，在这里记下各自读到哪了。
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = shell.update(cx, |s, cx| s.docs.iter().for_each(|d| d.update(cx, |d, cx| d.leave(cx))));
            true
        });
        s.import(cx);
        s.survey(cx);
        s
    }

    pub fn config(cx: &App) -> &Config {
        &cx.global::<Shared>().config
    }

    /// 保存设置，所有打开的文档换用新模型和新底色；自动翻译从下一份打开的文档起生效。
    pub fn save(cx: &mut App, change: impl FnOnce(&mut Config)) {
        let g = cx.global_mut::<Shared>();
        change(&mut g.config);
        g.config.save();
        let shell = g.shell.clone();
        let _ = shell.update(cx, |s, cx| {
            for d in s.docs.clone() {
                Self::refresh(&d, cx);
                d.update(cx, |d, cx| d.mark(cx));
            }
            // 换了模型，进度要重新算。
            s.survey(cx);
            cx.notify();
        });
    }

    /// 存用户确认过的文献信息；列表和标签上的名字跟着变。
    pub fn confirm(m: Meta, window: &mut Window, cx: &mut App) {
        let (hash, title) = (m.hash.clone(), m.title.clone());
        if let Err(e) = cx.update_global(|r: &mut Refs, _| r.0.confirm(m)) {
            return window.push_notification(Notification::error(format!("保存失败：{e}")), cx);
        }
        if !title.is_empty() {
            Shelf::change(cx, |b| b.named(&hash, &title));
            let shell = cx.global::<Shared>().shell.clone();
            let _ = shell.update(cx, |s, cx| {
                for d in s.docs.iter().filter(|d| d.read(cx).session().is_some_and(|s| s.hash() == hash)).cloned().collect::<Vec<_>>() {
                    d.update(cx, |d, cx| d.rename(&title, cx));
                }
            });
        }
        cx.refresh_windows();
    }

    /// 识别模型装好了，开着的扫描件重新识别。
    pub fn rescan(cx: &mut App) {
        let shell = cx.global::<Shared>().shell.clone();
        let _ = shell.update(cx, |s, cx| {
            for d in &s.docs {
                if let Some(s) = d.read(cx).session() {
                    s.rescan();
                }
            }
        });
    }

    fn flip_fold(cx: &mut App) {
        let config = &mut cx.global_mut::<Shared>().config;
        config.side_folded = !config.side_folded;
        config.save();
    }

    /// 双栏对照在左右排和上下排之间切换；记在设置里，所有文档一起变。
    fn flip_stacked(cx: &mut Context<Self>) {
        let config = &mut cx.global_mut::<Shared>().config;
        config.stacked = !config.stacked;
        config.save();
        cx.notify();
    }

    /// 离开正在看的文档之前，记下读到哪了。
    fn park(&self, cx: &mut Context<Self>) {
        self.with(cx, |d, cx| d.leave(cx));
    }

    fn forget(path: &Path, cx: &mut App) {
        cx.global_mut::<Shared>().config.forget(path);
    }

    /// 命令行或 agent 改了批注、生词本。
    pub fn reload(cx: &mut App) {
        cx.update_global(|b: &mut Book, _| b.0.refresh());
    }

    /// 命令行指定的页码，从 1 开始；翻的是刚打开的那份。
    pub fn go_to(&mut self, page: &str, cx: &mut Context<Self>) {
        if let Some(p) = page.parse::<usize>().ok().and_then(|p| p.checked_sub(1)) {
            self.with(cx, |d, cx| d.go_to(p, None, cx));
        }
    }

    fn refresh(doc: &Entity<DocView>, cx: &mut Context<Self>) {
        let p = Self::config(cx).provider.clone();
        doc.update(cx, |d, cx| {
            if let Some(s) = d.session() {
                s.set_provider(p);
            }
            d.want();
            cx.notify();
        });
    }

    /// 正在看的文档；在首页时没有。
    pub fn doc(&self) -> Option<Entity<DocView>> {
        self.docs.get(self.active).filter(|_| !self.away).cloned()
    }

    pub fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(i) = self.docs.iter().position(|d| d.read(cx).path == path) {
            return self.activate(i, window, cx);
        }
        cx.global_mut::<Shared>().config.opened(&path);
        let (provider, auto) = (Self::config(cx).provider.clone(), Self::config(cx).auto_translate);
        let doc = cx.new(|cx| DocView::new(&path, provider, auto, cx));
        cx.observe(&doc, |_, _, cx| cx.notify()).detach();
        self.docs.push(doc);
        self.activate(self.docs.len() - 1, window, cx);
    }

    /// 浏览器交来的在线 PDF：下载后打开。
    pub fn open_url(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::info(format!("正在下载 {url}")), cx);
        let file = crate::doc_view::blocking("download", move || crate::link::fetch(&url));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(done) = file.recv().await else { return };
            let _ = this.update_in(cx, |s, window, cx| {
                window.clear_notifications(cx);
                match done {
                    Ok(path) => s.open(path, window, cx),
                    Err(e) => window.push_notification(Notification::error(e), cx),
                }
            });
        })
        .detach();
    }

    fn activate(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.park(cx);
        if let Some(d) = self.docs.get(i) {
            (self.active, self.away) = (i, false);
            window.focus(&gpui_kit::Focusable::focus_handle(d.read(cx), cx), cx);
            d.read(cx).want();
            cx.notify();
        }
    }

    fn close(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.docs.len() {
            return;
        }
        self.docs.remove(i).update(cx, |d, cx| d.close(window, cx));
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.docs.is_empty() {
            self.away = false;
            window.focus(&self.focus, cx);
        }
        if self.at_home() {
            self.survey(cx);
        }
        cx.notify();
    }

    fn reorder(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from < self.docs.len() {
            let d = self.docs.remove(from);
            let to = to.min(self.docs.len());
            self.docs.insert(to, d);
            self.active = to;
            cx.notify();
        }
    }

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("打开 PDF".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let _ = this.update_in(cx, |s, window, cx| paths.into_iter().filter(|p| is_pdf(p)).for_each(|p| s.open(p, window, cx)));
        })
        .detach();
    }

    fn toggle(&mut self, d: Drawer, window: &mut Window, cx: &mut Context<Self>) {
        self.drawer = if self.drawer == Some(d) { None } else { Some(d) };
        if self.drawer == Some(Drawer::Find) {
            self.find.update(cx, |f, cx| f.focus(window, cx));
        }
        cx.notify();
    }

    fn with(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut DocView, &mut Context<DocView>)) {
        if let Some(d) = self.doc() {
            d.update(cx, f);
        }
    }

    // ---- 画 ----

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.docs.iter().enumerate().map(|(i, d)| {
            let close = Button::new(("close", i)).ghost().xsmall().icon(IconName::Close).tooltip("关闭").on_click(cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.close(i, window, cx);
            }));
            Tab::new().label(d.read(cx).name.clone()).suffix(div().pr_1().child(close))
        });
        TabBar::new("tabs")
            .when(!self.at_home(), |t| t.selected_index(self.active))
            .max_width(px(220.0))
            .children(tabs.collect::<Vec<_>>())
            .suffix(
                h_flex().px_1().child(
                    Button::new("open")
                        .ghost()
                        .small()
                        .icon(IconName::Plus)
                        .tooltip("首页：打开论文")
                        .selected(self.at_home())
                        .on_click(cx.listener(|s, _, window, cx| s.go_home(window, cx))),
                ),
            )
            .on_click(cx.listener(|s, i: &usize, window, cx| s.activate(*i, window, cx)))
            .on_reorder({
                let this = cx.entity();
                move |from, to, _, cx| this.update(cx, |s, cx| s.reorder(from, to, cx))
            })
    }

    fn toolbar(&self, doc: &Entity<DocView>, cx: &mut Context<Self>) -> impl IntoElement {
        let d = doc.read(cx);
        let (page, pages, zoom, columns) = (d.cam.current() + 1, d.cam.len(), d.cam.zoom, d.columns);
        let fit = d.cam.fit;
        let muted = cx.theme().muted_foreground;
        fn button(id: &'static str, icon: impl Into<Icon>, tip: &'static str) -> Button {
            Button::new(id).ghost().small().icon(icon).tooltip(tip)
        }
        let column = |id: &'static str, icon: IconName, tip: &'static str, c: Columns, cx: &mut Context<Self>| {
            button(id, icon, tip).selected(columns == c).on_click(cx.listener(move |s, _, _, cx| s.with(cx, |d, cx| d.set_columns(c, cx))))
        };
        let stacked = Self::config(cx).stacked;
        let icon = if stacked { Icon::default().data(include_bytes!("../icons/rows-2.svg")) } else { IconName::BookOpen.into() };
        let tip = match (columns == Columns::Both, stacked) {
            (false, _) => "双栏对照（翻译看到的页）",
            (true, false) => "双栏对照：左右排，再点改为上下排",
            (true, true) => "双栏对照：上下排，再点改为左右排",
        };
        let both = button("both", icon, tip)
            .selected(columns == Columns::Both)
            .on_click(cx.listener(move |s, _, _, cx| if columns == Columns::Both { Self::flip_stacked(cx) } else { s.with(cx, |d, cx| d.set_columns(Columns::Both, cx)) }));
        let label = |t: String| div().text_sm().text_color(muted).px_1().child(t);
        h_flex()
            .h(px(40.0))
            .px_2()
            .gap_0p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                button("outline", IconName::Menu, "目录")
                    .selected(self.drawer == Some(Drawer::Outline))
                    .on_click(cx.listener(|s, _, window, cx| s.toggle(Drawer::Outline, window, cx))),
            )
            .child(
                button("search", IconName::Search, "搜索（Ctrl+F）")
                    .selected(self.drawer == Some(Drawer::Find))
                    .on_click(cx.listener(|s, _, window, cx| s.toggle(Drawer::Find, window, cx))),
            )
            .child(
                button("notes", Icon::default().data(include_bytes!("../icons/highlighter.svg")), "高亮与批注")
                    .selected(self.drawer == Some(Drawer::Notes))
                    .on_click(cx.listener(|s, _, window, cx| s.toggle(Drawer::Notes, window, cx))),
            )
            .child(
                button("words", Icon::default().data(include_bytes!("../icons/book-marked.svg")), "生词本")
                    .selected(self.drawer == Some(Drawer::Words))
                    .on_click(cx.listener(|s, _, window, cx| s.toggle(Drawer::Words, window, cx))),
            )
            .child(label(if pages > 0 { format!("{page} / {pages}") } else { String::new() }))
            .child(button("zoom-out", IconName::Minus, "缩小（Ctrl+-）").on_click(cx.listener(|s, _, _, cx| s.with(cx, |d, cx| d.zoom_step(false, cx)))))
            .child(label(format!("{:.0}%", zoom * 100.0)))
            .child(button("zoom-in", IconName::Plus, "放大（Ctrl+=）").on_click(cx.listener(|s, _, _, cx| s.with(cx, |d, cx| d.zoom_step(true, cx)))))
            .child(button("fit", IconName::Maximize, "适合栏宽（Ctrl+0）").selected(fit).on_click(cx.listener(|s, _, _, cx| s.with(cx, DocView::fit_width))))
            .child(div().flex_1())
            .children(self.status(doc, cx))
            .child(column("only-left", IconName::PanelLeft, "只看原文", Columns::Only(Side::Left), cx))
            .child(both)
            .child(column("only-right", IconName::PanelRight, "只看译文", Columns::Only(Side::Right), cx))
            .child(button("settings", IconName::Settings, "设置（Ctrl+,）").on_click(|_, window, cx| crate::settings::open(window, cx)))
    }

    /// 当前页翻译到哪了。
    fn status(&self, doc: &Entity<DocView>, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let reading = !doc.read(cx).shows(Side::Right);
        let (text, color, action): (SharedString, _, Option<Button>) = match doc.read(cx).status()? {
            // 只看原文时不提翻译的事。
            Status::Waiting | Status::Working(..) | Status::Failed(_) if reading => return None,
            Status::Waiting => ("正在分析版面……".into(), muted, None),
            Status::Recognizing => ("扫描页，正在识别文字……".into(), muted, None),
            Status::Working(done, all) => (format!("翻译中 {done} / {all} 段").into(), muted, None),
            Status::Done | Status::Cut | Status::Empty { scan: false } => return None,
            Status::Empty { scan: true } => {
                let get = |label: String| Some(Button::new("ocr").label(label).on_click(|_, _, cx| ocr_models::start(cx)));
                match ocr_models::state(cx) {
                    Models::Ready => ("扫描页，没有认出文字".into(), muted, None),
                    Models::Missing => ("扫描页，需要识别模型才能选字和翻译".into(), muted, get(format!("下载（{}）", ocr_models::size()))),
                    Models::Downloading(n) => (format!("正在下载识别模型 {n}%").into(), muted, None),
                    Models::Failed(e) => (e.into(), danger, get("重试".into())),
                }
            }
            Status::Failed(Failure::Unconfigured) => {
                ("还没有配置翻译模型".into(), muted, Some(Button::new("setup").label("配置").on_click(|_, window, cx| crate::settings::open(window, cx))))
            }
            Status::Failed(f) => (
                f.to_string().into(),
                danger,
                Some(Button::new("retry").label("重试").on_click(cx.listener(|s, _, _, cx| {
                    if let Some(d) = s.doc() {
                        Self::refresh(&d, cx)
                    }
                }))),
            ),
        };
        Some(h_flex().gap_2().px_2().min_w_0().child(div().text_sm().text_color(color).truncate().max_w(px(420.0)).child(text)).children(action.map(|b| b.xsmall().outline())))
    }

    fn outline(&self, doc: &Entity<DocView>, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme();
        let (muted, hover, on) = (theme.muted_foreground, theme.accent, theme.secondary);
        let d = doc.read(cx);
        if d.outline.is_empty() {
            return div().p_4().text_sm().text_color(muted).child("这份文档没有目录").into_any_element();
        }
        let here = d.cam.current();
        let current = d.outline.iter().rposition(|r| r.page <= here);
        let rows: Vec<_> = d
            .outline
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let (page, top) = (r.page, r.top);
                h_flex()
                    .id(("toc", i))
                    .w_full()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .pl(px(8.0 + 12.0 * r.depth as f32))
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(hover))
                    .when(current == Some(i), |s| s.bg(on))
                    .child(div().flex_1().min_w_0().truncate().child(r.title.clone()))
                    .child(div().text_xs().text_color(muted).child((page + 1).to_string()))
                    .on_click(cx.listener(move |s, _, _, cx| s.with(cx, |d, cx| d.go_to(page, top, cx))))
            })
            .collect();
        v_flex().id("toc-list").size_full().p_2().gap_0p5().overflow_y_scroll().children(rows).into_any_element()
    }

    fn finder(&self, doc: &Entity<DocView>, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let both = doc.read(cx).shows(Side::Right);
        let f = &doc.read(cx).find;
        let state = match f.current {
            _ if f.query.is_empty() && !both => "回车搜索。".to_string(),
            _ if f.query.is_empty() => "回车搜索。查中文搜译文，查英文搜原文。".to_string(),
            Some(i) => format!("第 {} 处，共 {} 处{}", i + 1, f.hits.len(), if f.done { "" } else { "……" }),
            None if f.done => "没有找到".into(),
            None => "正在搜索……".into(),
        };
        v_flex()
            .p_3()
            .gap_2()
            .child(Input::new(&self.find).cleanable(true))
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().text_xs().text_color(cx.theme().muted_foreground).child(state))
                    .child(
                        Button::new("prev")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronUp)
                            .tooltip("上一处（Shift+F3）")
                            .on_click(cx.listener(|s, _, _, cx| s.with(cx, |d, cx| d.step_hit(false, cx)))),
                    )
                    .child(
                        Button::new("next")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown)
                            .tooltip("下一处（F3）")
                            .on_click(cx.listener(|s, _, _, cx| s.with(cx, |d, cx| d.step_hit(true, cx)))),
                    ),
            )
            .into_any_element()
    }

    /// 标题栏里的内容：横排的标签，或者标签在侧栏时正在看的论文名；首页自己有大标题，这里空着。
    fn title(&self, side: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if self.docs.is_empty() {
            return div().into_any_element();
        }
        // 标签和按钮在标题栏的拖动区里：按下若不拦住，系统会当成拖窗口，收不到松开，点击就没反应。
        let still = |e: gpui_kit::AnyElement| div().min_w_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(e);
        // 外层宽度从 0 撑开：标签再多也只在里面滚动，不会把窗口按钮挤出去；右边留一截空白用来拖窗口。
        let bar = h_flex().flex_1().w_0().pr(px(40.0));
        if !side {
            return bar.child(still(self.tabs(cx).into_any_element())).into_any_element();
        }
        let folded = Self::config(cx).side_folded;
        let (icon, tip) = if folded { (IconName::PanelLeftOpen, "展开侧边栏") } else { (IconName::PanelLeftClose, "收起侧边栏") };
        let fold = Button::new("fold").ghost().small().icon(icon).tooltip(tip).on_click(cx.listener(|s, _, _, cx| s.fold(cx)));
        let name = self.doc().map(|d| div().min_w_0().text_sm().text_color(cx.theme().muted_foreground).truncate().child(d.read(cx).name.clone()));
        bar.gap_2().child(still(fold.into_any_element())).children(name).into_any_element()
    }
}

fn is_pdf(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.doc();
        let side = Self::config(cx).side_tabs && !self.docs.is_empty();
        let folded = Self::config(cx).side_folded;
        let title = self.title(side, cx);
        let main = match &doc {
            None => self.start(cx),
            Some(d) => {
                let ready = matches!(d.read(cx).state, State::Ready(_));
                let drawer = self.drawer.filter(|_| ready).map(|x| {
                    let body = match x {
                        Drawer::Outline => self.outline(d, cx),
                        Drawer::Find => self.finder(d, cx),
                        Drawer::Notes => self.notes(d, cx),
                        Drawer::Words => self.words(cx),
                    };
                    div().w(px(260.0)).h_full().flex_shrink_0().border_r_1().border_color(cx.theme().border).child(body)
                });
                v_flex()
                    .size_full()
                    .min_h_0()
                    .child(self.toolbar(d, cx))
                    .child(h_flex().flex_1().min_h_0().w_full().items_start().children(drawer).child(div().flex_1().h_full().min_w_0().child(d.clone())))
                    .into_any_element()
            }
        };
        v_flex()
            .id("shell")
            .key_context("Reader")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|s, _: &Open, window, cx| s.pick_files(window, cx)))
            .on_action(cx.listener(|s, _: &CloseTab, window, cx| {
                if !s.at_home() {
                    s.close(s.active, window, cx)
                }
            }))
            .on_action(cx.listener(|s, _: &Search, window, cx| {
                if s.at_home() {
                    return s.search_home(window, cx);
                }
                s.drawer = None;
                s.toggle(Drawer::Find, window, cx);
            }))
            .on_action(|_: &Settings, window, cx| crate::settings::open(window, cx))
            .on_action(cx.listener(|s, _: &ZoomIn, _, cx| s.with(cx, |d, cx| d.zoom_step(true, cx))))
            .on_action(cx.listener(|s, _: &ZoomOut, _, cx| s.with(cx, |d, cx| d.zoom_step(false, cx))))
            .on_action(cx.listener(|s, _: &FitWidth, _, cx| s.with(cx, DocView::fit_width)))
            .on_action(cx.listener(|s, _: &NextHit, _, cx| s.with(cx, |d, cx| d.step_hit(true, cx))))
            .on_action(cx.listener(|s, _: &PrevHit, _, cx| s.with(cx, |d, cx| d.step_hit(false, cx))))
            .on_action(cx.listener(|s, _: &Copy, _, cx| s.with(cx, |d, cx| d.copy(cx))))
            .on_drop(cx.listener(|s, files: &ExternalPaths, window, cx| {
                for p in files.paths().iter().filter(|p| is_pdf(p)) {
                    s.open(p.clone(), window, cx);
                }
            }))
            .child(TitleBar::new().child(title))
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_start()
                    .when(side, |s| s.pl(px(Self::side_width(folded))))
                    .child(div().flex_1().h_full().min_w_0().child(main))
                    // 画在正文后面：收起后浮出来时要盖住正文。
                    .children(side.then(|| self.side(folded, cx))),
            )
    }
}
