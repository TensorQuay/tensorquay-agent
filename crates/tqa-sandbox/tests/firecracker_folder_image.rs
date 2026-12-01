//! SBX-F-041 on a real engine: a Docker workspace's folder made into its block image by the VM host image's helper,
//! with every kind of entry a workspace holds, and each refusal before any copy. The helper's own read-back checks the
//! image against the folder, so a success means every entry's type, owner, mode, size and bytes matched. Requirements
//! and how to run: tests/firecracker/support.rs.

use std::{
    error::Error,
    fs,
    os::unix::fs::{PermissionsExt, lchown, symlink},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use tqa_sandbox::{ByteSize, firecracker::FolderImageError};

#[path = "firecracker/support.rs"]
mod support;

use support::{Template, TestResult, host, run};

/// Long enough for the helper's start and a 20 MB file on a loaded host.
const BOUND: Duration = Duration::from_mins(5);
/// The sandbox user inside the engine's namespace, who owns a Docker workspace's files.
const SANDBOX_UID: u32 = 1000;

fn quota(bytes: u64) -> Result<ByteSize, Box<dyn Error>> {
    Ok(ByteSize::new(bytes)?)
}

/// Every entry under `path`, then `path` itself, owned by the sandbox user, links included.
fn own(path: &Path) -> Result<(), Box<dyn Error>> {
    if path.is_dir() && !path.is_symlink() {
        for entry in fs::read_dir(path)? {
            own(&entry?.path())?;
        }
    }
    lchown(path, Some(SANDBOX_UID), Some(SANDBOX_UID))?;
    Ok(())
}

/// A folder as a Docker workspace leaves it: hidden files and the runtime's `.tqa`, an empty and a private folder, a
/// private file, a symlink, a hard link and a 20 MB file, all the sandbox user's.
fn workspace(root: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let folder = root.join("folders/workspace_1");
    for directory in [".tqa/state", "sub/empty", "deep/a/b"] {
        fs::create_dir_all(folder.join(directory))?;
    }
    fs::write(folder.join("visible.txt"), "hello\n")?;
    fs::write(folder.join(".hidden"), "secret\n")?;
    fs::write(folder.join(".tqa/state/journal"), "state\n")?;
    fs::write(folder.join("deep/a/b/leaf"), "x")?;
    let big: Vec<u8> = (0..20_000_000_u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    fs::write(folder.join("big.bin"), big)?;
    symlink("visible.txt", folder.join("link-to-visible"))?;
    fs::hard_link(folder.join("visible.txt"), folder.join("hardlink.txt"))?;
    fs::write(folder.join("private.txt"), "private\n")?;
    fs::set_permissions(
        folder.join("private.txt"),
        fs::Permissions::from_mode(0o600),
    )?;
    fs::set_permissions(folder.join("deep"), fs::Permissions::from_mode(0o700))?;
    own(&folder)?;
    Ok(folder)
}

fn image_in(storage: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let directory = storage.join("workspaces");
    fs::create_dir_all(&directory)?;
    Ok(directory.join("workspace_1.ext4"))
}

// TEST: SBX-F-041
#[tokio::test]
#[ignore = "needs KVM and host setup"]
async fn sbx_f_041_a_workspace_folder_becomes_its_image_with_every_entry_checked() -> TestResult {
    let host = host(&Template::Probe).await?;
    let folder = workspace(host.storage.path())?;
    let image = image_in(host.storage.path())?;
    host.backend
        .image_from_folder(&folder, &image, quota(1 << 30)?, BOUND)
        .await?;
    // 1 GiB of quota gets 1152 MiB of image (SBX-F-025), and the temporary file is gone.
    assert_eq!(fs::metadata(&image)?.len(), 1152 << 20);
    assert!(!image.with_extension("ext4.tmp").exists());
    // The folder is untouched.
    assert_eq!(fs::read_to_string(folder.join("visible.txt"))?, "hello\n");
    // A second move to the same image is refused, and the image kept.
    let again = host
        .backend
        .image_from_folder(&folder, &image, quota(1 << 30)?, BOUND)
        .await;
    assert!(matches!(again, Err(FolderImageError::Exists)), "{again:?}");
    assert_eq!(fs::metadata(&image)?.len(), 1152 << 20);
    Ok(())
}

/// What makes a folder refused for `code`: a name with a newline, a pipe, a file its owner can't read; `too_large`
/// needs nothing but a small quota.
fn refusable(code: &str, folder: &Path) -> Result<(), Box<dyn Error>> {
    match code {
        "name" => fs::write(folder.join("two\nlines"), "x")?,
        "entry" => {
            run(Command::new("mkfifo").arg(folder.join("pipe")))?;
        }
        "unreadable" => fs::set_permissions(
            folder.join("private.txt"),
            fs::Permissions::from_mode(0o000),
        )?,
        _ => {}
    }
    Ok(())
}

// TEST: SBX-F-041
#[tokio::test]
#[ignore = "needs KVM and host setup"]
async fn sbx_f_041_each_refusal_comes_before_any_copy() -> TestResult {
    let host = host(&Template::Probe).await?;
    for (code, bytes) in [
        ("name", 1 << 30),
        ("entry", 1 << 30),
        ("unreadable", 1 << 30),
        ("too_large", 16 << 20),
    ] {
        let root = tempfile::tempdir_in(host.storage.path())?;
        let folder = workspace(root.path())?;
        refusable(code, &folder)?;
        own(&folder)?;
        let image = image_in(root.path())?;
        let refused = host
            .backend
            .image_from_folder(&folder, &image, quota(bytes)?, BOUND)
            .await;
        let error = refused.err().ok_or(format!("{code}: not refused"))?;
        assert_eq!(error.code(), code);
        assert!(
            !image.exists() && !image.with_extension("ext4.tmp").exists(),
            "{code}: nothing left"
        );
    }
    Ok(())
}
