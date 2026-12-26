//! The tokio runtime the core runs on.
//!
//! Each thread that allocates can get a heap of its own from glibc (an arena), and an arena
//! keeps what its thread freed instead of giving it back to the system. So the app's memory
//! grows with its threads: tokio's default of one worker for each core started 32 workers on a
//! 32-core machine, and up to 512 threads for blocking work. The runtime holds both to a few.

/// The most threads the runtime runs its tasks on: one for each core, up to this.
pub const WORKERS: usize = 4;
/// The most threads the runtime runs blocking work on at once (`spawn_blocking`, and tokio's
/// own file reads). Enough for a few long jobs (an unpack, a backup, a move) beside the short
/// ones (covers, store reads).
pub const BLOCKING: usize = 16;

/// The runtime, on [`WORKERS`] threads at most and [`BLOCKING`] threads for blocking work.
pub fn build() -> std::io::Result<tokio::runtime::Runtime> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cores.min(WORKERS))
        .max_blocking_threads(BLOCKING)
        .enable_all()
        .build()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_runtime_runs_its_tasks_on_a_few_threads_whatever_the_cores() {
        let runtime = build().unwrap();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert_eq!(runtime.metrics().num_workers(), cores.min(WORKERS));
    }

    #[test]
    fn blocking_work_runs_on_a_few_threads_however_much_waits() {
        let runtime = build().unwrap();
        let threads = Arc::new(Mutex::new(HashSet::new()));
        runtime.block_on(async {
            let jobs: Vec<_> = (0..BLOCKING * 3)
                .map(|_| {
                    let threads = threads.clone();
                    tokio::task::spawn_blocking(move || {
                        threads.lock().unwrap().insert(std::thread::current().id());
                        std::thread::sleep(Duration::from_millis(30));
                    })
                })
                .collect();
            for job in jobs {
                job.await.unwrap();
            }
        });
        let used = threads.lock().unwrap().len();
        assert!(used <= BLOCKING, "{used} threads ran the blocking work");
    }
}
