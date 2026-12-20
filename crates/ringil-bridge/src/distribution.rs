//! Blocking persistence for an isolated, single-device analytics worker.

use std::fs::{File, OpenOptions, read_dir};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use ringil_core::deployment::{Checkpoint, Store};
use serde::Deserialize;
use tempfile::NamedTempFile;
use vision_orchestration::deployment::Target;

const MAX_CHECKPOINT_BYTES: u64 = 1_100_000;

/// Operator-owned private directory, distinct from any mirror or TUF
/// datastore.
pub struct Disk {
    root: PathBuf,
    _lease: File,
    directory: File,
    fenced: bool,
}

impl Disk {
    /// Provision fresh storage once. Never reset a lost checkpoint on startup.
    ///
    /// # Errors
    /// Requires an empty directory with exclusive access.
    pub fn provision(root: impl AsRef<Path>) -> Result<Self> {
        ensure!(
            read_dir(&root)?.next().is_none(),
            "storage already initialized"
        );
        let mut disk = Self::lock(root.as_ref(), true)?;
        disk.commit(&Checkpoint::default())?;
        Ok(disk)
    }

    /// Reopen existing state under an exclusive process lock.
    ///
    /// # Errors
    /// Fails if another worker owns this directory or state was lost.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let disk = Self::lock(root.as_ref(), false)?;
        disk.checkpoint()?;
        Ok(disk)
    }

    fn lock(root: &Path, provision: bool) -> Result<Self> {
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(provision)
            .open(root.join("lease"))?;
        lease.try_lock()?;
        Ok(Self {
            root: root.to_owned(),
            _lease: lease,
            directory: File::open(root)?,
            fenced: false,
        })
    }

    fn replace(&mut self, file: NamedTempFile, name: &str) -> Result<()> {
        ensure!(!self.fenced, "reopen uncertain storage");
        file.as_file().sync_all()?;
        file.persist(self.root.join(name))?;
        self.fenced = true;
        self.directory.sync_all()?;
        self.fenced = false;
        Ok(())
    }

    fn quota(&self, incoming: u64) -> Result<()> {
        let mut size = incoming;
        for (index, item) in read_dir(&self.root)?.enumerate() {
            size = size
                .checked_add(item?.metadata()?.len())
                .context("cache size overflow")?;
            ensure!(index < 1024 && size <= 128 << 20, "cache full");
        }
        Ok(())
    }
}

impl Store for Disk {
    fn checkpoint(&self) -> Result<Checkpoint> {
        ensure!(!self.fenced, "reopen uncertain storage");
        let file = File::open(self.root.join("state"))?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), "invalid checkpoint file");
        ensure!(
            metadata.len() <= MAX_CHECKPOINT_BYTES,
            "oversized checkpoint"
        );
        let mut input =
            std::io::BufReader::new(file).take(MAX_CHECKPOINT_BYTES + 1);
        let mut decoder = serde_json::Deserializer::from_reader(&mut input);
        let checkpoint = Checkpoint::deserialize(&mut decoder)?;
        decoder.end()?;
        ensure!(input.limit() > 0, "oversized checkpoint");
        Ok(checkpoint)
    }

    fn commit(&mut self, state: &Checkpoint) -> Result<()> {
        let mut staging = NamedTempFile::new_in(&self.root)?;
        {
            let mut out = std::io::BufWriter::new(staging.as_file_mut());
            serde_json::to_writer(&mut out, state)?;
            out.flush()?;
        }
        self.replace(staging, "state")
    }

    fn read(&self, id: Target) -> Result<Option<Vec<u8>>> {
        ensure!(!self.fenced, "reopen uncertain storage");
        let file = match File::open(self.root.join(id.to_string())) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(None);
            },
            Err(error) => return Err(error.into()),
        };
        ensure!(
            file.metadata()?.len() == id.len_bytes() &&
                id.len_bytes() <= 32 << 20,
            "invalid cached length"
        );
        let mut bytes = Vec::with_capacity(usize::try_from(id.len_bytes())?);
        file.take(id.len_bytes()).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn cache(&mut self, id: Target, bytes: &[u8]) -> Result<()> {
        self.quota(id.len_bytes())?;
        ensure!(Target::new(bytes)? == id, "invalid cache object");
        let mut staging = NamedTempFile::new_in(&self.root)?;
        staging.write_all(bytes)?;
        self.replace(staging, &id.to_string())
    }
}

/// Filesystem-only TUF client for an isolated, pre-synchronized mirror.
/// Construct and drop this client on the dedicated deployment worker.
pub struct Tuf {
    runtime: tokio::runtime::Runtime,
    repository: tough::Repository,
}

impl Tuf {
    /// Refresh root, timestamp, snapshot and targets using persistent
    /// metadata. The trust anchor and private datastore must come from
    /// provisioning.
    ///
    /// # Errors
    /// Fails for an invalid root, metadata rollback, expiration or nested
    /// runtime.
    pub fn open(root: &[u8], mirror: &Path, datastore: &Path) -> Result<Self> {
        ensure!(
            tokio::runtime::Handle::try_current().is_err(),
            "blocking deployment worker required"
        );
        let base = url::Url::from_directory_path(mirror)
            .map_err(|()| anyhow::anyhow!("absolute mirror required"))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let loader = tough::RepositoryLoader::new(
            &root,
            base.join("metadata/")?,
            base.join("targets/")?,
        )
        .transport(tough::FilesystemTransport)
        .datastore(datastore);
        let repository = runtime.block_on(loader.load())?;
        Ok(Self {
            runtime,
            repository,
        })
    }

    /// Download the signed director assignment through the independent TUF
    /// root.
    ///
    /// # Errors
    /// Rejects missing, oversized or corrupted assignments.
    pub fn assignment(&self) -> Result<Vec<u8>> {
        self.download(
            &tough::TargetName::new("assignment")?,
            u64::try_from(vision_orchestration::deployment::MAX_ENVELOPE)?,
        )
    }

    fn download(
        &self,
        name: &tough::TargetName,
        limit: u64,
    ) -> Result<Vec<u8>> {
        use tough::IntoVec;
        ensure!(
            tokio::runtime::Handle::try_current().is_err(),
            "blocking deployment worker required"
        );
        let meta =
            self.repository.targets().signed.find_target(name, false)?;
        ensure!(meta.length <= limit, "oversized TUF target");
        self.runtime.block_on(async {
            let stream = self
                .repository
                .read_target(name)
                .await?
                .context("missing target")?;
            Ok(stream.into_vec().await?)
        })
    }
}

impl ringil_core::deployment::Repository for Tuf {
    fn fetch(&mut self, id: Target) -> Result<Vec<u8>> {
        self.download(&tough::TargetName::new(id.to_string())?, id.len_bytes())
    }
}
