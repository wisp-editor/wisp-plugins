//! Writable artifacts stay inside one atomically claimed directory.
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use wisp_sdk::{Result, storage};

pub struct Scratch(PathBuf);
impl Scratch {
    pub fn create() -> Result<Self> {
        Self::under(&storage::scratch_dir())
    }
    fn under(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err("No scratch directory for test artifacts.".into());
        }
        for id in 0..4096 {
            let dir = root.join(format!("test-{id}"));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err("No available test scratch directory.".into())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn refuses_missing_storage_and_keeps_other_jobs() {
    assert!(Scratch::under(Path::new("")).is_err());
    let root = std::env::temp_dir().join(format!("wisp-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    {
        let first = Scratch::under(&root).unwrap();
        let second = Scratch::under(&root).unwrap();
        assert_ne!(first.path(), second.path());
        drop(first);
        assert!(second.path().exists());
    }
    fs::remove_dir(root).unwrap();
}
