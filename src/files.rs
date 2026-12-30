//! Bridge to an existing, access-controlled Windows file share.
//! All paths are on the Windows host. The OS handles the SMB connection.
use crate::{
    model::{Receipt, leaf, validate_name},
    store::{Store, deliver, directory, open_file},
};
use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Exchange {
    incoming: PathBuf,
    outgoing: PathBuf,
}
impl Exchange {
    pub fn open(store: &Store, path: &Path, init: bool) -> Result<Self> {
        if init {
            fs::create_dir_all(path)?;
        }
        directory(path)?;
        let root = path.canonicalize()?;
        ensure!(
            !root.starts_with(store.root()) && !store.root().starts_with(&root),
            "keep the exchange and private store in separate folders"
        );
        let exchange = Self {
            incoming: root.join("To PC"),
            outgoing: root.join("From PC"),
        };
        for sub in [&exchange.incoming, &exchange.outgoing] {
            if init && !sub.try_exists()? {
                fs::create_dir(sub)?;
            }
            directory(sub)?;
        }
        Ok(exchange)
    }
    pub fn names(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.incoming)? {
            let e = entry?;
            if e.file_type()?.is_file()
                && let Ok(n) = leaf(&e.path())
            {
                names.push(n);
            }
        }
        names.sort();
        Ok(names)
    }
    pub async fn import(&self, store: &Store, name: &str) -> Result<Receipt> {
        validate_name(name)?;
        directory(&self.incoming)?;
        let src = self.incoming.join(name);
        let (f, len) = open_file(&src)?;
        store.stage(name, f, len, None).await
    }
    pub async fn publish(&self, path: &Path) -> Result<(PathBuf, String)> {
        let name = leaf(path)?;
        let (f, len) = open_file(path)?;
        deliver(&self.outgoing, &name, f, len, None).await
    }
}
