//! Heap-owned requests: the queue owns the closure and the result slot. A
//! sender timing out can drop its slot while a late receiver safely completes.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

pub(super) fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) type Slot<R> = Arc<Mutex<Option<R>>>;
pub(super) type Job<T> = Box<dyn FnOnce(&mut T) + Send>;
pub(super) struct Queue<T> {
    dead: bool,
    jobs: VecDeque<Job<T>>,
}
impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            dead: false,
            jobs: VecDeque::new(),
        }
    }
}
impl<T> Queue<T> {
    pub fn push(&mut self, job: Job<T>) -> bool {
        if self.dead || self.jobs.len() >= 128 {
            return false;
        }
        self.jobs.push_back(job);
        true
    }
    pub fn take(&mut self) -> VecDeque<Job<T>> {
        std::mem::take(&mut self.jobs)
    }
    pub fn close(&mut self) {
        self.dead = true;
        self.jobs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uia_abandoned_sender_and_late_receiver_are_safe() {
        let mut queue = Queue::<u32>::default();
        let slot = Slot::default();
        let receiver = slot.clone();
        assert!(queue.push(Box::new(move |value| {
            *lock(&receiver) = Some(*value);
        })));
        let weak = Arc::downgrade(&slot);
        drop(slot);
        for job in queue.take() {
            job(&mut 17);
        }
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn uia_dead_queue_does_not_enqueue_and_queue_is_bounded() {
        let mut queue = Queue::<()>::default();
        for _ in 0..128 {
            assert!(queue.push(Box::new(|_| {})));
        }
        assert!(!queue.push(Box::new(|_| {})));
        queue.close();
        assert!(!queue.push(Box::new(|_| panic!("must not run"))));
        assert!(queue.take().is_empty());
    }
}
