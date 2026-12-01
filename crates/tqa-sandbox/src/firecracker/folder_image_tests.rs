//! SBX-F-041: a workspace folder made into its block image by one helper, checked before it takes the image's name.
use std::{error::Error, fs, sync::Arc, time::Duration};

use std::path::Path;

use bollard::models::ContainerCreateBody;

use super::tests::{FakeEngine, backend};
use crate::{
    ByteSize, SandboxError,
    firecracker::{FolderImageError, folder_image::FOLDER_SCRIPT},
};

const BOUND: Duration = Duration::from_mins(1);

fn quota() -> Result<ByteSize, Box<dyn Error>> {
    Ok(ByteSize::new(1 << 30)?)
}

fn folder_helpers(engine: &FakeEngine) -> Result<Vec<ContainerCreateBody>, Box<dyn Error>> {
    Ok(engine
        .helpers
        .lock()
        .map_err(|_| "lock")?
        .iter()
        .filter(|body| {
            body.cmd
                .as_ref()
                .and_then(|cmd| cmd.first())
                .map(String::as_str)
                == Some("/bin/bash")
        })
        .cloned()
        .collect())
}

// TEST: SBX-F-041
#[tokio::test]
async fn sbx_f_041_one_isolated_helper_reads_the_folder_and_writes_only_the_image()
-> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let engine = Arc::new(FakeEngine::default());
    let (backend, _) = backend(root.path(), Arc::clone(&engine)).await?;
    let folder = root.path().join("folders/workspace_1");
    fs::create_dir_all(&folder)?;
    let image = root.path().join("workspaces/workspace_1.ext4");
    backend
        .image_from_folder(&folder, &image, quota()?, BOUND)
        .await?;
    assert_eq!(fs::read(&image)?, b"ext4");

    let helpers = folder_helpers(&engine)?;
    assert_eq!(helpers.len(), 1, "one helper");
    let body = &helpers[0];
    let cmd = body.cmd.clone().unwrap_or_default();
    assert_eq!(cmd[..2], ["/bin/bash".to_owned(), "-c".to_owned()]);
    assert_eq!(cmd[2], FOLDER_SCRIPT);
    // The image under /img, its size (the quota plus ext4's headroom: 1 GiB gets 1152 MiB) and the quota, in KiB.
    assert_eq!(
        cmd[4..],
        [
            "/img/workspace_1.ext4".to_owned(),
            format!("{}k", 1152 << 10),
            (1 << 20).to_string()
        ]
    );
    let host = body.host_config.clone().ok_or("host config")?;
    assert_eq!(host.network_mode.as_deref(), Some("none"));
    assert_eq!(host.readonly_rootfs, Some(true));
    assert_eq!(host.cap_drop, Some(vec!["ALL".to_owned()]));
    assert_eq!(
        host.cap_add,
        Some(vec!["DAC_READ_SEARCH".to_owned()]),
        "reading, nothing else"
    );
    assert_eq!(
        host.security_opt,
        Some(vec!["no-new-privileges".to_owned()])
    );
    let mounts: Vec<_> = host
        .mounts
        .unwrap_or_default()
        .into_iter()
        .map(|mount| {
            (
                mount.source.unwrap_or_default(),
                mount.target.unwrap_or_default(),
                mount.read_only,
            )
        })
        .collect();
    assert_eq!(
        mounts,
        [
            (folder.display().to_string(), "/src".to_owned(), Some(true)),
            (
                root.path().join("workspaces").display().to_string(),
                "/img".to_owned(),
                Some(false)
            ),
        ],
        "the folder read-only, only the image's directory writable"
    );
    assert!(body.user.is_some(), "the storage owner");
    // The script refuses before it copies and renames only after every check.
    let script = FOLDER_SCRIPT;
    let copy = script.find("mkfs.ext4").ok_or("mkfs")?;
    for refusal in ["exit 10", "exit 11", "exit 12", "exit 13"] {
        assert!(
            script.find(refusal).is_some_and(|at| at < copy),
            "{refusal} before the copy"
        );
    }
    let rename = script.rfind("mv \"$tmp\" \"$img\"").ok_or("rename")?;
    for check in ["e2fsck -fn", "sha256sum", "exit 22"] {
        assert!(
            script.find(check).is_some_and(|at| at < rename),
            "{check} before the rename"
        );
    }
    Ok(())
}

// TEST: SBX-F-041
#[tokio::test]
async fn sbx_f_041_each_refusal_and_failed_check_leaves_no_image() -> Result<(), Box<dyn Error>> {
    let cases = [
        (10, "name"),
        (11, "entry"),
        (12, "unreadable"),
        (13, "too_large"),
        (20, "copy_failed"),
        (21, "inconsistent"),
        (22, "differs"),
        (137, "copy_failed"),
    ];
    for (exit, code) in cases {
        let root = tempfile::tempdir()?;
        let engine = Arc::new(FakeEngine::default());
        engine
            .folder_exits
            .lock()
            .map_err(|_| "lock")?
            .push_back(exit);
        let (backend, _) = backend(root.path(), Arc::clone(&engine)).await?;
        let folder = root.path().join("folders/workspace_1");
        fs::create_dir_all(&folder)?;
        let image = root.path().join("workspaces/workspace_1.ext4");
        // What a helper the engine stopped mid-copy leaves.
        fs::write(root.path().join("workspaces/workspace_1.ext4.tmp"), b"part")?;
        let error = backend
            .image_from_folder(&folder, &image, quota()?, BOUND)
            .await
            .err()
            .ok_or("refused")?;
        assert_eq!(error.code(), code, "exit {exit}");
        assert!(!image.exists(), "exit {exit}: no image");
        assert!(
            !root.path().join("workspaces/workspace_1.ext4.tmp").exists(),
            "exit {exit}: no partial"
        );
        assert!(folder.exists(), "exit {exit}: the folder untouched");
    }
    Ok(())
}

// TEST: SBX-F-041
#[tokio::test]
async fn sbx_f_041_an_image_already_there_is_never_replaced() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let engine = Arc::new(FakeEngine::default());
    let (backend, _) = backend(root.path(), Arc::clone(&engine)).await?;
    let folder = root.path().join("folders/workspace_1");
    fs::create_dir_all(&folder)?;
    let image = root.path().join("workspaces/workspace_1.ext4");
    fs::write(&image, b"kept")?;
    let error = backend
        .image_from_folder(&folder, &image, quota()?, BOUND)
        .await
        .err()
        .ok_or("refused")?;
    assert!(matches!(error, FolderImageError::Exists));
    assert_eq!(fs::read(&image)?, b"kept");
    assert!(folder_helpers(&engine)?.is_empty(), "no helper ran");
    Ok(())
}

// TEST: SBX-F-041
#[tokio::test]
async fn sbx_f_041_relative_paths_are_refused_before_any_helper() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let engine = Arc::new(FakeEngine::default());
    let (backend, _) = backend(root.path(), Arc::clone(&engine)).await?;
    let image = root.path().join("workspaces/workspace_1.ext4");
    for (folder, image) in [
        (
            std::path::PathBuf::from("folders/workspace_1"),
            image.clone(),
        ),
        (
            root.path().join("folders/workspace_1"),
            std::path::PathBuf::from("workspace_1.ext4"),
        ),
    ] {
        let error = backend
            .image_from_folder(&folder, &image, quota()?, BOUND)
            .await
            .err()
            .ok_or("refused")?;
        assert_eq!(error.code(), "sandbox.invalid_spec", "{}", folder.display());
    }
    assert!(folder_helpers(&engine)?.is_empty());
    Ok(())
}

impl FakeEngine {
    /// The folder helper (SBX-F-041): its scripted exit; on 0 the image, at `/img/<file>`, holds "ext4".
    pub(super) fn folder_helper(
        &self,
        body: ContainerCreateBody,
        cmd: &[String],
    ) -> Result<i64, SandboxError> {
        let code = self
            .folder_exits
            .lock()
            .map_err(|_| SandboxError::NotFound)?
            .pop_front()
            .unwrap_or(0);
        let directory = body
            .host_config
            .as_ref()
            .and_then(|h| h.mounts.as_ref())
            .and_then(|m| m.iter().find(|m| m.target.as_deref() == Some("/img")))
            .and_then(|m| m.source.clone())
            .ok_or(SandboxError::NotFound)?;
        let file = cmd
            .get(4)
            .and_then(|arg| arg.strip_prefix("/img/"))
            .ok_or(SandboxError::NotFound)?
            .to_owned();
        self.helpers
            .lock()
            .map_err(|_| SandboxError::NotFound)?
            .push(body);
        if code == 0 {
            fs::write(Path::new(&directory).join(file), b"ext4")
                .map_err(|_| SandboxError::NotFound)?;
        }
        Ok(code)
    }
}
