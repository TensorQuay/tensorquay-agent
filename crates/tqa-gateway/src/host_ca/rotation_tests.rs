//! A rotation of the install CA that stops part-way, and which sandboxes the previous CA is kept for (ADR-0037 §6).
use super::{HostCa, Rotated, Sandboxes, rotate};
use crate::GatewayError;
use std::{
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    time::Duration,
};
use time::OffsetDateTime;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const KEY: &str = "host-ca-key.pem";
const CERTIFICATE: &str = "host-ca.pem";
const PREVIOUS_KEY: &str = "host-ca-previous-key.pem";
const PREVIOUS_CERTIFICATE: &str = "host-ca-previous.pem";
const ROTATED: &str = "host-ca-rotated";
const ISSUING: &str = "host-ca-issuing";
const WAIT: Duration = Duration::from_secs(5);

/// A start of the gateway that finds one sandbox, made an hour ago.
async fn start(directory: &Path) -> Result<HostCa, GatewayError> {
    let now = OffsetDateTime::now_utc();
    let oldest = Some(now - time::Duration::hours(1));
    HostCa::load(directory, Sandboxes { now, oldest }, now, WAIT).await
}

/// `rotate-host-ca`: whether a new CA was made by this call.
async fn command(directory: &Path) -> Result<bool, GatewayError> {
    Ok(rotate(directory, OffsetDateTime::now_utc(), false, WAIT).await? == Rotated::New)
}

fn read(directory: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(directory.join(name)).ok()
}

/// The file names the directory holds, the lock left out.
fn files(directory: &Path) -> Result<Vec<String>, std::io::Error> {
    let mut names: Vec<String> = std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "host-ca.lock")
        .collect();
    names.sort();
    Ok(names)
}

/// A CA under `root`, and the same one after a whole rotation: their directories.
async fn before_and_after(root: &Path) -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let (before, after) = (root.join("before"), root.join("after"));
    start(&before).await?;
    copy(&before, &after)?;
    command(&after).await?;
    Ok((before, after))
}

fn copy(from: &Path, to: &Path) -> Result<(), std::io::Error> {
    std::fs::DirBuilder::new().mode(0o700).create(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        std::fs::copy(entry.path(), to.join(entry.file_name()))?;
    }
    Ok(())
}

/// What a start makes of the files, and what the command does.
struct Stop {
    at: &'static str,
    /// Each file there is, from before the rotation or after it.
    files: &'static [(&'static str, bool)],
    /// Whether the CA before the rotation issues again (undone), or stays beside a new one.
    previous: Option<bool>,
    /// The command: a new CA, the rotation finished, or refused.
    command: Option<bool>,
}

const BEFORE: bool = false;
const AFTER: bool = true;

/// Every point at which the steps of a rotation can stop, and the files of a CA before that a start or a hand left behind.
const STOPS: [Stop; 10] = [
    Stop {
        at: "the certificate moved",
        files: &[(KEY, BEFORE), (PREVIOUS_CERTIFICATE, AFTER)],
        previous: None,
        command: Some(true),
    },
    Stop {
        at: "the key moved too",
        files: &[(PREVIOUS_KEY, AFTER), (PREVIOUS_CERTIFICATE, AFTER)],
        previous: Some(true),
        command: Some(false),
    },
    Stop {
        at: "the time written",
        files: &[
            (PREVIOUS_KEY, AFTER),
            (PREVIOUS_CERTIFICATE, AFTER),
            (ROTATED, AFTER),
        ],
        previous: Some(true),
        command: Some(false),
    },
    Stop {
        at: "the new certificate made",
        files: &[
            (PREVIOUS_KEY, AFTER),
            (PREVIOUS_CERTIFICATE, AFTER),
            (ROTATED, AFTER),
            (CERTIFICATE, AFTER),
        ],
        previous: Some(true),
        command: Some(false),
    },
    Stop {
        at: "the older key forgotten",
        files: &[
            (KEY, AFTER),
            (CERTIFICATE, AFTER),
            (PREVIOUS_CERTIFICATE, AFTER),
            (ROTATED, AFTER),
            (ISSUING, AFTER),
        ],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "the older certificate lost",
        files: &[
            (KEY, AFTER),
            (CERTIFICATE, AFTER),
            (PREVIOUS_KEY, AFTER),
            (ROTATED, AFTER),
            (ISSUING, AFTER),
        ],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "only the older times left",
        files: &[
            (KEY, AFTER),
            (CERTIFICATE, AFTER),
            (ROTATED, AFTER),
            (ISSUING, AFTER),
        ],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "only when it was rotated left",
        files: &[(KEY, AFTER), (CERTIFICATE, AFTER), (ROTATED, AFTER)],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "only when it issued left",
        files: &[(KEY, AFTER), (CERTIFICATE, AFTER), (ISSUING, AFTER)],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "the time lost",
        files: &[
            (KEY, AFTER),
            (CERTIFICATE, AFTER),
            (PREVIOUS_KEY, AFTER),
            (PREVIOUS_CERTIFICATE, AFTER),
        ],
        previous: Some(true),
        command: None,
    },
];

fn stopped(stop: &Stop, before: &Path, after: &Path, place: &Path) -> Result<(), std::io::Error> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().mode(0o700).create(place)?;
    for (name, from) in stop.files {
        if *name == ISSUING {
            std::fs::write(place.join(name), "2026-01-01T00:00:00Z of-a-ca-before")?;
            continue;
        }
        let source = if *from == AFTER { after } else { before };
        std::fs::copy(source.join(name), place.join(name))?;
    }
    Ok(())
}

// TEST: GW-U-276
/// Wherever a rotation stopped, the next start finishes or undoes it and serves.
#[tokio::test]
async fn gw_u_276_a_start_repairs_a_rotation_that_stopped_part_way() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, after) = before_and_after(temporary.path()).await?;
    let old = start(&before).await?.certificates();
    let mut wrong = Vec::new();
    for (n, stop) in STOPS.iter().enumerate() {
        let place = temporary.path().join(format!("stop-{n}"));
        stopped(stop, &before, &after, &place)?;
        let loaded = match start(&place).await {
            Ok(loaded) => loaded.certificates(),
            Err(error) => {
                wrong.push(format!("{}: the start stops: {error}", stop.at));
                continue;
            }
        };
        let right = match stop.previous {
            None => loaded == old,
            Some(true) => loaded.len() == 2 && loaded[1..] == old[..] && loaded[0] != old[0],
            Some(false) => loaded.len() == 1 && loaded != old,
        };
        if !right {
            wrong.push(format!("{}: {} certificates", stop.at, loaded.len()));
        }
        // Nothing of a CA that isn't kept stays, and beside one that is, every file a release before this one needs.
        let left = match loaded.len() {
            1 => vec![KEY, CERTIFICATE],
            _ => vec![
                ISSUING,
                KEY,
                PREVIOUS_KEY,
                PREVIOUS_CERTIFICATE,
                ROTATED,
                CERTIFICATE,
            ],
        };
        if files(&place)? != left {
            wrong.push(format!("{}: the files left: {:?}", stop.at, files(&place)?));
        }
        // The next start finds nothing left to repair.
        let whole = files(&place)?;
        let again = start(&place).await.map(|again| again.certificates());
        if again.is_ok_and(|again| again != loaded) || files(&place)? != whole {
            wrong.push(format!("{}: another start changes it again", stop.at));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

// TEST: GW-U-276
/// The command does the same, then goes on: it makes a new CA where the old one issues again, and says so where it
/// finished the earlier rotation.
#[tokio::test]
async fn gw_u_276_the_command_repairs_a_rotation_that_stopped_part_way() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, after) = before_and_after(temporary.path()).await?;
    let old = read(&before, CERTIFICATE);
    let mut wrong = Vec::new();
    for (n, stop) in STOPS.iter().enumerate() {
        let place = temporary.path().join(format!("stop-{n}"));
        stopped(stop, &before, &after, &place)?;
        let had = read(&place, CERTIFICATE).or_else(|| read(&place, PREVIOUS_CERTIFICATE));
        let did = command(&place).await;
        if did.as_ref().ok() != stop.command.as_ref() {
            wrong.push(format!("{}: {did:?}", stop.at));
            continue;
        }
        if stop.command.is_none() {
            continue;
        }
        let kept = read(&place, PREVIOUS_CERTIFICATE);
        let expected = if stop.command == Some(false) {
            old.clone()
        } else {
            had
        };
        if kept != expected || read(&place, KEY).is_none() || read(&place, CERTIFICATE) == kept {
            wrong.push(format!("{}: the CA before it isn't the one kept", stop.at));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

// TEST: GW-U-276
/// The very first start stopped between the two files: there is nothing to rotate yet, and the next start makes a CA.
#[tokio::test]
async fn gw_u_276_a_first_start_that_stopped_part_way_is_made_again() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, _) = before_and_after(temporary.path()).await?;
    let place = temporary.path().join("first");
    std::fs::DirBuilder::new().mode(0o700).create(&place)?;
    std::fs::copy(before.join(CERTIFICATE), place.join(CERTIFICATE))?;
    let said = command(&place).await.err().ok_or("rotated without a CA")?;
    assert!(
        said.to_string().contains("no host keys CA to rotate yet"),
        "{said}"
    );
    let made = start(&place).await?.certificates();
    assert_eq!(files(&place)?, [KEY, CERTIFICATE]);
    assert_ne!(read(&place, CERTIFICATE), read(&before, CERTIFICATE));
    assert_eq!(start(&place).await?.certificates(), made);
    Ok(())
}

// TEST: GW-U-276
/// Files that no rotation leaves are left alone: the start and the command stop, and say what to do.
#[tokio::test]
async fn gw_u_276_files_no_rotation_leaves_are_not_touched() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, after) = before_and_after(temporary.path()).await?;
    for (n, names) in [
        &[KEY][..],
        &[PREVIOUS_KEY],
        &[PREVIOUS_CERTIFICATE, CERTIFICATE],
        &[KEY, PREVIOUS_KEY],
    ]
    .iter()
    .enumerate()
    {
        let place = temporary.path().join(format!("lone-{n}"));
        let whole: Vec<(&str, bool)> = names.iter().map(|name| (*name, AFTER)).collect();
        let stop = Stop {
            at: "",
            files: whole.leak(),
            previous: None,
            command: None,
        };
        stopped(&stop, &before, &after, &place)?;
        let there = files(&place)?;
        for said in [start(&place).await.err(), command(&place).await.err()] {
            let said = said.ok_or_else(|| format!("{names:?} was taken for a whole CA"))?;
            assert!(
                said.to_string().contains("restore its directory"),
                "{names:?}: {said}"
            );
        }
        assert_eq!(files(&place)?, there, "{names:?}");
    }
    Ok(())
}

// TEST: GW-U-278
/// A key with another CA's certificate, as two makings at once could leave: every keyed connection failed. The current
/// pair is made anew, and the previous CA, whose sandboxes still trust it, stays; a mixed previous pair is forgotten.
#[tokio::test]
async fn gw_u_278_a_key_with_another_ca_s_certificate_is_replaced() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, after) = before_and_after(temporary.path()).await?;
    let old = start(&before).await?.certificates();
    for (name, mixed, left) in [
        ("current", CERTIFICATE, 2),
        ("previous", PREVIOUS_CERTIFICATE, 1),
    ] {
        let place = temporary.path().join(name);
        copy(&after, &place)?;
        let other = temporary.path().join(format!("other-{name}"));
        start(&other).await?;
        std::fs::copy(other.join(CERTIFICATE), place.join(mixed))?;
        let ca = start(&place).await?;
        assert_eq!(ca.certificates().len(), left, "{name}");
        assert_ne!(
            read(&place, CERTIFICATE),
            read(&other, CERTIFICATE),
            "{name}"
        );
        // A leaf for a sandbox made now chains to the first certificate of the bundle.
        let now = OffsetDateTime::now_utc();
        let leaf = ca.leaf("api.example.com", now, now)?;
        assert!(
            chains(&ca.certificates()[0], leaf.certificate(), now)?,
            "{name}"
        );
        if left == 2 {
            assert_eq!(ca.certificates()[1..], old[..], "the previous CA stays");
        }
    }
    Ok(())
}

fn chains(ca: &[u8], leaf: &[u8], now: OffsetDateTime) -> Result<bool, Box<dyn std::error::Error>> {
    use rustls_pki_types::{CertificateDer, UnixTime};
    let ca = CertificateDer::from(ca.to_vec());
    let anchor = webpki::anchor_from_trusted_cert(&ca)?;
    let leaf = CertificateDer::from(leaf.to_vec());
    let at = UnixTime::since_unix_epoch(Duration::from_secs(u64::try_from(now.unix_timestamp())?));
    Ok(webpki::EndEntityCert::try_from(&leaf)?
        .verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &[],
            at,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .is_ok())
}

// TEST: GW-U-275
/// While a CA from before the last rotation is kept, another rotation would take it from the sandboxes that need it: the
/// command refuses, changing nothing.
#[tokio::test]
async fn gw_u_275_a_second_rotation_waits_until_the_first_one_s_ca_is_gone() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, after) = before_and_after(temporary.path()).await?;
    let (there, old) = (files(&after)?, read(&before, CERTIFICATE));
    let said = command(&after)
        .await
        .err()
        .ok_or("rotated twice: the sandboxes' CA is gone")?;
    assert!(said.to_string().contains("--now"), "{said}");
    assert_eq!(files(&after)?, there);
    assert_eq!(read(&after, PREVIOUS_CERTIFICATE), old);
    // With --now it goes ahead, and the CA it replaces is the one kept.
    let current = read(&after, CERTIFICATE);
    let did = rotate(&after, OffsetDateTime::now_utc(), true, WAIT).await?;
    assert_eq!(did, Rotated::New);
    assert_eq!(read(&after, PREVIOUS_CERTIFICATE), current);
    Ok(())
}

/// A rotated CA in `root`, and the CA before it.
async fn rotated(root: &Path) -> Result<(PathBuf, Vec<u8>), Box<dyn std::error::Error>> {
    let (before, after) = before_and_after(root).await?;
    let old = start(&before).await?.certificates().remove(0);
    Ok((after, old))
}

// TEST: GW-U-272
/// The previous CA is there for exactly the sandboxes made before the new one began to issue, however long they live.
#[tokio::test]
async fn gw_u_272_the_previous_ca_is_kept_while_a_sandbox_needs_it() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (place, old) = rotated(temporary.path()).await?;
    let first = OffsetDateTime::now_utc();
    let made = first - time::Duration::hours(1);
    for later in [0, 1, 7 * 24, 365 * 24] {
        let now = first + time::Duration::hours(later);
        let sandboxes = Sandboxes {
            now,
            oldest: Some(made),
        };
        let ca = HostCa::load(&place, sandboxes, now, WAIT).await?;
        assert_eq!(ca.certificates().last(), Some(&old), "{later} hours later");
    }
    // Only sandboxes made since are left.
    let now = first + time::Duration::days(366);
    let oldest = Some(first + time::Duration::minutes(1));
    let ca = HostCa::load(&place, Sandboxes { now, oldest }, now, WAIT).await?;
    assert_eq!(ca.certificates().len(), 1);
    assert_eq!(files(&place)?, [KEY, CERTIFICATE], "nothing of it stays");
    Ok(())
}

// TEST: GW-U-273
/// Both times come from the database's clock: the gateway's own, wrong by an hour, changes no sandbox's CA.
#[tokio::test]
async fn gw_u_273_the_gateway_s_own_clock_chooses_no_ca() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (whole, old) = rotated(temporary.path()).await?;
    let issuing = OffsetDateTime::now_utc();
    let second = time::Duration::seconds(1);
    for (n, wrong) in [-1, 0, 1].into_iter().enumerate() {
        let place = temporary.path().join(format!("clock-{n}"));
        copy(&whole, &place)?;
        let gateway = issuing + time::Duration::hours(wrong);
        let sandboxes = Sandboxes {
            now: issuing,
            oldest: Some(issuing - second),
        };
        let ca = HostCa::load(&place, sandboxes, gateway, WAIT).await?;
        let new = ca.certificates().remove(0);
        for (made, its) in [(issuing - second, &old), (issuing + second, &new)] {
            let leaf = ca.leaf("api.example.com", made, gateway)?;
            assert!(
                chains(its, leaf.certificate(), gateway)?,
                "{wrong} h, made {made}"
            );
        }
    }
    Ok(())
}

// TEST: GW-U-274
/// The first start with a new CA says since when it issues; later ones keep to it.
#[tokio::test]
async fn gw_u_274_when_the_new_ca_began_to_issue_is_written_once() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (place, _) = rotated(temporary.path()).await?;
    let first = OffsetDateTime::now_utc();
    let at = async |hours: i64| {
        let now = first + time::Duration::hours(hours);
        let oldest = Some(first - time::Duration::hours(1));
        HostCa::load(&place, Sandboxes { now, oldest }, now, WAIT).await
    };
    let noted = || -> Result<OffsetDateTime, Box<dyn std::error::Error>> {
        let text = std::fs::read_to_string(place.join(ISSUING))?;
        Ok(OffsetDateTime::parse(
            text.split_whitespace().next().ok_or("no time")?,
            &time::format_description::well_known::Rfc3339,
        )?)
    };
    at(0).await?;
    assert_eq!(noted()?, first);
    at(1).await?;
    assert_eq!(noted()?, first, "a later start doesn't move it");
    // Unreadable: the sandboxes there are trust the previous CA too, so it is written again and the gateway starts.
    std::fs::write(place.join(ISSUING), "yesterday")?;
    assert_eq!(at(2).await?.certificates().len(), 2);
    assert_eq!(noted()?, first + time::Duration::hours(2));
    // Another rotation: its CA begins to issue at the start after it.
    let of_the_one_before = std::fs::read(place.join(ISSUING))?;
    rotate(&place, first, true, WAIT).await?;
    assert!(!place.join(ISSUING).exists());
    at(3).await?;
    assert_eq!(noted()?, first + time::Duration::hours(3));
    // A release before this one rotates too, after a way back to it, and leaves the file as it was: it is another CA's.
    rotate(&place, first, true, WAIT).await?;
    std::fs::write(place.join(ISSUING), of_the_one_before)?;
    at(4).await?;
    assert_eq!(noted()?, first + time::Duration::hours(4));
    Ok(())
}

// TEST: GW-U-277
/// A start and the command keep off each other's files: the one that can't get them says so and changes nothing.
#[tokio::test]
async fn gw_u_277_a_start_and_the_command_wait_for_each_other() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, _) = before_and_after(temporary.path()).await?;
    let held = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(before.join("host-ca.lock"))?;
    held.lock()?;
    let (there, certificate) = (files(&before)?, read(&before, CERTIFICATE));
    let now = OffsetDateTime::now_utc();
    let short = Duration::from_millis(200);
    let started = HostCa::load(&before, Sandboxes { now, oldest: None }, now, short).await;
    let commanded = rotate(&before, now, false, short).await;
    for said in [started.err(), commanded.err()] {
        let said = said.ok_or("it went on beside the other")?;
        assert!(said.to_string().contains("in use"), "{said}");
    }
    assert_eq!(files(&before)?, there);
    assert_eq!(read(&before, CERTIFICATE), certificate);
    // Let go of while it waits, the files are its.
    let (waited, ()) = tokio::join!(start(&before), async {
        tokio::time::sleep(short).await;
        drop(held);
    });
    waited?;
    Ok(())
}

// TEST: GW-U-277
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gw_u_277_a_start_and_the_command_at_once_leave_whole_pairs() -> TestResult {
    let temporary = tempfile::tempdir()?;
    let (before, _) = before_and_after(temporary.path()).await?;
    let old = start(&before).await?.certificates();
    for round in 0..40 {
        let place = temporary.path().join(format!("round-{round}"));
        copy(&before, &place)?;
        let (one, other) = (place.clone(), place.clone());
        let started = tokio::spawn(async move { start(&one).await.map(|ca| ca.certificates()) });
        let commanded = tokio::spawn(async move { command(&other).await });
        let (started, commanded) = (started.await??, commanded.await??);
        assert!(commanded, "round {round}");
        assert_eq!(started.last(), old.first(), "round {round}");
        let ca = start(&place).await?;
        let now = OffsetDateTime::now_utc();
        let certificates = ca.certificates();
        assert_eq!(certificates.len(), 2, "round {round}");
        for (made, its) in [(now - time::Duration::minutes(5), 1), (now, 0)] {
            let leaf = ca.leaf("api.example.com", made, now)?;
            assert!(
                chains(&certificates[its], leaf.certificate(), now)?,
                "round {round}, CA {its}"
            );
        }
    }
    Ok(())
}
