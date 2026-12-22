//! 页面正文的字形，按内容流的绘制顺序、按“一次显示操作一组”收集。
//!
//! 引擎对每个 `Tj`/`TJ`/`'`/`"` 恰好回调一次 `draw_glyph_run`，所以这里的第 k 组就是内容流里
//! 第 k 个非空显示操作（`rewrite` 据此把“隐藏哪些字形”落回字节）。

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, Paint, RenderContent, SoftMask, TransformExt,
    interpret_page,
};
use kurbo::{Affine, BezPath, Point, Rect};
use reader_core::Document;

/// 一个字形。
#[derive(Clone, Debug)]
pub struct G {
    /// 字符码（内容流字符串里的原值），重画公式时原样写回。
    pub code: u32,
    pub text: String,
    /// 1 em 的字形空间到页面空间（左上角为原点、y 向下）；已去掉替代字体的宽度适配。
    pub em: Affine,
}

impl G {
    pub fn origin(&self) -> Point {
        self.em * Point::ORIGIN
    }
    /// 页面空间里的有效字号。
    pub fn size(&self) -> f64 {
        self.em.determinant().abs().sqrt()
    }
}

/// 一次显示操作画出的字形。
#[derive(Clone, Debug)]
pub struct Run {
    pub glyphs: Vec<G>,
    /// 填充色；图案填充和描边字记为 `None`（重画时退回黑色）。
    pub color: Option<[f32; 3]>,
    pub invisible: bool,
}

#[derive(Default)]
struct Collect {
    runs: Vec<Run>,
    /// 上一组是填充，且紧接着的描边会重复它（渲染模式 2：先填后描，同一操作回调两次）。
    filled: bool,
}

impl<'a> Device<'a> for Collect {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.filled = false;
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let glyphs: Vec<G> = run
            .glyphs()
            .iter()
            .map(|g| {
                let fit = match &**g {
                    Glyph::Outline(o) => o.fit(),
                    Glyph::Type3(_) => Affine::IDENTITY,
                };
                let unfit = if fit.determinant().abs() > 1e-9 { fit.inverse() } else { Affine::IDENTITY };
                let text = match g.as_unicode() {
                    Some(BfString::Char(c)) => c.to_string(),
                    Some(BfString::String(s)) => s,
                    None => String::new(),
                };
                G { code: g.char_code(), text, em: props.transform * g.transform() * unfit * Affine::scale(1000.0) }
            })
            .collect();
        let stroke = matches!(mode, DrawMode::Stroke(_));
        if stroke
            && self.filled
            && let Some(last) = self.runs.last()
            && last.glyphs.len() == glyphs.len()
            && last.glyphs.iter().zip(&glyphs).all(|(a, b)| a.code == b.code && (a.origin() - b.origin()).hypot() < 1e-3)
        {
            self.filled = false;
            return;
        }
        self.filled = matches!(mode, DrawMode::Fill(_));
        let color = match &props.paint {
            Paint::Color(c) if !stroke => {
                let [r, g, b, _] = c.to_rgba().components();
                Some([r, g, b])
            }
            _ => None,
        };
        self.runs.push(Run { glyphs, color, invisible: matches!(mode, DrawMode::Invisible) });
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.filled = false;
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// 收集第 `page` 页内容流（不含批注外观）的字形，以及用户空间到页面空间的变换。
pub fn collect(doc: &Document, page: usize) -> Option<(Vec<Run>, Affine)> {
    let pdf = doc.engine_pdf()?;
    let mut settings = InterpreterSettings { render_content: RenderContent::PAGE, ..Default::default() };
    // 按当前图层状态，和核心取字时一致：看不见的图层不出字形。
    settings.ocg_visibility = doc.engine_ocg_visibility();
    collect_in(&pdf, page, settings)
}

fn collect_in(pdf: &Pdf, page: usize, settings: InterpreterSettings) -> Option<(Vec<Run>, Affine)> {
    // 用一份脱离的页面副本，避免共享页面一直握着解码后的内容流。
    let page = pdf.pages().get(page)?.detached();
    let (w, h) = page.render_dimensions();
    let to_page = page.initial_transform(true).to_kurbo();
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(to_page, Rect::new(0.0, 0.0, w as f64, h as f64), &cache, page.xref(), settings);
    let mut dev = Collect::default();
    interpret_page(&page, &mut ctx, &mut dev);
    Some((dev.runs, to_page))
}
