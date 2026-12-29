use std::fmt;
use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerError {
    QueueFull,
    Disconnected,
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkerError::QueueFull => write!(f, "Background I/O queue is busy; try again shortly."),
            WorkerError::Disconnected => write!(f, "Background worker pool is shut down."),
        }
    }
}

impl std::error::Error for WorkerError {}

/// Genuinely bounded background worker pool keeping blocking filesystem I/O off the GTK main thread.
/// Uses `sync_channel` with non-blocking `try_send` so UI threads never stall under heavy load.
#[derive(Clone)]
pub struct WorkerPool {
    sender: mpsc::SyncSender<Job>,
    capacity: usize,
}

impl WorkerPool {
    pub fn new(threads: usize, queue_capacity: usize) -> Self {
        let count = threads.clamp(1, 4);
        let capacity = queue_capacity.max(1);
        let (tx, rx) = mpsc::sync_channel::<Job>(capacity);
        let rx = Arc::new(Mutex::new(rx));

        for idx in 0..count {
            let rx_clone = Arc::clone(&rx);
            let _ = thread::Builder::new()
                .name(format!("nova-io-{idx}"))
                .spawn(move || loop {
                    let job = match rx_clone.lock() {
                        Ok(guard) => guard.recv(),
                        Err(_) => break,
                    };
                    match job {
                        Ok(f) => f(),
                        Err(_) => break,
                    }
                });
        }

        Self { sender: tx, capacity }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Submits a job without ever blocking the calling thread.
    /// Returns `Err(WorkerError::QueueFull)` when the bounded queue is saturated.
    pub fn try_spawn<F>(&self, f: F) -> Result<(), WorkerError>
    where
        F: FnOnce() + Send + 'static,
    {
        self.sender.try_send(Box::new(f)).map_err(|err| match err {
            TrySendError::Full(_) => WorkerError::QueueFull,
            TrySendError::Disconnected(_) => WorkerError::Disconnected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    #[test]
    fn rejects_jobs_when_bounded_queue_is_saturated() {
        let pool = WorkerPool::new(1, 1);
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));

        let e_bg = Arc::clone(&entered);
        let r_bg = Arc::clone(&release);
        pool.try_spawn(move || {
            e_bg.wait();
            r_bg.wait();
        })
        .expect("first job starts immediately");

        // Wait until worker thread is parked inside first job
        entered.wait();

        // Exactly 1 slot fits in the bounded queue
        pool.try_spawn(|| {}).expect("queue slot should accept job");

        // Subsequent job must be rejected immediately without blocking
        let err = pool.try_spawn(|| {}).expect_err("queue should be full");
        assert_eq!(err, WorkerError::QueueFull);

        // Unblock worker so thread cleans up cleanly
        release.wait();
    }

    #[test]
    fn executes_queued_jobs_and_tracks_capacity() {
        let pool = WorkerPool::new(2, 4);
        assert_eq!(pool.capacity(), 4);
        let counter = Arc::new(AtomicUsize::new(0));
        let (done_tx, done_rx) = mpsc::channel();
        for _ in 0..4 {
            let c = Arc::clone(&counter);
            let d = done_tx.clone();
            pool.try_spawn(move || {
                c.fetch_add(1, Ordering::Relaxed);
                let _ = d.send(());
            })
            .unwrap();
        }
        for _ in 0..4 {
            done_rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        }
        assert_eq!(counter.load(Ordering::Relaxed), 4);
    }
}
