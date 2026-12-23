//! GW-U-279 to GW-U-281: a `store_unavailable` answer says what kind of trouble it is (the database-stops design, D4
//! and D5), never the database's own text.
use super::{DiskFull, MARK_FOR};
use crate::GatewayError;
use axum::response::IntoResponse;
use std::{borrow::Cow, error::Error, fmt, time::Duration};
use tokio::time::Instant;

/// A database error as `PostgreSQL` sends it, with its SQLSTATE and a message that must never be shown.
#[derive(Debug)]
struct Refused(&'static str);
impl fmt::Display for Refused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("could not write init file f63-made-up-9")
    }
}
impl Error for Refused {}
impl sqlx::error::DatabaseError for Refused {
    fn message(&self) -> &'static str {
        "could not write init file f63-made-up-9"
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

/// The answer's `error` object.
async fn answered(error: GatewayError) -> Result<serde_json::Value, Box<dyn Error>> {
    let response = error.into_response();
    assert_eq!(response.status(), 503);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    let body: serde_json::Value = serde_json::from_slice(&bytes)?;
    Ok(body["error"].clone())
}

// TEST: GW-U-279
#[tokio::test]
async fn gw_u_279_a_disk_full_error_from_the_database_makes_answers_say_disk_full()
-> Result<(), Box<dyn Error>> {
    // PostgreSQL's connect-time FATAL "could not write init file" carries 53100, as a write on a full disk does.
    let error = GatewayError::from(sqlx::Error::Database(Box::new(Refused("53100"))));
    let body = answered(error).await?;
    assert_eq!(body["code"], "store_unavailable");
    assert_eq!(body["reason"], "disk_full");
    assert!(
        !body.to_string().contains("f63-made-up"),
        "never the database's own text: {body}"
    );
    Ok(())
}

// TEST: GW-U-280
#[test]
fn gw_u_280_the_disk_full_mark_says_so_for_ten_minutes_then_unreachable() {
    let mark = DiskFull::default();
    let start = Instant::now();
    assert!(!mark.recent(start), "no disk full seen: unreachable");
    mark.note(start);
    assert!(mark.recent(start));
    assert!(mark.recent(start + MARK_FOR - Duration::from_secs(1)));
    assert!(
        !mark.recent(start + MARK_FOR),
        "an old mark ages out: the database may be gone for another reason now"
    );
    // Another error with another SQLSTATE doesn't make it disk full.
    let other = DiskFull::default();
    other.note_error(&sqlx::Error::Database(Box::new(Refused("57P03"))), start);
    assert!(!other.recent(start));
    other.note_error(&sqlx::Error::Database(Box::new(Refused("53100"))), start);
    assert!(other.recent(start));
    assert_eq!(MARK_FOR, Duration::from_mins(10));
}

// TEST: GW-U-281
#[tokio::test]
async fn gw_u_281_a_newer_database_and_an_unreachable_one_say_so() -> Result<(), Box<dyn Error>> {
    let newer = answered(GatewayError::NewerDatabase {
        applied: 2,
        known: 1,
    })
    .await?;
    assert_eq!(newer["code"], "store_unavailable");
    assert_eq!(newer["reason"], "newer_database");
    let mark = DiskFull::default();
    assert_eq!(
        GatewayError::StoreUnavailable.store_reason_with(&mark, Instant::now()),
        Some("unreachable")
    );
    assert_eq!(
        GatewayError::NotFound.store_reason_with(&mark, Instant::now()),
        None
    );
    Ok(())
}

// TEST: GW-U-306
/// The database ended a statement that took too long, or waited too long for a row: it runs, and answers late.
#[tokio::test]
async fn gw_u_306_a_database_that_answers_late_isnt_called_unreachable()
-> Result<(), Box<dyn Error>> {
    let refused = || sqlx::Error::Io(std::io::ErrorKind::ConnectionRefused.into());
    for code in ["57014", "55P03"] {
        // Each sets the mark by itself: the one before it is gone.
        let gone = answered(GatewayError::from(refused())).await?;
        assert_eq!(gone["reason"], "unreachable");
        let late = answered(GatewayError::from(sqlx::Error::Database(Box::new(
            Refused(code),
        ))))
        .await?;
        assert_eq!(late["code"], "store_unavailable");
        assert_eq!(late["reason"], "slow", "{code}");
        assert!(!late.to_string().contains("f63-made-up"), "{late}");
    }
    // The pool has no connection left meanwhile: the same trouble.
    let waited = answered(GatewayError::from(sqlx::Error::PoolTimedOut)).await?;
    assert_eq!(waited["reason"], "slow");
    // Then its connection breaks: now it can't be reached.
    assert_eq!(
        answered(GatewayError::from(refused())).await?["reason"],
        "unreachable"
    );
    Ok(())
}
