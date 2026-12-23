//! 两栏共用的相机：页面竖排、缩放、滚动。
//!
//! 左右两栏页面尺寸相同、栏宽相同，所以只有一个相机，同步滚动和缩放不靠互相追赶。
//! 单位是窗口的逻辑像素；页面坐标是点，原点在页面左上角。

use reader_core::{Point, Rect, Size, TileKey};
use std::ops::Range;

/// 页与页之间、页与边缘之间。
const GAP: f32 = 12.0;
const ZOOM: Range<f32> = 0.2..8.0;

#[derive(Default)]
pub struct Camera {
    sizes: Vec<Size>,
    /// 每页之前所有页的高度之和（点）。
    before: Vec<f32>,
    widest: f32,
    pub zoom: f32,
    /// 跟随栏宽。
    pub fit: bool,
    pub scroll: [f32; 2],
    pub viewport: [f32; 2],
    /// 显示缩放（1.0、1.25、1.5……）。
    pub scale: f32,
}

impl Camera {
    pub fn new(sizes: Vec<Size>) -> Camera {
        let mut sum = 0.0;
        let before = sizes
            .iter()
            .map(|s| {
                sum += s.h;
                sum - s.h
            })
            .collect();
        let widest = sizes.iter().map(|s| s.w).fold(1.0, f32::max);
        Camera { before, widest, sizes, zoom: 1.0, fit: true, scroll: [0.0; 2], viewport: [0.0; 2], scale: 1.0 }
    }

    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    /// 缩放取到渲染器的 1/256 网格上，瓦片才能一个像素对一个像素，不被重采样。
    fn snap(&self, zoom: f32) -> f32 {
        TileKey::quantize(zoom.clamp(ZOOM.start, ZOOM.end) * self.scale) as f32 / 256.0 / self.scale
    }

    fn width(&self) -> f32 {
        (self.widest * self.zoom + 2.0 * GAP).max(self.viewport[0])
    }

    pub fn height(&self) -> f32 {
        let last = self.len().saturating_sub(1);
        self.before.get(last).map_or(0.0, |b| (b + self.sizes[last].h) * self.zoom + (last as f32 + 2.0) * GAP)
    }

    /// 第 `i` 页在内容里的位置。
    pub fn page_rect(&self, i: usize) -> Rect {
        let s = self.sizes[i];
        Rect::from_xywh((self.width() - s.w * self.zoom) * 0.5, self.before[i] * self.zoom + (i as f32 + 1.0) * GAP, s.w * self.zoom, s.h * self.zoom)
    }

    /// 与内容的 `y0..y1` 相交的页。
    pub fn range(&self, y0: f32, y1: f32) -> Range<usize> {
        let bottom = |i: usize| self.page_rect(i).y1;
        let (mut a, mut b) = (0, self.len());
        while a < b {
            let m = (a + b) / 2;
            if bottom(m) <= y0 { a = m + 1 } else { b = m }
        }
        let end = (a..self.len()).find(|&i| self.page_rect(i).y0 >= y1).unwrap_or(self.len());
        a..end
    }

    pub fn visible(&self) -> Range<usize> {
        self.range(self.scroll[1], self.scroll[1] + self.viewport[1])
    }

    /// 占视口最多的那一页。
    pub fn current(&self) -> usize {
        let (y0, y1) = (self.scroll[1], self.scroll[1] + self.viewport[1]);
        let shown = |i: &usize| {
            let r = self.page_rect(*i);
            r.y1.min(y1) - r.y0.max(y0)
        };
        self.visible().max_by(|a, b| shown(a).total_cmp(&shown(b)).then(b.cmp(a))).unwrap_or(0)
    }

    /// 视口里的一点落在哪一页的哪里。
    pub fn hit(&self, p: [f32; 2]) -> Option<(usize, Point)> {
        let (x, y) = (p[0] + self.scroll[0], p[1] + self.scroll[1]);
        self.range(y, y + 0.1).find_map(|i| {
            let r = self.page_rect(i);
            (x >= r.x0 && x <= r.x1 && y >= r.y0).then(|| (i, Point { x: (x - r.x0) / self.zoom, y: (y - r.y0) / self.zoom }))
        })
    }

    /// 拖选时用：落在页外就归到最近的一页的边上。
    pub fn nearest(&self, p: [f32; 2]) -> Option<(usize, Point)> {
        let (x, y) = (p[0] + self.scroll[0], p[1] + self.scroll[1]);
        let i = self.range(y, y + 0.1).next().unwrap_or(self.len().checked_sub(1)?);
        let (r, s) = (self.page_rect(i), self.sizes[i]);
        Some((i, Point { x: ((x - r.x0) / self.zoom).clamp(0.0, s.w), y: ((y - r.y0) / self.zoom).clamp(0.0, s.h) }))
    }

    pub fn clamp(&mut self) {
        let max = [self.width() - self.viewport[0], self.height() - self.viewport[1]];
        for (s, m) in self.scroll.iter_mut().zip(max) {
            *s = s.clamp(0.0, m.max(0.0));
        }
    }

    /// 栏的大小或显示缩放变了；跟随栏宽时重新适配。
    pub fn resize(&mut self, viewport: [f32; 2], scale: f32) -> bool {
        if self.viewport == viewport && self.scale == scale {
            return false;
        }
        let first = self.viewport[0] == 0.0;
        let anchor = self.anchor([0.0, 0.0]);
        (self.viewport, self.scale) = (viewport, scale);
        self.zoom = if self.fit { self.fitting() } else { self.snap(self.zoom) };
        if !first {
            self.restore(anchor, [0.0, 0.0]);
        }
        self.clamp();
        true
    }

    fn fitting(&self) -> f32 {
        // 取整后不能反而宽过栏。
        let z = (self.viewport[0] - 2.0 * GAP) / self.widest;
        self.snap(z - 0.5 / 256.0 / self.scale)
    }

    pub fn fit_width(&mut self) {
        let anchor = self.anchor([0.0, 0.0]);
        self.fit = true;
        self.zoom = self.fitting();
        self.restore(anchor, [0.0, 0.0]);
    }

    /// 视口里的一点对应的页和页内位置（可以在页外）。
    fn anchor(&self, at: [f32; 2]) -> (usize, f32, f32) {
        let (x, y) = (at[0] + self.scroll[0], at[1] + self.scroll[1]);
        let i = self.range(y, f32::MAX).start.min(self.len().saturating_sub(1));
        if self.len() == 0 {
            return (0, 0.0, 0.0);
        }
        let r = self.page_rect(i);
        (i, (x - r.x0) / self.zoom, (y - r.y0) / self.zoom)
    }

    fn restore(&mut self, (i, x, y): (usize, f32, f32), at: [f32; 2]) {
        if self.len() == 0 {
            return;
        }
        let r = self.page_rect(i);
        self.scroll = [r.x0 + x * self.zoom - at[0], r.y0 + y * self.zoom - at[1]];
        self.clamp();
    }

    /// 缩放到 `zoom`，视口里 `at` 处的内容不动。
    pub fn zoom_to(&mut self, zoom: f32, at: [f32; 2]) {
        let anchor = self.anchor(at);
        self.fit = false;
        self.zoom = self.snap(zoom);
        self.restore(anchor, at);
    }

    /// 视口上沿在哪一页的几分之几；和缩放、栏宽无关，存下来下次还能回到这里。
    pub fn place(&self) -> (usize, f32) {
        let (i, _, y) = self.anchor([0.0, 0.0]);
        (i, self.sizes.get(i).map_or(0.0, |s| y / s.h))
    }

    pub fn return_to(&mut self, page: usize, offset: f32) {
        if page < self.len() {
            let r = self.page_rect(page);
            self.scroll[1] = r.y0 + offset * (r.y1 - r.y0);
            self.clamp();
        }
    }

    /// 看得见一大块的页：露出一半以上，或占了视口的四成。
    pub fn facing(&self) -> Vec<usize> {
        let (y0, y1) = (self.scroll[1], self.scroll[1] + self.viewport[1]);
        let large = |i: &usize| {
            let r = self.page_rect(*i);
            let shown = r.y1.min(y1) - r.y0.max(y0);
            shown > 0.5 * (r.y1 - r.y0) || shown > 0.4 * self.viewport[1]
        };
        self.visible().filter(large).collect()
    }

    pub fn go_to(&mut self, page: usize, top: Option<f32>) {
        if page < self.len() {
            // 目标上方留一点空，标题不会贴着边。
            self.scroll[1] = self.page_rect(page).y0 + top.map_or(-GAP, |t| t * self.zoom - 24.0);
            self.clamp();
        }
    }
}
