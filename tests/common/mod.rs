use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

static FAKE_BIN_LOCK: Mutex<()> = Mutex::new(());

pub struct FakeBinDir {
    _guard: MutexGuard<'static, ()>,
    dir: PathBuf,
}

impl FakeBinDir {
    pub fn new(tag: &str) -> Result<Self, String> {
        let guard = FAKE_BIN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("streamflow-{tag}-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(Self { _guard: guard, dir })
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    #[cfg(unix)]
    pub fn write(&self, name: &str, unix_body: &str, _win_body: &str) -> Result<PathBuf, String> {
        use std::os::unix::fs::PermissionsExt as _;

        let path = self.dir.join(name);
        let content = format!("#!/bin/sh\n{unix_body}\n");
        fs::write(&path, content).map_err(|err| err.to_string())?;
        let mut perms = fs::metadata(&path)
            .map_err(|err| err.to_string())?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).map_err(|err| err.to_string())?;
        Ok(path)
    }

    #[cfg(windows)]
    pub fn write(&self, name: &str, _unix_body: &str, win_body: &str) -> Result<PathBuf, String> {
        let path = self.dir.join(format!("{name}.cmd"));
        let content = format!("@echo off\r\n{win_body}\r\n");
        fs::write(&path, content).map_err(|err| err.to_string())?;
        Ok(path)
    }
}
