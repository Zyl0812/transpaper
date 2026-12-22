//! 页面图块：向核心的渲染线程要图，转成 GPUI 的图片，不再用到的及时从显存释放。

use crate::camera::Camera;
use gpui_kit::{Bounds, Pixels, RenderImage, Window, point, px, size};
use reader_core::{Document, PageRenderer, Rect, TILE, TileJob, TileKey, TileKind};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// 渲染线程一侧的缓存上限。
const BUDGET: usize = 96 << 20;
/// 一帧最多上传几块：每块 1 MB，一次传太多会掉帧。
const UPLOADS: usize = 12;

#[derive(Clone)]
enum Paint {
    Image(Arc<RenderImage>),
    /// 整块同色（多半是白纸），不占显存。
    Solid([u8; 4]),
}

struct Shown {
    paint: Paint,
    /// 在页面上的像素位置，按图块自己的缩放。
    at: [u32; 4],
}

pub struct Tiles {
    renderer: PageRenderer,
    shown: HashMap<TileKey, Shown>,
}

/// 一栏里要画的一页。
pub struct PageDraw {
    pub page: usize,
    /// 相对视口左上角。
    pub rect: Rect,
    images: Vec<(Rect, Paint)>,
}

impl Tiles {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Tiles {
        let renderer = PageRenderer::new(0, BUDGET);
        renderer.set_notify(notify);
        Tiles { renderer, shown: HashMap::new() }
    }

    pub fn busy(&self) -> bool {
        self.renderer.busy()
    }

    /// 为两栏准备这一帧：排渲染任务、收下已画好的图块。返回每栏要画的页，以及是否还有图块
    /// 等着下一帧上传。`steady` 为假（正在连续缩放）时只用现有图块拉伸，不为每一步都重画。
    pub fn frame(&mut self, docs: [Option<&Document>; 2], cam: &Camera, steady: bool, window: &mut Window) -> ([Vec<PageDraw>; 2], bool) {
        let view = Rect::from_xywh(cam.scroll[0], cam.scroll[1], cam.viewport[0], cam.viewport[1]);
        let vis = cam.visible();
        let half = view.height() * 0.5;
        let near = cam.range(view.y0 - 2.0 * half, view.y1 + 2.0 * half);
        let rs = cam.zoom * cam.scale;
        let docs: Vec<Option<(&Document, u64)>> = docs.into_iter().map(|d| d.map(|d| (d, d.layer_generation()))).collect();
        let shown = || docs.iter().flatten().copied();

        let job = |doc: &Document, key: TileKey| TileJob { doc: doc.clone(), key };
        let mut jobs: Vec<TileJob> = Vec::new();
        let mut keep: HashSet<TileKey> = HashSet::new();
        // 先要看得见的整页预览，再从视口中间往外要清晰图块，最后是上下各一屏的预取。
        for (doc, layers) in shown() {
            jobs.extend(vis.clone().map(|i| job(doc, preview(doc, i, layers))));
        }
        let mut sharp: Vec<(f32, TileJob)> = Vec::new();
        for (doc, layers) in shown() {
            for i in vis.clone() {
                for key in cover(doc, i, layers, cam.page_rect(i), view, cam) {
                    let r = place(&key, cam.page_rect(i), cam);
                    let (dx, dy) = (r.center().x - view.center().x, r.center().y - view.center().y);
                    sharp.push((dx * dx + dy * dy, job(doc, key)));
                }
            }
        }
        sharp.sort_by(|a, b| a.0.total_cmp(&b.0));
        jobs.extend(sharp.into_iter().map(|s| s.1));
        keep.extend(jobs.iter().map(|j| j.key));
        for (doc, layers) in shown() {
            for i in near.clone().filter(|i| !vis.contains(i)) {
                let key = preview(doc, i, layers);
                keep.insert(key);
                jobs.push(job(doc, key));
            }
            let ahead = view.inflate(0.0, half);
            for i in near.clone() {
                jobs.extend(cover(doc, i, layers, cam.page_rect(i), ahead, cam).into_iter().filter(|k| !keep.contains(k)).map(|k| job(doc, k)));
            }
        }
        if steady {
            // 已经拿在手里的不用再排队。
            jobs.retain(|j| !self.shown.contains_key(&j.key));
            self.renderer.want(jobs);
        }

        let mut left = UPLOADS;
        let mut more = false;
        for key in &keep {
            if self.shown.contains_key(key) {
                continue;
            }
            if self.renderer.get(key).is_none_or(|t| t.provisional()) {
                continue;
            }
            if left == 0 {
                more = true;
                break;
            }
            if let Some(t) = self.renderer.take(key) {
                left -= usize::from(t.solid.is_none());
                let at = [t.x, t.y, t.bitmap.width, t.bitmap.height];
                let paint = match t.solid {
                    Some(c) => Paint::Solid(c),
                    None => match upload(t.bitmap.data, at[2], at[3]) {
                        Some(image) => Paint::Image(image),
                        None => continue,
                    },
                };
                self.shown.insert(*key, Shown { paint, at });
            }
        }

        // 某页的新图块还没到齐时，旧缩放、旧译文的图块继续垫着，换上时不闪白。
        let ids: Vec<u64> = shown().map(|(d, _)| d.id()).collect();
        let waiting: HashSet<(u64, u32)> = keep.iter().filter(|k| !self.shown.contains_key(k)).map(|k| (k.doc, k.page)).collect();
        let stale: Vec<TileKey> = self.shown.keys().filter(|k| !keep.contains(k) && !(ids.contains(&k.doc) && vis.contains(&(k.page as usize)) && (!steady || waiting.contains(&(k.doc, k.page))))).copied().collect();
        for key in stale {
            if let Some(Shown { paint: Paint::Image(image), .. }) = self.shown.remove(&key) {
                let _ = window.drop_image(image);
            }
        }

        let q = TileKey::quantize(rs);
        let draws = [0, 1].map(|side| {
            let Some((doc, layers)) = docs[side] else { return Vec::new() };
            vis.clone()
                .map(|page| {
                    let rect = cam.page_rect(page);
                    let mut images: Vec<(&TileKey, &Shown)> = self.shown.iter().filter(|(k, _)| k.doc == doc.id() && k.page as usize == page).collect();
                    // 预览垫底，然后是旧的，最上面是当前的。
                    images.sort_by_key(|(k, _)| (k.kind != TileKind::Preview, k.layers == layers, k.scale_q == q, k.layers, k.scale_q));
                    let origin = [snap(rect.x0 - cam.scroll[0], cam.scale), snap(rect.y0 - cam.scroll[1], cam.scale)];
                    let images = images
                        .into_iter()
                        .map(|(k, s)| {
                            // 当前缩放的图块严格落在设备像素上，文字才不发虚。
                            let f = if k.scale_q == q { 1.0 / cam.scale } else { cam.zoom / k.scale() };
                            let [x, y, w, h] = s.at.map(|v| v as f32 * f);
                            (Rect::from_xywh(origin[0] + x, origin[1] + y, w, h), s.paint.clone())
                        })
                        .collect();
                    PageDraw { page, rect: Rect::from_xywh(origin[0], origin[1], rect.width(), rect.height()), images }
                })
                .collect()
        });
        (draws, more)
    }

    /// 关闭文档时释放显存。
    pub fn clear(&mut self, window: &mut Window) {
        for (_, s) in self.shown.drain() {
            if let Paint::Image(image) = s.paint {
                let _ = window.drop_image(image);
            }
        }
    }
}

impl PageDraw {
    pub fn paint(&self, at: gpui_kit::Point<Pixels>, window: &mut Window) {
        window.paint_quad(gpui_kit::fill(bounds(at, self.rect), gpui_kit::white()));
        // 图块边缘不出纸。
        let mask = gpui_kit::ContentMask { bounds: bounds(at, self.rect) };
        window.with_content_mask(Some(mask), |window| {
            for (r, paint) in &self.images {
                let b = bounds(at, *r);
                match paint {
                    Paint::Image(image) => {
                        let _ = window.paint_image(b, b, Default::default(), image.clone(), 0, false);
                    }
                    Paint::Solid([r, g, bl, a]) => window.paint_quad(gpui_kit::fill(b, gpui_kit::rgba(u32::from_be_bytes([*r, *g, *bl, *a])))),
                }
            }
        });
    }
}

pub fn bounds(at: gpui_kit::Point<Pixels>, r: Rect) -> Bounds<Pixels> {
    Bounds { origin: at + point(px(r.x0), px(r.y0)), size: size(px(r.width()), px(r.height())) }
}

fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// 整页的低清预览：长边约 640 像素，与缩放无关，翻得再快也有东西可看。
fn preview(doc: &Document, page: usize, layers: u64) -> TileKey {
    let s = doc.page_size(page).unwrap_or_default();
    TileKey::preview(doc.id(), page, (640.0 / s.w.max(s.h).max(1.0)).clamp(0.2, 1.5)).with_layers(layers)
}

/// 盖住 `view` 里这一页所需的图块。
fn cover(doc: &Document, page: usize, layers: u64, rect: Rect, view: Rect, cam: &Camera) -> Vec<TileKey> {
    let r = rect.intersect(&view);
    if r.is_empty() {
        return Vec::new();
    }
    let side = TILE as f32 / cam.scale;
    let (c0, r0) = (((r.x0 - rect.x0) / side) as u32, ((r.y0 - rect.y0) / side) as u32);
    let (c1, r1) = (((r.x1 - rect.x0) / side).ceil() as u32, ((r.y1 - rect.y0) / side).ceil() as u32);
    (r0..r1).flat_map(|row| (c0..c1).map(move |col| (col, row))).map(|(col, row)| TileKey::tile(doc.id(), page, cam.zoom * cam.scale, col, row).with_layers(layers)).collect()
}

fn place(key: &TileKey, rect: Rect, cam: &Camera) -> Rect {
    let side = TILE as f32 / cam.scale;
    match key.kind {
        TileKind::Tile { col, row } => Rect::from_xywh(rect.x0 + f32::from(col) * side, rect.y0 + f32::from(row) * side, side, side),
        TileKind::Preview => rect,
    }
}

/// GPUI 的图片是 BGRA。
fn upload(mut data: Vec<u8>, w: u32, h: u32) -> Option<Arc<RenderImage>> {
    data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    let buffer = image::RgbaImage::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)])))
}
