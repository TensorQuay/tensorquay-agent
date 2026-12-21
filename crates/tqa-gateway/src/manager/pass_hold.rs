//! A hold point in an admission pass, for tests only: between its read of the line and its read of the free places. It
//! makes a sandbox that ends while a pass reads reproducible (GW-I-491, GW-I-492). Nothing holds one unless a test asks;
//! there is no endpoint.
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

/// While held, the next admission pass waits at the point.
#[derive(Default)]
pub(super) struct PassGate {
    held: Mutex<Option<PassHold>>,
}

/// A held admission pass: a test waits until a pass reaches the point, does what it needs, then releases it. The pass
/// waits within its own store bound, so a test releases it well inside that.
#[derive(Clone)]
pub struct PassHold {
    reached: Arc<Notify>,
    release: Arc<Notify>,
}

impl PassHold {
    /// Waits until a pass has read the line and waits before it reads the free places.
    pub async fn reached(&self) {
        self.reached.notified().await;
    }

    /// Lets the waiting pass go on.
    pub fn release(&self) {
        self.release.notify_one();
    }
}

impl PassGate {
    /// Holds the next pass until the returned hold is released.
    pub(super) fn hold(&self) -> PassHold {
        let hold = PassHold {
            reached: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
        };
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(hold.clone());
        hold
    }

    /// Passes at once unless held; when held, says so and waits for the release (once).
    pub(super) async fn pass(&self) {
        let held = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(hold) = held {
            hold.reached.notify_one();
            hold.release.notified().await;
        }
    }
}
