//! 左侧抽屉里的批注列表和生词本，以及导出。

use super::Shell;
use crate::doc_view::{Book, DocView, change, tint};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, IconName, Sizable, StyledExt, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, SharedString, Window, div, px, rgb, uniform_list};
use std::path::PathBuf;
use transpaper_library::export::{self, Format};
use transpaper_library::notebook::{Annotation, Word, key};

/// 列表每行一样高，几千条也只画看得见的。
const ROW: f32 = 74.0;

/// 导出哪些。
#[derive(Clone)]
enum What {
    Words,
    /// 这份文档（内容哈希）的批注。
    Notes(String),
}

impl Shell {
    pub(super) fn notes(&self, doc: &Entity<DocView>, cx: &mut Context<Self>) -> AnyElement {
        let d = doc.read(cx);
        let (rows, hash) = (d.notes.clone(), d.session().map(|s| s.hash().to_string()).unwrap_or_default());
        let formats = [("Markdown 笔记（.md）", Format::Markdown), ("Excel 表格（.csv）", Format::Csv), ("JSON（.json）", Format::Json)];
        let head = head(format!("批注 {}", rows.len()), rows.is_empty(), &formats, What::Notes(hash), format!("{} 批注", d.title), cx);
        if rows.is_empty() {
            return empty(head, "划选文字后点颜色，就会高亮并保存。\n点已有的高亮可以写批注。", cx);
        }
        let doc = doc.clone();
        let list = uniform_list("notes", rows.len(), move |range, _, cx| range.map(|i| note_row(i, &rows[i], &doc, cx)).collect::<Vec<_>>());
        v_flex().size_full().child(head).child(list.flex_1().w_full()).into_any_element()
    }

    pub(super) fn words(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = cx.global::<Book>().0.words.rows().len();
        let formats = [("Excel 表格（.csv）", Format::Csv), ("Anki 导入文本（.txt）", Format::Anki), ("Markdown 笔记（.md）", Format::Markdown), ("JSON（.json）", Format::Json)];
        let head = head(format!("生词本 {count}"), count == 0, &formats, What::Words, "生词本".into(), cx);
        if count == 0 {
            return empty(head, "划选一个词，在释义卡片里点“加入生词本”。", cx);
        }
        let shell = cx.entity();
        // 新加的在上面。
        let list = uniform_list("words", count, move |range, _, cx| {
            let rows: Vec<Word> = cx.global::<Book>().0.words.rows().iter().rev().skip(range.start).take(range.len()).cloned().collect();
            rows.into_iter().map(|w| word_row(w, &shell, cx)).collect::<Vec<_>>()
        });
        v_flex().size_full().child(head).child(list.flex_1().w_full()).into_any_element()
    }

    /// 翻到这个词最近一次出现的地方；在别的文件里就打开那个文件。
    fn show_word(&mut self, word: &Word, window: &mut Window, cx: &mut Context<Self>) {
        let Some((source, page)) = word.examples.iter().rev().find_map(|e| Some((e.source.clone()?, e.page?))) else { return };
        let here = |d: &Entity<DocView>| d.read(cx).session().is_some_and(|s| s.hash() == source.hash);
        if let Some(i) = self.docs.iter().position(here) {
            self.activate(i, window, cx);
        } else if source.path.is_file() {
            self.open(source.path, window, cx);
        } else {
            return window.push_notification(Notification::warning(format!("找不到原文件：{}", source.path.display())), cx);
        }
        self.with(cx, |d, cx| d.go_to(page.saturating_sub(1), None, cx));
    }
}

fn head(title: String, bare: bool, formats: &[(&'static str, Format)], what: What, name: String, cx: &App) -> Div {
    let formats = formats.to_vec();
    let export = Button::new("export").ghost().xsmall().label("导出").dropdown_menu(move |menu, _, _| {
        formats.iter().fold(menu, |menu, (label, format)| {
            let (what, name, format) = (what.clone(), name.clone(), *format);
            menu.item(PopupMenuItem::new(*label).on_click(move |_, window, cx| save_as(what.clone(), &name, format, window, cx)))
        })
    });
    h_flex().px_3().py_2().border_b_1().border_color(cx.theme().border).child(div().flex_1().text_sm().font_semibold().child(title)).children((!bare).then_some(export))
}

fn empty(head: Div, hint: &'static str, cx: &App) -> AnyElement {
    v_flex().size_full().child(head).child(div().p_4().text_sm().text_color(cx.theme().muted_foreground).child(hint)).into_any_element()
}

fn row(id: impl Into<SharedString>, cx: &App) -> gpui_kit::Stateful<Div> {
    let hover = cx.theme().accent;
    h_flex().id(id.into()).group("row").w_full().h(px(ROW)).px_3().py_1p5().gap_2().items_start().overflow_hidden().cursor_pointer().hover(move |s| s.bg(hover))
}

/// 指针移到这一行才出现的删除按钮。
fn delete(id: SharedString, f: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    let button = Button::new(id).ghost().xsmall().icon(IconName::Close).tooltip("删除").on_click(move |_, window, cx| {
        cx.stop_propagation();
        f(window, cx)
    });
    div().invisible().group_hover("row", |s| s.visible()).child(button)
}

fn note_row(i: usize, a: &Annotation, doc: &Entity<DocView>, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let body = if a.note.is_empty() { &a.translation } else { &a.note };
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(div().text_sm().line_clamp(2).text_ellipsis().child(a.quote.clone()))
        .child(div().text_xs().truncate().when(a.note.is_empty(), |s| s.text_color(muted)).child(body.lines().collect::<Vec<_>>().join(" ")));
    let (show, remove, id, gone) = (doc.clone(), doc.clone(), a.id.clone(), a.id.clone());
    row(format!("note-{}", a.id), cx)
        .child(div().w(px(3.0)).h_full().flex_shrink_0().rounded_full().bg(rgb(tint(a.color))))
        .child(text)
        .child(
            v_flex()
                .items_end()
                .child(div().text_xs().text_color(muted).child(a.page.to_string()))
                .child(delete(format!("remove-note-{i}").into(), move |window, cx| remove.update(cx, |d, cx| d.remove_note(&gone, window, cx)))),
        )
        .on_click(move |_, window, cx| show.update(cx, |d, cx| d.show_note(&id, window, cx)))
}

fn word_row(w: Word, shell: &Entity<Shell>, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let from = w.examples.last().and_then(|e| e.source.as_ref().map(|s| s.title.clone())).unwrap_or_default();
    let tags = w.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ");
    let small = |t: String| div().text_xs().text_color(muted).truncate().child(t);
    let text = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(h_flex().gap_2().child(div().text_sm().font_semibold().truncate().child(w.word.clone())).child(small(w.class.clone())))
        .child(div().text_sm().truncate().child(w.meaning.clone()))
        .child(small(if tags.is_empty() { from } else { tags }));
    let (shell, id) = (shell.clone(), key(&w.word));
    row(format!("word-{id}"), cx)
        .child(text)
        .child(delete(format!("remove-word-{id}").into(), move |window, cx| {
            change(window, cx, |b| b.words.remove(&id).map(drop));
        }))
        .on_click(move |_, window, cx| shell.update(cx, |s, cx| s.show_word(&w, window, cx)))
}

fn save_as(what: What, name: &str, format: Format, window: &mut Window, cx: &mut App) {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    let documents = home.join("Documents");
    let folder = if documents.is_dir() { documents } else { home };
    let picked = cx.prompt_for_new_path(&folder, Some(&format!("{name}.{}", format.extension())));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = cx.update(|window, cx| {
                let note = match save(&what, path, format, cx) {
                    Ok((count, path)) => Notification::success(format!("已导出 {count} 条到 {}", path.display())),
                    Err(e) => Notification::error(e),
                };
                window.push_notification(note, cx);
            });
        })
        .detach();
}

fn save(what: &What, path: PathBuf, format: Format, cx: &App) -> Result<(usize, PathBuf), String> {
    let book = &cx.global::<Book>().0;
    let (count, text) = match what {
        What::Words => {
            let words: Vec<_> = book.words.rows().iter().collect();
            (words.len(), export::words(&words, format))
        }
        What::Notes(hash) => {
            let notes: Vec<_> = book.notes.rows().iter().filter(|a| a.source.hash == *hash).collect();
            (notes.len(), export::notes(&notes, format)?)
        }
    };
    // 改名时删掉了扩展名就补上。
    let path = if path.extension().is_some() { path } else { path.with_extension(format.extension()) };
    // 另存为对话框已经问过要不要覆盖。
    Ok((count, export::write(&path, &text, true)?))
}
