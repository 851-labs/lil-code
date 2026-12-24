//! Follow refresh hints. The stream carries no state and is never replayed.

use crate::{Api, Failure};
use lil_code_client::Event;
use lil_code_protocol::Refresh;
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub enum Pulse {
    /// Connected or reconnected. Refresh everything that's visible.
    Ready,
    /// One project, or everything when no project is named.
    Changed(Refresh),
    /// Disconnected. Mark views as stale until the next `Ready`.
    Lost(Failure),
    /// This app's own server restarted at another address. Nothing more
    /// arrives until the app connects again.
    Moved,
}

/// Resubscribe until the receiver goes away or the token is revoked.
pub async fn follow(api: Arc<Api>, mut emit: impl FnMut(Pulse) -> bool + Send) {
    let mut wait = Duration::from_millis(250);
    loop {
        let failure = match api.events().await {
            Ok(mut events) => loop {
                match events.next().await {
                    Ok(Some(Event::Ready)) => {
                        wait = Duration::from_millis(250);
                        if !emit(Pulse::Ready) {
                            return;
                        }
                    }
                    Ok(Some(Event::Changed(hint))) => {
                        if !emit(Pulse::Changed(hint)) {
                            return;
                        }
                    }
                    Ok(None) => break Failure::Offline,
                    Err(error) => break error.into(),
                }
            },
            Err(failure) => failure,
        };
        api.doubt();
        let stop = matches!(
            failure,
            Failure::Rejected {
                status: 401 | 403,
                ..
            }
        );
        if !emit(Pulse::Lost(failure)) || stop {
            return;
        }
        if api.moved().await {
            emit(Pulse::Moved);
            return;
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(8));
    }
}
