//! 名称匹配：单趟并行扫描，三档排名（完全同名 / 前缀 / 包含），同趟统计类型计数。

use rayon::prelude::*;

use super::index::{FilesIndex, ROOT_BASE};
use super::{FileCounts, FileEntry, FileSearchQuery, FileSearchResult, FILE_KINDS};

const CHUNK_SIZE: usize = 32 * 1024;

#[derive(Default)]
struct ChunkResult {
    counts: [i64; 8],
    total: i64,
    exact: Vec<u32>,
    prefix: Vec<u32>,
    contains: Vec<u32>,
}

fn to_ascii_lower(byte: u8) -> u8 {
    if byte.is_ascii_uppercase() {
        byte + 32
    } else {
        byte
    }
}

/// 子串匹配：ASCII 大小写不敏感，非 ASCII 按字节精确比较（中文无大小写）。
fn contains_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| to_ascii_lower(*left) == to_ascii_lower(*right))
    })
}

fn starts_with_ci(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len()
        && haystack
            .iter()
            .zip(needle.iter())
            .all(|(left, right)| to_ascii_lower(*left) == to_ascii_lower(*right))
}

fn equals_ci(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() == needle.len() && starts_with_ci(haystack, needle)
}

pub fn kind_filter_index(kind: Option<&str>) -> Option<u8> {
    let kind = kind?;
    if kind == "all" {
        return None;
    }
    FILE_KINDS
        .iter()
        .position(|item| *item == kind)
        .map(|index| index as u8)
}

/// 执行一次查询；空关键词返回空结果。
pub fn search(index: &FilesIndex, query: &FileSearchQuery) -> FileSearchResult {
    let started = std::time::Instant::now();
    let keyword = query.keyword.trim();
    if keyword.is_empty() {
        return FileSearchResult {
            entries: Vec::new(),
            total: 0,
            took_ms: 0,
            counts: FileCounts::default(),
        };
    }
    let needle = keyword.as_bytes();
    let kind_filter = kind_filter_index(query.kind.as_deref());
    let limit = query
        .limit
        .filter(|value| *value > 0)
        .unwrap_or(super::MAX_RESULTS)
        .min(super::MAX_RESULTS) as usize;

    let chunks: Vec<ChunkResult> = index
        .entries
        .par_chunks(CHUNK_SIZE)
        .enumerate()
        .map(|(chunk_index, chunk)| {
            let base = chunk_index * CHUNK_SIZE;
            let mut result = ChunkResult::default();
            for (offset, entry) in chunk.iter().enumerate() {
                if entry.is_deleted() {
                    continue;
                }
                let id = (base + offset) as u32;
                if id >= ROOT_BASE {
                    continue;
                }
                let name = index.name_of(id);
                if !contains_ci(name, needle) {
                    continue;
                }
                let kind = entry.kind as usize;
                if kind < result.counts.len() {
                    result.counts[kind] += 1;
                }
                if let Some(filter) = kind_filter {
                    if entry.kind != filter {
                        continue;
                    }
                }
                result.total += 1;
                if equals_ci(name, needle) {
                    result.exact.push(id);
                } else if starts_with_ci(name, needle) {
                    result.prefix.push(id);
                } else {
                    result.contains.push(id);
                }
            }
            result
        })
        .collect();

    let mut counts = FileCounts::default();
    let mut total = 0i64;
    let mut buckets: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for chunk in chunks {
        total += chunk.total;
        for (kind, value) in chunk.counts.iter().enumerate() {
            if *value == 0 {
                continue;
            }
            let label = FILE_KINDS[kind];
            match label {
                "folder" => counts.folder += *value,
                "image" => counts.image += *value,
                "document" => counts.document += *value,
                "video" => counts.video += *value,
                "audio" => counts.audio += *value,
                "archive" => counts.archive += *value,
                "code" => counts.code += *value,
                _ => counts.other += *value,
            }
        }
        buckets[0].extend(chunk.exact);
        buckets[1].extend(chunk.prefix);
        buckets[2].extend(chunk.contains);
    }

    let by_recency = |left: &u32, right: &u32| {
        let left_entry = &index.entries[*left as usize];
        let right_entry = &index.entries[*right as usize];
        right_entry
            .mtime
            .cmp(&left_entry.mtime)
            .then_with(|| index.name_of(*left).cmp(index.name_of(*right)))
    };

    let mut ordered: Vec<u32> = Vec::with_capacity(limit);
    for bucket in buckets.iter_mut() {
        if bucket.len() > limit {
            bucket.select_nth_unstable_by(limit, by_recency);
            bucket.truncate(limit);
        }
        bucket.sort_by(by_recency);
        ordered.extend(bucket.iter().copied());
        if ordered.len() >= limit {
            break;
        }
    }
    ordered.truncate(limit);

    let entries: Vec<FileEntry> = ordered
        .iter()
        .filter_map(|id| {
            let entry = &index.entries[*id as usize];
            let name = index.name_string(*id);
            let path = index.entry_path(*id);
            let dir = index.dir_of_path(*id);
            Some(FileEntry {
                path,
                name: name.clone(),
                dir,
                extension: if entry.is_dir() {
                    String::new()
                } else {
                    super::index::extension_of(&name)
                },
                kind: FILE_KINDS[entry.kind as usize].to_string(),
                size: entry.size as i64,
                modified_at: entry.mtime as i64 * 1000,
            })
        })
        .collect();

    FileSearchResult {
        entries,
        total,
        took_ms: started.elapsed().as_millis() as i64,
        counts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ci(haystack: &str, needle: &str) -> bool {
        contains_ci(haystack.as_bytes(), needle.as_bytes())
    }

    #[test]
    fn ascii_case_insensitive_and_chinese() {
        assert!(ci("README.md", "readme"));
        assert!(ci("Annual-Report-2026.PDF", "REPORT"));
        assert!(ci("年度报告.docx", "报告"));
        assert!(!ci("年度报告.docx", "年报"));
        assert!(starts_with_ci(b"Readme.txt", b"read"));
        assert!(equals_ci(b"README.MD", b"readme.md"));
    }
}
