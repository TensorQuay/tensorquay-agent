//! GW-U-400 to GW-U-406, GW-U-410, GW-U-411: a folder in which agents and builds go on working is copied whatever one entry of it does. What
//! can't be copied is left out and counted; the bounds and a full disk end a copy as before.
use super::*;
use std::{io::SeekFrom, os::unix::net::UnixListener};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const ROOMY: Limits = Limits {
    bytes: 1 << 30,
    entries: 10_000,
};

/// The names directly in `folder`, in order.
fn names(folder: &Path) -> std::io::Result<Vec<String>> {
    let mut names = fs::read_dir(folder)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

// TEST: GW-U-400
#[test]
fn gw_u_400_every_name_a_disk_takes_is_copied() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let mut expected = Vec::new();
    // The longest names, and those a copy's temporary file has or once had.
    for length in 240..=255 {
        expected.push("n".repeat(length));
    }
    for name in [".tqa-copy", ".tqa-copy_", ".a.tqa-copy", "a"] {
        expected.push(name.to_owned());
    }
    expected.sort();
    for name in &expected {
        fs::write(source.path().join(name), name)?;
    }
    let copied = copy_tree(source.path(), target.path(), ROOMY)?;
    assert_eq!(copied.left_out, LeftOut::default());
    assert_eq!(names(target.path())?, expected);
    for name in &expected {
        assert_eq!(&fs::read_to_string(target.path().join(name))?, name);
    }
    Ok(())
}

// TEST: GW-U-401
#[test]
fn gw_u_401_what_the_gateway_may_not_read_is_left_out() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let root = source.path();
    fs::create_dir_all(root.join("sub/closed"))?;
    fs::write(root.join("sub/closed/in"), "in")?;
    fs::create_dir(root.join("listed"))?;
    fs::write(root.join("listed/in"), "in")?;
    fs::write(root.join("sub/good"), "good")?;
    fs::write(root.join("secret"), "secret")?;
    let modes = [("sub/closed", 0o000), ("listed", 0o444), ("secret", 0o000)];
    for (path, mode) in modes {
        fs::set_permissions(root.join(path), fs::Permissions::from_mode(mode))?;
    }
    let copied = copy_tree(root, target.path(), ROOMY);
    // The folder itself is removed after the case.
    for (path, _) in modes {
        fs::set_permissions(root.join(path), fs::Permissions::from_mode(0o755))?;
    }
    let copied = copied?;
    assert_eq!(copied.left_out.count(), 3, "{:?}", copied.left_out);
    assert_eq!(copied.bytes, 4, "what is left out costs nothing");
    assert_eq!(fs::read_to_string(target.path().join("sub/good"))?, "good");
    assert!(!target.path().join("secret").exists());
    assert!(names(&target.path().join("sub/closed"))?.is_empty());
    Ok(())
}

/// The real disk; at the first flush, `change` happens to the source.
struct Meanwhile<F>(Option<F>);
impl<F: FnOnce() -> std::io::Result<()>> Disk for Meanwhile<F> {
    fn flush(&mut self, copy: &fs::File, offset: u64, length: u64) -> std::io::Result<()> {
        if let Some(change) = self.0.take() {
            change()?;
        }
        Kernel.flush(copy, offset, length)
    }
    fn flush_all(&mut self, copy: &fs::File) -> std::io::Result<()> {
        Kernel.flush_all(copy)
    }
}

// TEST: GW-U-402
/// Two files, each flushed in its middle: at the first one's flush both become something else, so the one being copied is
/// whole, and the other isn't a file any more when its turn comes.
#[test]
fn gw_u_402_a_file_that_became_a_link_or_a_socket_is_left_out() -> Result {
    type Becomes = fn(&Path) -> std::io::Result<()>;
    let link: Becomes = |path| std::os::unix::fs::symlink("/etc/hostname", path);
    let socket: Becomes = |path| UnixListener::bind(path).map(drop);
    for becomes in [link, socket] {
        let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let large = vec![7_u8; usize::try_from(super::super::flushed::STEP)?];
        let both = ["a", "b"].map(|name| source.path().join(name));
        for path in &both {
            fs::write(path, &large)?;
        }
        let mut disk = Meanwhile(Some(|| {
            for path in &both {
                fs::remove_file(path)?;
                becomes(path)?;
            }
            Ok(())
        }));
        let (copied, _) = copy_walk_to(source.path(), target.path(), ROOMY, &mut disk)?;
        assert_eq!(copied.left_out.count(), 1, "{:?}", copied.left_out);
        assert_eq!(copied.bytes, large.len() as u64);
        let there = names(target.path())?;
        assert_eq!(there.len(), 1, "{there:?}");
        // Not the file in the message, should it differ.
        let same = fs::read(target.path().join(&there[0]))? == large;
        assert!(same, "the one being copied isn't whole");
    }
    Ok(())
}

// TEST: GW-U-402
#[test]
fn gw_u_402_a_link_that_became_a_file_and_a_name_met_twice_are_left_out() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    fs::write(source.path().join("was-a-link"), "now a file")?;
    std::os::unix::fs::symlink("x", source.path().join("twice"))?;
    let directory: OwnedFd = fs::File::open(source.path())?.into();
    let mut disk = Kernel;
    let mut copying = Copying::new(target.path(), ROOMY, &mut disk);
    let path = target.path().join("was-a-link");
    let fault = copying.link(&directory, b"was-a-link", &path);
    assert!(matches!(fault, Err(Fault::Entry(Reason::Changed))));
    let path = target.path().join("twice");
    assert!(copying.link(&directory, b"twice", &path).is_ok());
    let fault = copying.link(&directory, b"twice", &path);
    assert!(matches!(fault, Err(Fault::Entry(Reason::Changed))));
    Ok(())
}

/// A file whose disk gives its first bytes and then an error, `broken` times.
struct Breaks {
    bytes: Vec<u8>,
    at: usize,
    broken: usize,
}
impl Read for Breaks {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let half = self.bytes.len() / 2;
        if self.at == half && self.broken > 0 {
            self.broken -= 1;
            return Err(Errno::IO.into());
        }
        let end = if self.at < half {
            half
        } else {
            self.bytes.len()
        };
        let read = (&self.bytes[self.at..end]).read(buffer)?;
        self.at += read;
        Ok(read)
    }
}
impl Seek for Breaks {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        if let SeekFrom::Start(at) = to {
            self.at = usize::try_from(at).map_err(std::io::Error::other)?;
        }
        Ok(self.at as u64)
    }
}

// TEST: GW-U-403
#[test]
fn gw_u_403_a_file_that_breaks_while_it_is_read_leaves_nothing_and_costs_nothing() -> Result {
    let target = tempfile::tempdir()?;
    let mut disk = Kernel;
    let mut copying = Copying::new(target.path(), ROOMY, &mut disk);
    let (temporary, path) = (target.path().join(".tqa-copy"), target.path().join("a"));
    let broken = |broken| Breaks {
        bytes: vec![7; 100],
        at: 0,
        broken,
    };
    // Twice: left out. Once: the second try has it, whole.
    let fault = copying.take(broken(2), (100, 0o644), (&temporary, &path));
    assert!(matches!(fault, Err(Fault::Entry(Reason::Disk))));
    assert!(names(target.path())?.is_empty());
    assert_eq!(copying.walk.bytes, 0);
    assert!(
        copying
            .take(broken(1), (100, 0o750), (&temporary, &path))
            .is_ok()
    );
    let mode = fs::metadata(&path)?.permissions().mode() & 0o7777;
    assert_eq!(mode, 0o750, "also after a second try");
    assert_eq!(names(target.path())?, ["a"]);
    assert_eq!(fs::read(&path)?, [7; 100]);
    assert_eq!(copying.walk.bytes, 100);
    Ok(())
}

// TEST: GW-U-403
/// The kernel's own failure: a process's memory is a file whose first byte can't be read.
#[test]
fn gw_u_403_a_read_error_of_the_kernels_is_the_files() -> Result {
    let target = tempfile::tempdir()?;
    let directory: OwnedFd = fs::File::open("/proc/self")?.into();
    let input = sys::openat(&directory, "mem", FILE, Mode::empty())?;
    let mut disk = Kernel;
    let mut copying = Copying::new(target.path(), ROOMY, &mut disk);
    let (temporary, path) = (target.path().join(".tqa-copy"), target.path().join("mem"));
    let fault = copying.take(fs::File::from(input), (100, 0o600), (&temporary, &path));
    assert!(matches!(fault, Err(Fault::Entry(Reason::Disk))));
    assert!(names(target.path())?.is_empty());
    Ok(())
}

/// A disk that refuses what is written with `.0`.
struct Refuses(Errno);
impl Disk for Refuses {
    fn flush(&mut self, _: &fs::File, _: u64, _: u64) -> std::io::Result<()> {
        Err(self.0.into())
    }
    fn flush_all(&mut self, _: &fs::File) -> std::io::Result<()> {
        Err(self.0.into())
    }
}

// TEST: GW-U-404
#[test]
fn gw_u_404_the_copys_own_disk_ends_it_whatever_it_says() -> Result {
    let source = tempfile::tempdir()?;
    let step = usize::try_from(super::super::flushed::STEP)?;
    fs::write(source.path().join("large"), vec![7_u8; step + 1])?;
    // An error of the source's disk has the same number as one of the copy's.
    for errno in [Errno::NOSPC, Errno::DQUOT, Errno::IO] {
        let target = tempfile::tempdir()?;
        let ended = copy_walk_to(source.path(), target.path(), ROOMY, &mut Refuses(errno));
        assert!(
            matches!(&ended, Err(CopyError::Io(error)) if error.raw_os_error() == Some(errno.raw_os_error())),
            "{errno:?}: {ended:?}"
        );
    }
    Ok(())
}

/// A disk that refuses once what is written, at its `.1`th flush, and never again: as the kernel reports a failed write-back.
struct RefusesOnce(Errno, usize);
impl RefusesOnce {
    fn look(&mut self) -> std::io::Result<()> {
        self.1 = self.1.wrapping_sub(1);
        if self.1 == 0 {
            return Err(self.0.into());
        }
        Ok(())
    }
}
impl Disk for RefusesOnce {
    fn flush(&mut self, _: &fs::File, _: u64, _: u64) -> std::io::Result<()> {
        self.look()
    }
    fn flush_all(&mut self, _: &fs::File) -> std::io::Result<()> {
        self.look()
    }
}

// TEST: GW-U-411
/// One flush stands for all the small files before it: whether the next one goes well says nothing of them. So a copy whose
/// disk refused once is over, and never good without what that flush held.
#[test]
fn gw_u_411_one_failed_flush_ends_the_copy_though_the_next_goes_well() -> Result {
    let step = usize::try_from(super::super::flushed::STEP)?;
    // Small files that fill a step and a half, flushed together at the eighth and at the end; one large file, flushed in its
    // middle and at its end.
    for (count, size) in [(12, step / 8), (1, step + 1)] {
        let source = tempfile::tempdir()?;
        for n in 0..count {
            fs::write(source.path().join(format!("f{n}")), vec![7_u8; size])?;
        }
        for errno in [Errno::IO, Errno::STALE, Errno::NOSPC] {
            for at in [1, 2] {
                let target = tempfile::tempdir()?;
                let mut disk = RefusesOnce(errno, at);
                let ended = copy_walk_to(source.path(), target.path(), ROOMY, &mut disk);
                assert!(
                    matches!(&ended, Err(CopyError::Io(error)) if error.raw_os_error() == Some(errno.raw_os_error())),
                    "{count} files, flush {at}, {errno:?}: {ended:?}"
                );
            }
        }
    }
    Ok(())
}

// TEST: GW-U-411
/// The same while a file is tried for the second time: its own trouble is over, and the copy's disk is the one that fails.
#[test]
fn gw_u_411_a_flush_that_fails_in_a_files_second_try_ends_the_copy() -> Result {
    let step = super::super::flushed::STEP;
    let target = tempfile::tempdir()?;
    let mut disk = RefusesOnce(Errno::IO, 1);
    let mut copying = Copying::new(target.path(), ROOMY, &mut disk);
    let input = Breaks {
        bytes: vec![7; usize::try_from(step)?],
        at: 0,
        broken: 1,
    };
    let (temporary, path) = (target.path().join(".tqa-copy"), target.path().join("a"));
    let fault = copying.take(input, (step, 0o644), (&temporary, &path));
    assert!(matches!(fault, Err(Fault::End(CopyError::Io(_)))));
    Ok(())
}

// TEST: GW-U-405
#[test]
fn gw_u_405_a_source_that_cant_be_listed_is_no_copy() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    fs::write(source.path().join("a"), "a")?;
    // One that can't be opened, and one that opens and whose list can't be read: the log gets the reason, as of any failure.
    for mode in [0o000, 0o444] {
        fs::set_permissions(source.path(), fs::Permissions::from_mode(mode))?;
        let closed = copy_tree(source.path(), target.path(), ROOMY);
        fs::set_permissions(source.path(), fs::Permissions::from_mode(0o755))?;
        assert!(
            matches!(&closed, Err(CopyError::Io(error)) if error.raw_os_error() == Some(Errno::ACCESS.raw_os_error())),
            "{mode:o}: {closed:?}"
        );
    }
    Ok(())
}

// TEST: GW-U-405
/// Nothing came over and something was left out, for whatever reason: not an empty folder. One that is empty is copied.
#[test]
fn gw_u_405_a_source_of_which_nothing_came_over_is_no_copy() -> Result {
    for why in [
        Reason::Changed,
        Reason::Unreadable,
        Reason::Name,
        Reason::Disk,
    ] {
        for any in [false, true] {
            let target = tempfile::tempdir()?;
            let mut disk = Kernel;
            let mut copying = Copying::new(target.path(), ROOMY, &mut disk);
            copying.left_out.add(Path::new("a"), why);
            copying.any = any;
            assert_eq!(copying.finish().is_ok(), any, "{why:?}");
        }
    }
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    fs::create_dir(source.path().join("empty"))?;
    let copied = copy_tree(source.path(), target.path(), ROOMY)?;
    assert_eq!(copied.left_out, LeftOut::default());
    // The same with one file in it that can't be read.
    let closed = source.path().join("empty/closed");
    fs::write(&closed, "closed")?;
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000))?;
    let target = tempfile::tempdir()?;
    let ended = copy_tree(source.path(), target.path(), ROOMY);
    assert!(matches!(ended, Err(CopyError::Io(_))), "{ended:?}");
    Ok(())
}

// TEST: GW-U-406
/// A build that writes its log while the folder is copied: the copy takes what the file had when its turn came, so a log
/// that grows faster than it is read never takes the copy over its quota.
#[test]
fn gw_u_406_a_file_that_grows_meanwhile_is_taken_as_long_as_it_was() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let log = source.path().join("build.log");
    let step = super::super::flushed::STEP;
    fs::write(&log, vec![7_u8; usize::try_from(step)?])?;
    let mut disk = Meanwhile(Some(|| {
        fs::OpenOptions::new()
            .write(true)
            .open(&log)?
            .set_len(step * 2)
    }));
    let limits = Limits {
        bytes: step + 1,
        entries: 10,
    };
    let (copied, _) = copy_walk_to(source.path(), target.path(), limits, &mut disk)?;
    assert_eq!((copied.bytes, copied.left_out.count()), (step, 0));
    assert_eq!(fs::metadata(target.path().join("build.log"))?.len(), step);
    Ok(())
}

// TEST: GW-U-410
/// A build's wrapper script and the programs of a project's packages start in a helper's copy as in the lead's folder.
#[test]
fn gw_u_410_a_copied_file_keeps_its_permission_bits_and_no_others() -> Result {
    let (source, target) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let modes = [
        (0o755, 0o755),
        (0o775, 0o775),
        (0o666, 0o666),
        (0o644, 0o644),
        (0o600, 0o600),
        (0o444, 0o444),
        (0o4755, 0o755),
        (0o2755, 0o755),
        (0o1644, 0o644),
    ];
    for (mode, _) in modes {
        let path = source.path().join(format!("{mode:o}"));
        fs::write(&path, "words")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        // Else the case would prove nothing of that bit.
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o7777, mode);
    }
    let copied = copy_tree(source.path(), target.path(), ROOMY)?;
    assert_eq!(copied.left_out, LeftOut::default());
    for (mode, kept) in modes {
        let path = target.path().join(format!("{mode:o}"));
        let found = fs::metadata(&path)?.permissions().mode() & 0o7777;
        assert_eq!(found, kept, "{mode:o} became {found:o}");
        assert_eq!(fs::read_to_string(path)?, "words");
    }
    Ok(())
}
