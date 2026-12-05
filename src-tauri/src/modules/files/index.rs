//! 文件名内存索引：父链 + 去重名池 + 子节点表，路径按需还原。
//!
//! 条目只保存轻量元数据（父节点、名字偏移、类型、大小、修改时间），
//! 不保存完整路径；查询结果只有 Top200 时才按父链拼出路径。

use std::collections::HashMap;
use std::path::Path;

/// 根节点的虚拟 id 基址；真实条目 id 从 0 开始，不会与根冲突。
pub const ROOT_BASE: u32 = 0xF000_0000;

pub const FLAG_DIR: u8 = 1;
pub const FLAG_DELETED: u8 = 2;

pub const KIND_FOLDER: u8 = 0;
pub const KIND_IMAGE: u8 = 1;
pub const KIND_DOCUMENT: u8 = 2;
pub const KIND_VIDEO: u8 = 3;
pub const KIND_AUDIO: u8 = 4;
pub const KIND_ARCHIVE: u8 = 5;
pub const KIND_CODE: u8 = 6;
pub const KIND_OTHER: u8 = 7;

/// 索引格式版本；快照版本不一致时整体重建。
///
/// 版本 2：macOS 跳过 `/System/Volumes` 重复路径，旧快照需丢弃重建一次。
pub const INDEX_VERSION: u32 = 2;

/// 单条索引记录（紧凑结构，约 24 字节）。
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub name_off: u32,
    pub name_len: u32,
    pub parent: u32,
    pub flags: u8,
    pub kind: u8,
    pub size: u64,
    /// 修改时间（Unix 秒）
    pub mtime: u32,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.flags & FLAG_DIR != 0
    }

    pub fn is_deleted(&self) -> bool {
        self.flags & FLAG_DELETED != 0
    }
}

/// 根目录（用户选择的搜索目录），不占用条目 id。
#[derive(Debug, Clone)]
pub struct RootInfo {
    pub path: String,
    pub norm: String,
}

/// 快照结构：只序列化必要字段，子节点表与根 id 在加载时重建。
#[derive(serde::Serialize, serde::Deserialize)]
pub struct IndexSnapshot {
    pub version: u32,
    pub saved_at: i64,
    pub roots: Vec<String>,
    pub names: Vec<u8>,
    pub entries: Vec<Entry>,
}

/// 把路径统一为 `/` 分隔、去掉末尾分隔符，并在 Windows / macOS 上转小写。
pub fn normalize_path(path: &str) -> String {
    let mut value = path.replace('\\', "/");
    while value.len() > 1 && value.ends_with('/') {
        value.pop();
    }
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        value = value.to_lowercase();
    }
    value
}

/// 按扩展名判定类型编号；规则与 `file_kind_of` 保持一致。
pub fn kind_index_of(name: &str) -> u8 {
    let extension = extension_of(name);
    if extension.is_empty() {
        return KIND_OTHER;
    }
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif" => KIND_IMAGE,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "odt"
        | "ods" | "odp" | "epub" | "pages" | "numbers" | "key" | "wps" => KIND_DOCUMENT,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts"
        | "3gp" => KIND_VIDEO,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "mid" | "midi" => {
            KIND_AUDIO
        }
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "dmg" => KIND_ARCHIVE,
        "js" | "jsx" | "tsx" | "vue" | "py" | "java" | "c" | "cpp" | "h" | "cc" | "hpp" | "cs"
        | "go" | "rs" | "rb" | "php" | "swift" | "kt" | "kts" | "scala" | "sh" | "bash" | "zsh"
        | "ps1" | "sql" | "html" | "htm" | "css" | "scss" | "sass" | "less" | "json" | "jsonc"
        | "yaml" | "yml" | "xml" | "toml" | "ini" | "conf" | "env" | "bat" | "cmd" | "lua"
        | "r" | "dart" => KIND_CODE,
        _ => KIND_OTHER,
    }
}

/// 取扩展名：最后一段、小写、不含点。
pub fn extension_of(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(index) if index > 0 => base[index + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// 把 `mtime` 转成 Unix 秒（越界或不可用按 0 处理）。
pub fn mtime_seconds(time: Option<std::time::SystemTime>) -> u32 {
    time.and_then(|value| value.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs().min(u32::MAX as u64) as u32)
        .unwrap_or(0)
}

/// 路径是否在根目录内（含根自身）。
fn path_within(root_norm: &str, path_norm: &str) -> bool {
    path_norm == root_norm
        || path_norm
            .strip_prefix(root_norm)
            .map(|rest| rest.starts_with('/'))
            .unwrap_or(false)
}

/// 拆分路径的父目录与文件名（均为规范化形式）。
fn split_norm_path(path_norm: &str) -> Option<(String, String)> {
    let index = path_norm.rfind('/')?;
    let dir = if index == 0 {
        "/".to_string()
    } else {
        path_norm[..index].to_string()
    };
    let name = path_norm[index + 1..].to_string();
    if name.is_empty() {
        return None;
    }
    Some((dir, name))
}

pub struct FilesIndex {
    pub roots: Vec<RootInfo>,
    pub entries: Vec<Entry>,
    pub names: Vec<u8>,
    /// 父节点（含虚拟根 id）→ 子条目 id；仅目录需要，但统一记录便于遍历。
    pub children: HashMap<u32, Vec<u32>>,
    /// 子节点表是否已构建；快照加载后延迟到首次写入 / 查找时构建。
    pub children_ready: bool,
    pub deleted: usize,
    pub saved_at: Option<i64>,
}

impl Default for FilesIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesIndex {
    pub fn new() -> Self {
        Self {
            roots: Vec::new(),
            entries: Vec::new(),
            names: Vec::new(),
            children: HashMap::new(),
            children_ready: true,
            deleted: 0,
            saved_at: None,
        }
    }

    /// 首次需要父子关系时构建子节点表（快照加载后延迟执行，缩短启动耗时）。
    pub fn ensure_children(&mut self) {
        if self.children_ready {
            return;
        }
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (position, entry) in self.entries.iter().enumerate() {
            children
                .entry(entry.parent)
                .or_default()
                .push(position as u32);
        }
        self.children = children;
        self.children_ready = true;
    }

    /// 设置根目录；返回根目录是否发生变化。
    pub fn set_roots(&mut self, roots: &[String]) -> bool {
        let next: Vec<RootInfo> = roots
            .iter()
            .map(|path| RootInfo {
                path: path.clone(),
                norm: normalize_path(path),
            })
            .filter(|root| !root.norm.is_empty())
            .collect();
        let changed = next.len() != self.roots.len()
            || next
                .iter()
                .zip(self.roots.iter())
                .any(|(left, right)| left.norm != right.norm);
        if changed {
            self.roots = next;
        }
        changed
    }

    pub fn same_roots(&self, roots: &[String]) -> bool {
        if roots.len() != self.roots.len() {
            return false;
        }
        roots
            .iter()
            .map(|path| normalize_path(path))
            .zip(self.roots.iter())
            .all(|(left, right)| left == right.norm)
    }

    /// 路径所属的根序号（嵌套根取最深的一个）。
    pub fn root_index_of_norm(&self, norm: &str) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        for (index, root) in self.roots.iter().enumerate() {
            if path_within(&root.norm, norm) {
                let depth = root.norm.len();
                if best.map(|(_, current)| depth > current).unwrap_or(true) {
                    best = Some((index, depth));
                }
            }
        }
        best.map(|(index, _)| index)
    }

    pub fn root_index_of(&self, path: &str) -> Option<usize> {
        self.root_index_of_norm(&normalize_path(path))
    }

    pub fn root_id(&self, index: usize) -> u32 {
        ROOT_BASE + index as u32
    }

    pub fn root_id_of_path(&self, path: &str) -> Option<u32> {
        self.root_index_of(path).map(|index| self.root_id(index))
    }

    pub fn len(&self) -> usize {
        self.entries.len().saturating_sub(self.deleted)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn name_of(&self, id: u32) -> &[u8] {
        let entry = &self.entries[id as usize];
        let start = entry.name_off as usize;
        let end = start + entry.name_len as usize;
        &self.names[start..end]
    }

    pub fn name_string(&self, id: u32) -> String {
        String::from_utf8_lossy(self.name_of(id)).to_string()
    }

    fn push_name(&mut self, name: &str) -> (u32, u32) {
        let bytes = name.as_bytes();
        let start = self.names.len() as u32;
        self.names.extend_from_slice(bytes);
        (start, bytes.len() as u32)
    }

    fn child_matches(&self, child: u32, name_norm: &str) -> bool {
        let entry = &self.entries[child as usize];
        if entry.is_deleted() {
            return false;
        }
        let current = String::from_utf8_lossy(self.name_of(child));
        if cfg!(any(target_os = "windows", target_os = "macos")) {
            current.to_lowercase() == name_norm
        } else {
            current == name_norm
        }
    }

    pub fn find_child(&mut self, parent: u32, name_norm: &str) -> Option<u32> {
        self.ensure_children();
        let children = self.children.get(&parent)?;
        children
            .iter()
            .copied()
            .find(|child| self.child_matches(*child, name_norm))
    }

    /// 按路径逐级查找条目；不存在返回 None。
    pub fn find_path(&mut self, path: &str) -> Option<u32> {
        let norm = normalize_path(path);
        let root_index = self.root_index_of_norm(&norm)?;
        let root = &self.roots[root_index];
        if norm == root.norm {
            return Some(self.root_id(root_index));
        }
        let remainder = &norm[root.norm.len() + 1..];
        let mut current = self.root_id(root_index);
        for component in remainder.split('/') {
            if component.is_empty() {
                continue;
            }
            current = self.find_child(current, component)?;
        }
        Some(current)
    }

    /// 插入（或返回已存在的）指定父节点下的条目。
    pub fn insert_child(
        &mut self,
        parent: u32,
        name: &str,
        is_dir: bool,
        size: u64,
        mtime: u32,
    ) -> u32 {
        if let Some(existing) = self.find_child(parent, &normalize_path(name)) {
            let entry = &mut self.entries[existing as usize];
            if !is_dir {
                entry.size = size;
                entry.mtime = mtime;
            }
            return existing;
        }
        self.insert_child_unchecked(parent, name, is_dir, size, mtime)
    }

    /// 批量建索引专用：不做同名去重，避免大目录退化为 O(n²)。
    pub fn insert_child_unchecked(
        &mut self,
        parent: u32,
        name: &str,
        is_dir: bool,
        size: u64,
        mtime: u32,
    ) -> u32 {
        self.ensure_children();
        let (name_off, name_len) = self.push_name(name);
        let id = self.entries.len() as u32;
        let kind = if is_dir {
            KIND_FOLDER
        } else {
            kind_index_of(name)
        };
        self.entries.push(Entry {
            name_off,
            name_len,
            parent,
            flags: if is_dir { FLAG_DIR } else { 0 },
            kind,
            size,
            mtime,
        });
        self.children.entry(parent).or_default().push(id);
        id
    }

    /// 确保路径上的目录都存在，返回最后一级条目 id（根目录返回虚拟 id）。
    pub fn upsert_path(&mut self, path: &str, is_dir: bool, size: u64, mtime: u32) -> Option<u32> {
        let norm = normalize_path(path);
        let root_index = self.root_index_of_norm(&norm)?;
        let root = &self.roots[root_index];
        if norm == root.norm {
            return Some(self.root_id(root_index));
        }
        let remainder = &norm[root.norm.len() + 1..];
        let mut current = self.root_id(root_index);
        let components: Vec<&str> = remainder
            .split('/')
            .filter(|item| !item.is_empty())
            .collect();
        for (index, component) in components.iter().enumerate() {
            let last = index == components.len() - 1;
            current = match self.find_child(current, component) {
                Some(id) => id,
                None => {
                    let dir = !last || is_dir;
                    self.insert_child(current, component, dir, if last { size } else { 0 }, mtime)
                }
            };
        }
        Some(current)
    }

    /// 条目绝对路径（使用系统分隔符）。
    pub fn entry_path(&self, id: u32) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut current = id;
        let mut root_index: Option<usize> = None;
        for _ in 0..512 {
            if current >= ROOT_BASE {
                root_index = Some((current - ROOT_BASE) as usize);
                break;
            }
            let entry = &self.entries[current as usize];
            parts.push(self.name_string(current));
            current = entry.parent;
        }
        let root = root_index
            .and_then(|index| self.roots.get(index))
            .map(|root| root.path.clone())
            .unwrap_or_default();
        parts.reverse();
        #[cfg(target_os = "windows")]
        let root = root.replace('/', "\\");
        if parts.is_empty() {
            return root;
        }
        let joined = parts.join(std::path::MAIN_SEPARATOR_STR);
        if root.is_empty() {
            return joined;
        }
        format!(
            "{}{}{}",
            root.trim_end_matches(['/', '\\']),
            std::path::MAIN_SEPARATOR_STR,
            joined
        )
    }

    pub fn dir_of_path(&self, id: u32) -> String {
        let path = self.entry_path(id);
        Path::new(&path)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub fn is_visible(&self, id: u32) -> bool {
        let mut current = id;
        for _ in 0..512 {
            if current >= ROOT_BASE {
                return true;
            }
            let entry = &self.entries[current as usize];
            if entry.is_deleted() {
                return false;
            }
            current = entry.parent;
        }
        false
    }

    /// 标记子树为删除（墓碑），返回删除的条目数。
    pub fn remove_subtree(&mut self, path: &str) -> usize {
        let Some(id) = self.find_path(path) else {
            return 0;
        };
        self.remove_id(id)
    }

    pub fn remove_id(&mut self, id: u32) -> usize {
        if id >= ROOT_BASE {
            return 0;
        }
        self.ensure_children();
        let mut removed = 0;
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if current >= ROOT_BASE {
                continue;
            }
            if self.entries[current as usize].is_deleted() {
                continue;
            }
            if let Some(children) = self.children.get(&current) {
                stack.extend(children.iter().copied());
            }
            self.entries[current as usize].flags |= FLAG_DELETED;
            self.deleted += 1;
            removed += 1;
        }
        removed
    }

    /// 删除比例过高时压实：重建条目、名池与子节点表。
    pub fn compact(&mut self) {
        if self.deleted == 0 {
            return;
        }
        let mut mapping: HashMap<u32, u32> = HashMap::new();
        let mut entries = Vec::with_capacity(self.len());
        let mut names = Vec::with_capacity(self.names.len());
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.is_deleted() {
                continue;
            }
            let new_id = entries.len() as u32;
            mapping.insert(index as u32, new_id);
            let start = entry.name_off as usize;
            let end = start + entry.name_len as usize;
            let name_off = names.len() as u32;
            names.extend_from_slice(&self.names[start..end]);
            let parent = if entry.parent >= ROOT_BASE {
                entry.parent
            } else {
                mapping.get(&entry.parent).copied().unwrap_or(ROOT_BASE)
            };
            entries.push(Entry {
                name_off,
                name_len: entry.name_len,
                parent,
                flags: entry.flags & !FLAG_DELETED,
                kind: entry.kind,
                size: entry.size,
                mtime: entry.mtime,
            });
        }
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            children.entry(entry.parent).or_default().push(index as u32);
        }
        self.entries = entries;
        self.names = names;
        self.children = children;
        self.children_ready = true;
        self.deleted = 0;
    }

    pub fn to_snapshot(&self, saved_at: i64) -> IndexSnapshot {
        IndexSnapshot {
            version: INDEX_VERSION,
            saved_at,
            roots: self.roots.iter().map(|root| root.path.clone()).collect(),
            names: self.names.clone(),
            entries: self.entries.clone(),
        }
    }

    /// 生成不含墓碑的快照：重建条目与名字池、重映射父 id，但不修改活动索引。
    ///
    /// NTFS 模式下条目 id 与 FRN 映射绑定，不能就地 `compact()`，
    /// 因此后台保存改用该副本快照，保证已删除条目不会写入磁盘。
    pub fn to_compacted_snapshot(&self, saved_at: i64) -> IndexSnapshot {
        if self.deleted == 0 {
            return self.to_snapshot(saved_at);
        }
        let mut mapping: HashMap<u32, u32> = HashMap::with_capacity(self.len());
        let mut entries: Vec<Entry> = Vec::with_capacity(self.len());
        let mut names: Vec<u8> = Vec::with_capacity(self.names.len());
        for (position, entry) in self.entries.iter().enumerate() {
            if entry.is_deleted() {
                continue;
            }
            let new_id = entries.len() as u32;
            mapping.insert(position as u32, new_id);
            let start = entry.name_off as usize;
            let end = start + entry.name_len as usize;
            let name_off = names.len() as u32;
            names.extend_from_slice(&self.names[start..end]);
            let parent = if entry.parent >= ROOT_BASE {
                entry.parent
            } else {
                mapping.get(&entry.parent).copied().unwrap_or(ROOT_BASE)
            };
            entries.push(Entry {
                name_off,
                name_len: entry.name_len,
                parent,
                flags: entry.flags & !FLAG_DELETED,
                kind: entry.kind,
                size: entry.size,
                mtime: entry.mtime,
            });
        }
        IndexSnapshot {
            version: INDEX_VERSION,
            saved_at,
            roots: self.roots.iter().map(|root| root.path.clone()).collect(),
            names,
            entries,
        }
    }

    pub fn from_snapshot(snapshot: IndexSnapshot) -> Option<Self> {
        if snapshot.version != INDEX_VERSION {
            return None;
        }
        let mut index = FilesIndex::new();
        index.set_roots(&snapshot.roots);
        index.names = snapshot.names;
        index.entries = snapshot.entries;
        index.deleted = index
            .entries
            .iter()
            .filter(|entry| entry.is_deleted())
            .count();
        // 子节点表延迟构建：快照加载只恢复数组，首次写入 / 路径查找时再建。
        index.children = HashMap::new();
        index.children_ready = false;
        index.saved_at = Some(snapshot.saved_at);
        Some(index)
    }

    pub fn entry_of(&self, id: u32, modified_at_ms: i64) -> Option<super::FileEntry> {
        if id >= ROOT_BASE || id as usize >= self.entries.len() {
            return None;
        }
        let entry = &self.entries[id as usize];
        if entry.is_deleted() {
            return None;
        }
        let name = self.name_string(id);
        let path = self.entry_path(id);
        let dir = self.dir_of_path(id);
        Some(super::FileEntry {
            path,
            name: name.clone(),
            dir,
            extension: if entry.is_dir() {
                String::new()
            } else {
                extension_of(&name)
            },
            kind: super::FILE_KINDS[entry.kind as usize].to_string(),
            size: entry.size as i64,
            modified_at: if modified_at_ms > 0 {
                modified_at_ms
            } else {
                entry.mtime as i64 * 1000
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_version_snapshot_roundtrips() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root = index.root_id(0);
        index.insert_child(root, "Readme.md", false, 12, 1);
        let loaded = FilesIndex::from_snapshot(index.to_snapshot(9)).expect("当前版本应可加载");
        assert_eq!(loaded.len(), 1);
    }

    #[test]
    fn stale_version_snapshot_is_rejected() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let mut snapshot = index.to_snapshot(1);
        snapshot.version = INDEX_VERSION.saturating_sub(1);
        assert!(FilesIndex::from_snapshot(snapshot).is_none());
    }

    #[test]
    fn compacted_snapshot_does_not_mutate_live_index() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root = index.root_id(0);
        let docs = index.insert_child(root, "docs", true, 0, 0);
        index.insert_child(docs, "keep.md", false, 1, 1);
        let keep_id = index.find_child(docs, "keep.md").unwrap();
        let gone = index.insert_child(root, "gone", true, 0, 0);
        index.remove_id(gone);

        let snapshot = index.to_compacted_snapshot(5);
        assert!(snapshot.entries.iter().all(|entry| !entry.is_deleted()));
        assert_eq!(snapshot.entries.len(), index.entries.len() - 1);
        // 活动索引保持原状：墓碑与条目 id 不被重排（NTFS 的 FRN 映射依赖 id）。
        assert_eq!(index.deleted, 1);
        assert_eq!(index.find_child(docs, "keep.md"), Some(keep_id));

        let mut loaded = FilesIndex::from_snapshot(snapshot).unwrap();
        assert!(loaded.find_path("/tmp/root/docs/keep.md").is_some());
        assert!(loaded.find_path("/tmp/root/gone").is_none());
    }
}
