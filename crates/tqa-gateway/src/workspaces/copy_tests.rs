use super::*;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

/// [`copy_walk_to`] the real disk: the bytes, and the most directories held open at once.
fn copy_walk(
    source: &Path,
    target: &Path,
    limits: Limits,
) -> std::result::Result<(u64, usize), CopyError> {
    copy_walk_to(source, target, limits, &mut Kernel).map(|(copied, peak)| (copied.bytes, peak))
}

/// [`copy_tree`] onto `disk`: the bytes.
fn copy_tree_to(
    source: &Path,
    target: &Path,
    limits: Limits,
    disk: &mut impl Disk,
) -> std::result::Result<u64, CopyError> {
    copy_walk_to(source, target, limits, disk).map(|(copied, _)| copied.bytes)
}

const WIDE: Limits = Limits {
    bytes: 1 << 20,
    entries: 100,
};

fn tree() -> std::result::Result<(tempfile::TempDir, tempfile::TempDir), Box<dyn std::error::Error>>
{
    let source = tempfile::tempdir()?;
    let root = source.path();
    std::fs::write(root.join("a.txt"), "alpha")?;
    std::fs::create_dir_all(root.join("nested/deeper"))?;
    std::fs::write(root.join("nested/deeper/b.txt"), "beta")?;
    let outside = tempfile::tempdir()?;
    std::fs::write(outside.path().join("big.bin"), vec![0_u8; 4096])?;
    std::os::unix::fs::symlink(outside.path().join("big.bin"), root.join("link"))?;
    std::os::unix::fs::symlink(outside.path(), root.join("dir-link"))?;
    // A socket: neither a regular file, a directory nor a link.
    let _socket = std::os::unix::net::UnixListener::bind(root.join("socket"))?;
    Ok((source, outside))
}

#[test]
fn sec_014_a_copy_keeps_files_and_links_and_never_follows_a_link() -> Result {
    let (source, outside) = tree()?;
    let target = tempfile::tempdir()?;
    let copied = copy_tree(source.path(), target.path(), WIDE)?;
    assert_eq!(copied.left_out.count(), 0);
    assert_eq!(copied.bytes, 9, "regular file bytes: alpha + beta");
    let root = target.path();
    assert_eq!(std::fs::read_to_string(root.join("a.txt"))?, "alpha");
    assert_eq!(
        std::fs::read_to_string(root.join("nested/deeper/b.txt"))?,
        "beta"
    );
    for link in ["link", "dir-link"] {
        assert!(
            std::fs::symlink_metadata(root.join(link))?
                .file_type()
                .is_symlink(),
            "{link}"
        );
    }
    assert_eq!(std::fs::read_link(root.join("dir-link"))?, outside.path());
    assert!(
        !root.join("socket").exists(),
        "other file types are skipped"
    );
    let names: Vec<_> = std::fs::read_dir(root)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<std::result::Result<_, _>>()?;
    assert!(
        names
            .iter()
            .all(|name| !name.to_string_lossy().contains(".tqa-copy")),
        "{names:?}"
    );
    Ok(())
}

#[test]
fn gw_i_030_a_copy_stops_at_its_byte_and_entry_bounds() -> Result {
    let (source, _outside) = tree()?;
    for limits in [
        Limits {
            bytes: 8,
            entries: 100,
        },
        Limits {
            bytes: 1 << 20,
            entries: 3,
        },
    ] {
        let target = tempfile::tempdir()?;
        assert!(matches!(
            copy_tree(source.path(), target.path(), limits),
            Err(CopyError::Exceeded)
        ));
    }
    Ok(())
}

/// The charge of everything under `root`, computed independently with `std::fs` (never following a link).
fn expected(root: &Path) -> std::result::Result<u64, Box<dyn std::error::Error>> {
    use std::os::unix::fs::MetadataExt;
    let mut total = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let path = entry?.path();
            let metadata = std::fs::symlink_metadata(&path)?;
            let blocks = metadata.blocks() * 512;
            total += if metadata.is_file() {
                blocks.max(metadata.len())
            } else {
                blocks
            };
            if metadata.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(total)
}

// TEST: GW-U-053
#[test]
fn gw_i_030_measuring_charges_allocated_blocks_without_following_links() -> Result {
    let (source, _outside) = tree()?;
    // The link to a 4 KiB file outside, and the link to a directory, are charged as links, never followed.
    let charged = measure(source.path(), WIDE)?;
    assert_eq!(charged, expected(source.path())?);
    assert!(charged >= 9, "at least the regular files' lengths");
    assert!(matches!(
        measure(
            source.path(),
            Limits {
                bytes: 1 << 20,
                entries: 2
            }
        ),
        Err(CopyError::Exceeded)
    ));
    // Measuring is not bounded by bytes: an over-quota workspace still reports its real size.
    assert_eq!(
        measure(
            source.path(),
            Limits {
                bytes: 1,
                entries: 100
            }
        )?,
        charged
    );
    Ok(())
}

// TEST: GW-U-053
#[test]
fn gw_u_053_small_and_sparse_files_are_charged_for_what_they_hold() -> Result {
    let small = tempfile::tempdir()?;
    for index in 0..200 {
        std::fs::write(small.path().join(format!("f{index}")), "x")?;
    }
    // Two hundred one-byte files take at least a block each wherever blocks are counted, not 200 bytes.
    let charged = measure(small.path(), MANY)?;
    assert_eq!(charged, expected(small.path())?);
    assert!(charged >= 200);
    let sparse = tempfile::tempdir()?;
    std::fs::File::create(sparse.path().join("hole"))?.set_len(1 << 30)?;
    // A sparse file counts its full length, though it allocates almost nothing.
    assert!(measure(sparse.path(), MANY)? >= 1 << 30);
    Ok(())
}

// TEST: GW-U-053
#[test]
fn gw_u_053_a_bounded_measure_stops_past_its_byte_limit() -> Result {
    let (source, _outside) = tree()?;
    let charged = measure(source.path(), WIDE)?;
    assert_eq!(
        measure_within(
            source.path(),
            Limits {
                bytes: charged,
                entries: 100
            }
        )?,
        charged
    );
    assert!(matches!(
        measure_within(
            source.path(),
            Limits {
                bytes: charged - 1,
                entries: 100
            }
        ),
        Err(CopyError::Exceeded)
    ));
    Ok(())
}

#[test]
fn gw_i_030_a_missing_source_is_an_error_not_an_empty_copy() -> Result {
    let target = tempfile::tempdir()?;
    let missing = target.path().join("absent");
    assert!(matches!(
        copy_tree(&missing, target.path(), WIDE),
        Err(CopyError::Io(_))
    ));
    Ok(())
}

const MANY: Limits = Limits {
    bytes: 1 << 20,
    entries: 100_000,
};

/// A chain of `levels` nested directories `d/d/…`, with a file at the bottom.
fn chain(root: &Path, levels: usize) -> Result {
    let mut path = root.to_path_buf();
    for _ in 0..levels {
        path.push("d");
    }
    std::fs::create_dir_all(&path)?;
    std::fs::write(path.join("end.txt"), "end")?;
    Ok(())
}

// TEST: GW-U-053
#[test]
fn gw_u_053_a_wide_tree_holds_one_descriptor_per_level_not_one_per_directory() -> Result {
    // Two thousand sibling directories each holding a file: a walk that opened every directory it discovered would
    // hold two thousand descriptors at once (the gateway's descriptors run out on a wider tree).
    let source = tempfile::tempdir()?;
    for index in 0..2000 {
        let directory = source.path().join(format!("s{index}"));
        std::fs::create_dir(&directory)?;
        std::fs::write(directory.join("f.txt"), "x")?;
    }
    let (bytes, peak) = measure_walk(source.path(), MANY, false)?;
    assert_eq!(bytes, expected(source.path())?);
    assert!(peak <= 2, "held {peak} directories open at once");
    let target = tempfile::tempdir()?;
    let (bytes, peak) = copy_walk(source.path(), target.path(), MANY)?;
    assert_eq!(bytes, 2000);
    assert!(peak <= 2, "held {peak} directories open at once");
    assert!(target.path().join("s1999/f.txt").exists());
    Ok(())
}

// TEST: GW-U-053
#[test]
fn gw_u_053_a_deep_chain_is_walked_to_the_depth_bound_and_refused_past_it() -> Result {
    let within = tempfile::tempdir()?;
    chain(within.path(), MAX_DEPTH)?;
    let (bytes, peak) = measure_walk(within.path(), MANY, false)?;
    assert_eq!(bytes, expected(within.path())?);
    assert!(peak <= 2, "held {peak} directories open at once");
    let target = tempfile::tempdir()?;
    let (bytes, _) = copy_walk(within.path(), target.path(), MANY)?;
    assert_eq!(bytes, 3);
    let beyond = tempfile::tempdir()?;
    chain(beyond.path(), MAX_DEPTH + 1)?;
    assert!(matches!(
        measure(beyond.path(), MANY),
        Err(CopyError::Exceeded)
    ));
    let target = tempfile::tempdir()?;
    assert!(matches!(
        copy_tree(beyond.path(), target.path(), MANY),
        Err(CopyError::Exceeded)
    ));
    Ok(())
}

/// The disk as [`super::super::flushed::Disk`] has it, noted: what a folder's copy has written and not flushed at each
/// flush, looked up in the copy itself.
struct Noted<'a> {
    target: &'a Path,
    flushed: u64,
    files: usize,
    waits: usize,
    longest: u64,
    most_bytes: u64,
    most_files: usize,
    fails: bool,
}
impl<'a> Noted<'a> {
    fn new(target: &'a Path) -> Self {
        Self {
            target,
            flushed: 0,
            files: 0,
            waits: 0,
            longest: 0,
            most_bytes: 0,
            most_files: 0,
            fails: false,
        }
    }
}
/// The files under `root` and their bytes.
fn written(root: &Path) -> std::io::Result<(usize, u64)> {
    let mut found = (0, 0);
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let (files, bytes) = written(&entry.path())?;
            found = (found.0 + files, found.1 + bytes);
        } else if kind.is_file() {
            found = (found.0 + 1, found.1 + entry.metadata()?.len());
        }
    }
    Ok(found)
}
impl Noted<'_> {
    /// How far the copy is, at a flush.
    fn look(&mut self) -> std::io::Result<(usize, u64)> {
        if self.fails {
            return Err(std::io::Error::other("the disk is gone"));
        }
        let (files, bytes) = written(self.target)?;
        self.most_bytes = self.most_bytes.max(bytes - self.flushed);
        self.most_files = self.most_files.max(files - self.files);
        self.waits += 1;
        Ok((files, bytes))
    }
}
impl super::super::flushed::Disk for Noted<'_> {
    fn flush(&mut self, _: &fs::File, _: u64, length: u64) -> std::io::Result<()> {
        self.look()?;
        self.longest = self.longest.max(length);
        self.flushed += length;
        Ok(())
    }
    fn flush_all(&mut self, _: &fs::File) -> std::io::Result<()> {
        (self.files, self.flushed) = self.look()?;
        Ok(())
    }
}
const ROOMY: Limits = Limits {
    bytes: 1 << 30,
    entries: 10_000,
};

// TEST: GW-U-333
#[test]
fn gw_u_333_a_large_file_is_flushed_step_by_step() -> Result {
    const STEP: u64 = super::super::flushed::STEP;
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let large = vec![7_u8; usize::try_from(STEP * 3 + 11)?];
    std::fs::write(source.path().join("large.bin"), &large)?;
    let mut disk = Noted::new(target.path());
    let copied = copy_tree_to(source.path(), target.path(), ROOMY, &mut disk)?;
    assert_eq!(copied, STEP * 3 + 11);
    // Not both files in the message, should they differ.
    let same = std::fs::read(target.path().join("large.bin"))? == large;
    assert!(same, "the large file isn't the same");
    assert!(disk.longest <= STEP, "{}", disk.longest);
    assert!(disk.most_bytes <= STEP, "{} ahead", disk.most_bytes);
    assert_eq!(disk.flushed, copied, "all of it, its end too");
    Ok(())
}

// TEST: GW-U-333
#[test]
fn gw_u_333_many_small_files_are_flushed_together_a_step_at_a_time() -> Result {
    const STEP: u64 = super::super::flushed::STEP;
    // Short ones, then few but as large as a step allows, with a large one among them.
    for (count, size) in [(323, 100), (20, usize::try_from(STEP)? / 4)] {
        let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
        for n in 0..count {
            let folder = source.path().join(format!("d{}", n % 7));
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(format!("f{n}")), vec![7_u8; size])?;
        }
        let large = usize::try_from(STEP)? + 11;
        std::fs::write(source.path().join("d3/large"), vec![7_u8; large])?;
        std::fs::write(source.path().join("empty"), "")?;
        let mut disk = Noted::new(target.path());
        let copied = copy_tree_to(source.path(), target.path(), ROOMY, &mut disk)?;
        assert_eq!(copied, u64::try_from(count * size + large)?);
        assert_eq!(written(target.path())?, (count + 2, copied));
        // The file that fills a step may go over it by itself, and is less than a step.
        assert!(disk.most_bytes < STEP * 2, "{} ahead", disk.most_bytes);
        assert_eq!(disk.flushed, copied, "none is left, at the end either");
    }
    Ok(())
}

// TEST: GW-U-333
/// A flush for each small file took ten thousand of them from 0.2 to 20 seconds, and minutes on a busy disk (measured on 28
/// Dec 2026, before a release had it): a project's packages are more than that.
#[test]
fn gw_u_333_small_files_dont_wait_for_the_disk_one_by_one() -> Result {
    const STEP: u64 = super::super::flushed::STEP;
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    for n in 0..5000 {
        std::fs::write(source.path().join(format!("f{n}")), "{}")?;
    }
    let mut disk = Noted::new(target.path());
    copy_tree_to(source.path(), target.path(), ROOMY, &mut disk)?;
    // Each takes a block of 4 KiB in memory, however short it is: 5,000 are not quite three steps.
    assert_eq!(written(target.path())?.0, 5000);
    let steps = usize::try_from(5000 * 4096 / STEP)? + 1;
    assert_eq!(disk.waits, steps, "{} waits for 5,000 files", disk.waits);
    assert!(disk.most_files <= 2048, "{} files", disk.most_files);
    Ok(())
}

// TEST: GW-U-333
#[test]
fn gw_u_333_a_flush_that_fails_fails_the_copy() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    std::fs::write(source.path().join("a.txt"), "alpha")?;
    let mut disk = Noted::new(target.path());
    disk.fails = true;
    let failed = copy_tree_to(source.path(), target.path(), ROOMY, &mut disk);
    assert!(matches!(failed, Err(CopyError::Io(_))), "{failed:?}");
    Ok(())
}
