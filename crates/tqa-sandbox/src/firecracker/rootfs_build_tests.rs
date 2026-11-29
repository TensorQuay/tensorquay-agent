//! SBX-U-027: a rootfs build from the gateway (ADR-0006's amendment of 29 Nov 2026) follows the host script's rules:
//! the image must be linux/amd64 with a numeric non-root user and an absolute entrypoint; the revision label, the
//! filesystem UUID and the creation time come out as `images/rootfs/build_rootfs.py` computes them; a malformed build
//! result is refused; and the manifest it writes is one the backend's own verification takes as ready.
use std::collections::HashMap;

use bollard::models::{ImageConfig, ImageInspect};

use super::{
    BuildResult, fs_uuid, image_config, manifest, parse_result, protocol_revision, script_json,
    source_date_epoch,
};
use crate::{
    ImageRef, SandboxError,
    firecracker::{
        RootfsStatus,
        manifest::{Verified, status},
    },
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const ID: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BUILDER: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn inspect(user: &str, entrypoint: &[&str], label: Option<&str>) -> ImageInspect {
    ImageInspect {
        id: Some(ID.into()),
        os: Some("linux".into()),
        architecture: Some("amd64".into()),
        created: Some("2026-11-29T12:00:00.5Z".into()),
        repo_digests: Some(vec!["example/env@sha256:cccc".into()]),
        config: Some(ImageConfig {
            user: Some(user.into()),
            env: Some(vec!["PATH=/usr/bin".into(), "LANG=C.UTF-8".into()]),
            entrypoint: Some(entrypoint.iter().map(|&part| part.to_owned()).collect()),
            labels: label.map(|label| {
                HashMap::from([(
                    "org.tensorquay.protocol-revision".to_owned(),
                    label.to_owned(),
                )])
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn refused(result: Result<serde_json::Value, SandboxError>) -> String {
    match result {
        Err(SandboxError::InvalidSpec { reason, .. }) => reason.into_owned(),
        other => format!("unexpected: {other:?}"),
    }
}

#[test]
fn sbx_u_027_the_image_needs_its_platform_a_numeric_user_and_an_absolute_entrypoint() -> TestResult
{
    let config = image_config(&inspect("1000:1000", &["/usr/local/bin/tqa-runtime"], None))?;
    assert_eq!(config["user"], "1000:1000");
    assert_eq!(config["working_dir"], "/");
    assert_eq!(config["env"][1], "LANG=C.UTF-8");
    for user in ["0:0", "agent", "1000", "01:1", ":1000"] {
        assert_eq!(
            refused(image_config(&inspect(user, &["/bin/x"], None))),
            "the image user must be a numeric non-root uid:gid",
            "{user}"
        );
    }
    assert_eq!(
        refused(image_config(&inspect("1000:1000", &["tqa-runtime"], None))),
        "the image needs an absolute entrypoint"
    );
    assert_eq!(
        refused(image_config(&inspect("1000:1000", &[], None))),
        "the image needs an absolute entrypoint"
    );
    let mut arm = inspect("1000:1000", &["/bin/x"], None);
    arm.architecture = Some("arm64".into());
    assert_eq!(refused(image_config(&arm)), "the image must be linux/amd64");
    Ok(())
}

#[test]
fn sbx_u_027_the_revision_uuid_and_time_come_out_as_the_host_script_computes_them() -> TestResult {
    assert_eq!(protocol_revision(&inspect("1:1", &["/x"], None))?, 1);
    assert_eq!(protocol_revision(&inspect("1:1", &["/x"], Some("16")))?, 16);
    for label in ["07", "abc", "", "123456"] {
        assert!(
            protocol_revision(&inspect("1:1", &["/x"], Some(label))).is_err(),
            "{label}"
        );
    }
    // Python: str(uuid.UUID(hashlib.sha256(ID.encode()).hexdigest()[:32])).
    assert_eq!(fs_uuid(ID), "9f447b1b-473d-3598-84f2-b8541a1ad0b7");
    // Python: int(datetime.fromisoformat(...).timestamp()), the fraction dropped.
    for (created, epoch) in [
        ("2026-11-29T12:00:00Z", 1_795_953_600),
        ("2026-11-29T12:00:00.123456789Z", 1_795_953_600),
        ("2026-11-29T20:00:00+08:00", 1_795_953_600),
        ("1999-12-31T23:59:59-05:30", 946_704_599),
        ("2024-02-29T00:00:00Z", 1_709_164_800),
    ] {
        assert_eq!(source_date_epoch(Some(created))?, epoch, "{created}");
    }
    for created in [
        "",
        "2026-11-29 12:00:00Z",
        "2026-11-29T12:00:00",
        "2026-13-01T00:00:00Z",
        "2026-11-29T12:00:00.Z",
        // The offset's place falls inside a character: refused, never a panic.
        "2026-11-29T12:00\u{e9}+0000",
    ] {
        assert!(source_date_epoch(Some(created)).is_err(), "{created}");
    }
    assert!(source_date_epoch(None).is_err());
    Ok(())
}

#[test]
fn sbx_u_027_a_malformed_build_result_is_refused() -> TestResult {
    let hex = |c: char| c.to_string().repeat(64);
    let good = format!(
        "tree_sha256={}\nruntime_sha256={}\ninit_sha256={}\ne2fsprogs=1.47.0\n",
        hex('1'),
        hex('2'),
        hex('3')
    );
    let result = parse_result(&good)?;
    assert_eq!(result.runtime_sha256, hex('2'));
    assert_eq!(result.e2fsprogs, "1.47.0");
    for bad in [
        good.replace("e2fsprogs=1.47.0", "e2fsprogs=new"),
        good.replace(&hex('1'), "1234"),
        good.replace(&format!("init_sha256={}\n", hex('3')), ""),
        format!("{good}extra=1\n"),
    ] {
        assert!(matches!(
            parse_result(&bad),
            Err(SandboxError::Preflight(
                "the rootfs step returned an incomplete result"
            ))
        ));
    }
    Ok(())
}

#[test]
fn sbx_u_027_the_manifest_written_is_one_the_backend_takes_as_ready() -> TestResult {
    let directory = tempfile::tempdir()?;
    let build = directory.path().join(ID.trim_start_matches("sha256:"));
    std::fs::create_dir(&build)?;
    let bytes = b"not really ext4, but hashed as the backend hashes it".to_vec();
    std::fs::write(build.join("rootfs.ext4"), &bytes)?;
    let sha = {
        use sha2::{Digest, Sha256};
        Sha256::digest(&bytes)
            .iter()
            .fold(String::new(), |mut text, byte| {
                use std::fmt::Write as _;
                let _ = write!(text, "{byte:02x}");
                text
            })
    };
    let result = BuildResult {
        tree_sha256: "1".repeat(64),
        runtime_sha256: "2".repeat(64),
        init_sha256: "3".repeat(64),
        e2fsprogs: "1.47.0".into(),
    };
    let image = inspect("1000:1000", &["/usr/local/bin/tqa-runtime"], Some("16"));
    let document = manifest(&image, (&result, 16), (&sha, bytes.len() as u64), BUILDER);
    assert_eq!(
        document["image"]["env_keys"],
        serde_json::json!(["LANG", "PATH"])
    );
    std::fs::write(
        build.join("manifest.json"),
        serde_json::to_vec_pretty(&document)?,
    )?;
    let pin = ImageRef::local_id(ID)?;
    assert_eq!(
        status(directory.path(), &pin, Some(BUILDER), &Verified::default()),
        RootfsStatus::Ready
    );
    // Built by another VM host image: rebuilt, never used.
    assert_eq!(
        status(directory.path(), &pin, Some(ID), &Verified::default()),
        RootfsStatus::Outdated
    );
    Ok(())
}

#[test]
fn sbx_u_027_image_json_is_the_scripts_byte_for_byte() -> TestResult {
    let mut image = inspect("1000:1000", &["/usr/local/bin/tqa-runtime"], None);
    if let Some(config) = image.config.as_mut() {
        config.env = Some(vec!["GREETING=h\u{e9}llo \u{1f30d}".into()]);
    }
    // Python: json.dumps({"user", "env", "working_dir", "entrypoint", "cmd"}, indent=2) + "\n".
    let expected = concat!(
        "{\n  \"user\": \"1000:1000\",\n  \"env\": [\n    \"GREETING=h\\u00e9llo \\ud83c\\udf0d\"\n  ],\n",
        "  \"working_dir\": \"/\",\n  \"entrypoint\": [\n    \"/usr/local/bin/tqa-runtime\"\n  ],\n",
        "  \"cmd\": []\n}\n"
    );
    assert_eq!(script_json(&image_config(&image)?)?, expected);
    Ok(())
}
