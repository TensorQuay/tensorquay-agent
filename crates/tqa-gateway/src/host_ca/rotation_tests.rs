//! A rotation of the install CA that stops part-way, and which sandboxes the previous CA is kept for (ADR-0037 §6).
use super::{HostCa, rotate};
use crate::GatewayError;
use std::{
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

/// A start of the gateway that finds one sandbox, made an hour ago.
async fn start(directory: &Path) -> Result<HostCa, GatewayError> {
    let now = OffsetDateTime::now_utc();
    HostCa::load(directory, Duration::from_hours(8), now).await
}

/// `rotate-host-ca`: whether a new CA was made by this call.
async fn command(directory: &Path) -> Result<bool, GatewayError> {
    rotate(directory, OffsetDateTime::now_utc()).await?;
    Ok(true)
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
    use std::os::unix::fs::DirBuilderExt as _;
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

/// Every point at which the steps of a rotation can stop.
const STOPS: [Stop; 8] = [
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
        ],
        previous: Some(false),
        command: Some(true),
    },
    Stop {
        at: "only the older time left",
        files: &[(KEY, AFTER), (CERTIFICATE, AFTER), (ROTATED, AFTER)],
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
    Ok(())
}
