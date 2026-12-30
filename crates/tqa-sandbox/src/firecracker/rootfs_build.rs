//! Builds an environment image's microVM root filesystem from the gateway (ADR-0006 §3, SBX-F-005, SBX-F-010, and its
//! amendment of 29 Nov 2026), the same steps as `images/rootfs/build_rootfs.py`: the image's filesystem is exported
//! from a never-started container, the VM host image's `mkrootfs.sh` makes the ext4 image as the container's
//! namespaced root (so the image's file ownership is kept), the runtime the guest will execute must equal the image's
//! byte for byte, and the result goes into `<rootfs_dir>/<image id>/` with its manifest, read-only, only once it is
//! whole. Nothing is written for a refused build; nothing of an image's content is ever in an error.
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};

use bollard::models::{ContainerCreateBody, HostConfig, ImageInspect, Mount, MountType};
use sha2::{Digest, Sha256};

use super::{FirecrackerBackend, backend::blocking, engine::helper_labels, manifest};
use crate::{
    ImageRef, SandboxError,
    docker::DockerImageFiles,
    template::{RuntimeBinaryError, runtime_sha256},
};

/// The gateway's own work directories under the rootfs directory, apart from the host script's `.build-`.
const WORK_PREFIX: &str = ".gateway-build-";
/// One build's bound, as the host script's: a large image takes minutes to export and pack.
pub const BUILD_TIMEOUT: Duration = Duration::from_mins(30);
/// The bound of a build's small steps. They take a second, but come right after gigabytes were written, when a busy
/// disk holds everything up; an ordinary engine call's ten seconds failed a whole build that was good (SBX-U-033).
const STEP_TIMEOUT: Duration = Duration::from_mins(5);
/// The runtime binary inside every environment image.
const RUNTIME: &str = "/usr/local/bin/tqa-runtime";
/// The image label naming its runtime protocol revision; an unlabelled image is revision 1 (ADR-0026).
const REVISION_LABEL: &str = "org.tensorquay.protocol-revision";
/// The builder's capabilities: enough to give the unpacked files their owners and modes, nothing more.
const BUILD_CAPABILITIES: [&str; 4] = ["CHOWN", "DAC_OVERRIDE", "FOWNER", "FSETID"];

impl FirecrackerBackend {
    /// Whether a build of the image's root filesystem is on disk that this VM host image made, by its manifest alone:
    /// as cheap as [`Self::template_built`], but an earlier version's doesn't count.
    ///
    /// # Errors
    /// A timeout or a failure to read the storage.
    pub async fn template_current(&self, image: &ImageRef) -> Result<bool, SandboxError> {
        let Some(located) = self.located(image).await? else {
            return Ok(false);
        };
        let (directory, builder) = (self.config.rootfs_dir.clone(), self.builder());
        blocking(self.config.operation_timeout, move || {
            Ok(manifest::made_by(&directory, &located, builder.as_deref()))
        })
        .await
    }

    /// Builds `image`'s root filesystem into the configured rootfs directory; an image that already has one is done.
    /// `files` reads the image through the same engine.
    ///
    /// # Errors
    /// `ImageNotFound`; `InvalidSpec` naming what the image lacks (a platform, a non-root numeric user, an absolute
    /// entrypoint, a well-formed creation time or revision label); `Preflight` when the build step fails or its runtime
    /// differs from the image's; timeouts and engine or storage failures.
    pub async fn build_rootfs(
        &self,
        files: &DockerImageFiles,
        image: &ImageRef,
    ) -> Result<PathBuf, SandboxError> {
        let inspect = crate::template::ImageSource::inspect(files, &image.to_string()).await?;
        let id = inspect
            .id
            .clone()
            .filter(|id| id.starts_with("sha256:"))
            .ok_or(SandboxError::Backend("the engine named no image ID".into()))?;
        let builder =
            crate::template::ImageSource::inspect(files, &self.config.vmm_image.to_string())
                .await?
                .id
                .ok_or(SandboxError::Backend(
                    "the engine named no VM host image ID".into(),
                ))?;
        let target = self
            .config
            .rootfs_dir
            .join(id.trim_start_matches("sha256:"));
        // A ready build is kept; one that is outdated, differs from its manifest or names another image is rebuilt and
        // replaced once the new one is whole.
        if target.exists() && self.template_status(image).await? == super::RootfsStatus::Ready {
            return Ok(target);
        }
        // A build this gateway stopped (a restart, a cancel) left its work directory: it goes before a new one starts.
        self.sweep_work(&self.config.rootfs_dir).await;
        let config = image_config(&inspect)?;
        let epoch = source_date_epoch(inspect.created.as_deref())?;
        let revision = protocol_revision(&inspect)?;
        let work = work_directory(&self.config.rootfs_dir).await?;
        let built = self
            .build_in(
                files,
                (&inspect, &id, &builder),
                (&work, &target),
                (&config, epoch, revision),
            )
            .await;
        // The work directory goes whatever happened; the builder's own files in it are the gateway's by then.
        let _ = self.owned_by_gateway(&work, &[]).await;
        let _ = tokio::fs::remove_dir_all(&work).await;
        built.map(|()| target)
    }

    async fn build_in(
        &self,
        files: &DockerImageFiles,
        (inspect, id, builder): (&ImageInspect, &str, &str),
        (work, target): (&Path, &Path),
        (config, epoch, revision): (&serde_json::Value, i64, u16),
    ) -> Result<(), SandboxError> {
        let image_json = script_json(config)?;
        tokio::fs::write(work.join("image.json"), image_json)
            .await
            .map_err(storage)?;
        files
            .export_filesystem(id, &work.join("rootfs.tar"), BUILD_TIMEOUT)
            .await?;
        let code = self
            .engine
            .run(self.builder_body(work, id, epoch)?, BUILD_TIMEOUT)
            .await?;
        if code != 0 {
            return Err(SandboxError::Preflight(
                "the rootfs build step failed (run images/rootfs/build_rootfs.py by hand to see why)",
            ));
        }
        // The builder ran as the namespace's root: its files become the gateway's before the gateway reads them.
        self.owned_by_gateway(work, &["rootfs.ext4"]).await?;
        let result = parse_result(
            &tokio::fs::read_to_string(work.join("result.env"))
                .await
                .map_err(storage)?,
        )?;
        let image = ImageRef::local_id(id)?;
        let runtime =
            runtime_sha256(files, &image, STEP_TIMEOUT)
                .await
                .map_err(|error| match error {
                    RuntimeBinaryError::Timeout => SandboxError::Timeout,
                    _ => SandboxError::Preflight("the image's runtime binary couldn't be read"),
                })?;
        if result.runtime_sha256 != runtime {
            return Err(SandboxError::Preflight(
                "the rootfs runtime binary differs from the source image's",
            ));
        }
        let staged = work.join("out");
        tokio::fs::create_dir(&staged).await.map_err(storage)?;
        let rootfs = staged.join("rootfs.ext4");
        tokio::fs::rename(work.join("rootfs.ext4"), &rootfs)
            .await
            .map_err(storage)?;
        let (rootfs_sha256, bytes) = sha256_file(&rootfs).await?;
        let document = manifest(
            inspect,
            (&result, revision),
            (&rootfs_sha256, bytes),
            builder,
        );
        let mut text = serde_json::to_string_pretty(&document)
            .map_err(|_| SandboxError::Backend("the manifest couldn't be written".into()))?;
        text.push('\n');
        tokio::fs::write(staged.join("manifest.json"), text)
            .await
            .map_err(storage)?;
        for path in [&rootfs, &staged.join("manifest.json")] {
            read_only(path).await?;
        }
        // An earlier build in the way (outdated, mismatched, another image's) moves into the work directory, which goes
        // after this; it comes back if the new one can't take its place.
        let old = work.join("replaced");
        let replaced = target.exists();
        if replaced {
            tokio::fs::rename(target, &old).await.map_err(storage)?;
        }
        if let Err(error) = tokio::fs::rename(&staged, target).await {
            if replaced {
                let _ = tokio::fs::rename(&old, target).await;
            }
            return Err(storage(error));
        }
        tracing::info!(replaced, "built a microVM root filesystem");
        Ok(())
    }

    /// The build step: the VM host image's `mkrootfs.sh` as the namespace's root, without a network, with only the
    /// capabilities that keep the files' owners and modes; the unpacked tree lives on a volume removed with it.
    fn builder_body(
        &self,
        work: &Path,
        image_id: &str,
        epoch: i64,
    ) -> Result<ContainerCreateBody, SandboxError> {
        Ok(ContainerCreateBody {
            image: Some(self.config.vmm_image.to_string()),
            labels: Some(helper_labels(&self.config.network)),
            user: Some("0:0".into()),
            entrypoint: Some(vec!["/bin/bash".into()]),
            cmd: Some(vec!["/usr/local/lib/tqa/mkrootfs.sh".into()]),
            env: Some(vec![
                format!("FS_UUID={}", fs_uuid(image_id)),
                format!("SOURCE_DATE_EPOCH={epoch}"),
            ]),
            host_config: Some(HostConfig {
                network_mode: Some("none".into()),
                cap_drop: Some(vec!["ALL".into()]),
                cap_add: Some(
                    BUILD_CAPABILITIES
                        .iter()
                        .map(|&cap| cap.to_owned())
                        .collect(),
                ),
                security_opt: Some(vec!["no-new-privileges".into()]),
                mounts: Some(vec![
                    Mount {
                        typ: Some(MountType::BIND),
                        source: Some(utf8(work)?.to_owned()),
                        target: Some("/work".into()),
                        ..Default::default()
                    },
                    Mount {
                        typ: Some(MountType::VOLUME),
                        target: Some("/build".into()),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    /// Removes the work directories of builds that never finished; a failure is logged, never fatal.
    async fn sweep_work(&self, rootfs_dir: &Path) {
        let Ok(mut entries) = tokio::fs::read_dir(rootfs_dir).await else {
            return;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.file_name().to_string_lossy().starts_with(WORK_PREFIX) {
                continue;
            }
            let path = entry.path();
            let _ = self.owned_by_gateway(&path, &[]).await;
            if tokio::fs::remove_dir_all(&path).await.is_ok() {
                tracing::info!("removed an unfinished rootfs build's work directory");
            } else {
                tracing::warn!("an unfinished rootfs build's work directory couldn't be removed");
            }
        }
    }

    /// Gives the work directory's files the gateway's owner (the storage root's), `read_only` among them 0444, through
    /// a short helper as the namespace's root.
    pub(super) async fn owned_by_gateway(
        &self,
        work: &Path,
        read_only: &[&str],
    ) -> Result<(), SandboxError> {
        let (uid, gid) = self.owner;
        let mut script = format!("chown -R {uid}:{gid} /work");
        for name in read_only {
            let _ = write!(script, " && chmod 0444 /work/{name}");
        }
        let body = ContainerCreateBody {
            image: Some(self.config.vmm_image.to_string()),
            labels: Some(helper_labels(&self.config.network)),
            user: Some("0:0".into()),
            entrypoint: Some(Vec::new()),
            cmd: Some(vec!["/bin/sh".into(), "-c".into(), script]),
            host_config: Some(HostConfig {
                network_mode: Some("none".into()),
                cap_drop: Some(vec!["ALL".into()]),
                cap_add: Some(vec!["CHOWN".into(), "FOWNER".into()]),
                security_opt: Some(vec!["no-new-privileges".into()]),
                mounts: Some(vec![Mount {
                    typ: Some(MountType::BIND),
                    source: Some(utf8(work)?.to_owned()),
                    target: Some("/work".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        match self.engine.run(body, STEP_TIMEOUT).await? {
            0 => Ok(()),
            _ => Err(SandboxError::Preflight(
                "the rootfs build's files couldn't be handed to the gateway",
            )),
        }
    }
}

/// The build step's result.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct BuildResult {
    pub(crate) tree_sha256: String,
    pub(crate) runtime_sha256: String,
    pub(crate) init_sha256: String,
    pub(crate) e2fsprogs: String,
}

/// `image.json` as the host script writes it (`json.dumps(..., indent=2)` and a newline): its fields in the script's
/// order and every non-ASCII character escaped, so the tree, and so the build, is the script's byte for byte.
///
/// # Errors
/// `Backend` when it can't be written.
pub(crate) fn script_json(config: &serde_json::Value) -> Result<String, SandboxError> {
    #[derive(serde::Serialize)]
    struct Ordered<'a> {
        user: &'a serde_json::Value,
        env: &'a serde_json::Value,
        working_dir: &'a serde_json::Value,
        entrypoint: &'a serde_json::Value,
        cmd: &'a serde_json::Value,
    }
    let ordered = Ordered {
        user: &config["user"],
        env: &config["env"],
        working_dir: &config["working_dir"],
        entrypoint: &config["entrypoint"],
        cmd: &config["cmd"],
    };
    let text = serde_json::to_string_pretty(&ordered)
        .map_err(|_| SandboxError::Backend("the image configuration couldn't be written".into()))?;
    let mut ascii = String::with_capacity(text.len() + 1);
    for character in text.chars() {
        if character.is_ascii() {
            ascii.push(character);
        } else {
            let mut units = [0_u16; 2];
            for unit in character.encode_utf16(&mut units) {
                let _ = write!(ascii, "\\u{unit:04x}");
            }
        }
    }
    ascii.push('\n');
    Ok(ascii)
}

/// The process configuration an exported filesystem loses, which the guest init reads (`tqa-vm-init`).
///
/// # Errors
/// `InvalidSpec` naming what the image lacks.
pub(crate) fn image_config(inspect: &ImageInspect) -> Result<serde_json::Value, SandboxError> {
    if inspect.os.as_deref() != Some("linux") || inspect.architecture.as_deref() != Some("amd64") {
        return Err(SandboxError::invalid(
            "image",
            "the image must be linux/amd64",
        ));
    }
    let config = inspect.config.clone().unwrap_or_default();
    let user = config.user.clone().unwrap_or_default();
    let numeric = |part: &str| {
        !part.is_empty()
            && !part.starts_with('0')
            && part.len() <= 10
            && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !user
        .split_once(':')
        .is_some_and(|(uid, gid)| numeric(uid) && numeric(gid))
    {
        return Err(SandboxError::invalid(
            "image",
            "the image user must be a numeric non-root uid:gid",
        ));
    }
    let entrypoint = config.entrypoint.clone().unwrap_or_default();
    let cmd = config.cmd.clone().unwrap_or_default();
    if !entrypoint
        .iter()
        .chain(&cmd)
        .next()
        .is_some_and(|first| first.starts_with('/'))
    {
        return Err(SandboxError::invalid(
            "image",
            "the image needs an absolute entrypoint",
        ));
    }
    Ok(serde_json::json!({
        "user": user,
        "env": config.env.clone().unwrap_or_default(),
        "working_dir": config.working_dir.clone().filter(|dir| !dir.is_empty()).unwrap_or_else(|| "/".into()),
        "entrypoint": entrypoint,
        "cmd": cmd,
    }))
}

/// The image's runtime protocol revision; an unlabelled image is revision 1 (ADR-0026).
///
/// # Errors
/// `InvalidSpec` for a malformed label.
pub(crate) fn protocol_revision(inspect: &ImageInspect) -> Result<u16, SandboxError> {
    let label = inspect
        .config
        .as_ref()
        .and_then(|config| config.labels.as_ref())
        .and_then(|labels| labels.get(REVISION_LABEL))
        .map_or("1", String::as_str);
    if label.is_empty()
        || label.len() > 5
        || label.starts_with('0')
        || !label.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(SandboxError::invalid(
            "image",
            "malformed protocol revision label",
        ));
    }
    label
        .parse()
        .map_err(|_| SandboxError::invalid("image", "malformed protocol revision label"))
}

/// A filesystem UUID and hash seed derived from the image identity, so rebuilds agree.
pub(crate) fn fs_uuid(image_id: &str) -> String {
    let hex: String =
        Sha256::digest(image_id.as_bytes())
            .iter()
            .fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            });
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The image's creation time in whole seconds since the epoch: `YYYY-MM-DDTHH:MM:SS`, any fraction dropped, then `Z`
/// or an offset.
///
/// # Errors
/// `InvalidSpec` for any other text.
pub(crate) fn source_date_epoch(created: Option<&str>) -> Result<i64, SandboxError> {
    let malformed = || SandboxError::invalid("image", "malformed image creation time");
    let text = created.ok_or_else(malformed)?;
    let (stamp, zone) = if let Some(stamp) = text.strip_suffix('Z') {
        (stamp, 0)
    } else {
        let at = text
            .len()
            .checked_sub(6)
            .filter(|at| text.is_char_boundary(*at))
            .ok_or_else(malformed)?;
        let (stamp, zone) = text.split_at(at);
        let sign = match zone.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return Err(malformed()),
        };
        let (hours, minutes) = zone[1..].split_once(':').ok_or_else(malformed)?;
        let number = |part: &str| -> Result<i64, SandboxError> {
            (part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
                .ok_or_else(malformed)
        };
        (
            stamp,
            sign * (number(hours)? * 3600 + number(minutes)? * 60),
        )
    };
    let (seconds, fraction) = stamp.split_once('.').unwrap_or((stamp, ""));
    if !fraction.bytes().all(|b| b.is_ascii_digit()) || (stamp.contains('.') && fraction.is_empty())
    {
        return Err(malformed());
    }
    let bytes = seconds.as_bytes();
    if bytes.len() != 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(malformed());
    }
    let field = |range: std::ops::Range<usize>| -> Result<i64, SandboxError> {
        let part = &seconds[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
            .ok_or_else(malformed)
    };
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute, second) = (field(11..13)?, field(14..16)?, field(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return Err(malformed());
    }
    Ok(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - zone)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The build step's `result.env`, refusing anything unexpected.
///
/// # Errors
/// `Preflight` for an incomplete or malformed result.
pub(crate) fn parse_result(text: &str) -> Result<BuildResult, SandboxError> {
    let incomplete = || SandboxError::Preflight("the rootfs step returned an incomplete result");
    let mut pairs = std::collections::BTreeMap::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            pairs.insert(key, value);
        }
    }
    let keys: Vec<&str> = pairs.keys().copied().collect();
    if keys != ["e2fsprogs", "init_sha256", "runtime_sha256", "tree_sha256"] {
        return Err(incomplete());
    }
    let hex64 = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let version = pairs["e2fsprogs"];
    let parts: Vec<&str> = version.split('.').collect();
    if !(2..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(incomplete());
    }
    for key in ["tree_sha256", "runtime_sha256", "init_sha256"] {
        if !hex64(pairs[key]) {
            return Err(incomplete());
        }
    }
    Ok(BuildResult {
        tree_sha256: pairs["tree_sha256"].to_owned(),
        runtime_sha256: pairs["runtime_sha256"].to_owned(),
        init_sha256: pairs["init_sha256"].to_owned(),
        e2fsprogs: version.to_owned(),
    })
}

/// The manifest the backend verifies before every start (schema 2, with the image policy section).
pub(crate) fn manifest(
    inspect: &ImageInspect,
    (result, revision): (&BuildResult, u16),
    (rootfs_sha256, bytes): (&str, u64),
    builder: &str,
) -> serde_json::Value {
    let config = inspect.config.clone().unwrap_or_default();
    let mut env_keys: Vec<String> = config
        .env
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            entry
                .split_once('=')
                .map_or(entry.as_str(), |(key, _)| key)
                .to_owned()
        })
        .collect();
    env_keys.sort();
    env_keys.dedup();
    let mut volumes: Vec<String> = config.volumes.unwrap_or_default().into_iter().collect();
    volumes.sort();
    let mut digests = inspect.repo_digests.clone().unwrap_or_default();
    digests.sort();
    serde_json::json!({
        "schema": 2,
        "source_image": {
            "id": inspect.id,
            "repo_digests": digests,
            "protocol_revision": revision,
        },
        "rootfs": {"file": "rootfs.ext4", "sha256": rootfs_sha256, "bytes": bytes, "tree_sha256": result.tree_sha256},
        "init": {"path": "/usr/sbin/tqa-vm-init", "sha256": result.init_sha256},
        "runtime": {"path": RUNTIME, "sha256": result.runtime_sha256},
        "builder": {"image_id": builder, "e2fsprogs": result.e2fsprogs},
        "image": {"env_keys": env_keys, "volumes": volumes},
    })
}

/// A private temporary directory beside the builds, so the final rename never crosses filesystems.
async fn work_directory(rootfs_dir: &Path) -> Result<PathBuf, SandboxError> {
    tokio::fs::create_dir_all(rootfs_dir)
        .await
        .map_err(storage)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let work = rootfs_dir.join(format!("{WORK_PREFIX}{stamp:x}"));
    tokio::fs::create_dir(&work).await.map_err(storage)?;
    Ok(work)
}

async fn sha256_file(path: &Path) -> Result<(String, u64), SandboxError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        let mut file = std::fs::File::open(&path).map_err(storage)?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0_u8; 1 << 20];
        let mut bytes = 0_u64;
        loop {
            let read = file.read(&mut buffer).map_err(storage)?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
            bytes += read as u64;
        }
        let hex = digest
            .finalize()
            .iter()
            .fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            });
        Ok((hex, bytes))
    })
    .await
    .map_err(|_| SandboxError::Backend("the rootfs hash worker stopped".into()))?
}

async fn read_only(path: &Path) -> Result<(), SandboxError> {
    use std::os::unix::fs::PermissionsExt as _;
    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o444))
        .await
        .map_err(storage)
}

fn utf8(path: &Path) -> Result<&str, SandboxError> {
    path.to_str()
        .ok_or_else(|| SandboxError::invalid("rootfs_dir", "path is not UTF-8"))
}

fn storage(_: std::io::Error) -> SandboxError {
    SandboxError::Backend("the rootfs storage failed".into())
}

#[cfg(test)]
#[path = "rootfs_build_tests.rs"]
mod tests;
