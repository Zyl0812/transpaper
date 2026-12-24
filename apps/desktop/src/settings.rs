//! 设置对话框：左边分类，右边是通用（界面和颜色）、翻译模型、阅读，和系统、浏览器的关联，以及关于。

use crate::doc_view::{SENTENCE, blocking, wash};
use crate::ocr_models::{self, State as Models};
use crate::shell::Shell;
use crate::update;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, StyledExt, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Hsla, Rgba, SharedString, Window, div, px, rgb, rgba};
use transpaper_engine::provider::Provider;
use transpaper_library::brand;

/// 常见服务的地址；模型名由用户自己填，写死了很快就过时。
const PRESETS: [(&str, &str); 4] =
    [("OpenAI", "https://api.openai.com/v1"), ("DeepSeek", "https://api.deepseek.com/v1"), ("Ollama", "http://localhost:11434/v1"), ("LM Studio", "http://localhost:1234/v1")];

/// 现成的悬停底色；都够淡，盖上去字仍是黑的。
const COLORS: [(&str, u32); 6] = [("琥珀", SENTENCE), ("黄", 0xfbf2cc), ("绿", 0xd6f0da), ("蓝", 0xd6e6fa), ("粉", 0xfadce6), ("灰", 0xe4e4e4)];

/// 各类设置一样高，切换时对话框不跳动。
const HEIGHT: f32 = 440.0;
/// 标题、底部按钮和对话框四周的留白。
const CHROME: f32 = 160.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    General,
    Model,
    Reading,
    System,
    About,
}

/// 检查更新的结果。
enum Update {
    Checking,
    Latest,
    Newer(String),
    Failed(String),
}

struct Form {
    pane: Pane,
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    parallel: Entity<InputState>,
    auto: bool,
    /// 联网核对文献信息。
    check: bool,
    side: bool,
    /// 侧栏收起时停上去就浮出来。
    hover: bool,
    /// 悬停句子时加底色。
    tint: bool,
    /// 悬停句子的底色。
    color: u32,
    custom: Entity<ColorPickerState>,
    base: Provider,
    testing: bool,
    result: Option<Result<String, String>>,
    update: Option<Update>,
}

/// 在当前窗口打开设置。
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let c = Shell::config(cx);
    let (p, auto, check, side, hover, tint) = (c.provider.clone(), c.auto_translate, !c.local_meta, c.side_tabs, c.side_hover, !c.plain_hover);
    let color = c.sentence_color.unwrap_or(SENTENCE);
    let form = cx.new(|cx| {
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://…/v1").default_value(p.base_url.clone()));
        // 手改地址时，上面选中的服务商跟着变。
        cx.observe(&url, |_, _, cx| cx.notify()).detach();
        let custom = cx.new(|cx| ColorPickerState::new(window, cx).default_value(rgb(color)));
        cx.subscribe(&custom, |f: &mut Form, _, e: &ColorPickerEvent, cx| {
            let ColorPickerEvent::Change(Some(c)) = e else { return };
            f.color = hex(*c);
            cx.notify();
        })
        .detach();
        Form {
            // 还没配模型时，多半就是来配它的。
            pane: if p.configured() { Pane::General } else { Pane::Model },
            url,
            model: cx.new(|cx| InputState::new(window, cx).placeholder("模型名，如 deepseek-chat、qwen3:8b").default_value(p.model.clone())),
            key: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("本地模型可留空").default_value(p.api_key.clone())),
            parallel: cx.new(|cx| InputState::new(window, cx).default_value(p.concurrency.to_string())),
            auto,
            check,
            side,
            hover,
            tint,
            color,
            custom,
            base: p,
            testing: false,
            result: None,
            update: None,
        }
    });
    window.open_dialog(cx, move |d, _, _| d.title("设置").w(px(720.0)).child(form.clone()));
}

impl Form {
    fn provider(&self, cx: &App) -> Provider {
        let text = |s: &Entity<InputState>| s.read(cx).value().trim().to_string();
        Provider {
            base_url: text(&self.url),
            model: text(&self.model),
            api_key: text(&self.key),
            concurrency: text(&self.parallel).parse().unwrap_or(self.base.concurrency).clamp(1, 32),
            ..self.base.clone()
        }
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        let p = self.provider(cx);
        (self.testing, self.result) = (true, None);
        let answer = blocking("test-model", move || p.ask("把用户的话译成简体中文，只输出译文。", "Attention is all you need."));
        cx.spawn(async move |this, cx| {
            let done = answer.recv().await;
            let _ = this.update(cx, |f: &mut Form, cx| {
                f.testing = false;
                f.result = done.ok().map(|r| r.map(|t| t.trim().chars().take(40).collect()).map_err(|e| e.to_string()));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        self.update = Some(Update::Checking);
        let answer = blocking("update", update::check);
        cx.spawn(async move |this, cx| {
            let done = answer.recv().await.unwrap_or_else(|_| Err("检查时出错".into()));
            let _ = this.update(cx, |f: &mut Form, cx| {
                f.update = Some(match done {
                    Ok(None) => Update::Latest,
                    Ok(Some(v)) => Update::Newer(v),
                    Err(e) => Update::Failed(e),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, on, muted) = (theme.accent, theme.secondary, theme.muted_foreground);
        let item = |pane: Pane, icon: IconName, label: &'static str, cx: &mut Context<Self>| {
            let here = self.pane == pane;
            h_flex()
                .id(label)
                .h(px(34.0))
                .px_2p5()
                .gap_2()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .when(here, |s| s.bg(on).font_medium())
                .child(Icon::new(icon).small().when(!here, |i| i.text_color(muted)))
                .child(label)
                .on_click(cx.listener(move |f, _, _, cx| {
                    f.pane = pane;
                    cx.notify();
                }))
        };
        v_flex()
            .w(px(160.0))
            .h_full()
            .flex_shrink_0()
            .pr_3()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(item(Pane::General, IconName::Settings2, "通用", cx))
            .child(item(Pane::Model, IconName::Bot, "翻译模型", cx))
            .child(item(Pane::Reading, IconName::BookOpen, "阅读", cx))
            .child(item(Pane::System, IconName::Globe, "系统与浏览器", cx))
            .child(item(Pane::About, IconName::Info, "关于", cx))
    }

    fn model(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let url = self.url.read(cx).value().trim().trim_end_matches('/').to_string();
        let presets = h_flex().gap_1p5().children(PRESETS.map(|(name, to)| {
            Button::new(name).small().outline().label(name).selected(url == to).on_click(cx.listener(move |f, _, window, cx| f.url.update(cx, |s, cx| s.set_value(to, window, cx))))
        }));
        let field = |label: &'static str, input: AnyElement| // 标签和输入框的第一行对齐，下面可以再有说明。
            h_flex().gap_3().items_start().child(h_flex().w(px(84.0)).h(px(32.0)).flex_shrink_0().text_sm().child(label)).child(v_flex().flex_1().min_w_0().min_h(px(32.0)).justify_center().child(input));
        let verdict = match (&self.testing, &self.result) {
            (true, _) => Some(("正在连接……".to_string(), muted)),
            (_, Some(Ok(t))) => Some((format!("连接正常，试译：{t}"), success)),
            (_, Some(Err(e))) => Some((e.clone(), danger)),
            _ => None,
        };
        let ready = self.provider(cx).configured();
        v_flex()
            .gap_3()
            .child(title("翻译模型", "支持所有 OpenAI 兼容接口，包括本机运行的模型。", cx))
            .child(field("服务商", presets.into_any_element()))
            .child(field("接口地址", Input::new(&self.url).into_any_element()))
            .child(field("模型", Input::new(&self.model).into_any_element()))
            .child(field(
                "API 密钥",
                v_flex()
                    .gap_1()
                    .child(Input::new(&self.key).mask_toggle())
                    .child(div().text_xs().text_color(muted).child("只存在本机，按当前 Windows 用户加密"))
                    .into_any_element(),
            ))
            .child(field(
                "同时请求数",
                h_flex()
                    .gap_2()
                    .child(div().w(px(72.0)).child(Input::new(&self.parallel)))
                    .child(div().text_xs().text_color(muted).child("越大翻得越快；提示限流时调小"))
                    .into_any_element(),
            ))
            .child(field(
                "",
                v_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        Button::new("test")
                            .small()
                            .outline()
                            .label("测试连接")
                            .loading(self.testing)
                            .disabled(self.testing || !ready)
                            .on_click(cx.listener(|f, _, _, cx| f.test(cx))),
                    )
                    .children(verdict.map(|(t, c)| div().text_xs().text_color(c).line_clamp(3).child(t)))
                    .into_any_element(),
            ))
            .into_any_element()
    }

    fn general(&self, cx: &mut Context<Self>) -> AnyElement {
        let hover = Switch::new("hover").accessibility_label("鼠标移到侧边栏时自动展开").checked(self.hover).on_change(cx.listener(|f, on: &bool, _, cx| {
            f.hover = *on;
            cx.notify();
        }));
        let places = h_flex().gap_3().child(self.layout(false, "顶部横栏", cx)).child(self.layout(true, "左侧边栏", cx));
        v_flex()
            .gap_3()
            .child(title("通用", "", cx))
            .child(line(cx).child(v_flex().gap_2().child(div().text_sm().child("标签位置")).child(places)))
            // 只对侧边栏有用。
            .children(self.side.then(|| row("鼠标移到侧边栏时自动展开", "只在侧边栏收起时有用；关闭时点标题栏左边的按钮展开和收起", hover, cx)))
            .child(self.tone(cx))
            .into_any_element()
    }

    /// 悬停底色：现成的几种、自选，和盖在字上的样子。
    fn tone(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (ring, line, muted) = (theme.primary, theme.border, theme.muted_foreground);
        let swatch = |(name, color): (&'static str, u32)| {
            let on = self.color == color;
            div()
                .id(name)
                .size(px(26.0))
                .rounded_full()
                .border_2()
                .border_color(if on { ring } else { line })
                .bg(rgb(color))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
                .on_click(cx.listener(move |f, _, window, cx| {
                    f.custom.update(cx, |s, cx| s.set_value(rgb(color), window, cx));
                    f.color = color;
                    cx.notify();
                }))
        };
        let swatches = COLORS.map(swatch);
        // 和页面上一样：白纸黑字，色块盖在字上面。
        let sample = |text: &'static str| {
            div().relative().px_1().text_sm().text_color(gpui_kit::black()).child(text).child(div().absolute().inset_0().rounded(px(2.0)).bg(rgba(wash(self.color))))
        };
        let tint = Switch::new("tint").accessibility_label("悬停句子时加底色").checked(self.tint).on_change(cx.listener(|f, on: &bool, _, cx| {
            f.tint = *on;
            cx.notify();
        }));
        let palette = self.tint.then(|| {
            h_flex()
                .gap_2()
                .children(swatches)
                .child(div().w(px(1.0)).h(px(18.0)).mx_1().bg(line))
                .child(ColorPicker::new(&self.custom).small().accessibility_label("自选悬停底色"))
                .child(div().text_xs().text_color(muted).child("自选"))
        });
        let preview = self.tint.then(|| {
            h_flex()
                .gap_3()
                .px_3()
                .py_2p5()
                .rounded_md()
                .border_1()
                .border_color(line)
                .bg(gpui_kit::white())
                .child(sample("Attention is all you need."))
                .child(sample("你只需要注意力。"))
        });
        v_flex()
            .gap_2()
            .child(row("悬停句子时加底色", "指针停在句子上时，标出两栏的对应句；选得太深会自动调淡，保证字看得清", tint, cx).border_b_0().pb_0())
            .children(palette)
            .children(preview)
    }

    fn reading(&self, cx: &mut Context<Self>) -> AnyElement {
        let auto = Switch::new("auto").accessibility_label("打开时自动翻译英文 PDF").checked(self.auto).on_change(cx.listener(|f, on: &bool, _, cx| {
            f.auto = *on;
            cx.notify();
        }));
        let check = Switch::new("check").accessibility_label("联网核对文献信息").checked(self.check).on_change(cx.listener(|f, on: &bool, _, cx| {
            f.check = *on;
            cx.notify();
        }));
        v_flex()
            .gap_3()
            .child(title("阅读", "", cx))
            .child(row("打开时自动翻译英文 PDF", "关闭时只显示原文，点工具栏的「双栏对照」再翻译", auto, cx))
            .child(row("联网核对文献信息", "打开论文时用上面印的 DOI 或 arXiv 编号查作者、年份等，只发送编号", check, cx))
            .into_any_element()
    }

    /// 标签位置的一个选项：画出窗口的样子，比文字好懂。
    fn layout(&self, side: bool, label: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let on = self.side == side;
        let (line, mark, tone, page) = (theme.border, theme.primary, theme.muted, theme.background);
        let tab = |first: bool| div().rounded_sm().bg(if first { mark } else { line });
        let picture = if side {
            h_flex()
                .size_full()
                .child(v_flex().w(px(44.0)).h_full().p_1p5().gap_1().border_r_1().border_color(line).children([true, false, false].map(|f| tab(f).w_full().h(px(6.0)))))
                .child(div().flex_1().h_full().bg(page))
        } else {
            v_flex()
                .size_full()
                .child(h_flex().w_full().h(px(16.0)).px_1p5().gap_1().border_b_1().border_color(line).children([true, false, false].map(|f| tab(f).w(px(28.0)).h(px(6.0)))))
                .child(div().flex_1().w_full().bg(page))
        };
        v_flex()
            .id(label)
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .child(div().w(px(168.0)).h(px(96.0)).rounded_md().overflow_hidden().border_2().border_color(if on { mark } else { line }).bg(tone).child(picture))
            .child(div().text_sm().when(on, |s| s.font_medium()).child(label))
            .on_click(cx.listener(move |f, _, _, cx| {
                f.side = side;
                cx.notify();
            }))
    }

    fn system(&self, cx: &mut Context<Self>) -> AnyElement {
        let default = crate::default_app::is_default();
        let open_with = Button::new("default").small().outline().label(if default { "已是默认" } else { "设为默认" }).disabled(default).on_click(|_, window, cx| {
            let note = match crate::default_app::register() {
                Ok(()) => {
                    cx.open_url(&crate::default_app::settings_page());
                    Notification::info(format!("请在打开的系统设置里，把 .pdf 的默认应用改成 {}。", brand::NAME))
                }
                Err(e) => Notification::error(e),
            };
            window.push_notification(note, cx);
        });
        let link = Button::new("link").small().outline().label("允许浏览器唤起").on_click(|_, window, cx| {
            let note = match crate::link::register() {
                Ok(()) => Notification::success("已登记。再到浏览器里加载 extension 目录里的扩展即可。"),
                Err(e) => Notification::error(e),
            };
            window.push_notification(note, cx);
        });
        let models = ocr_models::state(cx);
        let (label, hint) = match &models {
            Models::Missing => ("下载".to_string(), format!("让扫描件也能选字、查词和翻译。约 {}，下载后离线识别", ocr_models::size())),
            Models::Downloading(n) => (format!("下载中 {n}%"), "可以关掉设置，会在后台继续".into()),
            Models::Failed(e) => ("重试".into(), e.clone()),
            Models::Ready => ("已下载".into(), "扫描件会自动离线识别，中英文都支持".into()),
        };
        let idle = matches!(models, Models::Missing | Models::Failed(_));
        let scan = Button::new("ocr").small().outline().label(label).disabled(!idle).on_click(|_, _, cx| ocr_models::start(cx));
        v_flex()
            .gap_3()
            .child(title("系统与浏览器", "这里的操作立即生效，不用点保存。", cx))
            .child(row("默认 PDF 阅读器", "设好之后，双击 PDF 就用它打开", open_with, cx))
            .child(row("从浏览器打开", "配合浏览器扩展，在论文网页上一键打开 PDF", link, cx))
            .child(row("扫描件识别模型", hint, scan, cx))
            .into_any_element()
    }

    fn about(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, success, danger) = (theme.muted_foreground, theme.success, theme.danger);
        // 名字本身就是链接：产品名去项目页，作者名去 GitHub 主页。
        let link =
            |id: &'static str, text: String, url: &'static str| div().id(id).cursor_pointer().hover(|s| s.underline()).child(text).on_click(move |_, _, cx| cx.open_url(url));
        let head = h_flex().gap_3().pt_4().pb_3().child(Icon::default().data(include_bytes!("../icons/logo.svg")).size(px(52.0))).child(
            v_flex()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_baseline()
                        .child(link("home", brand::NAME.into(), update::HOME).text_lg().font_semibold())
                        .child(link("author", format!("@{}", update::AUTHOR), update::AUTHOR_PAGE).text_sm().text_color(muted)),
                )
                .child(div().text_xs().text_color(muted).child("双栏对照阅读英文论文，译文保留原版式")),
        );
        let checking = matches!(self.update, Some(Update::Checking));
        let (note, color) = match &self.update {
            None => (String::new(), muted),
            Some(Update::Checking) => ("正在检查……".into(), muted),
            Some(Update::Latest) => ("已经是最新版本".into(), success),
            Some(Update::Newer(v)) => (format!("有新版本 v{v}，下载安装程序后直接覆盖安装即可"), success),
            Some(Update::Failed(e)) => (e.clone(), danger),
        };
        let action = match &self.update {
            Some(Update::Newer(v)) => {
                let url = update::page(v);
                Button::new("download").small().primary().icon(IconName::ExternalLink).label("去下载").on_click(move |_, _, cx| cx.open_url(&url))
            }
            _ => Button::new("check").small().outline().label("检查更新").loading(checking).disabled(checking).on_click(cx.listener(|f, _, _, cx| f.check(cx))),
        };
        v_flex()
            .gap_3()
            .child(head)
            .child(
                line(cx)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().child(format!("当前版本 v{}", update::CURRENT)))
                            .children((!note.is_empty()).then(|| div().text_xs().text_color(color).line_clamp(3).child(note))),
                    )
                    .child(action),
            )
            .into_any_element()
    }
}

fn hex(c: Hsla) -> u32 {
    let c = Rgba::from(c);
    [c.r, c.g, c.b].into_iter().fold(0, |n, c| n << 8 | (c.clamp(0.0, 1.0) * 255.0).round() as u32)
}

fn title(text: &'static str, hint: &'static str, cx: &App) -> Div {
    v_flex().gap_0p5().pb_1().child(div().font_semibold().child(text)).children((!hint.is_empty()).then(|| div().text_xs().text_color(cx.theme().muted_foreground).child(hint)))
}

/// 带下划线的一行。
fn line(cx: &App) -> Div {
    h_flex().gap_4().pb_3().border_b_1().border_color(cx.theme().border)
}

/// 左边说明、右边控件的一行。
fn row(label: &'static str, hint: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    line(cx)
        .child(v_flex().flex_1().min_w_0().gap_0p5().child(div().text_sm().child(label)).child(div().text_xs().text_color(cx.theme().muted_foreground).child(hint.into())))
        .child(control)
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 窗口矮时内容区跟着变矮、自己滚动，底下的按钮始终看得见。
        let height = px(HEIGHT).min(window.viewport_size().height - px(CHROME)).max(px(160.0));
        let pane = match self.pane {
            Pane::General => self.general(cx),
            Pane::Model => self.model(cx),
            Pane::Reading => self.reading(cx),
            Pane::System => self.system(cx),
            Pane::About => self.about(cx),
        };
        v_flex()
            .gap_4()
            .child(h_flex().h(height).items_start().child(self.nav(cx)).child(div().id("pane").flex_1().min_w_0().h_full().pl_5().pr_1().overflow_y_scroll().child(pane)))
            .child(h_flex().gap_2().justify_end().child(Button::new("cancel").ghost().label("取消").on_click(|_, window, cx| window.close_dialog(cx))).child(
                Button::new("save").primary().label("保存").on_click(cx.listener(|f, _, window, cx| {
                    let (p, auto, check, side, hover, tint, color) = (f.provider(cx), f.auto, f.check, f.side, f.hover, f.tint, f.color);
                    window.close_dialog(cx);
                    Shell::save(cx, |c| {
                        c.provider = p;
                        (c.auto_translate, c.local_meta) = (auto, !check);
                        (c.side_tabs, c.side_hover) = (side, hover);
                        c.plain_hover = !tint;
                        c.sentence_color = (color != SENTENCE).then_some(color);
                    });
                })),
            ))
    }
}
