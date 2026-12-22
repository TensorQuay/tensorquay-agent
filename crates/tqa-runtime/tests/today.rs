//! RT-I-090: every run's prompt says the day it started on, in the time zone its sandbox was started in (`TZ`), so an
//! invoice "dated today" carries the person's date (an agent dated a sale made on 22 Dec 2026 to 9 July).
#[path = "support/fixture.rs"]
mod support;
use support::*;
use tqa_runtime::Runtime;
use tqa_types::ServerFrame;

/// The last line of the system prompt of each run, one run per clock time, in one session in `zone`.
async fn days(
    zone: Option<&str>,
    times: &[&str],
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let f = Fixture::in_memory(times.iter().map(|_| answer()).collect()).await?;
    *f.time_zone.lock().map_err(|_| "zone")? = zone.map(str::to_owned);
    let runtime = Runtime::new(f.deps()?)?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let cancel = shutdown.clone();
    let task = tokio::spawn(async move { runtime.run(cancel).await });
    f.gateway.set_bound(true);
    f.gateway.wait_for_registrations(1).await?;
    for (index, time) in times.iter().enumerate() {
        f.wall.set(time);
        f.gateway.send(user()).await?;
        wait_for(|| {
            f.gateway
                .frames()
                .iter()
                .filter(|frame| {
                    matches!(frame, ServerFrame::Event { event, .. }
                        if event_name(event) == "run.completed")
                })
                .count()
                > index
        })
        .await?;
    }
    stop(shutdown, task).await?;
    let mut lines = Vec::new();
    for request in f.gateway.model_requests() {
        let system = request.body["messages"][0]["content"]
            .as_str()
            .ok_or("no system prompt")?;
        lines.push(
            system
                .lines()
                .find(|line| line.starts_with("Today is "))
                .ok_or("the prompt says no day")?
                .to_owned(),
        );
    }
    f.gateway.shutdown().await?;
    Ok(lines)
}

// TEST: RT-I-090
#[tokio::test]
async fn rt_i_090_a_run_says_the_day_it_is_where_its_person_is() -> TestResult {
    // Singapore is eight hours ahead: 15:59 UTC is a minute before midnight there. The task stays open over midnight.
    assert_eq!(
        days(
            Some("Asia/Singapore"),
            &["2026-12-22T15:59:00Z", "2026-12-22T16:01:00Z"]
        )
        .await?,
        [
            "Today is Tuesday, 22 December 2026 (Asia/Singapore).",
            "Today is Wednesday, 23 December 2026 (Asia/Singapore)."
        ]
    );
    // Already tomorrow in the east, still yesterday in the west; a zone with summer time.
    assert_eq!(
        days(Some("Asia/Singapore"), &["2026-12-31T23:30:00Z"]).await?,
        ["Today is Friday, 1 January 2027 (Asia/Singapore)."]
    );
    assert_eq!(
        days(
            Some("America/New_York"),
            &["2026-07-02T03:30:00Z", "2026-12-02T04:30:00Z"]
        )
        .await?,
        [
            "Today is Wednesday, 1 July 2026 (America/New_York).",
            "Today is Tuesday, 1 December 2026 (America/New_York)."
        ]
    );
    Ok(())
}

// TEST: RT-I-090
#[tokio::test]
async fn rt_i_090_without_a_zone_it_can_read_the_day_is_utc_and_says_so() -> TestResult {
    for zone in [
        None,
        Some(""),
        Some("Atlantis/Capital"),
        Some("../etc/passwd"),
        Some("/etc/localtime"),
        Some(":Asia/Singapore"),
        Some("SGT-8"),
        // A folder of zones, not a zone.
        Some("Asia"),
        Some("zone.tab"),
    ] {
        assert_eq!(
            days(zone, &["2026-12-22T23:30:00Z"]).await?,
            ["Today is Tuesday, 22 December 2026 (UTC)."],
            "{zone:?}"
        );
    }
    Ok(())
}
