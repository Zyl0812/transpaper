//! 高亮、批注和收生词。
//!
//! 数据在全局的 `Book` 里：别的标签页改了、agent 在另一个进程里改了，都由它通知到每份文档。

use super::{Answer, DocView, Goal, Mark, Side, blocking};
use crate::shell::Shell;
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Context, Entity, Global, Hsla, Pixels, Subscription, Window, rgba};
use reader_core::Rect;
use transpaper_engine::align;
use transpaper_library::export::place;
use transpaper_library::log::Record;
use transpaper_library::meta::{self, Metas, State};
use transpaper_library::notebook::{Annotation, Color, Example, Notebook, Source, Word, key};
use transpaper_library::now;
use transpaper_library::papers::Papers;

pub struct Book(pub Notebook);

impl Global for Book {}

/// 打开过的论文。
pub struct Shelf(pub Papers);

impl Global for Shelf {}

impl Shelf {
    /// 列表写不进磁盘不影响阅读，只记日志。
    pub fn change(cx: &mut App, f: impl FnOnce(&mut Papers) -> std::io::Result<()>) {
        if let Err(e) = cx.update_global(|s: &mut Shelf, _| f(&mut s.0)) {
            tracing::warn!("保存论文列表失败：{e}");
        }
    }
}

/// 各篇的文献信息。
pub struct Refs(pub Metas);

impl Global for Refs {}

/// 改批注或生词本；写不进磁盘时告诉用户。
pub fn change(window: &mut Window, cx: &mut App, f: impl FnOnce(&mut Notebook) -> std::io::Result<()>) -> bool {
    let done = cx.update_global(|b: &mut Book, _| f(&mut b.0));
    if let Err(e) = &done {
        window.push_notification(Notification::error(format!("保存失败：{e}")), cx);
    }
    done.is_ok()
}

/// 高亮的颜色，不含透明度。
pub fn tint(c: Color) -> u32 {
    match c {
        Color::Yellow => 0xfacc15,
        Color::Green => 0x4ade80,
        Color::Blue => 0x60a5fa,
        Color::Pink => 0xf472b6,
    }
}

pub struct Editing {
    pub id: String,
    pub side: Side,
    pub input: Entity<TextareaState>,
    /// 上次存下的内容；没动过就不写，免得盖掉 agent 刚改的。
    saved: String,
    _events: Subscription,
}

pub(super) struct NoteMark {
    /// `DocView::notes` 的下标。
    note: usize,
    at: Mark,
}

impl DocView {
    /// 记到首页的列表里；第一次打开的再认一下文献名和文献信息。
    pub(super) fn shelve(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session().cloned() else { return };
        let (hash, path, pages) = (s.hash().to_string(), self.path.clone(), s.left().page_count());
        Shelf::change(cx, |b| b.opened(&hash, &path, pages));
        let mut named = false;
        if let Some(p) = cx.global::<Shelf>().0.get(&hash).cloned() {
            self.seen = p.seen();
            // 命令行、生词本指定了页码的，以那个为准。
            if self.pending.is_none()
                && let Some(page) = p.page.checked_sub(1)
            {
                self.pending = Some((page, Goal::Place(p.offset)));
            }
            if !p.title.is_empty() {
                self.name = p.title.into();
                named = true;
            }
        }
        let wanted = cx.global::<Refs>().0.wanted(&hash);
        let online = !Shell::config(cx).local_meta;
        cx.spawn(async move |this, cx| {
            if !named {
                let s = s.clone();
                if let Ok(Some(title)) = blocking("title", move || s.title()).recv().await {
                    let _ = this.update(cx, |v, cx| v.rename(&title, cx));
                }
            }
            if !wanted {
                return;
            }
            let Ok(m) = blocking("meta", move || meta::identify(&s, online)).recv().await else { return };
            // 核对过的标题比从版面上认的准。
            let title = Some(m.title.clone()).filter(|t| !t.is_empty() && m.state != State::Unknown);
            // 这时标签可能已经关了，结果照样存下。
            cx.update(|cx| {
                if let Err(e) = cx.update_global(|r: &mut Refs, _| r.0.found(m)) {
                    tracing::warn!("保存文献信息失败：{e}");
                }
                cx.refresh_windows();
            });
            if let Some(title) = title {
                let _ = this.update(cx, |v, cx| v.rename(&title, cx));
            }
        })
        .detach();
    }

    /// 换文献名，首页的列表跟着变。
    pub fn rename(&mut self, title: &str, cx: &mut Context<Self>) {
        let Some(hash) = self.session().map(|s| s.hash().to_string()) else { return };
        Shelf::change(cx, |b| b.named(&hash, title));
        self.name = title.to_string().into();
        cx.notify();
    }

    /// 记下读到哪了。还没显示过的不记，免得盖掉上次的位置。
    pub(super) fn keep_place(&self, cx: &mut App) {
        if let Some(s) = self.session()
            && self.pending.is_none()
            && self.cam.viewport[1] > 0.0
        {
            Shelf::change(cx, |b| b.reading(s.hash(), self.cam.place(), &self.seen));
        }
    }

    pub fn source(&self) -> Option<Source> {
        Some(Source::new(&self.path, self.session()?.hash()))
    }

    pub(super) fn load_notes(&mut self, cx: &mut Context<Self>) {
        let Some(hash) = self.session().map(|s| s.hash().to_string()) else { return };
        let mut notes: Vec<Annotation> = cx.global::<Book>().0.notes.rows().iter().filter(|a| a.source.hash == hash).cloned().collect();
        notes.sort_by(|a, b| a.page.cmp(&b.page).then_with(|| place(a, b)));
        self.notes = notes.into();
        if self.editing.as_ref().is_some_and(|e| !self.notes.iter().any(|a| a.id == e.id)) {
            self.editing = None;
        }
        self.place_notes();
        cx.notify();
    }

    /// 批注存的是左栏的矩形；右栏的位置按现在的译文和排版重新对应。
    pub(super) fn place_notes(&mut self) {
        let mut out: [Vec<NoteMark>; 2] = Default::default();
        for (note, a) in self.notes.iter().enumerate() {
            let Some(page) = a.page.checked_sub(1).filter(|p| *p < self.cam.len()) else { continue };
            let color = tint(a.color) << 8 | 0x66;
            let right = self.session().and_then(|s| s.page(page)).map(|(src, c)| match align::spots(&src, &c, &a.rects).as_slice() {
                // 这里没有译文，右栏画的还是原文，位置相同。
                [] => a.rects.clone(),
                [one] => Some(align::target_phrase_rects(&c, *one, &a.translation)).filter(|r| !r.is_empty()).unwrap_or_else(|| align::target_rects(&c, *one)),
                many => many.iter().flat_map(|s| align::target_rects(&c, *s)).collect(),
            });
            let mut add = |side: Side, rects: Vec<Rect>| out[side as usize].extend(rects.into_iter().map(|rect| NoteMark { note, at: Mark { page, rect, color } }));
            add(Side::Right, right.unwrap_or_else(|| a.rects.clone()));
            add(Side::Left, a.rects.clone());
        }
        self.noted = out;
    }

    /// 高亮的色块；写了批注的在下沿加一道线。
    pub(super) fn note_quads(&self, side: Side) -> Vec<(usize, Rect, Hsla)> {
        let mut out = Vec::new();
        for m in &self.noted[side as usize] {
            let r = m.at.rect;
            out.push((m.at.page, r, rgba(m.at.color).into()));
            if self.notes.get(m.note).is_some_and(|a| !a.note.is_empty()) {
                out.push((m.at.page, Rect::new(r.x0, r.y1 - 1.0, r.x1, r.y1), rgba(m.at.color | 0xff).into()));
            }
        }
        out
    }

    pub(super) fn note_at(&self, side: Side, at: [f32; 2]) -> Option<String> {
        let (page, p) = self.cam.hit(at)?;
        let hit = self.noted[side as usize].iter().rev().find(|m| m.at.page == page && m.at.rect.contains(p))?;
        Some(self.notes.get(hit.note)?.id.clone())
    }

    /// 一条批注在这一栏的外框（窗口坐标）；滚出视野时没有。
    pub fn note_bounds(&self, id: &str, side: Side) -> Option<Bounds<Pixels>> {
        let mut marks = self.noted[side as usize].iter().filter(|m| self.notes.get(m.note).is_some_and(|a| a.id == id)).map(|m| &m.at);
        let first = marks.next()?;
        self.window_rect(side, first.page, marks.fold(first.rect, |a, m| a.union(&m.rect)))
    }

    /// 给选区加高亮，返回第一条的 id（选区跨页时每页一条）。
    pub fn highlight(&mut self, color: Color, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let (side, sel) = self.selection?;
        let (session, doc, source) = (self.session()?.clone(), self.doc(side)?, self.source()?);
        // 查过词的话，另一栏只标对应的那个词，不标整句。
        let phrase = self.picked.as_ref().and_then(|p| if let Answer::Ready(c) = &p.answer { Some(c.counterpart.clone()) } else { None }).filter(|s| !s.is_empty());
        let selected = self.selected();
        let single = selected.len() == 1;
        let mut rows = Vec::new();
        for (page, rects) in selected {
            let Some((tp, range)) = doc.text_page(page).ok().and_then(|tp| sel.page_range(page, tp.chars.len()).map(|r| (tp, r))) else { continue };
            if rects.is_empty() {
                continue;
            }
            let text = align::flowing(&tp.text_range(range));
            let done = session.page(page);
            let spots = done.as_ref().map_or_else(Vec::new, |(src, c)| if side == Side::Left { align::spots(src, c, &rects) } else { align::covered(c, &rects) });
            let (rects, quote, translation) = match (&done, spots.as_slice()) {
                // 没有译文的地方，查过词就记下查到的译法。
                (None, _) | (_, []) => (rects, text, phrase.clone().filter(|_| single).unwrap_or_default()),
                (Some((src, c)), spots) => {
                    let (source, target): (Vec<String>, Vec<String>) = spots.iter().map(|s| align::plain(src, c, *s)).unzip();
                    let one = if let [s] = spots { Some(*s) } else { None };
                    if side == Side::Left {
                        (rects, text, phrase.clone().filter(|_| one.is_some()).unwrap_or_else(|| target.concat()))
                    } else {
                        let word = one.zip(phrase.as_deref()).map(|(s, p)| (align::phrase_rects(src, c, s, p), p)).filter(|(r, _)| !r.is_empty());
                        let left = || spots.iter().flat_map(|s| align::source_rects(src, c, *s)).collect();
                        let picked = if one.is_some() { text } else { target.concat() };
                        word.map(|(r, p)| (r, p.to_string(), picked.clone())).unwrap_or_else(|| (left(), source.join(" "), picked))
                    }
                }
            };
            rows.push(Annotation::new(source.clone(), page + 1, rects, quote, translation, color));
        }
        let first = rows.first()?.id.clone();
        if !change(window, cx, |b| rows.into_iter().try_for_each(|r| b.notes.put(r))) {
            return None;
        }
        (self.picked, self.selection) = (None, None);
        self.load_notes(cx);
        self.mark(cx);
        Some(first)
    }

    pub fn open_note(&mut self, id: &str, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.close_note(window, cx);
        let Some(a) = self.notes.iter().find(|a| a.id == id) else { return };
        let saved = a.note.clone();
        let input = cx.new(|cx| TextareaState::new(window, cx).placeholder("写点批注……").default_value(saved.clone()));
        input.update(cx, |i, cx| i.focus(window, cx));
        let events = cx.subscribe_in(&input, window, |v, _, e: &InputEvent, window, cx| match e {
            InputEvent::Blur => v.save_note(window, cx),
            InputEvent::PressEnter { secondary: true, .. } => drop(v.close_note(window, cx)),
            _ => {}
        });
        self.editing = Some(Editing { id: id.into(), side, input, saved, _events: events });
        cx.notify();
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &mut self.editing else { return };
        let text = e.input.read(cx).value().trim().to_string();
        if text == e.saved {
            return;
        }
        e.saved = text.clone();
        let id = e.id.clone();
        self.edit_note(&id, window, cx, |a| a.note = text);
    }

    /// 存下并关掉；本来就没开着时返回 `false`。
    pub fn close_note(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_note(window, cx);
        let open = self.editing.take().is_some();
        if open {
            window.focus(&self.focus, cx);
            cx.notify();
        }
        open
    }

    pub fn edit_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Annotation)) {
        change(window, cx, |b| {
            b.notes.refresh();
            let Some(mut a) = b.notes.get(id).cloned() else { return Ok(()) };
            f(&mut a);
            a.updated = now();
            b.notes.put(a)
        });
    }

    pub fn remove_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref().is_some_and(|e| e.id == id) {
            self.editing = None;
            window.focus(&self.focus, cx);
        }
        change(window, cx, |b| b.notes.remove(id).map(drop));
    }

    /// 从侧栏点过来：翻到那里并打开。
    pub fn show_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.notes.iter().find(|a| a.id == id) else { return };
        let (page, top) = (a.page.saturating_sub(1), a.rects.first().map(|r| (r.y0 - 60.0).max(0.0)));
        self.go_to(page, top, cx);
        let side = if self.shows(Side::Left) { Side::Left } else { Side::Right };
        self.open_note(id, side, window, cx);
    }

    /// 查词卡片对应的词条，出处是当前这句话。
    fn word(&self) -> Option<Word> {
        let p = self.picked.as_ref()?;
        let Answer::Ready(card) = &p.answer else { return None };
        let (sentence, translation) = match p.spot {
            Some(spot) => {
                let (src, c) = self.session()?.page(p.page)?;
                align::plain(&src, &c, spot)
            }
            None => (p.source.clone(), String::new()),
        };
        let example = Example { sentence, translation, source: self.source(), page: Some(p.page + 1), ..Default::default() };
        Some(Word::looked_up(&p.text, p.side == Side::Left, card, example))
    }

    /// 没有可收的词时返回 `None`；否则说明它（连同这句话）是不是已经在生词本里。
    pub fn collected(&self, cx: &App) -> Option<bool> {
        let new = self.word()?;
        let old = cx.global::<Book>().0.words.get(&key(&new.word));
        Some(old.is_some_and(|w| w.examples.iter().any(|e| Some(&e.sentence) == new.examples.first().map(|x| &x.sentence))))
    }

    pub fn collect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.word().filter(|w| !w.id().is_empty()) {
            change(window, cx, |b| b.collect(w));
        }
    }
}
