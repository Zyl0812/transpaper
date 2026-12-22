//! 在内容流里隐藏指定的字形和细线，其余字节保持原样。
//!
//! 隐藏用文本渲染模式 3（`3 Tr`）而不是删字节：位置推进仍由引擎按原字体宽度计算，后面的
//! 字形一个点都不会移动，也就不需要自己读字宽。表单 XObject 里的正文在私有副本上改写。

use crate::glyphs::Run;
use kurbo::{Affine, Point, Rect};
use reader_ops::edit::content::{Operation, encode, parse_spans, splice};
use reader_ops::pdf::{Data, Dict, EditDoc, Obj, StreamObj};
use std::ops::Range;

/// 表单嵌套上限，与引擎的量级一致；再深的内容原样留下。
const MAX_DEPTH: usize = 12;

/// 要隐藏什么。
pub struct Hide<'a> {
    pub runs: &'a [Run],
    /// `glyphs[k][i]`：第 k 组第 i 个字形要隐藏。
    pub glyphs: &'a [Vec<bool>],
    /// 细线（分数线、根号横线、下划线）落在这里面就隐藏，页面空间。
    pub rules: &'a [Rect],
}

#[derive(Default)]
pub struct Rewritten {
    pub content: Vec<u8>,
    /// 新的页面资源（加入了改写后的表单）。
    pub resources: Dict,
    /// 每一组所用字体的资源对象，供公式原样重画。
    pub fonts: Vec<Option<Obj>>,
    /// 隐藏掉的细线，页面空间；属于公式的由 `compose` 随公式重画。
    pub rules: Vec<Rect>,
    /// 应隐藏却没能落到内容流上的字形数（0 表示完全对齐）。
    pub missed: usize,
}

pub fn page(d: &mut EditDoc, page: usize, to_page: Affine, hide: &Hide<'_>) -> Option<Rewritten> {
    let pid = d.page(page).ok()?;
    let pd = d.get_dict(pid)?;
    let res = d.inherited(pid, b"Resources").map(|o| d.resolve(&o)).and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let content = page_content(d, &pd)?;
    let mut w = Walk { d, hide, next: 0, fonts: vec![None; hide.runs.len()], done: vec![false; hide.runs.len()], forms: 0, rules: Vec::new() };
    let state = State { ctm: to_page, font: None, tr: 0 };
    let (content, resources) = w.stream(&content, &res, state, 0);
    let missed = hide.glyphs.iter().zip(&w.done).filter(|(_, done)| !**done).map(|(g, _)| g.iter().filter(|h| **h).count()).sum();
    let (fonts, rules) = (w.fonts, w.rules);
    Some(Rewritten { content, resources, fonts, rules, missed })
}

fn page_content(d: &EditDoc, pd: &Dict) -> Option<Vec<u8>> {
    let parts = match d.resolve(pd.get(b"Contents")?) {
        Obj::Array(a) => a.iter().map(|o| d.resolve(o)).collect(),
        o => vec![o],
    };
    let mut out = Vec::new();
    for p in parts {
        if let Obj::Stream(s) = p {
            out.extend(d.stream_decoded(&s)?);
            out.push(b'\n');
        }
    }
    Some(out)
}

#[derive(Clone)]
struct State {
    ctm: Affine,
    font: Option<Obj>,
    tr: i64,
}

struct Walk<'a, 'd> {
    d: &'d mut EditDoc,
    hide: &'a Hide<'a>,
    next: usize,
    fonts: Vec<Option<Obj>>,
    done: Vec<bool>,
    forms: usize,
    rules: Vec<Rect>,
}

impl Walk<'_, '_> {
    fn stream(&mut self, b: &[u8], res: &Dict, mut st: State, depth: usize) -> (Vec<u8>, Dict) {
        let (ops, spans, _) = parse_spans(b);
        let fonts = self.d.dget(res, b"Font").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        let xobjects = self.d.dget(res, b"XObject").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
        let mut added: Vec<(String, Obj)> = Vec::new();
        let mut edits: Vec<(Range<usize>, Vec<Operation>)> = Vec::new();
        let mut stack: Vec<State> = Vec::new();
        // 自上次绘制以来的路径操作：只认“单条直线描边”和“单个矩形填充”两种细线。
        let mut path: Vec<usize> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            let n = |k: usize| op.operands.get(k).and_then(Obj::as_f64).unwrap_or(0.0);
            match op.operator.as_str() {
                "q" => stack.push(st.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                "cm" => st.ctm *= Affine::new([n(0), n(1), n(2), n(3), n(4), n(5)]),
                "Tf" => st.font = op.operands.first().and_then(Obj::as_name).and_then(|name| fonts.get(name)).cloned(),
                "Tr" => st.tr = n(0) as i64,
                "gs" => {
                    // 图形状态字典也能设置字体。
                    let dict = self
                        .d
                        .dget(res, b"ExtGState")
                        .and_then(|o| o.as_dict().cloned())
                        .and_then(|g| self.d.dget(&g, op.operands.first()?.as_name()?))
                        .and_then(|o| o.as_dict().cloned());
                    if let Some(f) = dict.and_then(|g| self.d.dget(&g, b"Font")).and_then(|o| o.as_array().and_then(|a| a.first().cloned())) {
                        st.font = Some(f);
                    }
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    if let Some(new) = self.show(op, &st) {
                        edits.push((i..i + 1, new));
                    }
                }
                "Do" => {
                    if let Some(name) = op.operands.first().and_then(Obj::as_name)
                        && let Some(target) = xobjects.get(name)
                        && let Some(form) = self.form(target, res, &st, depth)
                    {
                        self.forms += 1;
                        let fresh = format!("BtF{}", self.forms);
                        edits.push((i..i + 1, vec![Operation::new("Do", vec![Obj::name(fresh.as_bytes())])]));
                        added.push((fresh, form));
                    }
                }
                "m" | "l" | "c" | "v" | "y" | "h" | "re" => path.push(i),
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                    if let Some(r) = thin(&ops, &path, op.operator.as_str(), st.ctm)
                        && self.hide.rules.iter().any(|h| h.contains(r.center()) && r.x0 >= h.x0 - 1.0 && r.x1 <= h.x1 + 1.0)
                    {
                        self.rules.push(r);
                        for &k in &path {
                            edits.push((k..k + 1, Vec::new()));
                        }
                        edits.push((i..i + 1, vec![Operation::new("n", Vec::new())]));
                    }
                    path.clear();
                }
                _ => {}
            }
        }
        let content = if edits.is_empty() { b.to_vec() } else { splice(b, &spans, &edits) };
        let mut res = res.clone();
        if !added.is_empty() {
            let mut x = xobjects;
            for (name, form) in added {
                x.set(name.as_bytes(), form);
            }
            res.set("XObject", Obj::Dict(x));
        }
        (content, res)
    }

    /// 表单里有要隐藏的字形时，返回改写后的私有副本。
    fn form(&mut self, target: &Obj, outer: &Dict, st: &State, depth: usize) -> Option<Obj> {
        let Obj::Stream(s) = self.d.resolve(target) else { return None };
        if s.dict.name(b"Subtype") != Some(b"Form") || depth >= MAX_DEPTH {
            return None;
        }
        let content = self.d.stream_decoded(&s)?;
        let own = self.d.dget(&s.dict, b"Resources").and_then(|o| o.as_dict().cloned());
        let m = s.dict.get(b"Matrix").map(|o| self.d.resolve(o)).and_then(|o| {
            let v: Vec<f64> = o.as_array()?.iter().filter_map(|x| self.d.resolve(x).as_f64()).collect();
            <[f64; 6]>::try_from(v).ok()
        });
        let inner = State { ctm: st.ctm * Affine::new(m.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])), ..st.clone() };
        let (new, res) = self.stream(&content, own.as_ref().unwrap_or(outer), inner, depth + 1);
        if new == content {
            return None;
        }
        let mut dict = s.dict.clone();
        for k in [&b"Filter"[..], b"DecodeParms", b"Length", b"F", b"FFilter", b"FDecodeParms"] {
            dict.remove(k);
        }
        dict.set("Resources", Obj::Dict(res));
        Some(Obj::Ref(self.d.add(Obj::Stream(Box::new(StreamObj { dict, data: Data::Bytes(new.into()) })))))
    }

    /// 与这个显示操作对应的字形组；要隐藏其中一部分时返回替换它的操作。
    fn show(&mut self, op: &Operation, st: &State) -> Option<Vec<Operation>> {
        let last = op.operands.last()?;
        let items: Vec<Obj> = match last {
            Obj::Array(a) => a.clone(),
            o => vec![o.clone()],
        };
        let bytes: Vec<u8> = items.iter().filter_map(|o| if let Obj::Str(s) = o { Some(s.as_slice()) } else { None }).flatten().copied().collect();
        if bytes.is_empty() {
            return None;
        }
        // 引擎不会为看不见的图层或没有字体的文字回调；那样的操作和下一组对不上，跳过即可。
        let run = self.hide.runs.get(self.next)?;
        let width = code_width(&bytes, run)?;
        let k = self.next;
        self.next += 1;
        self.fonts[k] = st.font.clone();
        self.done[k] = true;
        let hidden = &self.hide.glyphs[k];
        // 模式 4 以上参与裁剪，改成 3 会让后面的内容失去裁剪。
        if st.tr >= 3 || !hidden.iter().any(|h| *h) {
            return None;
        }
        let mode = |m: i64| Operation::new("Tr", vec![Obj::Int(m)]);
        let mut out = Vec::new();
        match op.operator.as_str() {
            "'" => out.push(Operation::new("T*", Vec::new())),
            "\"" => {
                out.push(Operation::new("Tw", vec![op.operands[0].clone()]));
                out.push(Operation::new("Tc", vec![op.operands.get(1)?.clone()]));
                out.push(Operation::new("T*", Vec::new()));
            }
            _ => {}
        }
        if hidden.iter().all(|h| *h) {
            out.push(mode(3));
            out.push(Operation::new("TJ", vec![Obj::Array(items)]));
            out.push(mode(st.tr));
            return Some(out);
        }
        // 按隐藏与否切成若干段；字距数字跟着它前面的段走，总推进量不变。
        let mut segments: Vec<(bool, Vec<Obj>)> = Vec::new();
        let mut g = 0;
        for item in items {
            let Obj::Str(s) = &item else {
                match segments.last_mut() {
                    Some(seg) => seg.1.push(item),
                    None => segments.push((hidden[0], vec![item])),
                }
                continue;
            };
            for code in s.chunks(width) {
                let h = hidden.get(g).copied().unwrap_or(false);
                g += 1;
                if segments.last().is_none_or(|seg| seg.0 != h) {
                    segments.push((h, Vec::new()));
                }
                let seg = &mut segments.last_mut()?.1;
                match seg.last_mut() {
                    Some(Obj::Str(open)) => open.extend_from_slice(code),
                    _ => seg.push(Obj::Str(code.to_vec())),
                }
            }
        }
        for (h, items) in segments {
            out.push(mode(if h { 3 } else { st.tr }));
            out.push(Operation::new("TJ", vec![Obj::Array(items)]));
        }
        out.push(mode(st.tr));
        Some(out)
    }
}

/// 字符码的字节数（1 或 2），并确认字节与这组字形的字符码逐个一致。
fn code_width(bytes: &[u8], run: &Run) -> Option<usize> {
    let n = run.glyphs.len();
    if bytes.len() == n && bytes.iter().zip(&run.glyphs).all(|(b, g)| u32::from(*b) == g.code) {
        return Some(1);
    }
    (bytes.len() == n * 2 && bytes.chunks(2).zip(&run.glyphs).all(|(b, g)| u32::from(b[0]) << 8 | u32::from(b[1]) == g.code)).then_some(2)
}

/// `path` 若恰好是一条水平/竖直细线（直线描边或不厚于 1.5 pt 的矩形填充），它的页面空间范围。
fn thin(ops: &[Operation], path: &[usize], paint: &str, ctm: Affine) -> Option<Rect> {
    let n = |i: usize, k: usize| ops[i].operands.get(k).and_then(Obj::as_f64);
    let r = match (path, paint) {
        ([a], "f" | "F" | "f*") if ops[*a].operator == "re" => {
            let (x, y, w, h) = (n(*a, 0)?, n(*a, 1)?, n(*a, 2)?, n(*a, 3)?);
            Rect::from_points(Point::new(x, y), Point::new(x + w, y + h))
        }
        ([a, b], "S" | "s") if ops[*a].operator == "m" && ops[*b].operator == "l" => Rect::from_points(Point::new(n(*a, 0)?, n(*a, 1)?), Point::new(n(*b, 0)?, n(*b, 1)?)),
        _ => return None,
    };
    let r = ctm.transform_rect_bbox(r);
    (r.width().min(r.height()) <= 1.5).then_some(r)
}

/// 供 `compose` 拼接自己的操作。
pub fn bytes(ops: &[Operation]) -> Vec<u8> {
    encode(ops)
}
