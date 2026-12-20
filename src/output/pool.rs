//! Lends things out, and takes them back when they're dropped.

use std::mem;
use std::ops::{Deref, DerefMut};

use parking_lot::{Condvar, Mutex};
use triomphe::Arc;

struct State<T: Default> {
    /// The most recently returned item is last, and gets used first because it's the most likely to be in the cache.
    free: Vec<T>,

    stopped: bool,
}

struct Pool<T: Default> {
    state: Mutex<State<T>>,

    /// Notified when an item is returned or the pool is stopped.
    changed: Condvar,
}

/// The pool was stopped, so nothing more should be taken from it.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("the pool was stopped")]
pub struct Stopped;

pub struct PoolRef<T: Default>(Arc<Pool<T>>);
impl<T: Default> PoolRef<T> {
    pub fn new(items: Vec<T>) -> Self {
        Self(Arc::new(Pool {
            state: Mutex::new(State {
                free: items,
                stopped: false,
            }),

            changed: Condvar::new(),
        }))
    }

    fn lend(&self, item: T) -> Pooled<T> {
        Pooled {
            item,
            pool_ref: self.clone(),
        }
    }

    /// Takes an item, sleeping until one is returned if they're all in use. It's in the state that its last user left it.
    ///
    /// Once the pool is stopped, this always fails, even if there are free items.
    pub fn take(&self) -> Result<Pooled<T>, Stopped> {
        let mut state = self.0.state.lock();

        let item = loop {
            if state.stopped {
                return Err(Stopped);
            }

            match state.free.pop() {
                Some(item) => break item,
                None => self.0.changed.wait(&mut state),
            }
        };

        Ok(self.lend(item))
    }

    /// Takes an item like [`PoolRef::take`], but adds a new one to the pool if they're all in use. This never waits or
    /// fails.
    pub fn take_or_default(&self) -> Pooled<T> {
        let item = self.0.state.lock().free.pop();

        self.lend(item.unwrap_or_default())
    }

    /// Makes every [`PoolRef::take`] fail from now on, including ones that are already waiting. Items that have been taken
    /// aren't affected.
    pub fn stop(&self) {
        self.0.state.lock().stopped = true;
        self.0.changed.notify_all();
    }

    #[cfg(test)]
    pub fn free(&self) -> usize {
        self.0.state.lock().free.len()
    }
}
impl<T: Default> Clone for PoolRef<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// Something from a pool, which goes back when this is dropped.
pub struct Pooled<T: Default> {
    item: T,
    pool_ref: PoolRef<T>,
}
impl<T: Default> Drop for Pooled<T> {
    fn drop(&mut self) {
        let pool = &self.pool_ref.0;

        pool.state.lock().free.push(mem::take(&mut self.item));
        pool.changed.notify_one();
    }
}
impl<T: Default> Deref for Pooled<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.item
    }
}
impl<T: Default> DerefMut for Pooled<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.item
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn last_returned_item_is_used_first() {
        let pool_ref = PoolRef::new(vec![0; 3]);
        let items = [pool_ref.take().unwrap(), pool_ref.take().unwrap(), pool_ref.take().unwrap()];

        for (value, mut item) in (1..).zip(items) {
            *item = value;
        }

        assert_eq!(*pool_ref.take().unwrap(), 3);
    }

    #[test]
    fn take_waits_for_an_item() {
        let pool_ref = PoolRef::new(vec![0]);
        let item = pool_ref.take().unwrap();
        let (sender, receiver) = mpsc::channel();

        thread::scope(|scope| {
            scope.spawn(|| {
                let _item = pool_ref.take().unwrap();
                sender.send(()).unwrap();
            });

            assert!(
                receiver.recv_timeout(Duration::from_millis(50)).is_err(),
                "there was nothing to take"
            );

            drop(item);
            receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        });
    }

    #[test]
    fn take_or_default_adds_items_when_needed() {
        let pool_ref = PoolRef::new(vec![7]);

        let items = [pool_ref.take_or_default(), pool_ref.take_or_default()];
        assert_eq!((*items[0], *items[1]), (7, 0));

        drop(items);
        assert_eq!(pool_ref.free(), 2);
    }

    #[test]
    fn stopping_wakes_a_waiting_take() {
        let pool_ref = PoolRef::new(vec![5]);
        let item = pool_ref.take().unwrap();
        let (sender, receiver) = mpsc::channel();

        // not scoped, so that a take that never wakes up fails the test instead of hanging it
        thread::spawn({
            let pool_ref = pool_ref.clone();
            move || sender.send(pool_ref.take().err())
        });

        assert!(
            receiver.recv_timeout(Duration::from_millis(50)).is_err(),
            "there was nothing to take"
        );

        pool_ref.stop();
        assert_eq!(receiver.recv_timeout(Duration::from_secs(10)), Ok(Some(Stopped)));

        // what was already taken still works
        assert_eq!(*item, 5);
        drop(item);
        assert_eq!(pool_ref.free(), 1);
    }

    #[test]
    fn stopped_pool_lends_nothing_even_if_it_could() {
        let pool_ref = PoolRef::new(vec![0; 2]);

        pool_ref.stop();
        assert_eq!(pool_ref.free(), 2);
        assert_eq!(pool_ref.take().err(), Some(Stopped));
    }
}
