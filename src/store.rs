use crate::model::{BUFFER, MAX_FILE, Receipt, id, validate_id, validate_name};
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::{
    fs::File,
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

pub fn check_entry(metadata: &fs::Metadata) -> Result<()> {
    ensure!(!metadata.is_symlink(), "symbolic links are not allowed");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            metadata.file_attributes() & 0x400 == 0,
            "reparse points are not allowed"
        );
    }
    Ok(())
}

pub fn directory(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    check_entry(&meta)?;
    ensure!(meta.is_dir(), "expected a directory");
    Ok(())
}

fn private_directory(path: &Path) -> Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(path)?;
    directory(path)
}

pub fn open_file(path: &Path) -> Result<(File, u64)> {
    let meta = fs::symlink_metadata(path).context("could not inspect source")?;
    check_entry(&meta)?;
    ensure!(meta.is_file(), "only regular files can be transferred");
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the final entry itself and deny writes during a snapshot.
        opts.custom_flags(0x00200000).share_mode(1);
    }
    let f = opts
        .open(path)
        .context("could not open source, wait for the copy to finish")?;
    let m = f.metadata()?;
    check_entry(&m)?;
    ensure!(
        m.is_file() && m.len() <= MAX_FILE,
        "expected a regular file up to 2 GiB"
    );
    Ok((File::from_std(f), m.len()))
}

// Read with backpressure. A timed-out, mismatched or interrupted write never reaches publication.
pub async fn stream<R: AsyncRead + Unpin>(
    mut src: R,
    dest: &mut File,
    bytes: u64,
    expected: Option<&str>,
) -> Result<String> {
    ensure!(bytes <= MAX_FILE, "file exceeds 2 GiB");
    let mut buf = vec![0u8; BUFFER];
    let mut hash = Sha256::new();
    let mut count = 0u64;
    loop {
        let n = timeout(Duration::from_secs(45), src.read(&mut buf))
            .await
            .context("transfer stalled")??;
        if n == 0 {
            break;
        }
        count += n as u64;
        ensure!(count <= bytes, "source exceeded declared length");
        dest.write_all(&buf[..n]).await?;
        hash.update(&buf[..n]);
    }
    ensure!(count == bytes, "source ended early");
    let digest = hex::encode(hash.finalize());
    if let Some(want) = expected {
        ensure!(digest == want, "SHA-256 mismatch");
    }
    dest.flush().await?;
    dest.sync_all().await?;
    Ok(digest)
}

pub async fn copy_to_new<R: AsyncRead + Unpin>(
    src: R,
    dest: &Path,
    bytes: u64,
    expected: Option<&str>,
) -> Result<String> {
    let mut output = File::create_new(dest).await?;
    stream(src, &mut output, bytes, expected).await
}

// A new name is reserved by the OS. A pre-existing destination never gets replaced.
pub async fn deliver<R: AsyncRead + Unpin>(
    dir: &Path,
    name: &str,
    src: R,
    bytes: u64,
    expected: Option<&str>,
) -> Result<(PathBuf, String)> {
    validate_name(name)?;
    directory(dir)?;
    let tmp = tempfile::Builder::new()
        .prefix(".salem-")
        .suffix(".part")
        .tempfile_in(dir)?;
    let mut out = File::from_std(tmp.reopen()?);
    let digest = stream(src, &mut out, bytes, expected).await?;
    drop(out);
    let (stem, ext) = name.rsplit_once('.').context("missing extension")?;
    let mut file: NamedTempFile = tmp;
    for i in 0..1000 {
        let target = if i == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({i}).{ext}"))
        };
        match file.persist_noclobber(&target) {
            Ok(_) => return Ok((target, digest)),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    bail!("too many files with the same name")
}

impl Store {
    pub fn new(root: &Path) -> Result<Self> {
        private_directory(root)?;
        let store = Self {
            root: root.canonicalize()?,
        };
        for dir in [store.queue(), store.received(), store.scratch()] {
            private_directory(&dir)?;
        }
        Ok(store)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn queue(&self) -> PathBuf {
        self.root.join("pending")
    }
    pub fn received(&self) -> PathBuf {
        self.root.join("Received")
    }
    pub fn scratch(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub async fn stage<R: AsyncRead + Unpin>(
        &self,
        name: &str,
        src: R,
        bytes: u64,
        expected: Option<&str>,
    ) -> Result<Receipt> {
        validate_name(name)?;
        let tmp = tempfile::Builder::new()
            .prefix(".receiving-")
            .tempdir_in(self.queue())?;
        let sha256 = copy_to_new(src, &tmp.path().join("payload"), bytes, expected).await?;
        let receipt = Receipt {
            id: id(),
            name: name.into(),
            bytes,
            sha256,
        };
        let mut record = File::create_new(tmp.path().join("receipt.json")).await?;
        record
            .write_all(&serde_json::to_vec_pretty(&receipt)?)
            .await?;
        record.sync_all().await?;
        drop(record);
        fs::rename(tmp.path(), self.queue().join(&receipt.id))?;
        Ok(receipt)
    }

    pub fn receipt(&self, id: &str) -> Result<Receipt> {
        validate_id(id)?;
        let path = self.queue().join(id);
        directory(&path).context("pending transfer not found")?;
        let item: Receipt = serde_json::from_slice(&fs::read(path.join("receipt.json"))?)?;
        item.validate()?;
        ensure!(item.id == id, "receipt does not match transfer");
        Ok(item)
    }

    pub fn pending(&self) -> Result<Vec<Receipt>> {
        let mut items = Vec::new();
        for entry in fs::read_dir(self.queue())? {
            let id = entry?.file_name().to_string_lossy().into_owned();
            if validate_id(&id).is_ok() {
                items.push(self.receipt(&id)?);
            }
        }
        items.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(items)
    }
    // Only one local decision can run at a time, even in separate terminal windows.
    fn lock(&self) -> Result<fs::File> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join("decision.lock"))?;
        lock.try_lock().context("another decision is in progress")?;
        Ok(lock)
    }
    pub async fn accept(&self, id: &str) -> Result<PathBuf> {
        let _lock = self.lock()?;
        let r = self.receipt(id)?;
        let dir = self.queue().join(id);
        let (f, len) = open_file(&dir.join("payload"))?;
        ensure!(r.bytes == len, "pending size changed");
        let (path, _) = deliver(&self.received(), &r.name, f, len, Some(&r.sha256)).await?;
        fs::remove_dir_all(&dir).context("saved file, but pending cleanup failed")?;
        Ok(path)
    }
    pub fn reject(&self, id: &str) -> Result<()> {
        let _lock = self.lock()?;
        self.receipt(id)?;
        fs::remove_dir_all(self.queue().join(id))?;
        Ok(())
    }
}
