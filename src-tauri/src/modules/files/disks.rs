//! 本地磁盘 / 本地卷枚举：用于全盘自动索引，不依赖用户选择目录。

use std::path::PathBuf;

/// 返回本机所有可索引的本地磁盘 / 本地卷（已排序去重）。
pub fn local_disks() -> Vec<String> {
    let mut disks = platform_disks();
    disks.sort_by(|left, right| left.to_lowercase().cmp(&right.to_lowercase()));
    disks.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    disks
}

#[cfg(windows)]
fn platform_disks() -> Vec<String> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

    let mask = unsafe { GetLogicalDrives() };
    let mut disks = Vec::new();
    for index in 0..26u32 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index as u8) as char;
        let root = HSTRING::from(format!("{letter}:\\"));
        // DRIVE_FIXED = 3；跳过可移动盘与网络盘
        if unsafe { GetDriveTypeW(&root) } == 3 {
            disks.push(format!("{letter}:\\"));
        }
    }
    disks
}

#[cfg(target_os = "macos")]
fn platform_disks() -> Vec<String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    fn is_local(path: &std::path::Path) -> bool {
        let Ok(value) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        unsafe {
            let mut info: libc::statfs = std::mem::zeroed();
            if libc::statfs(value.as_ptr(), &mut info) != 0 {
                return false;
            }
            // macOS：MNT_LOCAL = 0x00001000
            info.f_flags & 0x0000_1000 != 0
        }
    }

    let mut disks = vec!["/".to_string()];
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for entry in entries.flatten() {
            let path = PathBuf::from(entry.path());
            if path.is_dir() && is_local(&path) {
                disks.push(path.to_string_lossy().to_string());
            }
        }
    }
    disks
}

#[cfg(target_os = "linux")]
fn platform_disks() -> Vec<String> {
    let mut disks = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/proc/mounts") {
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let _device = parts.next();
            let Some(mount) = parts.next() else {
                continue;
            };
            let Some(fs_type) = parts.next() else {
                continue;
            };
            if !is_local_fs_type(fs_type) {
                continue;
            }
            if mount.starts_with("/proc")
                || mount.starts_with("/sys")
                || mount.starts_with("/dev")
                || mount.starts_with("/run")
            {
                continue;
            }
            disks.push(mount.to_string());
        }
    }
    if !disks.iter().any(|item| item == "/") {
        disks.push("/".to_string());
    }
    disks
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn platform_disks() -> Vec<String> {
    vec!["/".to_string()]
}

#[cfg(target_os = "linux")]
fn is_local_fs_type(fs_type: &str) -> bool {
    matches!(
        fs_type,
        "ext2"
            | "ext3"
            | "ext4"
            | "xfs"
            | "btrfs"
            | "f2fs"
            | "zfs"
            | "reiserfs"
            | "vfat"
            | "ntfs"
            | "ntfs3"
            | "exfat"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_disks_are_sorted_and_unique() {
        let disks = local_disks();
        let mut sorted = disks.clone();
        sorted.sort_by(|left, right| left.to_lowercase().cmp(&right.to_lowercase()));
        assert_eq!(disks, sorted);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_fs_filter() {
        assert!(is_local_fs_type("ext4"));
        assert!(is_local_fs_type("btrfs"));
        assert!(!is_local_fs_type("proc"));
        assert!(!is_local_fs_type("nfs4"));
        assert!(!is_local_fs_type("tmpfs"));
    }
}
