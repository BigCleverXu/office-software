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
        let started = std::time::Instant::now();
        let bytes = std::fs::read(self.file_path()).ok()?;
        let compressed_size = bytes.len();
        let decoded = match zstd::decode_all(bytes.as_slice()) {
            Ok(decoded) => decoded,
            Err(error) => {
                eprintln!("[files] 快照解压失败: {error}");
                return None;
            }
        };
        let snapshot: IndexSnapshot = match bincode::deserialize(&decoded) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                eprintln!("[files] 快照反序列化失败: {error}");
                return None;
            }
        };
        if snapshot.version != INDEX_VERSION {
            eprintln!(
                "[files] 快照版本不匹配（{} != {}），丢弃并重建",
                snapshot.version, INDEX_VERSION
            );
            return None;
        }
        let index = FilesIndex::from_snapshot(snapshot)?;
        eprintln!(
            "[files] 快照加载完成：bytes={} entries={} 耗时={:?}",
            compressed_size,
            index.len(),
            started.elapsed()
        );
        Some(index)
    }

    /// 保存已克隆的快照（可在索引锁外执行压缩与写盘）。
    pub fn save_snapshot(&self, snapshot: &IndexSnapshot) -> Result<(), String> {
        let started = std::time::Instant::now();
        let encoded = bincode::serialize(snapshot).map_err(|error| error.to_string())?;
        // 索引数据以整数/短字符串为主，级别 1 即可获得大部分压缩收益，
        // 显著缩短全量重写耗时。
        let compressed =
            zstd::encode_all(encoded.as_slice(), 1).map_err(|error| error.to_string())?;
        let compressed_size = compressed.len();
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        let target = self.file_path();
        let temp = self.dir.join(format!("{}.tmp", SNAPSHOT_FILE));
        {
            let mut file = std::fs::File::create(&temp).map_err(|error| error.to_string())?;
            file.write_all(&compressed)
                .map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        replace_file(&temp, &target)?;
        eprintln!(
            "[files] 快照保存完成：bytes={} entries={} 耗时={:?}",
            compressed_size,
            snapshot.entries.len(),
            started.elapsed()
        );
        Ok(())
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
        store.save_snapshot(&index.to_snapshot(42)).unwrap();
        let mut loaded = store.load().expect("应能加载快照");
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.saved_at, Some(42));
        // 索引按平台文件系统语义匹配：Linux 区分大小写，macOS / Windows 不区分
        assert!(loaded.find_path("/tmp/root/docs/Readme.md").is_some());
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        assert!(loaded.find_path("/tmp/root/docs/readme.md").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_version_snapshot_is_not_loaded() {
        let dir = std::env::temp_dir().join(format!("rfidx-test-old-{}", std::process::id()));
        let store = SnapshotStore::new(dir.clone());
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let mut snapshot = index.to_snapshot(7);
        snapshot.version = INDEX_VERSION.saturating_sub(1);
        store.save_snapshot(&snapshot).unwrap();
        assert!(store.load().is_none(), "旧版本快照应被丢弃");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
