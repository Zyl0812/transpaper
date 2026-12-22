//! 内核的命令行入口：不开窗口就能看切分、跑翻译、渲染左右两栏，供验证和排查。
//!
//! 接口配置取自环境变量 `BILINGUAL_BASE_URL`、`BILINGUAL_MODEL`、`BILINGUAL_API_KEY`。

use bilingual_engine::align::{self, Spot};
use bilingual_engine::provider::Provider;
use bilingual_engine::segment::{self, Survey};
use bilingual_engine::session::{Session, Status};
use reader_core::{Bitmap, CancelToken, Document, Rect, RenderRequest};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "用法：
  bilingual-cli segments <pdf> <页码>
  bilingual-cli page <pdf> <页码> -o <输出目录> [--cache <目录>] [--scale 2] [--mark <x>,<y>]
      翻译一页并写出 left.png、right.png；--mark 用右栏页面坐标（点）查一句，两边都标出来
  bilingual-cli lookup <pdf> <页码> <x>,<y> <选中的译文> [--cache <目录>]";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut words = Vec::new();
    let (mut out, mut cache, mut scale, mut mark) = (PathBuf::from("."), std::env::temp_dir().join("bilingual-cli"), 2.0f32, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{a} 缺少参数"));
        match a.as_str() {
            "-o" => out = value()?.into(),
            "--cache" => cache = value()?.into(),
            "--scale" => scale = value()?.parse().map_err(|_| "--scale 要数字")?,
            "--mark" => mark = Some(point(&value()?)?),
            _ => words.push(a),
        }
    }
    let [command, pdf, page, rest @ ..] = words.as_slice() else { return Err(USAGE.into()) };
    let page = page.parse::<usize>().ok().and_then(|p| p.checked_sub(1)).ok_or("页码从 1 开始")?;
    match command.as_str() {
        "segments" => segments(Path::new(pdf), page),
        "page" => {
            let s = translated(Path::new(pdf), page, &cache)?;
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            let (mut left, mut right) = (Vec::new(), Vec::new());
            if let Some((p, c)) = s.page(page) {
                let over = c.blocks.iter().filter(|b| b.set.overflow).count();
                let small = c.blocks.iter().filter(|b| b.set.formula_scale < 0.999).count();
                println!("{} 段译文，缩小字号 {small} 段，截断 {over} 段，未能隐藏的字形 {}", c.blocks.len(), c.missed);
                if let Some(spot) = mark.and_then(|m| align::at(&c, m)) {
                    left = align::source_rects(&p, &c, spot);
                    right = align::target_rects(&c, spot);
                }
            }
            for (name, doc, marks) in [("left.png", s.left(), left), ("right.png", &s.right().doc, right)] {
                let t = Instant::now();
                let mut b = doc.render(&RenderRequest::page(page, scale), &CancelToken::new()).map_err(|e| e.to_string())?;
                println!("{name} {}x{} 渲染 {:.0} ms", b.width, b.height, t.elapsed().as_secs_f64() * 1e3);
                tint(&mut b, &marks, scale);
                save(&out.join(name), &b)?;
            }
            println!("右栏文字：\n{}", s.right().doc.text_page(page).map_err(|e| e.to_string())?.text());
            Ok(())
        }
        "lookup" => {
            let [at, picked] = rest else { return Err(USAGE.into()) };
            let s = translated(Path::new(pdf), page, &cache)?;
            let (p, c) = s.page(page).ok_or("这一页没有译文")?;
            let spot: Spot = align::at(&c, point(at)?).ok_or("这个位置没有译文")?;
            let card = s.lookup(page, spot, picked, false).map_err(|e| e.to_string())?;
            println!("{card:#?}\n原文位置：{:?}", align::phrase_rects(&p, &c, spot, &card.counterpart));
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn point(s: &str) -> Result<reader_core::Point, String> {
    let (x, y) = s.split_once(',').ok_or("坐标写作 x,y")?;
    Ok(reader_core::Point { x: x.parse().map_err(|_| "坐标要数字")?, y: y.parse().map_err(|_| "坐标要数字")? })
}

fn segments(pdf: &Path, page: usize) -> Result<(), String> {
    let doc = Document::open(pdf).map_err(|e| e.to_string())?;
    let c = CancelToken::new();
    let t = Instant::now();
    let survey = Survey::new(&doc, &c).map_err(|e| e.to_string())?;
    let surveyed = t.elapsed();
    let p = segment::page(&doc, page, &survey, &c).map_err(|e| e.to_string())?;
    println!("测量 {:.0} ms，切分 {:.0} ms，{} 段", surveyed.as_secs_f64() * 1e3, (t.elapsed() - surveyed).as_secs_f64() * 1e3, p.units.len());
    for (i, u) in p.units.iter().enumerate() {
        let r = u.rect;
        println!(
            "\n#{i} {:?} {:?} [{:.0} {:.0} {:.0} {:.0}] 下沿 {:.0} 字号 {:.1} 粗{} 衬线{} 缩进 {:.1} {} 行",
            u.kind,
            u.align,
            r.x0,
            r.y0,
            r.x1,
            r.y1,
            u.floor,
            u.size,
            u.bold,
            u.serif,
            u.indent,
            u.lines.len()
        );
        for (k, s) in u.sentences.iter().enumerate() {
            println!("  [{}] {}", k + 1, s.text);
        }
        for (k, f) in u.formulas.iter().enumerate() {
            println!("  v{} = {}", k + 1, f.chars.iter().map(|&c| p.text.chars[c].c).collect::<String>());
        }
    }
    Ok(())
}

fn translated(pdf: &Path, page: usize, cache: &Path) -> Result<Session, String> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let provider = Provider { base_url: env("BILINGUAL_BASE_URL"), model: env("BILINGUAL_MODEL"), api_key: env("BILINGUAL_API_KEY"), ..Default::default() };
    let t = Instant::now();
    let s = Session::open(pdf, None, cache, provider).map_err(|e| e.to_string())?;
    s.want(vec![page]);
    s.wait(&[page]);
    println!("第 {} 页：{:?}，{:.0} ms", page + 1, s.status(page), t.elapsed().as_secs_f64() * 1e3);
    if let Some(Status::Failed(f)) = s.status(page) {
        eprintln!("{f}");
    }
    Ok(s)
}

fn tint(b: &mut Bitmap, rects: &[Rect], scale: f32) {
    for r in rects {
        for y in (r.y0 * scale).max(0.0) as u32..((r.y1 * scale) as u32).min(b.height) {
            for x in (r.x0 * scale).max(0.0) as u32..((r.x1 * scale) as u32).min(b.width) {
                let i = (y * b.width + x) as usize * 4;
                b.data[i + 2] = (u32::from(b.data[i + 2]) * 110 / 255) as u8;
            }
        }
    }
}

fn save(path: &Path, b: &Bitmap) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), b.width, b.height);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().and_then(|mut w| w.write_image_data(&b.data)).map_err(|e| e.to_string())
}
