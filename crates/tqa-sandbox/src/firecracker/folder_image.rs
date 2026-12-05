//! Moving a workspace to microVMs (18.4.0, SBX-F-041): a Docker workspace's folder made into its block image by one
//! short-lived helper in the VM host image, then checked against the folder before it takes the image's name. The
//! helper runs as the storage owner with no network and every capability dropped but reading (`DAC_READ_SEARCH`, which
//! a non-root owner never holds), the folder mounted read-only and only the image's directory writable. It reads back
//! only the image it has just made, which no VM has written, so e2fsprogs never parses bytes a model chose. Its answer
//! is its exit code alone.
use std::{path::Path, time::Duration};

use bollard::models::{ContainerCreateBody, HostConfig, Mount, MountType};

use super::{FirecrackerBackend, backend::workspace_image_size, engine::helper_labels};
use crate::{ByteSize, SandboxError};

/// The helper's script. Arguments: the image under `/img`, its size and the quota (both KiB); the folder is `/src`.
/// Refusals come before any copy; the image is made under a temporary name and renamed only once every check passed.
pub(crate) const FOLDER_SCRIPT: &str = r#"set -u -o pipefail
img=$1 size=$2 quota=$3 tmp=$1.tmp
rm -f "$tmp"
cd /src || exit 30
# A name debugfs can't address: a control character, a double quote or a backslash.
if find . -mindepth 1 \( -name '*[[:cntrl:]]*' -o -name '*"*' -o -name '*\\*' \) | grep -q .; then exit 10; fi
# An entry the guest's ext4 workspace doesn't carry: a device file, a socket or a pipe.
if find . -mindepth 1 ! -type f ! -type d ! -type l | grep -q .; then exit 11; fi
# A file or folder its own owner can't read.
if find . -mindepth 1 \( -type f ! -perm -0400 -o -type d ! -perm -0500 \) | grep -q .; then exit 12; fi
# More than the quota.
if [ "$(du -sk . | cut -f1)" -gt "$quota" ]; then exit 13; fi
/usr/sbin/mkfs.ext4 -q -m 0 -E root_owner=1000:1000 -d /src "$tmp" "$size" > /dev/null 2>&1 || { rm -f "$tmp"; exit 20; }
/usr/sbin/e2fsck -fn "$tmp" > /dev/null 2>&1 || { rm -f "$tmp"; exit 21; }
# Every entry: its type, owner and mode, a file's or link's size, and a file's bytes.
find . -mindepth 1 -print0 | while IFS= read -r -d '' path; do
  rel=${path#.}
  # Type and mode from the Inode line, owner and size from the User line (the Fragment line has a Size of its own).
  got=$(/usr/sbin/debugfs -R "stat \"$rel\"" "$tmp" 2>/dev/null | awk '
    /^Inode:/ { for (i = 1; i < NF; i++) { if ($i == "Type:") t = $(i + 1); if ($i == "Mode:") m = $(i + 1) } }
    /^User:/ { for (i = 1; i < NF; i++) {
        if ($i == "User:") u = $(i + 1); if ($i == "Group:") g = $(i + 1); if ($i == "Size:") s = $(i + 1) } }
    END { print t, m, u, g, s }')
  set -- $got
  if [ -L "$path" ]; then want=symlink; elif [ -d "$path" ]; then want=directory; else want=regular; fi
  [ "${1:-}" = "$want" ] || exit 22
  [ $((8#${2:-x})) -eq $((8#$(stat -c %a "$path"))) ] 2>/dev/null || exit 22
  [ "${3:-}" = "$(stat -c %u "$path")" ] && [ "${4:-}" = "$(stat -c %g "$path")" ] || exit 22
  [ "$want" = directory ] || [ "${5:-}" = "$(stat -c %s "$path")" ] || exit 22
  if [ "$want" = regular ]; then
    a=$(sha256sum < "$path" | cut -c1-64) || exit 22
    b=$(/usr/sbin/debugfs -R "cat \"$rel\"" "$tmp" 2>/dev/null | sha256sum | cut -c1-64)
    [ "$a" = "$b" ] || exit 22
  fi
done || { code=$?; rm -f "$tmp"; exit "$code"; }
mv "$tmp" "$img""#;

/// Why a folder wasn't made into an image. The workspace stays where it was; `code` is what the menu explains.
#[derive(Debug)]
pub enum FolderImageError {
    /// A name with a control character, a double quote or a backslash.
    Name,
    /// A device file, a socket or a pipe.
    Entry,
    /// A file or folder its own owner can't read.
    Unreadable,
    /// More than the workspace's quota.
    TooLarge,
    /// A workspace image is already there; it is never replaced.
    Exists,
    /// mkfs failed.
    CopyFailed,
    /// The new image isn't a consistent ext4 filesystem.
    Inconsistent,
    /// An entry of the image differs from the folder's.
    Differs,
    /// The engine, the storage or a bound.
    Sandbox(SandboxError),
}

impl FolderImageError {
    /// A stable code for logs, the API and the menu.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Entry => "entry",
            Self::Unreadable => "unreadable",
            Self::TooLarge => "too_large",
            Self::Exists => "exists",
            Self::CopyFailed => "copy_failed",
            Self::Inconsistent => "inconsistent",
            Self::Differs => "differs",
            Self::Sandbox(error) => error.code(),
        }
    }

    /// The helper's exit code read as its outcome; any code it doesn't give is a failed copy.
    fn from_exit(code: i64) -> Option<Self> {
        Some(match code {
            0 => return None,
            10 => Self::Name,
            11 => Self::Entry,
            12 => Self::Unreadable,
            13 => Self::TooLarge,
            21 => Self::Inconsistent,
            22 => Self::Differs,
            _ => Self::CopyFailed,
        })
    }
}

impl From<SandboxError> for FolderImageError {
    fn from(error: SandboxError) -> Self {
        Self::Sandbox(error)
    }
}

impl std::fmt::Display for FolderImageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for FolderImageError {}

impl FirecrackerBackend {
    /// Makes the workspace folder `folder` into the block image `image` for a workspace of `quota`, checked against the
    /// folder, within `bound` (the caller's, from the folder's size). The folder is only read. An image already at
    /// `image` is refused and kept; a failed or timed-out helper leaves no image and no temporary file.
    ///
    /// # Errors
    /// The refusal or the failed check, or the engine's or storage's error.
    pub async fn image_from_folder(
        &self,
        folder: &Path,
        image: &Path,
        quota: ByteSize,
        bound: Duration,
    ) -> Result<(), FolderImageError> {
        if image.exists() {
            return Err(FolderImageError::Exists);
        }
        let body = self.folder_helper(folder, image, quota)?;
        let outcome = self.engine.run(body, bound).await;
        let failure = match outcome {
            Ok(code) => FolderImageError::from_exit(code),
            Err(error) => Some(FolderImageError::Sandbox(error)),
        };
        let Some(failure) = failure else {
            return Ok(());
        };
        // The script removes its temporary file on every refusal it gives; a helper the engine stopped can't.
        let mut temporary = image.as_os_str().to_owned();
        temporary.push(".tmp");
        match std::fs::remove_file(&temporary) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(FolderImageError::Sandbox(SandboxError::Backend(
                    "removing a partial workspace image failed".into(),
                )));
            }
            _ => {}
        }
        Err(failure)
    }

    /// The helper: the folder at `/src`, read-only; the image's directory at `/img`, the only writable place.
    fn folder_helper(
        &self,
        folder: &Path,
        image: &Path,
        quota: ByteSize,
    ) -> Result<ContainerCreateBody, SandboxError> {
        let invalid = || {
            SandboxError::invalid(
                "disk",
                "a workspace folder and its image must be absolute UTF-8 paths",
            )
        };
        let size = workspace_image_size(quota)?;
        let (Some(folder), Some(directory), Some(file)) = (
            folder.is_absolute().then(|| folder.to_str()).flatten(),
            image
                .parent()
                .filter(|parent| parent.is_absolute())
                .and_then(Path::to_str),
            image.file_name().and_then(|name| name.to_str()),
        ) else {
            return Err(invalid());
        };
        let mount = |source: &str, target: &str, read_only: bool| Mount {
            typ: Some(MountType::BIND),
            source: Some(source.into()),
            target: Some(target.into()),
            read_only: Some(read_only),
            ..Default::default()
        };
        Ok(ContainerCreateBody {
            image: Some(self.config.vmm_image.to_string()),
            labels: Some(helper_labels(&self.config.network)),
            user: Some(format!("{}:{}", self.owner.0, self.owner.1)),
            entrypoint: Some(Vec::new()),
            cmd: Some(vec![
                "/bin/bash".to_owned(),
                "-c".to_owned(),
                FOLDER_SCRIPT.to_owned(),
                "bash".to_owned(),
                format!("/img/{file}"),
                format!("{}k", size.bytes() / 1024),
                (quota.bytes() / 1024).to_string(),
            ]),
            host_config: Some(HostConfig {
                network_mode: Some("none".into()),
                readonly_rootfs: Some(true),
                cap_drop: Some(vec!["ALL".into()]),
                cap_add: Some(vec!["DAC_READ_SEARCH".into()]),
                security_opt: Some(vec!["no-new-privileges".into()]),
                mounts: Some(vec![
                    mount(folder, "/src", true),
                    mount(directory, "/img", false),
                ]),
                ..Default::default()
            }),
            ..Default::default()
        })
    }
}
