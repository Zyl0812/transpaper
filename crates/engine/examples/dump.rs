use reader_core::Document;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = Document::open(&a[1]).unwrap();
    let p: usize = a[2].parse::<usize>().unwrap() - 1;
    let (y0, y1): (f32, f32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let (tp, c) = doc.styled_page(p).unwrap();
    for l in &tp.lines { if l.bbox.y1 > y0 && l.bbox.y0 < y1 { println!("L {:?} [{:.1} {:.1} {:.1} {:.1}] {:?}", l.chars, l.bbox.x0, l.bbox.y0, l.bbox.x1, l.bbox.y1, tp.text_range(l.chars.clone())); } }
    for r in &c.rules { if r.y1 > y0 && r.y0 < y1 { println!("R {r:?}"); } }
    for g in &c.glyphs { let b = g.quad.bbox(); if g.text.is_empty() && b.y1 > y0 && b.y0 < y1 { println!("G {b:?} {}", g.size); } }
}
