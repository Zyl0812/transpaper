//! 右栏文档：没翻译的页直接用原文件，翻译好的页换成 `compose` 的结果。
//!
//! 它是 `reader-core` 的一个 `Backend`，所以选区、复制、搜索、分块渲染都和左栏走同一套代码。
//! 某页的译文换了，就把图层代数加一：视图会保留旧画面，直到新画面渲染好再换上，不会闪白。

use crate::compose::Composed;
use reader_core::backend::{Backend, DocInfo, PageContent, Rasterizer};
use reader_core::outline::{OutlineItem, PageAnnot, PageLink};
use reader_core::{Bitmap, CancelToken, Document, RenderRequest, Result, Size, display};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

pub struct Shared {
    base: Document,
    pages: RwLock<HashMap<usize, Arc<Composed>>>,
    generation: AtomicU64,
}

/// 右栏的句柄：换页用它，显示用 `doc`。
#[derive(Clone)]
pub struct Right {
    pub doc: Document,
    shared: Arc<Shared>,
}

impl Right {
    pub fn new(base: &Document) -> Right {
        let shared = Arc::new(Shared { base: base.clone(), pages: RwLock::default(), generation: AtomicU64::new(1) });
        Right { doc: Document::from_backend(Box::new(View(shared.clone()))), shared }
    }

    pub fn put(&self, page: usize, composed: Arc<Composed>) {
        self.shared.pages.write().unwrap_or_else(|e| e.into_inner()).insert(page, composed);
        self.changed();
    }

    /// 回到原文（换了模型、清了缓存）。
    pub fn clear(&self) {
        self.shared.pages.write().unwrap_or_else(|e| e.into_inner()).clear();
        self.changed();
    }

    pub fn page(&self, page: usize) -> Option<Arc<Composed>> {
        self.shared.page(page)
    }

    fn changed(&self) {
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        // 核心按文档缓存取过的字，换页后要重取。
        self.doc.trim_text();
    }
}

impl Shared {
    fn page(&self, page: usize) -> Option<Arc<Composed>> {
        self.pages.read().unwrap_or_else(|e| e.into_inner()).get(&page).cloned()
    }
    /// 负责画这一页的文档。
    fn doc(&self, page: usize) -> Document {
        self.page(page).map_or_else(|| self.base.clone(), |c| c.doc.clone())
    }
}

struct View(Arc<Shared>);

impl Backend for View {
    fn name(&self) -> &'static str {
        "bilingual"
    }
    fn page_count(&self) -> usize {
        self.0.base.page_count()
    }
    fn page_size(&self, page: usize) -> Result<Size> {
        self.0.base.page_size(page)
    }
    fn page_sizes(&self) -> Vec<Size> {
        self.0.base.page_sizes()
    }
    fn info(&self) -> DocInfo {
        self.0.base.info()
    }
    fn layer_generation(&self) -> u64 {
        self.0.generation.load(Ordering::Acquire) + self.0.base.layer_generation()
    }
    fn outline(&self) -> Vec<OutlineItem> {
        self.0.base.outline()
    }
    fn resolve_named_dest(&self, name: &str) -> Option<(usize, Option<f32>)> {
        self.0.base.resolve_named_dest(name)
    }
    fn links(&self, page: usize) -> Vec<PageLink> {
        self.0.doc(page).links(page)
    }
    fn annots(&self, page: usize) -> Vec<PageAnnot> {
        self.0.doc(page).annots(page).to_vec()
    }
    fn content(&self, page: usize) -> Result<PageContent> {
        match self.0.page(page) {
            Some(c) => Ok(PageContent { glyphs: c.glyphs.clone(), ..Default::default() }),
            None => Ok(self.0.base.styled_page(page)?.1),
        }
    }
    fn rasterizer(&self) -> &dyn Rasterizer {
        self
    }
    fn display_list(&self, page: usize, scale: f32, opts: display::ListOptions) -> Option<display::PageList> {
        self.0.doc(page).display_list(page, scale, opts)
    }
    fn forget_lists(&self, pages: Range<usize>, vector: bool) {
        for p in pages {
            self.0.doc(p).forget_lists(p..p + 1, vector);
        }
    }
}

impl Rasterizer for View {
    fn render(&self, req: &RenderRequest, cancel: &CancelToken) -> Result<Bitmap> {
        self.0.doc(req.page).render(req, cancel)
    }
    fn render_into(&self, req: &RenderRequest, pixels: &mut [u8], stride: u32, cancel: &CancelToken) -> Result<Bitmap> {
        self.0.doc(req.page).render_into(req, pixels, stride, cancel)
    }
}
