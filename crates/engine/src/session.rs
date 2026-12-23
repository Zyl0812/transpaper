//! 一个打开的文档：按视口排队翻译、逐批更新右栏、查词。
//!
//! 界面只做三件事：告诉它看到了哪几页（`want`），收到通知后重画，按需查词（`lookup`）。

use crate::align::{self, Spot};
use crate::cache::{self, Cache};
use crate::compose::{self, Block, Composed};
use crate::language;
use crate::provider::{Failure, Provider};
use crate::right::Right;
use crate::segment::{self, Page, Survey, Unit};
use crate::translate::{self, lookup::Card};
use crate::typeset::{self, Target};
use reader_core::ocr::OcrCacheRef;
use reader_core::{CancelToken, Document, OcrCache, OcrEngine, OcrParams, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};

/// 一批请求最多带多少原文字符：小了首屏快，大了省提示词。约合 500 个 token。
const BATCH: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// 排队或正在切分。
    Waiting,
    /// 扫描页，正在识别文字。
    Recognizing,
    /// 已译完多少段、共多少段。
    Working(usize, usize),
    Done,
    /// 只切分好，没有要译文。
    Cut,
    /// 这一页没有可译的文字；`scan` 表示它是扫描图像，而且没有认出文字。
    Empty {
        scan: bool,
    },
    Failed(Failure),
}

struct Inner {
    doc: Document,
    /// 文件内容的哈希。
    hash: String,
    right: Right,
    cache: Cache,
    provider: RwLock<Arc<Provider>>,
    survey: OnceLock<Option<Survey>>,
    /// 首次遇到扫描页时才加载（模型几十兆）。
    ocr: OnceLock<Option<OcrEngine>>,
    ocr_cache: OcrCacheRef,
    /// 切分好的页，不论有没有译文。
    pages: Mutex<HashMap<usize, Arc<Page>>>,
    status: Mutex<HashMap<usize, Status>>,
    /// 界面要的页，按优先级；工作线程从前往后取还没做的。
    wanted: Mutex<Wanted>,
    wake: Condvar,
    /// 换模型时加一，旧结果作废。
    epoch: AtomicU64,
    requests: Gate,
    notify: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    stop: CancelToken,
    closed: AtomicBool,
}

#[derive(Default, PartialEq)]
struct Wanted {
    pages: Vec<usize>,
    /// 要不要译文；不要时只切分、识别，不联网。
    translate: bool,
}

/// 限制同时进行的请求数。
struct Gate(Mutex<usize>, Condvar);

impl Gate {
    fn run<T>(&self, limit: usize, f: impl FnOnce() -> T) -> T {
        let mut n = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= limit.max(1) {
            n = self.1.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        drop(n);
        let out = f();
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.1.notify_all();
        out
    }
}

/// 关闭时（最后一个句柄释放）工作线程自行退出。
pub struct Session {
    inner: Arc<Inner>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.inner.closed.store(true, Ordering::Release);
        self.inner.stop.cancel();
        self.inner.wake.notify_all();
    }
}

impl Session {
    pub fn open(path: &Path, password: Option<&str>, cache_root: &Path, provider: Provider) -> Result<Session> {
        let doc = Document::open_with_password(path, password)?;
        Ok(Self::with_document(doc, cache_root, provider))
    }

    pub fn with_document(doc: Document, cache_root: &Path, provider: Provider) -> Session {
        let hash = doc.engine_pdf().map(|p| cache::file_hash(p.data().as_ref())).unwrap_or_else(|| "unknown".into());
        let inner = Arc::new(Inner {
            right: Right::new(&doc),
            cache: Cache::open(cache_root, &hash),
            hash,
            doc,
            provider: RwLock::new(Arc::new(provider)),
            survey: OnceLock::new(),
            ocr: OnceLock::new(),
            ocr_cache: OcrCache::new(cache_root.join("ocr"), 64 << 20),
            pages: Mutex::default(),
            status: Mutex::default(),
            wanted: Mutex::default(),
            wake: Condvar::new(),
            epoch: AtomicU64::new(0),
            requests: Gate(Mutex::new(0), Condvar::new()),
            notify: Mutex::new(None),
            stop: CancelToken::new(),
            closed: AtomicBool::new(false),
        });
        for n in 0..3 {
            let inner = inner.clone();
            std::thread::Builder::new().name(format!("translate-{n}")).spawn(move || inner.work()).expect("启动翻译线程");
        }
        Session { inner }
    }

    /// 文件内容的哈希；批注、生词用它认文件。
    pub fn hash(&self) -> &str {
        &self.inner.hash
    }

    pub fn left(&self) -> &Document {
        &self.inner.doc
    }

    pub fn right(&self) -> &Right {
        &self.inner.right
    }

    /// 有新内容时调用（在后台线程上），用来唤醒界面。
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.inner.notify.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
    }

    /// 现在需要哪些页，重要的在前。没列出且还没开始的页不再翻译。`translate` 为假时只在本地
    /// 切分和识别（划词、批注要用），不请求模型。
    pub fn want(&self, pages: Vec<usize>, translate: bool) {
        let wanted = Wanted { pages, translate };
        let mut w = self.inner.wanted.lock().unwrap_or_else(|e| e.into_inner());
        if *w != wanted {
            *w = wanted;
            self.inner.wake.notify_all();
        }
    }

    /// 从 `page` 往后看几页，是不是英文；文字太少（比如扫描件还没识别）时返回 `None`。
    pub fn english(&self, page: usize) -> Option<bool> {
        language::english(&self.inner.doc, page)
    }

    pub fn status(&self, page: usize) -> Option<Status> {
        self.inner.status.lock().unwrap_or_else(|e| e.into_inner()).get(&page).cloned()
    }

    /// 换模型或重试：没译完的页重新排队，已译好的译文若模型没变就从缓存立即恢复。
    pub fn set_provider(&self, provider: Provider) {
        let i = &self.inner;
        let changed = {
            let mut p = i.provider.write().unwrap_or_else(|e| e.into_inner());
            let changed = p.model != provider.model;
            *p = Arc::new(provider);
            changed
        };
        i.epoch.fetch_add(1, Ordering::AcqRel);
        if changed {
            i.pages.lock().unwrap_or_else(|e| e.into_inner()).clear();
            i.status.lock().unwrap_or_else(|e| e.into_inner()).clear();
            i.right.clear();
        } else {
            i.status.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, s| matches!(s, Status::Done | Status::Cut | Status::Empty { .. }));
        }
        i.wake.notify_all();
    }

    /// 一页的切分结果；还没轮到这一页时没有。
    pub fn cut(&self, page: usize) -> Option<Arc<Page>> {
        self.inner.pages.lock().unwrap_or_else(|e| e.into_inner()).get(&page).cloned()
    }

    /// 已经有译文的页。
    pub fn page(&self, page: usize) -> Option<(Arc<Page>, Arc<Composed>)> {
        Some((self.cut(page)?, self.inner.right.page(page)?))
    }

    /// 查词：释义，以及它在原句里对应的片段。阻塞，放在后台线程调用。
    pub fn lookup(&self, page: usize, spot: Spot, picked: &str, picked_is_source: bool) -> std::result::Result<Card, Failure> {
        let (p, c) = self.page(page).ok_or_else(|| Failure::Temporary("这一页还没有译好".into()))?;
        self.ask(&align::source_text(&p, &c, spot), &c.blocks[spot.block].targets[spot.target].text, picked, picked_is_source)
    }

    /// 在没有译文的地方查原文里的词，`source` 是它所在的句子。阻塞，同上。
    pub fn gloss(&self, source: &str, picked: &str) -> std::result::Result<Card, Failure> {
        self.ask(source, "", picked, true)
    }

    fn ask(&self, source: &str, target: &str, picked: &str, picked_is_source: bool) -> std::result::Result<Card, Failure> {
        let provider = self.inner.provider.read().unwrap_or_else(|e| e.into_inner()).clone();
        let key = cache::card_key(&provider.model, source, picked, picked_is_source, !target.is_empty());
        if let Some(card) = self.inner.cache.card(&key) {
            return Ok(card);
        }
        let answer = provider.ask(translate::lookup::SYSTEM, &translate::lookup::request(source, target, picked, picked_is_source))?;
        let card = translate::lookup::parse(&answer);
        if card.meaning.is_empty() && card.context.is_empty() {
            return Err(Failure::Temporary("模型没有按格式回答，请再试一次".into()));
        }
        self.inner.cache.put_card(key, &card);
        Ok(card)
    }

    /// 阻塞到这几页都有结果（命令行用）。
    pub fn wait(&self, pages: &[usize]) {
        while pages.iter().any(|p| matches!(self.status(*p), None | Some(Status::Waiting | Status::Recognizing | Status::Working(..)))) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    pub fn source_rects(&self, page: usize, spot: Spot) -> Vec<reader_core::Rect> {
        self.page(page).map(|(p, c)| align::source_rects(&p, &c, spot)).unwrap_or_default()
    }
}

impl Inner {
    fn changed(&self) {
        let f = self.notify.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(f) = f {
            f();
        }
    }

    fn set(&self, epoch: u64, page: usize, s: Status) {
        if self.epoch.load(Ordering::Acquire) == epoch {
            self.status.lock().unwrap_or_else(|e| e.into_inner()).insert(page, s);
            self.changed();
        }
    }

    /// 工作线程：取一页，做完，再取。
    fn work(&self) {
        loop {
            let (page, epoch, translate) = {
                let mut w = self.wanted.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if self.closed.load(Ordering::Acquire) {
                        return;
                    }
                    let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
                    let todo = |p: &usize| match status.get(p) {
                        None => true,
                        Some(Status::Cut) => w.translate,
                        Some(_) => false,
                    };
                    if let Some(p) = w.pages.iter().copied().find(|p| *p < self.doc.page_count() && todo(p)) {
                        status.insert(p, Status::Waiting);
                        break (p, self.epoch.load(Ordering::Acquire), w.translate);
                    }
                    drop(status);
                    w = self.wake.wait(w).unwrap_or_else(|e| e.into_inner());
                }
            };
            self.process(page, epoch, translate);
        }
    }

    fn process(&self, n: usize, epoch: u64, translate: bool) {
        let survey = self.survey.get_or_init(|| Survey::new(&self.doc, &self.stop).ok());
        let Some(survey) = survey else {
            return self.set(epoch, n, Status::Failed(Failure::Refused("读不出这份文档的文字".into())));
        };
        let mut cut = segment::page(&self.doc, n, survey, &self.stop);
        if cut.as_ref().is_ok_and(|p| p.text.chars.is_empty() && !p.content.images.is_empty()) {
            self.set(epoch, n, Status::Recognizing);
            if self.recognize(n) {
                cut = segment::page(&self.doc, n, survey, &self.stop);
            }
        }
        let page = match cut {
            Ok(mut p) => {
                typeset::widen(&mut p.units);
                Arc::new(p)
            }
            Err(e) => return self.set(epoch, n, Status::Failed(Failure::Refused(e.to_string()))),
        };
        if self.epoch.load(Ordering::Acquire) == epoch {
            self.pages.lock().unwrap_or_else(|e| e.into_inner()).insert(n, page.clone());
        }
        if page.units.is_empty() {
            let scan = page.text.chars.is_empty() && !page.content.images.is_empty();
            return self.set(epoch, n, Status::Empty { scan });
        }
        if !translate {
            return self.set(epoch, n, Status::Cut);
        }
        let provider = self.provider.read().unwrap_or_else(|e| e.into_inner()).clone();
        let mut targets: Vec<Option<Vec<Target>>> = page.units.iter().map(|u| self.cache.unit(&provider.model, u)).collect();
        let total = targets.len();
        let missing: Vec<usize> = (0..total).filter(|&i| targets[i].is_none()).collect();
        self.show(epoch, n, &page, &targets);
        if missing.is_empty() {
            return self.set(epoch, n, Status::Done);
        }
        if !provider.configured() {
            return self.set(epoch, n, Status::Failed(Failure::Unconfigured));
        }
        self.set(epoch, n, Status::Working(total - missing.len(), total));

        let mut batches: Vec<Vec<usize>> = Vec::new();
        let mut size = usize::MAX;
        for i in missing {
            let len: usize = page.units[i].sentences.iter().map(|s| s.text.len()).sum();
            if size.saturating_add(len) > BATCH {
                batches.push(Vec::new());
                size = 0;
            }
            batches.last_mut().expect("刚放入一批").push(i);
            size += len;
        }
        let failure: Mutex<Option<Failure>> = Mutex::new(None);
        let state = Mutex::new(&mut targets);
        std::thread::scope(|scope| {
            for batch in &batches {
                let (page, provider, failure, state) = (&page, &provider, &failure, &state);
                scope.spawn(move || {
                    let done = self.requests.run(provider.concurrency, || {
                        // 排队期间用户可能已经翻走、换了模型，或别的批次已确认密钥无效。
                        let refused = matches!(*failure.lock().unwrap_or_else(|e| e.into_inner()), Some(Failure::Refused(_)));
                        if refused || self.stop.is_cancelled() || self.epoch.load(Ordering::Acquire) != epoch {
                            return Ok(Vec::new());
                        }
                        self.batch(page, batch, provider)
                    });
                    match done {
                        Err(e) => {
                            tracing::warn!("第 {} 页翻译失败：{e}", n + 1);
                            failure.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                        }
                        Ok(list) if list.is_empty() => {}
                        Ok(list) => {
                            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                            for (i, t) in list {
                                self.cache.put_unit(&provider.model, &page.units[i], &t);
                                s[i] = Some(t);
                            }
                            self.show(epoch, n, page, &s);
                            self.set(epoch, n, Status::Working(s.iter().flatten().count(), total));
                        }
                    }
                });
            }
        });
        let left = targets.iter().filter(|t| t.is_none()).count();
        let failure = failure.into_inner().unwrap_or_else(|e| e.into_inner());
        self.set(
            epoch,
            n,
            match failure {
                _ if left == 0 => Status::Done,
                Some(f) => Status::Failed(f),
                None => Status::Failed(Failure::Temporary(format!("有 {left} 段模型没有正确返回"))),
            },
        );
    }

    /// 识别一页扫描图，把文字并进左栏的文字层（左栏因此也能选字、搜索）。
    fn recognize(&self, n: usize) -> bool {
        let engine = self.ocr.get_or_init(|| OcrEngine::platform_default(models().as_deref(), vec!["en-US".into()], false).map_err(|e| tracing::warn!("文字识别不可用：{e}")).ok());
        let Some(engine) = engine else { return false };
        match self.doc.recognize_cached(n, engine, OcrParams { force: true, ..Default::default() }, Some(&self.ocr_cache), &self.stop) {
            Ok(page) => page.word_count() > 0,
            Err(e) => {
                tracing::warn!("第 {} 页识别失败：{e}", n + 1);
                false
            }
        }
    }

    /// 翻译一批段落。整批里不合格的段落单独再问一次。
    fn batch(&self, page: &Page, batch: &[usize], provider: &Provider) -> std::result::Result<Vec<(usize, Vec<Target>)>, Failure> {
        let units: Vec<&Unit> = batch.iter().map(|&i| &page.units[i]).collect();
        // 紧挨在前面的一句原文，帮助判断指代和术语。
        let context = batch[0].checked_sub(1).and_then(|i| page.units[i].sentences.last()).map_or("", |s| s.text.as_str());
        let answer = provider.ask(translate::SYSTEM, &translate::request(&units, context))?;
        let mut out = Vec::new();
        for ((&i, u), t) in batch.iter().zip(&units).zip(translate::parse(&answer, units.len())) {
            let Some(problem) = translate::check(u, &t) else {
                out.push((i, t));
                continue;
            };
            tracing::info!("第 {} 页第 {} 段重译：{problem:?}", page.page + 1, i + 1);
            let again = translate::parse(&provider.ask(translate::SYSTEM, &translate::request(&[*u], ""))?, 1).remove(0);
            // 两次里挑问题轻的：公式不齐可以修补，缺句不行。
            for mut t in [again, t] {
                match translate::check(u, &t) {
                    Some(translate::Problem::Missing | translate::Problem::Language) => continue,
                    Some(translate::Problem::Formulas) => translate::mend(u, &mut t),
                    None => {}
                }
                out.push((i, t));
                break;
            }
        }
        Ok(out)
    }

    /// 用目前已有的译文重排这一页。
    fn show(&self, epoch: u64, n: usize, page: &Arc<Page>, targets: &[Option<Vec<Target>>]) {
        // 显示时再补标点，缓存里存的始终是模型的原话。
        let mut targets = targets.to_vec();
        targets.iter_mut().zip(&page.units).for_each(|(t, u)| translate::punctuate(u, t.as_deref_mut().unwrap_or_default()));
        let blocks: Vec<Block> =
            targets.iter().enumerate().filter_map(|(unit, t)| t.as_ref().map(|t| Block { unit, targets: t.clone(), set: typeset::set(&page.units[unit], t) })).collect();
        if blocks.is_empty() || self.epoch.load(Ordering::Acquire) != epoch {
            return;
        }
        match compose::page(&self.doc, page, blocks) {
            Some(c) => {
                if c.missed > 0 {
                    tracing::warn!("第 {} 页有 {} 个原文字形没能隐藏", n + 1, c.missed);
                }
                self.right.put(n, Arc::new(c));
                self.changed();
            }
            None => tracing::warn!("第 {} 页合成失败", n + 1),
        }
    }
}

/// PP-OCR 模型的位置：Darkline 自己的模型目录，或本机安装的 Darkline 里带的那份。都没有时返回
/// `None`，由 Windows 自带的识别顶上（对歪斜、低清的扫描件明显差一些）。
fn models() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cache/reader-ocr/models"));
    let installed = std::env::var_os("LOCALAPPDATA").map(|h| PathBuf::from(h).join("Programs/Darkline/ocr-models"));
    let set = std::env::var_os("READER_OCR_MODELS").map(PathBuf::from);
    [set, home, installed].into_iter().flatten().find(|d| std::fs::read_dir(d).is_ok_and(|mut f| f.next().is_some()))
}

/// 默认缓存目录由桌面端给出；命令行可以指定。
pub fn cache_root(base: impl Into<PathBuf>) -> PathBuf {
    base.into().join("cache")
}
