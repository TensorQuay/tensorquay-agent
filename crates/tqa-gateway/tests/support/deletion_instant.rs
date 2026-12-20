//! A channel's deletion while its members' person is switched off (GW-I-444, GW-I-488): the messages that both take,
//! held by the test in the order it chooses. Used by `disabled_person_races.rs`.
use super::channel_agent::{Agent, channel, post, text};
use super::same_instant::until_waiting;
use super::support::{Fixture, TestResult};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// The administrator, and the person with a task of their own, as `disabled_person_races.rs` makes them.
struct World {
    admin: String,
    person: Uuid,
}

impl World {
    async fn new(f: &Fixture) -> Result<Self, Box<dyn std::error::Error>> {
        let (_, admin) = f.admin().await?;
        let (person, _) = f.member("person@example.com").await?;
        f.conversation(person.id).await?;
        Ok(Self {
            admin,
            person: person.id,
        })
    }

    /// The administrator switches the person off: the answer.
    async fn switch_off(&self, f: &Fixture) -> Result<(u16, Value), Box<dyn std::error::Error>> {
        let path = format!("/api/v1/users/{}", self.person);
        let body = Some(json!({"disabled": true}));
        super::support::call(f, Method::PATCH, &path, &self.admin, (body, None)).await
    }
}

/// Two agents of theirs are marked to be woken by two messages of a channel, the later one by the earlier message.
/// Switching them off takes the marks off both, while the channel's owner deletes it with its messages; nobody is woken
/// in this installation, so no turn keeps the two apart. The test holds one message's row until both wait: the later
/// one, where marks taken off agent by agent would begin; or the earlier one, with the later marked first, so that the
/// rows lie in the table against their order and a deletion that takes them as they lie begins at the wrong end.
/// `posted_at_once` stamps the later message before the earlier, as two posts at once leave them (each takes its time at
/// its transaction's start, its seq later under the channel's lock): the deletion's cascade takes a channel's messages
/// by their time (`channel_messages_day_idx`), so without its own lock in their order it begins at the wrong end.
pub async fn a_deletion_in_the_same_instant(
    pool: PgPool,
    later_first: bool,
    posted_at_once: bool,
) -> TestResult {
    let no_wakes = "[channels]\nwake_budget = 0\n";
    Box::pin(super::support::run_configured(pool, None, no_wakes, async |f| {
        let w = World::new(f).await?;
        let first = Agent::new(f, w.person, "First").await?;
        let second = Agent::new(f, w.person, "Second").await?;
        let members = [(&first, "member"), (&second, "member")];
        let id = channel(f, &w.admin, "Reports", &members).await?;
        let earlier = post(f, &w.admin, &id, text("One"), None).await?;
        let later = post(f, &w.admin, &id, text("Two"), None).await?;
        if posted_at_once {
            sqlx::query(
                "UPDATE channel_messages SET created_at = (SELECT created_at FROM channel_messages \
                 WHERE channel_id = $1::uuid AND seq = $2) - interval '1 millisecond' WHERE channel_id = $1::uuid AND seq = $3",
            )
            .bind(&id)
            .bind(i64::try_from(earlier)?)
            .bind(i64::try_from(later)?)
            .execute(&f.pool)
            .await?;
        }
        let mut marks = [(earlier, &second), (later, &first)];
        if later_first {
            marks.reverse();
        }
        for (seq, agent) in marks {
            sqlx::query("UPDATE channel_messages SET wakes = ARRAY[$3] WHERE channel_id = $1::uuid AND seq = $2")
                .bind(&id)
                .bind(i64::try_from(seq)?)
                .bind(agent.uuid)
                .execute(&f.pool)
                .await?;
        }
        let mut held = f.pool.begin().await?;
        sqlx::query("SELECT seq FROM channel_messages WHERE channel_id = $1::uuid AND seq = $2 FOR UPDATE")
            .bind(&id)
            .bind(i64::try_from(if later_first { earlier } else { later })?)
            .execute(&mut *held)
            .await?;
        let delete = async {
            until_waiting(&f.pool, 1).await?;
            let path = format!("/api/v1/channels/{id}");
            super::support::call(f, Method::DELETE, &path, &w.admin, (None, None)).await
        };
        let release = async {
            until_waiting(&f.pool, 2).await?;
            held.rollback().await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (off, deleted, released) = tokio::join!(w.switch_off(f), delete, release);
        released?;
        let ((off, first), (deleted, second)) = (off?, deleted?);
        assert_eq!((off, deleted), (200, 204), "{first} {second}");
        Ok(())
    }))
    .await
}
