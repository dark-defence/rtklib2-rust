//! Work in a thread of its own, so that drawing never waits: the thread gives one result,
//! shows how far it is, and can be told to stop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::time::Duration;

/// How far the work is, and whether it shall stop. The work writes the bytes and reads
/// the flag; its owner does the reverse.
#[derive(Debug, Default)]
pub(crate) struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    /// Says how many bytes the work has to read.
    pub(crate) fn set_total(&self, bytes: u64) {
        self.total.store(bytes, Ordering::Relaxed);
    }

    /// Adds bytes that the work has read.
    pub(crate) fn add_done(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    /// The bytes that the work has read.
    pub(crate) fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// The bytes to read; 0 while this is not known.
    pub(crate) fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    /// Tells the work to stop.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether the work shall stop.
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// What a job has when its owner asks.
#[derive(Debug, PartialEq)]
pub(crate) enum Polled<T> {
    /// The work goes on.
    Running,
    /// The result, which is given once.
    Done(T),
    /// The work ended without a result: it panicked, or no thread could start.
    Failed,
}

/// Calls its closure when it goes out of scope, also when the work panics.
struct Wake<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for Wake<F> {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake();
        }
    }
}

/// Work in a thread. After [`Polled::Done`] or [`Polled::Failed`] the job is spent.
/// Dropping it tells the work to stop and does not wait for it.
pub(crate) struct Job<T> {
    result: Receiver<T>,
    progress: Arc<Progress>,
}

impl<T: Send + 'static> Job<T> {
    /// Starts `work` in a thread with the name `name`. The thread calls `wake` when the
    /// work has ended, after the result can be had.
    pub(crate) fn start(
        name: &str,
        work: impl FnOnce(&Progress) -> T + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Job<T> {
        let (sender, result) = channel();
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        // A thread that does not start drops the sender, so the poll says "failed".
        let _ = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                // Locals drop in reverse order: the sender goes before `wake` is called.
                let _wake = Wake(Some(wake));
                let sender = sender;
                // The owner may be gone: then nobody wants the result.
                let _ = sender.send(work(&shared));
            });
        Job { result, progress }
    }

    /// The result when it is there. It never waits.
    pub(crate) fn poll(&mut self) -> Polled<T> {
        match self.result.try_recv() {
            Ok(value) => Polled::Done(value),
            Err(TryRecvError::Empty) => Polled::Running,
            Err(TryRecvError::Disconnected) => Polled::Failed,
        }
    }

    /// How far the work is.
    pub(crate) fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Tells the work to stop and waits for its end at most `limit`: for the end of the
    /// program, so that the work can clean up. Returns whether the work has ended. A
    /// result that is there is lost.
    pub(crate) fn stop(&mut self, limit: Duration) -> bool {
        self.progress.cancel();
        !matches!(
            self.result.recv_timeout(limit),
            Err(RecvTimeoutError::Timeout)
        )
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Sender;

    /// A wake that says on a channel that it was called.
    fn waker() -> (impl FnOnce() + Send + 'static, Receiver<()>) {
        let (sender, woken): (Sender<()>, _) = channel();
        (move || sender.send(()).expect("the test waits"), woken)
    }

    #[test]
    fn a_job_gives_its_result_once_and_wakes_its_owner() {
        let (go, wait) = channel::<()>();
        let (wake, woken) = waker();
        let mut job = Job::start(
            "test",
            move |progress| {
                progress.set_total(10);
                progress.add_done(4);
                progress.add_done(3);
                wait.recv().expect("the test says go");
                7
            },
            wake,
        );
        assert_eq!(job.poll(), Polled::Running);
        go.send(()).expect("the work waits");
        woken.recv().expect("the end wakes");
        assert_eq!((job.progress().done(), job.progress().total()), (7, 10));
        assert_eq!(job.poll(), Polled::Done(7));
        assert_eq!(job.poll(), Polled::Failed);
    }

    #[test]
    fn dropping_a_job_tells_its_work_to_stop_without_waiting() {
        let (go, wait) = channel::<()>();
        let (saw, seen) = channel();
        let job = Job::start(
            "test",
            move |progress| {
                wait.recv().expect("the test says go");
                saw.send(progress.is_cancelled()).expect("the test waits");
            },
            || {},
        );
        assert!(!job.progress().is_cancelled());
        // The work still waits here, so a drop that waited for it would never return.
        drop(job);
        go.send(()).expect("the work waits");
        assert_eq!(seen.recv(), Ok(true));
    }

    #[test]
    fn stop_waits_for_the_work_at_most_the_given_time() {
        let (go, wait) = channel::<()>();
        let mut job = Job::start(
            "test",
            move |progress| {
                wait.recv().expect("the test says go");
                progress.is_cancelled()
            },
            || {},
        );
        // The work still waits here, so only the limit can end the call.
        assert!(!job.stop(Duration::from_millis(20)));
        assert!(job.progress().is_cancelled());
        go.send(()).expect("the work waits");
        // Longer than the work needs on a loaded computer.
        assert!(job.stop(Duration::from_secs(60)));
        assert!(job.stop(Duration::from_millis(20)), "it has ended already");
    }

    #[test]
    fn work_that_panics_is_a_failed_job() {
        let (wake, woken) = waker();
        let mut job: Job<u8> = Job::start("test", |_| panic!("made-up panic"), wake);
        woken.recv().expect("a panic wakes too");
        assert_eq!(job.poll(), Polled::Failed);
    }
}
