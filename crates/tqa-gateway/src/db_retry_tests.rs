//! GW-U-394: which failed transactions are played again, how often, and after what pause.
use super::{TRIES, again, pause};
use crate::GatewayError;
use std::{borrow::Cow, cell::Cell, error::Error, time::Duration};

/// A database error that carries only its state.
#[derive(Debug, thiserror::Error)]
#[error("made up")]
struct Refused(&'static str);
impl sqlx::error::DatabaseError for Refused {
    fn message(&self) -> &'static str {
        "made up"
    }
    fn code(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0))
    }
    fn as_error(&self) -> &(dyn Error + Send + Sync + 'static) {
        self
    }
    fn as_error_mut(&mut self) -> &mut (dyn Error + Send + Sync + 'static) {
        self
    }
    fn into_error(self: Box<Self>) -> Box<dyn Error + Send + Sync + 'static> {
        self
    }
    fn kind(&self) -> sqlx::error::ErrorKind {
        sqlx::error::ErrorKind::Other
    }
}

/// Plays a transaction whose first `fails` tries end with the state `code`: how often it was played, and its end.
async fn played(code: &'static str, fails: u32) -> (u32, Result<u32, GatewayError>) {
    let tries = Cell::new(0);
    let result = again(|| async {
        tries.set(tries.get() + 1);
        if tries.get() <= fails {
            Err(sqlx::Error::Database(Box::new(Refused(code))))?;
        }
        Ok(tries.get())
    })
    .await;
    (tries.get(), result)
}

// TEST: GW-U-394
#[tokio::test(start_paused = true)]
async fn gw_u_394_only_a_transaction_the_database_ended_for_another_is_played_again() {
    for code in ["40P01", "40001"] {
        assert!(
            matches!(played(code, 0).await, (1, Ok(1))),
            "{code}: one that ends well is played once"
        );
        assert!(matches!(played(code, 1).await, (2, Ok(2))), "{code}");
        assert!(matches!(played(code, 2).await, (3, Ok(3))), "{code}");
        assert!(
            matches!(
                played(code, u32::MAX).await,
                (TRIES, Err(GatewayError::StoreUnavailable))
            ),
            "{code}: one that never ends well is given up after {TRIES} tries"
        );
    }
    // A lock's time limit, a broken rule, a missing right, a shutdown: the caller's at once.
    for code in ["55P03", "23505", "42501", "57P01"] {
        assert!(
            matches!(
                played(code, 1).await,
                (1, Err(GatewayError::StoreUnavailable))
            ),
            "{code} is not played again"
        );
    }
    // A connection lost at the commit: whether it arrived, nobody knows.
    let tries = Cell::new(0);
    let lost = again(|| async {
        tries.set(tries.get() + 1);
        Err::<(), _>(GatewayError::from(sqlx::Error::PoolClosed))
    })
    .await;
    assert!(matches!(
        (tries.get(), lost),
        (1, Err(GatewayError::StoreUnavailable))
    ));
}

// TEST: GW-U-394
#[test]
fn gw_u_394_the_pauses_are_short_grow_and_are_uneven() {
    let all = |tries| (0..200).map(|_| pause(tries)).collect::<Vec<_>>();
    let (first, second) = (all(1), all(2));
    let within = |pauses: &[Duration], from, to| {
        pauses
            .iter()
            .all(|pause| (Duration::from_millis(from)..=Duration::from_millis(to)).contains(pause))
    };
    assert!(within(&first, 25, 50));
    assert!(within(&second, 100, 200));
    assert!(first.iter().any(|pause| *pause != first[0]), "uneven");
}
