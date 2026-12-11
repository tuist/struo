//! The first request to an origin goes alone.
//!
//! The HTTP client learns that an origin speaks HTTP/2 only from the TLS
//! handshake, so every request that starts before the first handshake
//! finishes opens a connection of its own. A burst of registry fetches then
//! opens dozens of connections, each paying its own TCP and TLS round trips,
//! where one multiplexed connection would carry them all. Holding the rest of
//! the burst until the first request has its response headers lets them share
//! that connection. An origin that speaks only HTTP/1.1 costs one request's
//! latency once per process, after which requests run concurrently as before.
//! The rest of the burst waits at most [`FIRST_REQUEST_WAIT`], so a server that
//! answers only once several requests have arrived cannot stall them.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use tokio::sync::watch;

/// Longer than a TLS handshake and first response usually take; past it,
/// waiting costs more than the separate connection it would save.
const FIRST_REQUEST_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Held by the first request to an origin until its response headers arrive
/// or it fails; dropping it releases every request waiting on that origin.
#[must_use]
pub(super) struct FirstRequest {
    _leader: Option<watch::Sender<()>>,
}

static ORIGINS: LazyLock<Mutex<HashMap<String, watch::Receiver<()>>>> =
    LazyLock::new(Default::default);

/// Wait for this origin's first request to settle, or become it.
pub(super) async fn first_request(url: &reqwest::Url) -> FirstRequest {
    let origin = url.origin().ascii_serialization();
    let waiting = {
        let mut origins = ORIGINS.lock().expect("origin gate lock");
        if let Some(receiver) = origins.get(&origin) {
            receiver.clone()
        } else {
            let (sender, receiver) = watch::channel(());
            origins.insert(origin, receiver);
            return FirstRequest {
                _leader: Some(sender),
            };
        }
    };
    let mut waiting = waiting;
    // The leader never sends: the channel closes when its turn is dropped.
    let settled = async { while waiting.changed().await.is_ok() {} };
    let _ = tokio::time::timeout(FIRST_REQUEST_WAIT, settled).await;
    FirstRequest { _leader: None }
}

/// Send `request` to `url` once its origin's first request has settled.
pub(super) async fn send(
    url: &reqwest::Url,
    request: reqwest::RequestBuilder,
) -> reqwest::Result<reqwest::Response> {
    let _first = first_request(url).await;
    request.send().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn url(origin: &str) -> reqwest::Url {
        reqwest::Url::parse(&format!("{origin}/index/entry")).unwrap()
    }

    #[tokio::test]
    async fn requests_wait_for_the_first_request_to_their_origin_only() {
        let leader = first_request(&url("https://gate-one.test")).await;
        let follower = tokio::spawn(async { first_request(&url("https://gate-one.test")).await });
        let other = tokio::time::timeout(
            Duration::from_secs(5),
            first_request(&url("https://gate-two.test")),
        )
        .await;
        assert!(other.is_ok(), "another origin waited on this one");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !follower.is_finished(),
            "a follower started before the first request settled"
        );
        drop(leader);
        drop(
            tokio::time::timeout(Duration::from_secs(5), follower)
                .await
                .expect("follower released when the first request settled")
                .unwrap(),
        );
    }

    #[tokio::test]
    async fn requests_after_the_first_run_concurrently() {
        drop(first_request(&url("https://gate-three.test")).await);
        let mut turns = Vec::new();
        for _ in 0..8 {
            turns.push(
                tokio::time::timeout(
                    Duration::from_secs(5),
                    first_request(&url("https://gate-three.test")),
                )
                .await
                .expect("a request waited after the origin's first request settled"),
            );
        }
    }

    // Some servers answer only once several requests have arrived, so a first
    // request that has not settled must not hold the rest of the burst.
    #[tokio::test(start_paused = true)]
    async fn followers_stop_waiting_for_a_first_request_that_does_not_settle() {
        let _leader = first_request(&url("https://gate-five.test")).await;
        let follower = tokio::spawn(async { first_request(&url("https://gate-five.test")).await });
        tokio::time::sleep(FIRST_REQUEST_WAIT.saturating_sub(Duration::from_millis(1))).await;
        assert!(!follower.is_finished(), "a follower stopped waiting early");
        tokio::time::sleep(Duration::from_millis(2)).await;
        drop(
            tokio::time::timeout(Duration::from_millis(1), follower)
                .await
                .expect("a follower waited past its bound")
                .unwrap(),
        );
    }

    // A first request that fails or times out is dropped like one that
    // succeeds, so its followers go ahead and try for themselves.
    #[tokio::test]
    async fn an_abandoned_first_request_releases_its_followers() {
        let leader = tokio::spawn(async {
            let _turn = first_request(&url("https://gate-four.test")).await;
            std::future::pending::<()>().await;
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let follower = tokio::spawn(async { first_request(&url("https://gate-four.test")).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!follower.is_finished());
        leader.abort();
        drop(
            tokio::time::timeout(Duration::from_secs(5), follower)
                .await
                .expect("follower released when the first request was abandoned")
                .unwrap(),
        );
    }
}
