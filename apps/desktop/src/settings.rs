//! 设置对话框：翻译模型，以及和系统、浏览器的关联。

use crate::doc_view::blocking;
use crate::shell::Shell;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use transpaper_engine::provider::Provider;
use transpaper_library::brand;

/// 常见服务的地址；模型名由用户自己填，写死了很快就过时。
const PRESETS: [(&str, &str); 4] =
    [("OpenAI", "https://api.openai.com/v1"), ("DeepSeek", "https://api.deepseek.com/v1"), ("Ollama", "http://localhost:11434/v1"), ("LM Studio", "http://localhost:1234/v1")];

struct Form {
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    parallel: Entity<InputState>,
    auto: bool,
    base: Provider,
    testing: bool,
    result: Option<Result<String, String>>,
}

/// 在当前窗口打开设置。
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let (p, auto) = (Shell::config(cx).provider.clone(), Shell::config(cx).auto_translate);
    let form = cx.new(|cx| Form {
        url: cx.new(|cx| InputState::new(window, cx).placeholder("https://…/v1").default_value(p.base_url.clone())),
        model: cx.new(|cx| InputState::new(window, cx).placeholder("模型名，如 deepseek-chat、qwen3:8b").default_value(p.model.clone())),
        key: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("只存在本机，按当前 Windows 用户加密").default_value(p.api_key.clone())),
        parallel: cx.new(|cx| InputState::new(window, cx).default_value(p.concurrency.to_string())),
        auto,
        base: p,
        testing: false,
        result: None,
    });
    window.open_dialog(cx, move |d, _, _| d.title("设置").w(px(480.0)).child(form.clone()));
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
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let field = |label: &'static str, input: Input| v_flex().gap_1().child(div().text_sm().child(label)).child(input);
        let presets = h_flex().gap_1p5().children(PRESETS.map(|(name, url)| {
            Button::new(name).small().outline().label(name).on_click(cx.listener(move |f, _, window, cx| f.url.update(cx, |s, cx| s.set_value(url, window, cx))))
        }));
        let verdict = match (&self.testing, &self.result) {
            (true, _) => Some(("正在连接……".to_string(), muted)),
            (_, Some(Ok(t))) => Some((format!("连接正常，试译：{t}"), success)),
            (_, Some(Err(e))) => Some((e.clone(), danger)),
            _ => None,
        };
        let ready = self.provider(cx).configured();
        let default = crate::default_app::is_default();
        v_flex()
            .gap_3()
            .child(presets)
            .child(field("接口地址（OpenAI 兼容）", Input::new(&self.url)))
            .child(field("模型", Input::new(&self.model)))
            .child(field("API 密钥（本地模型可留空）", Input::new(&self.key).mask_toggle()))
            .child(field("同时请求数", Input::new(&self.parallel)))
            .children(verdict.map(|(t, c)| div().text_sm().text_color(c).child(t)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().text_sm().child("打开时自动翻译英文 PDF"))
                            .child(div().text_xs().text_color(muted).child("关闭时只显示原文，点工具栏的「双栏对照」再翻译")),
                    )
                    .child(Switch::new("auto").accessibility_label("打开时自动翻译英文 PDF").checked(self.auto).on_change(cx.listener(|f, on: &bool, _, cx| {
                        f.auto = *on;
                        cx.notify();
                    }))),
            )
            .child(h_flex().gap_2().child(div().flex_1().text_sm().text_color(muted).child(format!("双击 PDF 就用 {} 打开", brand::NAME))).child(
                Button::new("default").small().outline().label(if default { "已是默认" } else { "设为默认" }).disabled(default).on_click(|_, window, cx| {
                    let note = match crate::default_app::register() {
                        Ok(()) => {
                            cx.open_url(&crate::default_app::settings_page());
                            Notification::info(format!("请在打开的系统设置里，把 .pdf 的默认应用改成 {}。", brand::NAME))
                        }
                        Err(e) => Notification::error(e),
                    };
                    window.push_notification(note, cx);
                }),
            ))
            .child(h_flex().gap_2().child(div().flex_1().text_sm().text_color(muted).child("配合浏览器扩展，从网页一键打开 PDF")).child(
                Button::new("link").small().outline().label("允许浏览器唤起").on_click(|_, window, cx| {
                    let note = match crate::link::register() {
                        Ok(()) => Notification::success("已登记。再到浏览器里加载 extension 目录里的扩展即可。"),
                        Err(e) => Notification::error(e),
                    };
                    window.push_notification(note, cx);
                }),
            ))
            .child(
                h_flex()
                    .pt_2()
                    .gap_2()
                    .child(Button::new("test").outline().label("测试连接").disabled(self.testing || !ready).on_click(cx.listener(|f, _, _, cx| f.test(cx))))
                    .child(div().flex_1())
                    .child(Button::new("cancel").ghost().label("取消").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("save").primary().label("保存").on_click(cx.listener(|f, _, window, cx| {
                        let (p, auto) = (f.provider(cx), f.auto);
                        window.close_dialog(cx);
                        Shell::save(p, auto, cx);
                    }))),
            )
    }
}
