//! GW-U-330: a snapshot's copies are stored many at once, each written, flushed and only then named.
use super::{AT_ONCE, Aside, Blobs, Copies, HELD, HELD_BYTES, Places, STORING};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, SystemTime},
};
use tqa_tools::workspace_tree::manifest::hex;

use sha2::{Digest, Sha256};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn content(file: usize) -> Vec<u8> {
    format!("file {file}").into_bytes()
}

/// How many files a reader finds by a name, and how many lie aside.
fn names(directory: &Path) -> std::io::Result<(usize, usize)> {
    let mut found = (0, 0);
    for entry in fs::read_dir(directory)? {
        if entry?.file_name().to_string_lossy().starts_with('.') {
            found.1 += 1;
        } else {
            found.0 += 1;
        }
    }
    Ok(found)
}

// TEST: GW-U-330
#[test]
fn gw_u_330_every_copy_is_stored_whole_and_nothing_is_left_aside() -> Result {
    let temporary = tempfile::tempdir()?;
    let directory = temporary.path().join("blobs");
    let blobs = Blobs::new(directory.clone());
    let mut copies = blobs.copies();
    for file in 0..400 {
        copies.add(content(file))?;
        copies.add(content(file))?;
        assert!(copies.held.len() < HELD);
    }
    copies.finish()?;
    assert_eq!(names(&directory)?, (400, 0));
    for file in 0..400 {
        let hash = hex(&Sha256::digest(content(file)));
        assert_eq!(blobs.get(&hash)?, content(file));
    }
    Ok(())
}

// Broken on purpose on 27 December 2026 (the bound by bytes gone), and no test noticed it.
// TEST: GW-U-345
#[test]
fn gw_u_345_a_snapshot_never_holds_more_than_a_batch_in_memory() -> Result {
    let temporary = tempfile::tempdir()?;
    let mut copies = Blobs::new(temporary.path().to_path_buf()).copies();
    // As large as a text file that is copied may be: sixty-four of these would be 64 MiB for one look.
    for file in 0..10_u8 {
        copies.add(vec![file; 1 << 20])?;
        assert!(copies.bytes < HELD_BYTES, "{} bytes held", copies.bytes);
        let held: usize = copies.held.iter().map(|(_, bytes)| bytes.len()).sum();
        assert_eq!(held, copies.bytes);
    }
    copies.finish()?;
    assert_eq!(names(temporary.path())?, (10, 0));
    Ok(())
}

// Broken on purpose on 27 December 2026 (a helper thread's failure left out), and no test noticed it.
// TEST: GW-U-345
#[test]
fn gw_u_345_one_copy_that_cannot_be_stored_fails_the_snapshot_whichever_thread_had_it() -> Result {
    // The copies go to the threads as they come, so one round could give the bad one to the snapshot's own.
    for round in 0..20 {
        let temporary = tempfile::tempdir()?;
        // A folder stands where its copy belongs: it is written aside, and can't be named.
        fs::create_dir(temporary.path().join(hex(&Sha256::digest(content(7)))))?;
        let mut copies = Blobs::new(temporary.path().to_path_buf()).copies();
        let stored = (0..HELD)
            .try_for_each(|file| copies.add(content(file)))
            .and_then(|()| copies.finish());
        assert!(stored.is_err(), "round {round}");
    }
    Ok(())
}

// TEST: GW-U-330
#[test]
fn gw_u_330_a_stop_between_flush_and_name_leaves_no_named_copy() -> Result {
    let temporary = tempfile::tempdir()?;
    let blobs = Blobs::new(temporary.path().to_path_buf());
    let hash = hex(&Sha256::digest(content(1)));
    // The gateway ends here: written and flushed, not named.
    let aside = Aside::write(temporary.path(), &hash, &content(1))?;
    let path = aside.aside;
    assert_eq!(fs::read(&path)?, content(1));
    assert_eq!(names(temporary.path())?, (0, 1));
    assert!(!blobs.contains(&hash) && blobs.get(&hash).is_err());
    // The next snapshot stores it. A tidying leaves what lies aside for now: a look at the live files may be storing it.
    assert_eq!(blobs.put(&content(1))?, hash);
    let keep = HashSet::from([hash.clone()]);
    blobs.prune(&keep)?;
    assert_eq!(names(temporary.path())?, (1, 1));
    // Ten minutes later nothing can be, and it goes.
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(SystemTime::now() - STORING)?;
    blobs.prune(&keep)?;
    assert_eq!(names(temporary.path())?, (1, 0));
    assert_eq!(blobs.get(&hash)?, content(1));
    Ok(())
}

// TEST: GW-U-330
#[test]
fn gw_u_330_places_are_for_the_whole_gateway() -> Result {
    static THREE: Places = Places::new(3);
    let (busy, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                let _place = THREE.take();
                most.fetch_max(busy.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(20));
                busy.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    assert_eq!(most.load(Ordering::SeqCst), 3);
    // A snapshot stores nothing without a place: all are taken, until one comes free.
    let temporary = tempfile::tempdir()?;
    let taken = [THREE.take(), THREE.take(), THREE.take()];
    thread::scope(|scope| {
        let snapshot = scope.spawn(|| {
            let mut copies = Copies::new(temporary.path().to_path_buf(), &THREE);
            copies.add(content(1))?;
            copies.finish()
        });
        thread::sleep(Duration::from_millis(100));
        assert_eq!(names(temporary.path())?, (0, 0));
        drop(taken);
        snapshot.join().map_err(|_| "panicked")??;
        assert_eq!(names(temporary.path())?, (1, 0));
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    // All snapshots of the gateway share one count.
    let blobs = Blobs::new(temporary.path().to_path_buf());
    assert!(std::ptr::eq(blobs.copies().places, blobs.copies().places));
    assert_eq!(AT_ONCE, 16);
    Ok(())
}

/// How many threads of this process are named `name`. A thread started without a name of its own has its starter's.
fn threads(name: &str) -> std::io::Result<usize> {
    let mut found = 0;
    for task in fs::read_dir("/proc/self/task")? {
        // One that has just ended is no longer there.
        if fs::read_to_string(task?.path().join("comm")).is_ok_and(|comm| comm.trim() == name) {
            found += 1;
        }
    }
    Ok(found)
}

// TEST: GW-U-330
/// A gateway may have 256 processes, and sixteen for each snapshot would run out of them.
#[test]
fn gw_u_330_forty_snapshots_at_once_start_no_more_threads_than_places() -> Result {
    const SNAPSHOTS: usize = 40;
    let temporary = tempfile::tempdir()?;
    let left = AtomicUsize::new(SNAPSHOTS);
    let most = thread::scope(|scope| {
        for snapshot in 0..SNAPSHOTS {
            let (directory, left) = (temporary.path().join(snapshot.to_string()), &left);
            thread::Builder::new()
                .name("gw-u-330".to_owned())
                .spawn_scoped(scope, move || {
                    let mut copies = Blobs::new(directory).copies();
                    let stored = (0..100)
                        .try_for_each(|file| copies.add(content(file)))
                        .and_then(|()| copies.finish());
                    left.fetch_sub(1, Ordering::SeqCst);
                    stored
                })?;
        }
        let mut most = 0;
        while left.load(Ordering::SeqCst) > 0 {
            most = most.max(threads("gw-u-330")?);
        }
        Ok::<usize, std::io::Error>(most)
    })?;
    // Each snapshot has its own thread, which stores as well. Linux still lists one thread in twenty for a moment after it
    // was joined, so a place can count twice; without places there would be sixteen threads for each snapshot.
    assert!(most <= SNAPSHOTS + 2 * AT_ONCE, "{most} threads");
    for snapshot in 0..SNAPSHOTS {
        assert_eq!(
            names(&temporary.path().join(snapshot.to_string()))?,
            (100, 0)
        );
    }
    Ok(())
}
