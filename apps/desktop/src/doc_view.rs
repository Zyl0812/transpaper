//! 一个打开的文档：左原文、右译文（也可以上下排），共用一个相机；句子和词语的双向高亮；划词。

mod notes;

use crate::camera::Camera;
use crate::shell::Shell;
use crate::tiles::{PageDraw, Tiles, bounds};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, CursorStyle, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, SharedString, Window, canvas, div, fill, px, rgba, size,
};
pub use notes::Editing;
use notes::NoteMark;
pub use notes::{Book, Refs, Shelf, change, tint};
use reader_core::{CancelToken, Document, Granularity, LinkTarget, OutlineItem, Rect, SearchHit, SearchOptions, Selection, TextPos};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use transpaper_engine::align::{self, Spot};
use transpaper_engine::language;
use transpaper_engine::provider::{Failure, Provider};
use transpaper_engine::session::{Session, Status};
use transpaper_engine::translate::lookup::Card;
use transpaper_library::config;
use transpaper_library::notebook::Annotation;

/// 悬停句子默认的底色：白纸上看到的颜色。
pub const SENTENCE: u32 = 0xf5e8d1;
/// 对应的词语、搜索结果和当前结果。
const PHRASE: u32 = 0xff7a0080;
const FOUND: u32 = 0x3b82f640;
const FOUND_HERE: u32 = 0x3b82f699;

/// 选中不超过这么长才自动查词；更长的按句子处理，只高亮，不花 token。
const LOOKUP_HAN: usize = 16;
const LOOKUP_WORDS: usize = 6;

/// 一页在眼前停这么久才算读过，翻过去不算。
const READ: Duration = Duration::from_secs(2);

/// 连续缩放停下这么久之后，才按新缩放重画图块。
const SETTLE: Duration = Duration::from_millis(120);

/// 白纸上要看到底色 `paper`（0xRRGGBB），该盖一层什么颜色（0xRRGGBBAA）。色块盖在字上面，会把黑字
/// 冲淡，所以取能得到这个底色的最低透明度；选得太浓时封顶，底色淡一些，字还看得清。
pub fn wash(paper: u32) -> u32 {
    let paper = [16, 8, 0].map(|k| (paper >> k & 0xff) as f32 / 255.0);
    let a = 1.0 - paper.into_iter().fold(1.0, f32::min);
    if a == 0.0 {
        return 0;
    }
    paper.map(|c| (c - 1.0 + a) / a).into_iter().chain([a.min(0.2)]).fold(0, |n, c| n << 8 | (c * 255.0).round() as u32)
}

/// 指针所在的那一栏淡一些，另一栏的对应句更显眼。
fn fainter(color: u32) -> u32 {
    color & !0xff | ((color & 0xff) * 3 / 5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn other(self) -> Side {
        if self == Side::Left { Side::Right } else { Side::Left }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columns {
    Both,
    Only(Side),
}

/// 打开后要去的地方。
enum Goal {
    /// 页首。
    Page,
    /// 上次读到的位置：视口上沿在这页的几分之几。
    Place(f32),
}

pub enum State {
    Opening,
    Ready(Arc<Session>),
    Failed(String),
}

pub enum Answer {
    /// 选了整句或一大段：不自动查，等用户点。
    Idle,
    Waiting,
    Ready(Card),
    Failed(Failure),
}

/// 划选之后的卡片。它在时，悬停不再改变高亮。
pub struct Picked {
    pub side: Side,
    pub page: usize,
    /// 所在的句子；划在没有译文的地方（表格、参考文献、没翻译的页）时没有，两栏之间对不上。
    pub spot: Option<Spot>,
    pub text: String,
    /// 选区在页面上的外框，卡片挂在它旁边。
    pub at: Rect,
    /// 所在的原文句子；空的不能查词，只能高亮。
    pub source: String,
    pub answer: Answer,
    /// 区分前后两次划选，迟到的回答不会贴到新的选区上。
    ticket: u64,
}

pub struct TocRow {
    pub depth: usize,
    pub title: SharedString,
    pub page: usize,
    pub top: Option<f32>,
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    side: Option<Side>,
    pub hits: Vec<SearchHit>,
    pub current: Option<usize>,
    pub done: bool,
    cancel: Option<CancelToken>,
}

struct Mark {
    page: usize,
    rect: Rect,
    color: u32,
}

/// 滚轮一格的余势：朝目标缓动，不是一跳一跳。
struct Glide {
    to: f32,
    at: Instant,
}

pub struct DocView {
    pub path: PathBuf,
    /// 文件名，导出时用。
    pub title: SharedString,
    /// 标签上显示的文献名；认不出来就是文件名。
    pub name: SharedString,
    pub state: State,
    pub cam: Camera,
    pub columns: Columns,
    /// 打开时要自动翻译，但还没看出是不是英文（扫描件要等识别）。
    undecided: bool,
    pub outline: Vec<TocRow>,
    pub picked: Option<Picked>,
    pub find: Find,
    /// 这份文档的批注，按页码和页内先后排好。
    pub notes: Rc<[Annotation]>,
    /// 批注在两栏里的位置。
    noted: [Vec<NoteMark>; 2],
    /// 正在看的那条批注。
    pub editing: Option<Editing>,
    /// 打开后要翻到的页；栏的大小还没定时先记着。
    pending: Option<(usize, Goal)>,
    /// 读过的页。
    seen: BTreeSet<usize>,
    /// 现在眼前的页，和区分前后两次停留的编号。
    facing: (Vec<usize>, u64),
    tiles: Tiles,
    /// 两栏在窗口里的左上角。
    origin: [Point<Pixels>; 2],
    hover: Option<(Side, usize, Spot)>,
    /// 指针停在还没有译文的一句上：哪一栏、哪一页、第几段第几句。
    bare: Option<(Side, usize, (usize, usize))>,
    marks: [Vec<Mark>; 2],
    selection: Option<(Side, Selection)>,
    /// 正在拖选：光标所在的页和行。
    dragging: Option<(usize, usize)>,
    over_link: bool,
    glide: Option<Glide>,
    zoomed: Option<Instant>,
    bar: Bar,
    changed: Arc<AtomicBool>,
    wake: async_channel::Sender<()>,
    tickets: u64,
    focus: FocusHandle,
}

impl DocView {
    pub fn new(path: &Path, provider: Provider, auto: bool, cx: &mut Context<Self>) -> DocView {
        let (wake, woken) = async_channel::bounded::<()>(1);
        // 渲染线程和翻译线程只往这个信道里丢一下；攒了多少次都只重画一次。
        cx.spawn(async move |this, cx| {
            while woken.recv().await.is_ok() {
                if this.update(cx, |v: &mut DocView, cx| v.woken(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.observe_global::<Book>(DocView::load_notes).detach();
        let file = path.to_path_buf();
        // 打开要算整个文件的哈希，大文件要几十毫秒，不占界面线程。
        let opened = blocking("open", move || {
            let s = Session::open(&file, None, &config::cache_dir(), provider).map_err(|e| e.to_string())?;
            let english = if auto { s.english(0) } else { Some(false) };
            Ok((s, english))
        });
        cx.spawn(async move |this, cx| {
            let done = opened.recv().await.unwrap_or_else(|_| Err("打开时出错".into()));
            let _ = this.update(cx, |v: &mut DocView, cx| {
                match done {
                    Ok((s, english)) => v.ready(s, english, cx),
                    Err(e) => v.state = State::Failed(e),
                }
                cx.notify();
            });
        })
        .detach();
        let notify = wake.clone();
        let title: SharedString = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into();
        DocView {
            path: path.to_path_buf(),
            name: title.clone(),
            title,
            state: State::Opening,
            cam: Camera::default(),
            columns: Columns::Only(Side::Left),
            undecided: false,
            outline: Vec::new(),
            picked: None,
            find: Find::default(),
            notes: Rc::new([]),
            noted: Default::default(),
            editing: None,
            pending: None,
            seen: BTreeSet::new(),
            facing: Default::default(),
            tiles: Tiles::new(move || {
                let _ = notify.try_send(());
            }),
            origin: Default::default(),
            hover: None,
            bare: None,
            marks: Default::default(),
            selection: None,
            dragging: None,
            over_link: false,
            glide: None,
            zoomed: None,
            bar: Bar::default(),
            changed: Arc::default(),
            wake,
            tickets: 0,
            focus: cx.focus_handle(),
        }
    }

    pub fn session(&self) -> Option<&Arc<Session>> {
        if let State::Ready(s) = &self.state { Some(s) } else { None }
    }

    fn doc(&self, side: Side) -> Option<Document> {
        let s = self.session()?;
        Some(if side == Side::Left { s.left().clone() } else { s.right().doc.clone() })
    }

    pub fn shows(&self, side: Side) -> bool {
        self.columns == Columns::Both || self.columns == Columns::Only(side)
    }

    /// `english` 为真就双栏翻译，为空表示还看不出来。
    fn ready(&mut self, s: Session, english: Option<bool>, cx: &mut Context<Self>) {
        self.undecided = english.is_none();
        if english == Some(true) {
            self.columns = Columns::Both;
        }
        let (changed, wake) = (self.changed.clone(), self.wake.clone());
        s.on_change(move || {
            changed.store(true, Ordering::Release);
            let _ = wake.try_send(());
        });
        self.cam = Camera::new(s.left().page_sizes());
        self.outline.clear();
        flatten(&s.left().outline(), 0, &mut self.outline);
        self.state = State::Ready(Arc::new(s));
        self.shelve(cx);
        self.load_notes(cx);
        self.want();
    }

    /// 后台有新图块或新译文。
    fn woken(&mut self, cx: &mut Context<Self>) {
        if self.changed.swap(false, Ordering::AcqRel) {
            if self.undecided
                && let Some(english) = self.session().and_then(|s| s.english(self.cam.current()))
            {
                self.undecided = false;
                if english {
                    self.set_columns(Columns::Both, cx);
                }
            }
            // 译文分批到，已有的高亮按新排版重算；选区里的译文位置可能变了，清掉。
            if self.selection.is_some_and(|(s, _)| s == Side::Right) && self.picked.is_none() {
                self.selection = None;
            }
            self.place_notes();
            self.mark(cx);
        }
        cx.notify();
    }

    /// 按视口告诉引擎要哪几页：正在看的最先，然后是看得见的，再预取后一页和前一页。
    /// 右栏没显示就不翻译。
    pub fn want(&self) {
        let Some(s) = self.session() else { return };
        // 还没布局时，先要马上会翻到的那页，不白译第一页。
        let here = self.pending.as_ref().map_or_else(|| self.cam.current(), |p| p.0);
        let count = self.cam.len();
        let mut pages = vec![here];
        for p in self.cam.visible().chain([here + 1]).chain(here.checked_sub(1)) {
            if p < count && !pages.contains(&p) {
                pages.push(p);
            }
        }
        s.want(pages, self.shows(Side::Right));
    }

    /// 要的页里还有没译完的。
    pub fn translating(&self) -> bool {
        let busy = |s: &Arc<Session>| (0..self.cam.len()).any(|p| matches!(s.status(p), Some(Status::Waiting | Status::Recognizing | Status::Working(..))));
        self.shows(Side::Right) && self.session().is_some_and(busy)
    }

    pub fn status(&self) -> Option<Status> {
        self.session()?.status(self.cam.current())
    }

    // ---- 相机 ----

    fn moved(&mut self, cx: &mut Context<Self>) {
        self.want();
        cx.notify();
    }

    fn center(&self) -> [f32; 2] {
        [self.cam.viewport[0] * 0.5, self.cam.viewport[1] * 0.5]
    }

    pub fn zoom_step(&mut self, inward: bool, cx: &mut Context<Self>) {
        const STEPS: [f32; 15] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 6.0];
        let z = self.cam.zoom;
        let next = if inward { STEPS.iter().find(|s| **s > z * 1.01) } else { STEPS.iter().rev().find(|s| **s < z * 0.99) };
        if let Some(next) = next {
            self.cam.zoom_to(*next, self.center());
            self.moved(cx);
        }
    }

    pub fn fit_width(&mut self, cx: &mut Context<Self>) {
        self.cam.fit_width();
        self.moved(cx);
    }

    pub fn set_columns(&mut self, c: Columns, cx: &mut Context<Self>) {
        // 用户自己选过了，就不再替他切换。
        self.undecided = false;
        self.columns = c;
        // 同一个词现在该去另一栏找：清掉旧结果，再按回车重新搜。
        if self.find.side.is_some_and(|s| s != self.find_side(&self.find.query)) {
            if let Some(c) = self.find.cancel.take() {
                c.cancel();
            }
            self.find = Find::default();
        }
        self.moved(cx);
    }

    pub fn go_to(&mut self, page: usize, top: Option<f32>, cx: &mut Context<Self>) {
        if self.cam.viewport[1] == 0.0 {
            self.pending = Some((page, Goal::Page));
            return;
        }
        self.glide = None;
        self.cam.go_to(page, top);
        self.moved(cx);
    }

    /// 眼前的页停够了时间就算读过。
    fn linger(&mut self, cx: &mut Context<Self>) {
        let now = self.cam.facing();
        if now == self.facing.0 {
            return;
        }
        self.facing = (now, self.facing.1 + 1);
        let round = self.facing.1;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(READ).await;
            let _ = this.update(cx, |v, cx| {
                let before = v.seen.len();
                if v.facing.1 == round {
                    v.seen.extend(v.facing.0.iter().copied());
                }
                if v.seen.len() > before {
                    v.keep_place(cx);
                }
            });
        })
        .detach();
    }

    /// 切走、关闭：没停够的不算读过，记下位置。
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.facing = (Vec::new(), self.facing.1 + 1);
        self.keep_place(cx);
    }

    fn scroll_by(&mut self, d: [f32; 2], cx: &mut Context<Self>) {
        self.cam.scroll[0] += d[0];
        self.cam.scroll[1] += d[1];
        self.cam.clamp();
        self.moved(cx);
    }

    fn wheel(&mut self, side: Side, e: &ScrollEvent, cx: &mut Context<Self>) {
        if self.session().is_none() {
            return;
        }
        if e.modifiers.control {
            let dy = match e.delta {
                // 滚轮一格是 3 行，合 15%。
                ScrollDelta::Lines(d) => d.y * 0.05,
                ScrollDelta::Pixels(d) => f32::from(d.y) / 300.0,
            };
            return self.zoom_by((1.0 + dy).clamp(0.5, 2.0), self.local(side, e.position), cx);
        }
        match e.delta {
            // 触摸板给出精确像素，直接跟手。
            ScrollDelta::Pixels(d) => {
                self.glide = None;
                let (mut x, mut y) = (f32::from(d.x), f32::from(d.y));
                if e.modifiers.shift && x == 0.0 {
                    (x, y) = (y, 0.0);
                }
                self.scroll_by([-x, -y], cx);
            }
            ScrollDelta::Lines(d) if e.modifiers.shift => self.scroll_by([-d.y * 40.0, 0.0], cx),
            ScrollDelta::Lines(d) => {
                let from = self.glide.as_ref().map_or(self.cam.scroll[1], |g| g.to);
                let max = (self.cam.height() - self.cam.viewport[1]).max(0.0);
                self.glide = Some(Glide { to: (from - d.y * 40.0).clamp(0.0, max), at: self.glide.as_ref().map_or_else(Instant::now, |g| g.at) });
                cx.notify();
            }
        }
    }

    fn zoom_by(&mut self, factor: f32, at: [f32; 2], cx: &mut Context<Self>) {
        self.glide = None;
        self.cam.zoom_to(self.cam.zoom * factor, at);
        self.zoomed = Some(Instant::now());
        // 停下之后再要清晰图块。
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        self.moved(cx);
    }

    fn local(&self, side: Side, p: Point<Pixels>) -> [f32; 2] {
        let o = self.origin[side as usize];
        [f32::from(p.x - o.x), f32::from(p.y - o.y)]
    }

    /// 页面上一块矩形现在在窗口里的位置；滚出这一栏的视野时没有。
    pub fn window_rect(&self, side: Side, page: usize, r: Rect) -> Option<Bounds<Pixels>> {
        let (on, [w, h]) = (self.on_screen(page, r), self.cam.viewport);
        (on.x1 > 0.0 && on.x0 < w && on.y1 > 0.0 && on.y0 < h).then(|| bounds(self.origin[side as usize], on))
    }

    fn on_screen(&self, page: usize, r: Rect) -> Rect {
        let (at, z, s) = (self.cam.page_rect(page), self.cam.zoom, self.cam.scroll);
        Rect::from_xywh(at.x0 - s[0] + r.x0 * z, at.y0 - s[1] + r.y0 * z, r.width() * z, r.height() * z)
    }

    // ---- 指针 ----

    fn mouse_down(&mut self, side: Side, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.close_note(window, cx);
        self.glide = None;
        self.picked = None;
        self.selection = None;
        if let Some((page, p)) = self.cam.hit(self.local(side, e.position))
            && let Some(tp) = self.doc(side).and_then(|d| d.text_page(page).ok())
        {
            let g = match e.click_count {
                0 | 1 => Granularity::Char,
                2 => Granularity::Word,
                _ => Granularity::Line,
            };
            let at = if g == Granularity::Char { align::drag_to(&tp, p, None) } else { tp.char_near(p).and_then(|i| Some((tp.line_of(i)?, i))) };
            self.selection = at.map(|(_, i)| (side, Selection::start(&tp, i, g)));
            self.dragging = at.map(|(line, _)| (page, line));
        }
        self.mark(cx);
        cx.notify();
    }

    fn mouse_move(&mut self, side: Side, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.local(side, e.position);
        if let Some((on, line)) = self.dragging {
            if let Some((from, sel)) = &mut self.selection
                && *from == side
                && let Some((page, p)) = self.cam.nearest(at)
                && let State::Ready(s) = &self.state
                && let Ok(tp) = if side == Side::Left { s.left() } else { &s.right().doc }.text_page(page)
                && let Some((line, caret)) = align::drag_to(&tp, p, (on == page).then_some(line))
            {
                let before = *sel;
                self.dragging = Some((page, line));
                sel.extend(&tp, caret);
                if *sel != before {
                    cx.notify();
                }
            }
            return;
        }
        let hit = self.cam.hit(at);
        let spot = hit.and_then(|(page, p)| {
            let (src, c) = self.session()?.page(page)?;
            let spot = if side == Side::Right { align::at(&c, p) } else { align::near_source(&src, &c, p) }?;
            Some((side, page, spot))
        });
        let link = self.link(side, at).is_some() || self.note_at(side, at).is_some();
        if std::mem::replace(&mut self.over_link, link) != link {
            cx.notify();
        }
        // 没译的段落两栏都是原文，位置也相同。
        let bare = hit.filter(|_| spot.is_none()).and_then(|(page, p)| {
            let s = self.session()?;
            let done = s.page(page);
            Some((side, page, align::near_sentence(&*s.cut(page)?, done.as_ref().map(|d| &*d.1), p)?))
        });
        self.set_hover(spot, bare, cx);
    }

    fn set_hover(&mut self, spot: Option<(Side, usize, Spot)>, bare: Option<(Side, usize, (usize, usize))>, cx: &mut Context<Self>) {
        if (self.hover, self.bare) != (spot, bare) {
            (self.hover, self.bare) = (spot, bare);
            if self.picked.is_none() {
                self.mark(cx);
                cx.notify();
            }
        }
    }

    fn mouse_up(&mut self, side: Side, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging.take().is_none() {
            return;
        }
        if self.selection.is_none_or(|(_, s)| s.is_empty()) {
            self.selection = None;
            let at = self.local(side, e.position);
            if let Some(target) = self.link(side, at) {
                self.follow(target, cx);
            } else if let Some(id) = self.note_at(side, at) {
                self.open_note(&id, side, window, cx);
            }
        } else {
            self.round_to_words();
            self.pick(cx);
        }
        cx.notify();
    }

    /// 英文按字符拖出来的选区补齐到整词，双击选中的词去掉两头的标点。中文没有词边界，拖选照原样。
    fn round_to_words(&mut self) {
        let Some((side, sel)) = self.selection else { return };
        let round = match (sel.granularity, side) {
            (Granularity::Char, Side::Left) => align::whole_words,
            (Granularity::Word, _) => align::bare_word,
            _ => return,
        };
        let (a, b) = sel.range();
        let Some(tp) = self.doc(side).filter(|_| a.page == b.page).and_then(|d| d.text_page(a.page).ok()) else { return };
        let r = round(&tp, a.index..b.index);
        let start = TextPos { index: r.start, ..a };
        self.selection = Some((side, Selection { anchor_start: start, anchor_end: start, focus: TextPos { index: r.end, ..b }, ..sel }));
    }

    fn link(&self, side: Side, at: [f32; 2]) -> Option<LinkTarget> {
        let (page, p) = self.cam.hit(at)?;
        self.doc(side)?.links(page).into_iter().find(|l| p.x >= l.rect[0] && p.x <= l.rect[2] && p.y >= l.rect[1] && p.y <= l.rect[3]).map(|l| l.target)
    }

    fn follow(&mut self, target: LinkTarget, cx: &mut Context<Self>) {
        match target {
            LinkTarget::Page { page, top } => self.go_to(page, top, cx),
            // 文件里的链接不可信：只打开网页，别的协议一律不动。
            LinkTarget::Uri(u) if u.starts_with("https://") || u.starts_with("http://") => cx.open_url(&u),
            _ => {}
        }
    }

    // ---- 选区与查词 ----

    /// 选区在每一页上的矩形。
    fn selected(&self) -> Vec<(usize, Vec<Rect>)> {
        let Some((side, sel)) = &self.selection else { return Vec::new() };
        let Some(doc) = self.doc(*side) else { return Vec::new() };
        let (a, b) = sel.range();
        (a.page..=b.page.min(self.cam.len().saturating_sub(1)))
            .filter_map(|p| {
                let tp = doc.text_page(p).ok()?;
                Some((p, tp.range_rects(sel.page_range(p, tp.chars.len())?)))
            })
            .collect()
    }

    /// 复制选区：分行的文字接成一段，行末断开的英文词接回去。
    pub fn copy(&self, cx: &mut App) {
        if let Some((side, sel)) = &self.selection
            && let Some(text) = self.doc(*side).and_then(|d| d.selection_text(sel).ok()).filter(|t| !t.is_empty())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(align::flowing(&text)));
        }
    }

    /// 选区定下来了：找出它在哪一句，短的就去查词。
    fn pick(&mut self, cx: &mut Context<Self>) {
        let Some((side, sel)) = self.selection else { return };
        let Some(session) = self.session().cloned() else { return };
        let Some(text) =
            self.doc(side).and_then(|d| d.selection_text(&sel).ok()).map(|t| align::flowing(&t).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty())
        else {
            return;
        };
        let Some((page, rects)) = self.selected().into_iter().max_by_key(|(_, r)| r.len()).filter(|(_, r)| !r.is_empty()) else { return };
        let done = session.page(page);
        let found = done.as_ref().and_then(|(src, c)| match side {
            Side::Right => align::picked(c, &rects),
            Side::Left => rects.iter().find_map(|r| align::at_source(src, c, r.center())).map(|s| (s, text.clone())),
        });
        let (spot, text) = found.map_or((None, text), |(s, t)| (Some(s), t));
        // 选的是中文就没什么可查的。
        let foreign = side == Side::Right || !language::mostly_wide(&text);
        let source = match done.zip(spot) {
            Some(((src, c), s)) => align::source_text(&src, &c, s),
            None if side == Side::Left && foreign => session.left().text_page(page).map(|tp| align::sentences(&tp, session.cut(page).as_deref(), &rects)).unwrap_or_default(),
            None => String::new(),
        };
        let Some(at) = rects.iter().copied().reduce(|a, r| a.union(&r)) else { return };
        let short = !source.is_empty() && foreign && if side == Side::Right { text.chars().count() <= LOOKUP_HAN } else { text.split_whitespace().count() <= LOOKUP_WORDS };
        self.tickets += 1;
        self.picked = Some(Picked { side, page, spot, text, at, source, answer: Answer::Idle, ticket: self.tickets });
        self.mark(cx);
        if short {
            self.ask(cx);
        }
    }

    /// 为当前选区查词：释义和对应的原词在同一次请求里。
    pub fn ask(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(p)) = (self.session().cloned(), &mut self.picked) else { return };
        if p.source.is_empty() {
            return;
        }
        let (page, spot, source, text, left, ticket) = (p.page, p.spot, p.source.clone(), p.text.clone(), p.side == Side::Left, p.ticket);
        p.answer = Answer::Waiting;
        let answer = blocking("lookup", move || match spot {
            Some(spot) => session.lookup(page, spot, &text, left),
            None => session.gloss(&source, &text),
        });
        cx.spawn(async move |this, cx| {
            let done = answer.recv().await.unwrap_or_else(|_| Err(Failure::Temporary("查词时出错".into())));
            let _ = this.update(cx, |v: &mut DocView, cx| {
                if let Some(p) = v.picked.as_mut().filter(|p| p.ticket == ticket) {
                    p.answer = done.map_or_else(Answer::Failed, Answer::Ready);
                    v.mark(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// 关掉卡片和选区；什么都没开着时返回 `false`。
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.close_note(window, cx) | self.picked.take().is_some() | self.selection.take().is_some();
        self.mark(cx);
        cx.notify();
        open
    }

    /// 重算两栏的高亮。全部是查表，不联网，所以悬停立即有反应。
    pub fn mark(&mut self, cx: &App) {
        let mut marks: [Vec<Mark>; 2] = Default::default();
        let color = wash(Shell::config(cx).sentence_color.unwrap_or(SENTENCE));
        let tint = !Shell::config(cx).plain_hover;
        let target = match &self.picked {
            Some(p) => p.spot.map(|s| (p.side, p.page, s)),
            None => self.hover.filter(|_| tint),
        };
        // 只显示一栏时没有对应句可比，用足颜色。
        let near = if self.columns == Columns::Both { fainter(color) } else { color };
        if let Some((side, page, at)) = self.bare.filter(|_| tint && self.picked.is_none())
            && let Some(s) = self.session()
            && let Some(src) = s.cut(page)
            && !align::translated(s.page(page).as_ref().map(|d| &*d.1), at.0)
        {
            for rect in align::sentence_rects(&src, at) {
                marks[side as usize].push(Mark { page, rect, color: near });
                marks[side.other() as usize].push(Mark { page, rect, color });
            }
        }
        if let Some((side, page, spot)) = target
            && let Some((src, c)) = self.session().and_then(|s| s.page(page))
        {
            let mut add = |to: Side, rects: Vec<Rect>, color: u32| marks[to as usize].extend(rects.into_iter().map(|rect| Mark { page, rect, color }));
            for (to, rects) in [(Side::Left, align::source_rects(&src, &c, spot)), (Side::Right, align::target_rects(&c, spot))] {
                add(to, rects, if to == side { near } else { color });
            }
            if let Some(p) = &self.picked {
                // 模型还没答时，数字、缩写这类两边写法相同的词先在本地对上。
                let phrase = match &p.answer {
                    Answer::Ready(card) if !card.counterpart.is_empty() => &card.counterpart,
                    _ => &p.text,
                };
                let to = side.other();
                add(to, if to == Side::Left { align::phrase_rects(&src, &c, spot, phrase) } else { align::target_phrase_rects(&c, spot, phrase) }, PHRASE);
            }
        }
        self.marks = marks;
    }

    /// 悬停处的译文因放不下被截断时，返回它的位置和全文，供展开。
    pub fn cut(&self) -> Option<(usize, Rect, String)> {
        let (_, page, spot) = self.hover.filter(|_| self.picked.is_none())?;
        let (_, c) = self.session()?.page(page)?;
        let b = c.blocks.get(spot.block).filter(|b| b.set.overflow)?;
        let rect = align::target_rects(&c, spot).into_iter().reduce(|a, r| a.union(&r))?;
        Some((page, rect, b.targets.iter().map(|t| t.text.as_str()).collect()))
    }

    // ---- 搜索 ----

    /// 查中文搜译文，否则搜原文；没显示译文时一律搜原文。
    fn find_side(&self, query: &str) -> Side {
        if self.shows(Side::Right) && query.chars().any(|c| matches!(c as u32, 0x3400..=0x9FFF)) { Side::Right } else { Side::Left }
    }

    /// 从当前页往后找，绕回开头。
    pub fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim().to_string();
        if let Some(c) = self.find.cancel.take() {
            c.cancel();
        }
        let side = self.find_side(&query);
        self.find = Find { query: query.clone(), side: Some(side), ..Default::default() };
        let Some(doc) = self.doc(side).filter(|_| !query.is_empty()) else { return cx.notify() };
        let (here, count) = (self.cam.current(), self.cam.len());
        let cancel = CancelToken::new();
        self.find.cancel = Some(cancel.clone());
        let (tx, rx) = async_channel::unbounded();
        let stop = cancel.clone();
        let _ = std::thread::Builder::new().name("search".into()).spawn(move || {
            let _ = doc.search(&query, SearchOptions::default(), (here..count).chain(0..here), &stop, |_, hits| tx.send_blocking(hits).is_ok());
        });
        cx.spawn(async move |this, cx| {
            loop {
                let hits = rx.recv().await;
                let done = hits.is_err();
                let alive = this.update(cx, |v: &mut DocView, cx| {
                    if cancel.is_cancelled() {
                        return;
                    }
                    v.find.hits.extend(hits.unwrap_or_default());
                    v.find.done = done;
                    if v.find.current.is_none() && !v.find.hits.is_empty() {
                        v.show_hit(0, cx);
                    }
                    cx.notify();
                });
                if done || alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn step_hit(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.find.hits.len();
        if n > 0 {
            let i = self.find.current.unwrap_or(0);
            self.show_hit(if forward { (i + 1) % n } else { (i + n - 1) % n }, cx);
        }
    }

    fn show_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        self.find.current = Some(i);
        let hit = &self.find.hits[i];
        let (page, r) = (hit.page, hit.rects.first().copied().unwrap_or_default());
        // 已经在屏幕上就不动。
        let on = self.on_screen(page, r);
        if on.y0 < 40.0 || on.y1 > self.cam.viewport[1] - 40.0 {
            self.cam.go_to(page, Some((r.y0 - self.cam.viewport[1] * 0.3 / self.cam.zoom).max(0.0)));
        }
        self.moved(cx);
    }

    // ---- 画 ----

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // 正在写批注：方向键、空格归输入框，这里只管 Esc。
        if self.editing.as_ref().is_some_and(|x| x.input.focus_handle(cx).is_focused(window)) && e.keystroke.key != "escape" {
            return;
        }
        if e.keystroke.modifiers.modified() && !e.keystroke.modifiers.shift {
            return;
        }
        let page = self.cam.viewport[1] * 0.9;
        match e.keystroke.key.as_str() {
            "down" => self.scroll_by([0.0, 48.0], cx),
            "up" => self.scroll_by([0.0, -48.0], cx),
            "right" => self.scroll_by([48.0, 0.0], cx),
            "left" => self.scroll_by([-48.0, 0.0], cx),
            "pagedown" => self.scroll_by([0.0, page], cx),
            "pageup" => self.scroll_by([0.0, -page], cx),
            "space" => self.scroll_by([0.0, if e.keystroke.modifiers.shift { -page } else { page }], cx),
            "home" => self.go_to(0, None, cx),
            "end" => self.go_to(self.cam.len().saturating_sub(1), None, cx),
            "escape" => drop(self.dismiss(window, cx)),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// 布局得到栏的位置后准备这一帧。两栏等宽，以先布局的那栏为准。
    fn prepare(&mut self, side: Side, at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<PageDraw> {
        self.origin[side as usize] = at.origin;
        // 滚动条贴在整个阅读区的右边，不是左栏的右边；上下排时贯通两栏。
        if side == Side::Right || !self.shows(Side::Right) {
            let first = if self.shows(Side::Left) { self.origin[0] } else { at.origin };
            self.bar.0.borrow_mut().view = Bounds::from_corners(first, at.bottom_right());
        }
        let lead = if self.shows(Side::Left) { Side::Left } else { Side::Right };
        if side == lead {
            if self.cam.resize([at.size.width.into(), at.size.height.into()], window.scale_factor()) {
                // 目标位置是按原来的缩放算的。
                self.glide = None;
                match self.pending.take() {
                    Some((page, Goal::Page)) => self.cam.go_to(page, None),
                    Some((page, Goal::Place(offset))) => self.cam.return_to(page, offset),
                    None => {}
                }
                self.want();
            }
            if let Some(y) = self.bar.0.borrow_mut().asked.take() {
                self.glide = None;
                self.cam.scroll[1] = y;
                self.cam.clamp();
                self.want();
            }
            if let Some(g) = &mut self.glide {
                let now = Instant::now();
                let dt = now.duration_since(g.at).as_secs_f32().min(0.05);
                g.at = now;
                let left = g.to - self.cam.scroll[1];
                let step = left * (1.0 - (-18.0 * dt.max(0.008)).exp());
                if left.abs() < 0.6 {
                    self.cam.scroll[1] = g.to;
                    self.glide = None;
                } else {
                    self.cam.scroll[1] += step;
                }
                self.want();
                cx.defer_in(window, |_, _, cx| cx.notify());
            }
            self.linger(cx);
            let mut b = self.bar.0.borrow_mut();
            (b.at, b.height, b.pane) = (self.cam.scroll[1], self.cam.height(), self.cam.viewport[1]);
        }
        let Some(s) = self.session().cloned() else { return Vec::new() };
        let steady = self.zoomed.is_none_or(|t| t.elapsed() >= SETTLE);
        if steady {
            self.zoomed = None;
        }
        // 两栏的图块一起排队，所以每栏各调一次时都带上另一栏。
        let docs = [Side::Left, Side::Right].map(|x| self.shows(x).then(|| if x == Side::Left { s.left() } else { &s.right().doc }));
        let (draws, more) = self.tiles.frame(docs, &self.cam, steady, window);
        if more {
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        let [left, right] = draws;
        if side == Side::Left { left } else { right }
    }

    fn column(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let selection = cx.theme().selection;
        let mut over: Vec<(usize, Rect, Hsla)> = self.note_quads(side);
        over.extend(self.marks[side as usize].iter().map(|m| (m.page, m.rect, Hsla::from(rgba(m.color)))));
        if self.find.side == Some(side) {
            let vis = self.cam.visible();
            over.extend(self.find.hits.iter().enumerate().filter(|(_, h)| vis.contains(&h.page)).flat_map(|(i, h)| {
                let color: Hsla = rgba(if self.find.current == Some(i) { FOUND_HERE } else { FOUND }).into();
                h.rects.iter().map(move |r| (h.page, *r, color))
            }));
        }
        if self.selection.is_some_and(|(s, _)| s == side) {
            over.extend(self.selected().into_iter().flat_map(|(p, rects)| rects.into_iter().map(move |r| (p, r, selection.opacity(0.45)))));
        }
        let draw = canvas(
            {
                let view = view.clone();
                move |at, window, cx| view.update(cx, |v, cx| v.prepare(side, at, window, cx))
            },
            move |at, pages, window, cx| {
                let v = view.read(cx);
                let over: Vec<_> = over.iter().filter(|o| pages.iter().any(|p| p.page == o.0)).map(|(p, r, c)| (v.on_screen(*p, *r), *c)).collect();
                window.with_content_mask(Some(gpui_kit::ContentMask { bounds: at }), |window| {
                    for p in &pages {
                        p.paint(at.origin, window);
                    }
                    // 单独一层，保证盖在图块上面。
                    window.paint_layer(|window| {
                        for (r, color) in over {
                            window.paint_quad(fill(bounds(at.origin, r), color).corner_radii(px(2.0)));
                        }
                    });
                });
            },
        )
        .size_full();
        div()
            .id(if side == Side::Left { "left" } else { "right" })
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .cursor(if self.over_link && self.dragging.is_none() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, e, window, cx| v.mouse_down(side, e, window, cx)))
            .on_mouse_move(cx.listener(move |v, e, _, cx| v.mouse_move(side, e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |v, e, window, cx| v.mouse_up(side, e, window, cx)))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |v, e, window, cx| {
                    if v.selection.is_some_and(|(s, _)| s == side) {
                        v.mouse_up(side, e, window, cx)
                    }
                }),
            )
            .on_hover(cx.listener(|v, inside: &bool, _, cx| {
                if !inside {
                    v.set_hover(None, None, cx)
                }
            }))
            .on_scroll(cx.listener(move |v, e, _, cx| v.wheel(side, e, cx)))
            .on_pinch(cx.listener(move |v, e: &PinchEvent, _, cx| {
                let at = v.local(side, e.position);
                v.zoom_by(1.0 + e.delta, at, cx);
            }))
            .child(draw)
    }

    /// 关闭标签页前释放显存。
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
        self.close_note(window, cx);
        self.tiles.clear(window);
    }
}

impl Focusable for DocView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (line, ground, muted) = (theme.border, theme.muted, theme.muted_foreground);
        let base = div().id("doc").track_focus(&self.focus).size_full().relative().flex().bg(ground).on_key_down(cx.listener(|v, e, window, cx| v.key(e, window, cx)));
        let note = |t: String| div().size_full().flex().items_center().justify_center().text_color(muted).child(t);
        match &self.state {
            State::Opening => return base.child(note("正在打开……".into())),
            State::Failed(e) => return base.child(note(format!("打不开这个文件：{e}"))),
            State::Ready(_) => {}
        }
        let stacked = Shell::config(cx).stacked;
        let left = self.shows(Side::Left).then(|| self.column(Side::Left, cx).into_any_element());
        let right = self.shows(Side::Right).then(|| self.column(Side::Right, cx).into_any_element());
        let divider = (left.is_some() && right.is_some()).then(|| div().flex_shrink_0().map(|d| if stacked { d.h(px(1.0)) } else { d.w(px(1.0)) }).bg(line));
        base.when(stacked, |d| d.flex_col())
            .children(left)
            .children(divider)
            .children(right)
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.bar)))
            .children(crate::card::card(self, cx))
    }
}

/// 滚动条和相机之间的转接：滚动条直接改位置，下一帧相机照做。
#[derive(Clone, Default)]
struct Bar(Rc<RefCell<BarState>>);

#[derive(Default)]
struct BarState {
    view: Bounds<Pixels>,
    at: f32,
    height: f32,
    /// 一栏的高度。
    pane: f32,
    asked: Option<f32>,
}

impl ScrollbarHandle for Bar {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().view
    }
    fn offset(&self) -> Point<Pixels> {
        gpui_kit::point(px(0.0), px(-self.0.borrow().at))
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        let mut b = self.0.borrow_mut();
        b.at = -f32::from(offset.y);
        b.asked = Some(b.at);
    }
    fn content_size(&self) -> gpui_kit::Size<Pixels> {
        let b = self.0.borrow();
        // 上下排时滚动条比一栏高，补上差的部分，拖到底才正好是文档末尾。
        size(b.view.size.width, b.view.size.height + px(b.height - b.pane))
    }
}

/// 在自己的线程上跑会阻塞的活（网络、大文件），结果从信道取。
pub fn blocking<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> async_channel::Receiver<T> {
    let (tx, rx) = async_channel::bounded(1);
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || drop(tx.send_blocking(f())));
    rx
}

fn flatten(items: &[OutlineItem], depth: usize, out: &mut Vec<TocRow>) {
    for i in items {
        if let Some(page) = i.page {
            out.push(TocRow { depth, title: i.title.trim().to_string().into(), page, top: i.top });
        }
        flatten(&i.children, depth + 1, out);
    }
}
