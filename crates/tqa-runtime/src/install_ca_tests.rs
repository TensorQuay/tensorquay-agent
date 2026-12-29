//! RT-I-130, the files: what a browser and wget are given to trust the install CA.
use super::{BROWSER_POLICY_FILE, WGET_SETTINGS_FILE, trusted};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const ONE: &str = "-----BEGIN CERTIFICATE-----\nAAAA\nBBBB\n-----END CERTIFICATE-----\n";
const TWO: &str = "-----BEGIN CERTIFICATE-----\r\nCCCC\r\n-----END CERTIFICATE-----\r\n";

// TEST: RT-I-130
#[test]
fn rt_i_130_browsers_and_wget_are_told_of_the_install_ca() -> Result {
    let state = tempfile::tempdir()?;
    let policy = state.path().join(BROWSER_POLICY_FILE);
    let read = || -> std::result::Result<serde_json::Value, Box<dyn std::error::Error>> {
        Ok(serde_json::from_str(&std::fs::read_to_string(&policy)?)?)
    };
    let bundle = trusted(state.path(), Some(ONE))?;
    assert_eq!(read()?, serde_json::json!({"CACertificates": ["AAAABBBB"]}));
    // An authority being replaced by its next one: both.
    trusted(state.path(), Some(&format!("{ONE}{TWO}")))?;
    assert_eq!(
        read()?,
        serde_json::json!({"CACertificates": ["AAAABBBB", "CCCC"]})
    );
    // A machine without roots of its own has no bundle to name (RT-I-037).
    if let Some(bundle) = bundle {
        let settings = std::fs::read_to_string(state.path().join(WGET_SETTINGS_FILE))?;
        assert!(
            settings.ends_with(&format!("\nca_certificate = {}\n", bundle.display())),
            "{settings}"
        );
    }
    let left: Vec<_> = std::fs::read_dir(state.path())?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|it| it == "new")
        })
        .collect();
    assert!(left.is_empty(), "{left:?}");
    // An installation without one: what an earlier session wrote goes.
    assert_eq!(trusted(state.path(), None)?, None);
    assert!(!policy.exists());
    Ok(())
}

// TEST: RT-I-130
/// A bundle that can't be written, as in a full state folder, leaves the one that running programs read whole.
#[test]
fn rt_i_130_a_bundle_that_cant_be_written_leaves_the_old_one_whole() -> Result {
    if !std::path::Path::new(super::SYSTEM_BUNDLE).exists() {
        return Ok(());
    }
    let state = tempfile::tempdir()?;
    let bundle = trusted(state.path(), Some(ONE))?.ok_or("no bundle")?;
    let whole = std::fs::read_to_string(&bundle)?;
    // Nothing can be written beside it.
    std::fs::create_dir(bundle.with_extension("new"))?;
    assert!(trusted(state.path(), Some(TWO)).is_err());
    assert_eq!(std::fs::read_to_string(&bundle)?, whole);
    Ok(())
}

/// Writes one content and the other in turn, 150 times.
fn writes(bundle: &std::path::Path, contents: &[String; 2], first: usize) -> std::io::Result<()> {
    contents
        .iter()
        .cycle()
        .skip(first)
        .take(150)
        .try_for_each(|content| super::replaced(bundle, content))
}

/// Reads until `going` ends: the length of the first that is neither content.
fn reads(
    bundle: &std::path::Path,
    contents: &[String; 2],
    going: &std::sync::atomic::AtomicBool,
) -> std::io::Result<Option<usize>> {
    while going.load(std::sync::atomic::Ordering::Acquire) {
        let read = std::fs::read_to_string(bundle)?;
        if !contents.contains(&read) {
            return Ok(Some(read.len()));
        }
    }
    Ok(None)
}

// TEST: RT-I-131
/// A run that starts and a browser that is started again write the bundle in one instant (Sign out everywhere, a run's end
/// reset): each finds it written, and whoever reads it meanwhile finds one of the two whole.
#[test]
fn rt_i_131_two_who_write_the_bundle_at_once_both_find_it_whole() -> Result {
    let state = tempfile::tempdir()?;
    let bundle = state.path().join("host-ca-bundle.pem");
    let contents = ["a", "b"].map(|letter| letter.repeat(300_000));
    writes(&bundle, &contents, 0)?;
    let going = std::sync::atomic::AtomicBool::new(true);
    let (written, cut) = std::thread::scope(|scope| {
        let writers = [0, 1, 0, 1].map(|first| {
            scope.spawn({
                let (bundle, contents) = (&bundle, &contents);
                move || writes(bundle, contents, first)
            })
        });
        let reader = scope.spawn(|| reads(&bundle, &contents, &going));
        let written = writers.map(std::thread::ScopedJoinHandle::join);
        going.store(false, std::sync::atomic::Ordering::Release);
        (written, reader.join())
    });
    for one in written {
        one.map_err(|_| "a writer panicked")??;
    }
    let cut = cut.map_err(|_| "the reader panicked")??;
    assert_eq!(cut, None, "a bundle cut short was read");
    Ok(())
}

// TEST: RT-I-131
/// A state folder that answers nothing, as on a volume that hangs: the start fails after its bound, and a stop ends it.
#[tokio::test]
async fn rt_i_131_a_state_folder_that_hangs_holds_nobody_for_good() -> Result {
    if !std::path::Path::new(super::SYSTEM_BUNDLE).exists() {
        return Ok(());
    }
    let state = tempfile::tempdir()?;
    // Reading a pipe that nobody writes to never ends.
    let bundle = state.path().join("host-ca-bundle.pem");
    let made = std::process::Command::new("mkfifo").arg(&bundle).status()?;
    assert!(made.success());
    let time = crate::time::Time {
        clock: std::sync::Arc::new(tqa_llm::SystemClock),
        sleeper: std::sync::Arc::new(tqa_llm::TokioSleeper),
    };
    let stop = tokio_util::sync::CancellationToken::new();
    let short = std::time::Duration::from_millis(200);
    let late = super::written(
        &time,
        (short, &stop),
        state.path().to_owned(),
        Some(ONE.into()),
    );
    let late = tokio::time::timeout(std::time::Duration::from_secs(20), late).await?;
    assert!(
        matches!(late, Err(crate::RuntimeError::Timeout)),
        "{late:?}"
    );
    stop.cancel();
    let long = std::time::Duration::from_mins(10);
    let stopped = super::written(
        &time,
        (long, &stop),
        state.path().to_owned(),
        Some(ONE.into()),
    );
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(20), stopped).await?;
    assert!(
        matches!(stopped, Err(crate::RuntimeError::Stopped)),
        "{stopped:?}"
    );
    // The readers go, so that the test's own runtime can end.
    let pipe = bundle.clone();
    tokio::task::spawn_blocking(move || std::fs::write(pipe, "")).await??;
    Ok(())
}
