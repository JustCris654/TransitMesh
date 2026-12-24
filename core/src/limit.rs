//! A limit on the searches of `/plan` that run at once.
//!
//! A search is almost only work for a processor. More of them than processors
//! do not end sooner: each one gets slower, for everybody. So some run, a few
//! wait, and the others get their answer at once.

use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::task::Poll;
use std::time::Duration;

use tm_contract::ErrorCode;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep, timeout, Instant};

use crate::ApiError;

/// Searches that may wait, for each one that may run.
const WAITING_PER_RUNNING: usize = 4;

/// For a search and its wait. A client can ask for less, not for more.
const DEADLINE: Duration = Duration::from_secs(30);

/// A search that does nothing for this long waits for a graph that hangs, and
/// lets another one run. Without this one such graph would stop all plans, also
/// those that do not need it.
const STALLED: Duration = Duration::from_millis(250);

/// When a client that was refused can try again (`retry-after`).
pub const RETRY_AFTER_S: u32 = 2;

pub struct Searches {
    running: Semaphore,
    waiting: Semaphore,
}

impl Searches {
    /// At most `limit` searches run at once.
    pub fn new(limit: usize) -> Searches {
        Searches {
            running: Semaphore::new(limit),
            waiting: Semaphore::new(limit * WAITING_PER_RUNNING),
        }
    }

    /// Runs `search` when it is its turn. Its place is free again when this
    /// future ends or is dropped, as it is when the client goes away.
    pub async fn run<T>(
        &self,
        search: impl Future<Output = Result<T, ApiError>>,
    ) -> Result<T, ApiError> {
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
        timeout(DEADLINE, in_turn).await.unwrap_or_else(|_| {
            let message = format!("no answer after {DEADLINE:?}");
            Err(ApiError::new(ErrorCode::Timeout, message))
        })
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
}
