use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, mpsc};

use super::renderer::CoverImage;

/// Loads cover pictures on two threads, in the order they were last asked for.
/// `J` says what to load, such as a file.
pub struct Loader<J> {
    shared: Arc<(Mutex<Work<J>>, Condvar)>,
    ready: mpsc::Receiver<(u64, usize, Option<CoverImage>)>,
}

struct Work<J> {
    wanted: Vec<(usize, J)>,
    /// Being loaded, or loaded and not collected yet.
    started: HashSet<usize>,
    /// Goes up when the list changes, so late pictures from the old list are ignored.
    list: u64,
    closed: bool,
}

impl<J: Send + 'static> Loader<J> {
    /// `on_ready` is called on a loading thread after each picture.
    pub fn new(
        load: impl Fn(J) -> Option<CoverImage> + Clone + Send + 'static,
        on_ready: impl Fn() + Clone + Send + 'static,
    ) -> Self {
        let shared = Arc::new((
            Mutex::new(Work {
                wanted: Vec::new(),
                started: HashSet::new(),
                list: 0,
                closed: false,
            }),
            Condvar::new(),
        ));
        let (send, ready) = mpsc::channel();
        for _ in 0..2 {
            let (shared, send) = (Arc::clone(&shared), send.clone());
            let (load, on_ready) = (load.clone(), on_ready.clone());
            std::thread::spawn(move || {
                while let Some((list, index, job)) = next(&shared) {
                    if send.send((list, index, load(job))).is_err() {
                        return;
                    }
                    on_ready();
                }
            });
        }
        Self { shared, ready }
    }

    /// Replaces what is waiting to be loaded, most important first.
    pub fn want(&self, jobs: impl IntoIterator<Item = (usize, J)>) {
        let mut work = self.shared.0.lock().unwrap();
        let started = std::mem::take(&mut work.started);
        work.wanted = jobs
            .into_iter()
            .filter(|(i, _)| !started.contains(i))
            .collect();
        work.started = started;
        drop(work);
        self.shared.1.notify_all();
    }

    /// The next finished picture. `None` inside means it could not be loaded.
    pub fn take_ready(&self) -> Option<(usize, Option<CoverImage>)> {
        loop {
            let (list, index, image) = self.ready.try_recv().ok()?;
            let mut work = self.shared.0.lock().unwrap();
            if list == work.list {
                work.started.remove(&index);
                return Some((index, image));
            }
        }
    }

    /// Call when the list of covers changes.
    pub fn reset(&self) {
        let mut work = self.shared.0.lock().unwrap();
        work.list += 1;
        work.wanted.clear();
        work.started.clear();
    }
}

fn next<J>(shared: &(Mutex<Work<J>>, Condvar)) -> Option<(u64, usize, J)> {
    let mut work = shared.0.lock().unwrap();
    while work.wanted.is_empty() && !work.closed {
        work = shared.1.wait(work).unwrap();
    }
    if work.closed {
        return None;
    }
    let (index, job) = work.wanted.remove(0);
    work.started.insert(index);
    Some((work.list, index, job))
}

impl<J> Drop for Loader<J> {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_all();
    }
}
