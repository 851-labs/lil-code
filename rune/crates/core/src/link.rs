//! Carry results from background work to state on the UI thread.

use std::{
    future::Future,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
};
use tokio::{runtime::Handle, task::AbortHandle};

/// Work for the UI thread.
pub type Job<S> = Box<dyn FnOnce(&mut S) + Send>;
type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Link<S> {
    jobs: Sender<Job<S>>,
    wake: Arc<OnceLock<Wake>>,
    runtime: Handle,
    tasks: Arc<AtomicUsize>,
}

/// Counts a task until it ends, even when it's aborted.
struct Task(Arc<AtomicUsize>);

impl Task {
    fn new(tasks: &Arc<AtomicUsize>) -> Self {
        tasks.fetch_add(1, Ordering::SeqCst);
        Self(tasks.clone())
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl<S> Clone for Link<S> {
    fn clone(&self) -> Self {
        Self {
            jobs: self.jobs.clone(),
            wake: self.wake.clone(),
            runtime: self.runtime.clone(),
            tasks: self.tasks.clone(),
        }
    }
}

pub struct Inbox<S>(Receiver<Job<S>>);

pub fn link<S>(runtime: Handle) -> (Link<S>, Inbox<S>) {
    let (jobs, inbox) = channel();
    (
        Link {
            jobs,
            wake: Arc::default(),
            runtime,
            tasks: Arc::default(),
        },
        Inbox(inbox),
    )
}

impl<S: 'static> Link<S> {
    /// Set once at window setup. Jobs posted earlier wait in the inbox.
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.wake.set(Arc::new(wake)).ok();
    }

    /// Run a job against state on the UI thread.
    pub fn post(&self, job: impl FnOnce(&mut S) + Send + 'static) {
        if self.jobs.send(Box::new(job)).is_ok()
            && let Some(wake) = self.wake.get()
        {
            wake();
        }
    }

    /// Await work off the UI thread, then hand its output to state.
    pub fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        done: impl FnOnce(&mut S, T) + Send + 'static,
    ) -> AbortHandle {
        let link = self.clone();
        let task = Task::new(&self.tasks);
        self.runtime
            .spawn(async move {
                let output = work.await;
                link.post(move |state| done(state, output));
                drop(task);
            })
            .abort_handle()
    }

    /// How many tasks haven't handed over their output yet.
    pub fn running(&self) -> usize {
        self.tasks.load(Ordering::SeqCst)
    }

    pub fn runtime(&self) -> &Handle {
        &self.runtime
    }
}

impl<S> Inbox<S> {
    /// Everything ready now. Collect first so jobs can borrow all of state.
    pub fn drain(&self) -> Vec<Job<S>> {
        self.0.try_iter().collect()
    }
}
