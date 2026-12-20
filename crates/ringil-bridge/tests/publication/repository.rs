//! Ephemeral TUF roles exist only in the isolated publication fixture.

use std::collections::HashMap;
use std::num::NonZeroU64;

use anyhow::{Result, anyhow};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::Ed25519KeyPair;
use tempfile::TempDir;
use tough::editor::RepositoryEditor;
use tough::editor::signed::SignedRole;
use tough::key_source::{KeySource, LocalKeySource};
use tough::schema::{KeyHolder, RoleKeys, RoleType, Root};
use vision_orchestration::deployment::Target;

pub(super) struct Published {
    pub root: Vec<u8>,
    pub base: TempDir,
}

pub(super) fn publish(
    assignment: &[u8],
    artifacts: &[&[u8]],
) -> Result<Published> {
    issue(assignment, artifacts, None)
}

pub(super) fn expired(
    assignment: &[u8],
    artifacts: &[&[u8]],
) -> Result<Published> {
    issue(assignment, artifacts, Some(jiff::Timestamp::UNIX_EPOCH))
}

fn issue(
    assignment: &[u8],
    artifacts: &[&[u8]],
    timestamp: Option<jiff::Timestamp>,
) -> Result<Published> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(build(assignment, artifacts, timestamp))
}

async fn build(
    assignment: &[u8],
    artifacts: &[&[u8]],
    timestamp: Option<jiff::Timestamp>,
) -> Result<Published> {
    let base = tempfile::tempdir()?;
    let private = tempfile::tempdir()?;
    let targets = base.path().join("targets");
    std::fs::create_dir(&targets)?;
    let version = NonZeroU64::MIN;
    let expires = jiff::Timestamp::now()
        .checked_add(std::time::Duration::from_secs(3600))?;
    let mut root = Root {
        spec_version: "1.0.0".to_owned(),
        consistent_snapshot: false,
        version,
        expires,
        keys: HashMap::new(),
        roles: HashMap::new(),
        _extra: HashMap::new(),
    };
    let random = SystemRandom::new();
    let mut keys: Vec<Box<dyn KeySource>> = Vec::new();
    for role in [
        RoleType::Root,
        RoleType::Snapshot,
        RoleType::Targets,
        RoleType::Timestamp,
    ] {
        let path = private.path().join(format!("{role:?}"));
        let key = Ed25519KeyPair::generate_pkcs8(&random)
            .map_err(|_| anyhow!("keygen"))?;
        std::fs::write(&path, key.as_ref())?;
        let source = LocalKeySource { path };
        let public = source
            .as_sign()
            .await
            .map_err(anyhow::Error::from_boxed)?
            .tuf_key();
        let id = public.key_id()?.clone();
        root.keys.insert(id.clone(), public);
        root.roles.insert(
            role,
            RoleKeys {
                keyids: vec![id],
                threshold: version,
                _extra: HashMap::new(),
            },
        );
        keys.push(Box::new(source));
    }
    let signed =
        SignedRole::new(root.clone(), &KeyHolder::Root(root), &keys, &random)
            .await?;
    let root = serde_json::to_vec(signed.signed())?;
    let path = private.path().join("root.json");
    std::fs::write(&path, &root)?;
    let mut editor = RepositoryEditor::new(&path).await?;
    editor
        .targets_expires(expires)?
        .targets_version(version)?
        .snapshot_expires(expires)
        .snapshot_version(version)
        .timestamp_expires(timestamp.unwrap_or(expires))
        .timestamp_version(version);
    let path = targets.join("assignment");
    std::fs::write(&path, assignment)?;
    editor.add_target_path(path).await?;
    for bytes in artifacts {
        let path = targets.join(Target::new(bytes)?.to_string());
        std::fs::write(&path, bytes)?;
        editor.add_target_path(path).await?;
    }
    editor
        .sign(&keys)
        .await?
        .write(base.path().join("metadata"))
        .await?;
    Ok(Published { root, base })
}
