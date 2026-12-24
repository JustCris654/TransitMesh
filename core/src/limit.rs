//! A limit on the searches of `/plan` that run at once.
//!
//! A search is work for a processor, with short waits for the graphs. More of them
//! than processors do not end sooner: each one gets slower, for everybody. So some
//! run, a few wait, and the others get their answer at once.

use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::task::Poll;
use std::time::Duration;

use tm_contract::metrics::Page;
use tm_contract::ErrorCode;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep, timeout, Instant};

use crate::ApiError;

/// Searches that may wait, for each one that may run.
const WAITING_PER_RUNNING: usize = 4;

/// For a search and its wait. A client can ask for less, not for more.
const DEADLINE: Duration = Duration::from_secs(30);

/// A search that does nothing for this long waits for a graph that is slow or
/// hangs, and lets another one run. The longer this is, the fewer such searches
/// stop all plans, also those that do not need that graph. Most calls take less.
const STALLED: Duration = Duration::from_millis(20);

/// When a client that was refused can try again (`retry-after`).
pub const RETRY_AFTER_S: u32 = 2;

/// Upper bounds, in seconds, of the times that are counted together.
const TIMES: [f64; 5] = [0.01, 0.05, 0.25, 1.0, 5.0];

pub struct Searches {
    limit: usize,
    running: Semaphore,
    waiting: Semaphore,
    in_progress: AtomicUsize,
    refused: AtomicU64,
    /// Of the searches that ended, their wait included, also of those that were
    /// abandoned: how many up to each of [`TIMES`] and above, and the sum in seconds.
    times: Mutex<([u64; TIMES.len() + 1], f64)>,
}

impl Searches {
    /// At most `limit` searches run at once.
    pub fn new(limit: usize) -> Searches {
        Searches {
            limit,
            running: Semaphore::new(limit),
            waiting: Semaphore::new(limit * WAITING_PER_RUNNING),
            in_progress: AtomicUsize::default(),
            refused: AtomicU64::default(),
            times: Mutex::default(),
        }
    }

    /// Runs `search` when it is its turn. Its place is free again when this
    /// future ends or is dropped, as it is when the client goes away.
    pub async fn run<T>(
        &self,
        search: impl Future<Output = Result<T, ApiError>>,
    ) -> Result<T, ApiError> {
        let mut progress = InProgress::new(self);
        let in_turn = async {
            let mut search = pin!(search);
            let mut turn = self.first_turn().await?;
            loop {
                if let Some(result) = until_stalled(search.as_mut()).await {
                    return result;
                }
                drop(turn);
                until_woken().await;
                turn = self.turn().await;
            }
        };
        let result = timeout(DEADLINE, in_turn).await.unwrap_or_else(|_| {
            let message = format!("no answer after {DEADLINE:?}");
            Err(ApiError::new(ErrorCode::Timeout, message))
        });
        progress.is_refused = matches!(&result, Err(e) if e.code == ErrorCode::TooManyRequests);
        result
    }

    pub fn write_metrics(&self, page: &mut Page) {
        let running = self.limit - self.running.available_permits();
        let waiting = self.limit * WAITING_PER_RUNNING - self.waiting.available_permits();
        let stalled = self.in_progress.load(Relaxed).saturating_sub(running + waiting);
        let help = "Searches of plans that run, wait for their first turn, or were stalled by a slow graph.";
        let mut now = page.gauge("tm_core_searches", help);
        now.add(&[("state", "running")], running as f64);
        now.add(&[("state", "waiting")], waiting as f64);
        now.add(&[("state", "stalled")], stalled as f64);
        let help = "Searches refused because too many were waiting.";
        page.counter("tm_core_searches_refused_total", help)
            .add(&[], self.refused.load(Relaxed) as f64);
        let help = "Time of the searches that ended, their wait included.";
        let times = self.times.lock().unwrap_or_else(|e| e.into_inner());
        page.histogram("tm_core_search_seconds", help, &TIMES, &times.0, times.1);
    }

    async fn first_turn(&self) -> Result<SemaphorePermit<'_>, ApiError> {
        if let Ok(turn) = self.running.try_acquire() {
            return Ok(turn);
        }
        let Ok(_place) = self.waiting.try_acquire() else {
            let message = "too many searches at the moment, try again later";
            return Err(ApiError::new(ErrorCode::TooManyRequests, message));
        };
        Ok(self.turn().await)
    }

    /// In the order of the calls.
    async fn turn(&self) -> SemaphorePermit<'_> {
        self.running.acquire().await.expect("it is never closed")
    }
}

/// A search from its call to its end, also when it is dropped before.
struct InProgress<'a> {
    searches: &'a Searches,
    started: Instant,
    is_refused: bool,
}

impl InProgress<'_> {
    fn new(searches: &Searches) -> InProgress<'_> {
        searches.in_progress.fetch_add(1, Relaxed);
        InProgress { searches, started: Instant::now(), is_refused: false }
    }
}

impl Drop for InProgress<'_> {
    fn drop(&mut self) {
        self.searches.in_progress.fetch_sub(1, Relaxed);
        if self.is_refused {
            self.searches.refused.fetch_add(1, Relaxed);
            return;
        }
        let elapsed_s = self.started.elapsed().as_secs_f64();
        let mut times = self.searches.times.lock().unwrap_or_else(|e| e.into_inner());
        times.0[TIMES.partition_point(|&t| t < elapsed_s)] += 1;
        times.1 += elapsed_s;
    }
}

/// The result of `search`, or `None` once nothing has woken it for [`STALLED`].
async fn until_stalled<T>(mut search: Pin<&mut impl Future<Output = T>>) -> Option<T> {
    let mut stalled = pin!(sleep(STALLED));
    poll_fn(|cx| {
        let is_stalled = stalled.as_mut().poll(cx).is_ready();
        // Always, or a wake that comes with the end of the time would be lost.
        match search.as_mut().poll(cx) {
            Poll::Ready(result) => Poll::Ready(Some(result)),
            Poll::Pending if is_stalled => Poll::Ready(None),
            Poll::Pending => {
                stalled.as_mut().reset(Instant::now() + STALLED);
                stalled.as_mut().poll(cx).map(|()| None)
            }
        }
    })
    .await
}

/// Until something wakes this task, as the search that it polled before will do.
async fn until_woken() {
    let mut is_woken = false;
    poll_fn(|_| match std::mem::replace(&mut is_woken, true) {
        true => Poll::Ready(()),
        false => Poll::Pending,
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};

    #[tokio::test]
    async fn a_place_is_free_again_after_every_end() {
        let searches = Searches::new(1);
        let mut all: Vec<_> = (0..1 + WAITING_PER_RUNNING)
            .map(|_| Box::pin(searches.run(pending::<Result<(), ApiError>>())))
            .collect();
        for search in &mut all {
            assert!(timeout(Duration::ZERO, search).await.is_err(), "it runs or waits");
        }
        for _ in 0..2 {
            let refused = searches.run(ready(Ok(()))).await.unwrap_err();
            assert_eq!(refused.code, ErrorCode::TooManyRequests);
        }
        // One that waits is abandoned: the next takes its place, not its turn.
        all.pop();
        let mut next = Box::pin(searches.run(ready(Ok(()))));
        assert!(timeout(Duration::ZERO, &mut next).await.is_err());
        // All the others too, also the one that runs.
        all.clear();
        assert_eq!(next.await, Ok(()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_search_that_hangs_does_not_stop_the_others() {
        let searches = Searches::new(1);
        let started = Instant::now();
        let slow = searches.run(async {
            sleep(4 * STALLED).await;
            Ok(started.elapsed())
        });
        let hangs = searches.run(pending::<Result<(), ApiError>>());
        let quick = searches.run(async { Ok(started.elapsed()) });
        let (slow, hangs, quick) = tokio::join!(slow, hangs, quick);
        assert!(slow.unwrap() < 5 * STALLED);
        assert!(quick.unwrap() < 3 * STALLED);
        assert_eq!(hangs.unwrap_err().code, ErrorCode::Timeout);
    }

    #[tokio::test(start_paused = true)]
    async fn the_page_shows_a_search_that_waits_for_a_graph_or_was_abandoned() {
        let searches = Searches::new(1);
        let shows = |line: &str| {
            let mut page = Page::default();
            searches.write_metrics(&mut page);
            let text = page.to_string();
            assert!(text.contains(&format!("{line}\n")), "no {line} in\n{text}");
        };
        let mut hangs = Box::pin(searches.run(pending::<Result<(), ApiError>>()));
        assert!(timeout(STALLED / 2, &mut hangs).await.is_err());
        shows(r#"tm_core_searches{state="running"} 1"#);
        shows(r#"tm_core_searches{state="stalled"} 0"#);
        assert!(timeout(STALLED, &mut hangs).await.is_err());
        shows(r#"tm_core_searches{state="running"} 0"#);
        shows(r#"tm_core_searches{state="stalled"} 1"#);
        drop(hangs);
        shows(r#"tm_core_searches{state="stalled"} 0"#);
        shows("tm_core_search_seconds_count 1");
    }
}
