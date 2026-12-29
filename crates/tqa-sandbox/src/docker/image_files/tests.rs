//! SBX-U-008 (engine side, without an engine): check containers are recognisable, unique, isolated and never started.
//! SBX-D-009 (without an engine): which listed leftovers a sweep removes.
use std::time::{Duration, SystemTime};

use bollard::models::ContainerSummary;

use super::{CHECK_LABEL, CHECK_PREFIX, MAX_SWEPT, check_body, check_name, due};
use crate::SandboxError;

#[test]
fn sbx_u_008_check_containers_are_named_labelled_and_without_a_network() {
    let (first, second) = (check_name(), check_name());
    assert!(first.starts_with(CHECK_PREFIX) && second.starts_with(CHECK_PREFIX));
    assert_ne!(first, second);
    let body = check_body("sha256:abc", "tqa-unit");
    assert_eq!(body.image.as_deref(), Some("sha256:abc"));
    assert_eq!(body.network_disabled, Some(true));
    assert_eq!(
        body.host_config
            .and_then(|host| host.network_mode)
            .as_deref(),
        Some("none")
    );
    let labels = body.labels.unwrap_or_default();
    assert_eq!(labels.get(CHECK_LABEL).map(String::as_str), Some("1"));
    assert_eq!(
        labels.get("tqa.instance").map(String::as_str),
        Some("tqa-unit")
    );
    // Nothing overrides what would run: the container is never started, so the image's own command stays inert.
    assert!(body.entrypoint.is_none() && body.cmd.is_none());
}

fn container(id: Option<&str>, created: Option<i64>) -> ContainerSummary {
    ContainerSummary {
        id: id.map(str::to_owned),
        created,
        ..Default::default()
    }
}

#[test]
fn sbx_d_009_a_sweep_takes_only_containers_at_least_the_bound_old() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let bound = Duration::from_mins(2);
    let listed = [
        container(Some("old"), Some(100)),
        container(Some("at-the-bound"), Some(880)),
        container(Some("fresh"), Some(881)),
        container(None, Some(100)),
        container(Some("no-time"), None),
        container(Some("before-the-epoch"), Some(-1)),
    ];
    assert_eq!(due(&listed, now, bound), ["old", "at-the-bound"]);
    // A bound longer than the clock reaches takes nothing.
    assert!(due(&listed, now, Duration::MAX).is_empty());
    // One sweep is bounded; the next start-up takes the rest.
    let many: Vec<_> = (0..=MAX_SWEPT)
        .map(|index| container(Some(&format!("c{index}")), Some(1)))
        .collect();
    assert_eq!(due(&many, now, bound).len(), MAX_SWEPT);
}

/// The disk as [`crate::flushed::Disk`] has it, noted: how far the file ran ahead of its flushes.
#[derive(Default)]
struct Noted {
    flushed: u64,
    flushes: usize,
    longest: u64,
    most_ahead: u64,
    fails_at: Option<usize>,
}
impl crate::flushed::Disk for Noted {
    fn flush(&mut self, file: &std::fs::File, _: u64, length: u64) -> std::io::Result<()> {
        if self.fails_at == Some(self.flushes) {
            return Err(std::io::Error::other("the disk is gone"));
        }
        let ahead = file.metadata()?.len() - self.flushed;
        self.most_ahead = self.most_ahead.max(ahead);
        self.longest = self.longest.max(length);
        self.flushed += length;
        self.flushes += 1;
        Ok(())
    }

    fn flush_all(&mut self, _: &std::fs::File) -> std::io::Result<()> {
        Err(std::io::Error::other("one file is flushed by itself"))
    }
}

/// An export as the engine streams it: `pieces` of `size` bytes.
fn export(
    pieces: usize,
    size: usize,
) -> impl futures::Stream<Item = Result<Vec<u8>, SandboxError>> + Unpin {
    futures::stream::iter((0..pieces).map(move |_| Ok(vec![7_u8; size])))
}

// TEST: SBX-U-032
/// An image's file system, up to 4 GB, is written no faster than the disk takes it, whatever the size of the engine's
/// pieces: the server's memory limit counts what isn't flushed.
#[tokio::test]
async fn sbx_u_032_an_images_export_never_runs_ahead_of_the_disk()
-> Result<(), Box<dyn std::error::Error>> {
    const STEP: u64 = crate::flushed::STEP;
    let folder = tempfile::tempdir()?;
    // Pieces that never end at a step, and one as large as a step and a half.
    for (pieces, size) in [(270, 100_003), (3, usize::try_from(STEP + STEP / 2)?)] {
        let file = folder.path().join(format!("rootfs-{pieces}.tar"));
        let disk = super::write_to(export(pieces, size), &file, Noted::default()).await?;
        let whole = u64::try_from(pieces * size)?;
        assert_eq!(std::fs::metadata(&file)?.len(), whole);
        assert_eq!(disk.flushed, whole, "all of it, its end too");
        assert!(disk.longest <= STEP, "{}", disk.longest);
        assert!(disk.most_ahead <= STEP, "{} ahead", disk.most_ahead);
    }
    Ok(())
}

// TEST: SBX-U-032
#[tokio::test]
async fn sbx_u_032_a_flush_or_a_stream_that_fails_fails_the_export()
-> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("rootfs.tar");
    for fails_at in [0, 1] {
        let disk = Noted {
            fails_at: Some(fails_at),
            ..Noted::default()
        };
        let failed = super::write_to(export(120, 100_003), &file, disk).await;
        assert!(
            matches!(failed, Err(SandboxError::Backend(_))),
            "{fails_at}"
        );
    }
    let cut = futures::stream::iter([Ok(vec![7_u8; 10]), Err(SandboxError::Timeout)]);
    let failed = super::write_to(cut, &file, Noted::default()).await;
    assert!(matches!(failed, Err(SandboxError::Timeout)));
    Ok(())
}
