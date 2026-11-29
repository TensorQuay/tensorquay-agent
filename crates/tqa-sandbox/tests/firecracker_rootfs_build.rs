//! SBX-F-040: a microVM root filesystem the gateway builds (ADR-0006's amendment of 29 Nov 2026) on the real engine
//! and KVM: it is the host script's build, file for file (the same tree, runtime and init, and the same ext4 bytes),
//! the backend takes it as ready, its files are read-only, nothing of the build is left behind, a second build is the
//! first, and a microVM starts from it with its posture intact.

use std::{os::unix::fs::PermissionsExt, path::PathBuf};

#[path = "firecracker/support.rs"]
mod support;

use support::{GATEWAY, Host, LINK_PORT, NETWORK, Template, TestResult, connect, env, host};
use tqa_sandbox::{
    docker::DockerImageFiles,
    firecracker::{FirecrackerBackendConfig, RootfsStatus},
};

#[tokio::test]
#[ignore = "needs KVM and host setup"]
async fn sbx_f_040_a_rootfs_the_gateway_builds_is_the_scripts_and_a_microvm_starts_from_it()
-> TestResult {
    // The host script's build, in the harness's rootfs directory.
    let scripted = host(&Template::Probe).await?;
    let script_dir = PathBuf::from(env("TQA_FC_ROOTFS_DIR")?);
    let id = scripted
        .image
        .digest()
        .trim_start_matches("sha256:")
        .to_owned();
    // The gateway's build, into a directory of its own beside the test storage.
    let scratch = std::env::var("TQA_FC_STORAGE").unwrap_or_else(|_| "/var/tmp".into());
    let built_dir = tempfile::tempdir_in(&scratch)?;
    let storage = tempfile::tempdir_in(&scratch)?;
    let mut config = FirecrackerBackendConfig::new(
        storage.path().into(),
        tqa_sandbox::ImageRef::local_id(env("TQA_VMM_IMAGE")?)?,
        NETWORK.into(),
        vec![LINK_PORT],
    )?;
    config.gateway_address = GATEWAY;
    config.kernel_dir = env("TQA_FC_KERNEL_DIR")?.into();
    config.rootfs_dir = built_dir.path().into();
    let backend = connect(config).await?;
    assert_eq!(
        backend.template_status(&scripted.image).await?,
        RootfsStatus::Missing
    );
    let files = DockerImageFiles::from_defaults(std::time::Duration::from_mins(1), NETWORK)?;
    let target = backend.build_rootfs(&files, &scripted.image).await?;
    assert_eq!(target, built_dir.path().join(&id));
    assert_eq!(
        backend.template_status(&scripted.image).await?,
        RootfsStatus::Ready
    );
    for name in ["rootfs.ext4", "manifest.json"] {
        let mode = std::fs::metadata(target.join(name))?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o444, "{name}");
    }
    // Only the build is left: no work directory.
    let left: Vec<String> = std::fs::read_dir(built_dir.path())?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    assert_eq!(left, std::slice::from_ref(&id));
    // The host script's build, file for file.
    let read =
        |directory: &std::path::Path| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
            Ok(serde_json::from_slice(&std::fs::read(
                directory.join(&id).join("manifest.json"),
            )?)?)
        };
    let (ours, theirs) = (read(built_dir.path())?, read(&script_dir)?);
    for field in [
        "source_image",
        "rootfs",
        "init",
        "runtime",
        "builder",
        "image",
    ] {
        assert_eq!(ours[field], theirs[field], "{field}");
    }
    // A second build is the first: nothing rebuilt.
    assert_eq!(backend.build_rootfs(&files, &scripted.image).await?, target);
    // A microVM starts from it, and its posture holds.
    let gateway_built = Host {
        backend,
        storage,
        image: scripted.image.clone(),
        vmm_overhead: scripted.vmm_overhead,
    };
    let (code, report) = gateway_built.probe("posture").await?;
    assert_eq!(
        code, 0,
        "the posture probe failed on the gateway's build: {report}"
    );
    Ok(())
}
