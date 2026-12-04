//! 索引快照：zstd 压缩 + bincode 序列化，临时文件原子替换。

use std::io::Write;
use std::path::{Path, PathBuf};

use super::index::{FilesIndex, IndexSnapshot, INDEX_VERSION};

pub const SNAPSHOT_FILE: &str = "index.bin";

pub struct SnapshotStore {
    dir: PathBuf,
}

impl SnapshotStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn file_path(&self) -> PathBuf {
        self.dir.join(SNAPSHOT_FILE)
    }

    pub fn load(&self) -> Option<FilesIndex> {
        let bytes = std::fs::read(self.file_path()).ok()?;
        let decoded = zstd::decode_all(bytes.as_slice()).ok()?;
        let snapshot: IndexSnapshot = bincode::deserialize(&decoded).ok()?;
        if snapshot.version != INDEX_VERSION {
            return None;
        }
        FilesIndex::from_snapshot(snapshot)
    }

    pub fn save(&self, index: &FilesIndex, saved_at: i64) -> Result<(), String> {
        self.save_snapshot(&index.to_snapshot(saved_at))
    }

    /// 保存已克隆的快照（可在索引锁外执行压缩与写盘）。
    pub fn save_snapshot(&self, snapshot: &IndexSnapshot) -> Result<(), String> {
        let encoded = bincode::serialize(snapshot).map_err(|error| error.to_string())?;
        let compressed = zstd::encode_all(encoded.as_slice(), 3).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        let target = self.file_path();
        let temp = self.dir.join(format!("{}.tmp", SNAPSHOT_FILE));
        {
            let mut file = std::fs::File::create(&temp).map_err(|error| error.to_string())?;
            file.write_all(&compressed).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        replace_file(&temp, &target)
    }
}

fn replace_file(source: &Path, target: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // Windows 上目标存在时 rename 会失败，先删除再改名。
        if target.exists() {
            std::fs::remove_file(target).map_err(|error| error.to_string())?;
        }
    }
    std::fs::rename(source, target).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rfidx-test-{}", std::process::id()));
        let store = SnapshotStore::new(dir.clone());
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root_id = index.root_id(0);
        index.insert_child(root_id, "docs", true, 0, 0);
        let docs = index.find_child(root_id, "docs").unwrap();
        index.insert_child(docs, "Readme.md", false, 1024, 1_700_000_000);
        store.save(&index, 42).unwrap();
        let mut loaded = store.load().expect("应能加载快照");
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.saved_at, Some(42));
        assert!(loaded.find_path("/tmp/root/docs/readme.md").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
