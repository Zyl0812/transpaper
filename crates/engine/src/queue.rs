//! 请求排队：限制同时进行的请求数，空出名额时先发正在看的那页，页内从上到下。

use std::sync::{Condvar, Mutex, MutexGuard};

#[derive(Default)]
pub struct Queue {
    slots: Mutex<Slots>,
    wake: Condvar,
}

#[derive(Default)]
struct Slots {
    running: usize,
    next: u64,
    waiting: Vec<Entry>,
}

#[derive(Clone, Copy)]
struct Entry {
    id: u64,
    page: usize,
    batch: usize,
}

/// 排队的位置，丢掉就让出。
pub struct Ticket<'a> {
    queue: &'a Queue,
    entry: Entry,
}

/// 占着的一个名额，丢掉就空出来。
pub struct Running<'a>(&'a Queue);

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 先登记再去等：登记过的页即使还没切分好，后面的页也不会抢到它前头。
    pub fn enqueue(&self, page: usize, batch: usize) -> Ticket<'_> {
        let mut s = self.lock();
        s.next += 1;
        let entry = Entry { id: s.next, page, batch };
        s.waiting.push(entry);
        Ticket { queue: self, entry }
    }

    /// 优先级或取消状态变了，让等着的重新看一眼。
    pub fn recheck(&self) {
        // 先拿锁：正要去等的线程不会错过这次通知。
        drop(self.lock());
        self.wake.notify_all();
    }
}

impl<'a> Ticket<'a> {
    /// 等到轮到自己。`rank` 给出一页现在的优先级，小的在前；`None` 表示不用再发了。
    pub fn enter(self, limit: usize, rank: impl Fn(usize) -> Option<usize>) -> Option<Running<'a>> {
        let queue = self.queue;
        let mut s = queue.lock();
        loop {
            let key = |e: &Entry| rank(e.page).map(|r| (r, e.batch, e.id));
            let mine = key(&self.entry)?;
            if s.running < limit.max(1) && s.waiting.iter().filter_map(key).all(|k| k >= mine) {
                s.running += 1;
                return Some(Running(queue));
            }
            s = queue.wake.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.queue.lock().waiting.retain(|e| e.id != self.entry.id);
        self.queue.wake.notify_all();
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.lock().running -= 1;
        self.0.wake.notify_all();
    }
}
