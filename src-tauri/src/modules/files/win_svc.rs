//! Windows 索引服务客户端：通过命名管道请求卷枚举与 USN 变更。

#![cfg(windows)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const PIPE: &str = r"\\.\pipe\reminder-index";
/// 管道实例全被占用（ERROR_PIPE_BUSY）
const PIPE_BUSY: i32 = 231;
/// 管道不存在（ERROR_FILE_NOT_FOUND）：服务未运行或正在重建实例
const PIPE_MISSING: i32 = 2;
/// 连接重试次数与间隔：合计约 1.5 秒
const CONNECT_ATTEMPTS: u32 = 15;
const CONNECT_INTERVAL: Duration = Duration::from_millis(100);
/// 单次请求整体等待上限：覆盖连接重试与单页枚举的处理耗时
const REQUEST_TIMEOUT: Duration = Duration::from_millis(10_000);

const BUSY_MESSAGE: &str = "索引服务繁忙，请稍后重试";
const IO_MESSAGE: &str = "索引服务通信失败";
const TIMEOUT_MESSAGE: &str = "索引服务响应超时";

/// 瞬时连接失败（实例占满 / 实例尚未重建）可以重试，其余错误直接失败。
fn is_retryable_connect_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(PIPE_BUSY) | Some(PIPE_MISSING))
        || error.kind() == std::io::ErrorKind::NotFound
}

/// 连接索引服务：服务是串行 accept，并发请求会短暂遇到实例占满，需要等待重试。
fn connect() -> Result<std::fs::File, String> {
    for attempt in 1..=CONNECT_ATTEMPTS {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(PIPE)
        {
            Ok(file) => return Ok(file),
            Err(error) => {
                if !is_retryable_connect_error(&error) {
                    return Err(IO_MESSAGE.to_string());
                }
            }
        }
        if attempt < CONNECT_ATTEMPTS {
            std::thread::sleep(CONNECT_INTERVAL);
        }
    }
    Err(BUSY_MESSAGE.to_string())
}

fn request(payload: Value) -> Result<Value, String> {
    let text = payload.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<Value, String> {
            let mut file = connect()?;
            file.write_all(text.as_bytes())
                .map_err(|_| IO_MESSAGE.to_string())?;
            file.write_all(b"\n").map_err(|_| IO_MESSAGE.to_string())?;
            let mut reader = BufReader::new(file);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|_| IO_MESSAGE.to_string())?;
            serde_json::from_str(&line).map_err(|_| IO_MESSAGE.to_string())
        })();
        let _ = tx.send(result);
    });
    rx.recv_timeout(REQUEST_TIMEOUT)
        .map_err(|_| TIMEOUT_MESSAGE.to_string())?
}

pub fn ping() -> bool {
    matches!(request(json!({ "cmd": "ping" })), Ok(value) if value.get("ok") == Some(&json!(true)))
}

pub struct EnumeratePage {
    pub records: Vec<(u64, u64, bool, String)>,
    pub next: u64,
}

pub fn enumerate(drive: &str, start: u64) -> Result<EnumeratePage, String> {
    let value = request(json!({ "cmd": "enum", "drive": drive, "start": start }))?;
    if value.get("ok") != Some(&json!(true)) {
        return Err(value
            .get("error")
            .and_then(|item| item.as_str())
            .unwrap_or("枚举卷失败")
            .to_string());
    }
    let mut records = Vec::new();
    if let Some(items) = value.get("records").and_then(|item| item.as_array()) {
        for item in items {
            let Some(parts) = item.as_array() else {
                continue;
            };
            if parts.len() < 5 {
                continue;
            }
            let frn = parts[0].as_u64().unwrap_or(0);
            let parent = parts[1].as_u64().unwrap_or(0);
            let dir = parts[2].as_bool().unwrap_or(false);
            let name = parts[4].as_str().unwrap_or("").to_string();
            if frn != 0 && !name.is_empty() {
                records.push((frn, parent, dir, name));
            }
        }
    }
    Ok(EnumeratePage {
        records,
        next: value
            .get("next")
            .and_then(|item| item.as_u64())
            .unwrap_or(0),
    })
}

pub struct UsnPage {
    pub journal: u64,
    pub records: Vec<(u64, u64, bool, u32, String)>,
    pub next: u64,
}

pub fn read_usn(drive: &str, journal: u64, start: u64) -> Result<UsnPage, String> {
    let value = request(json!({
        "cmd": "usn",
        "drive": drive,
        "journal": journal,
        "start": start
    }))?;
    if value.get("ok") != Some(&json!(true)) {
        return Err(value
            .get("error")
            .and_then(|item| item.as_str())
            .unwrap_or("读取变更日志失败")
            .to_string());
    }
    let mut records = Vec::new();
    if let Some(items) = value.get("records").and_then(|item| item.as_array()) {
        for item in items {
            let Some(parts) = item.as_array() else {
                continue;
            };
            if parts.len() < 5 {
                continue;
            }
            let frn = parts[0].as_u64().unwrap_or(0);
            let parent = parts[1].as_u64().unwrap_or(0);
            let dir = parts[2].as_bool().unwrap_or(false);
            let reason = parts[3].as_u64().unwrap_or(0) as u32;
            let name = parts[4].as_str().unwrap_or("").to_string();
            if frn != 0 && !name.is_empty() {
                records.push((frn, parent, dir, reason, name));
            }
        }
    }
    Ok(UsnPage {
        journal: value
            .get("journal")
            .and_then(|item| item.as_u64())
            .unwrap_or(0),
        records,
        next: value
            .get("next")
            .and_then(|item| item.as_u64())
            .unwrap_or(0),
    })
}

/// 服务二进制位于应用目录或 resources 子目录。
pub fn service_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidates = [
        dir.join("reminder-index-svc.exe"),
        dir.join("resources").join("reminder-index-svc.exe"),
        dir.join("resources")
            .join("binaries")
            .join("reminder-index-svc.exe"),
        dir.join("binaries").join("reminder-index-svc.exe"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

/// 通过 UAC 提权运行安装 / 卸载。
pub fn run_elevated(argument: &str) -> Result<(), String> {
    let binary = service_binary().ok_or_else(|| "未找到索引服务程序".to_string())?;
    let script = format!(
        "Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait",
        binary.to_string_lossy().replace('\'', "''"),
        argument
    );
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("用户取消或提权失败".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_connect_errors() {
        assert!(is_retryable_connect_error(
            &std::io::Error::from_raw_os_error(PIPE_BUSY)
        ));
        assert!(is_retryable_connect_error(
            &std::io::Error::from_raw_os_error(PIPE_MISSING)
        ));
        assert!(is_retryable_connect_error(&std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "pipe missing"
        )));
    }

    #[test]
    fn non_retryable_connect_errors() {
        assert!(!is_retryable_connect_error(
            &std::io::Error::from_raw_os_error(5)
        ));
        assert!(!is_retryable_connect_error(&std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied"
        )));
    }

    /// 界面上不应出现 `os error 231` 这类原始系统文本。
    #[test]
    fn messages_are_localized() {
        for message in [BUSY_MESSAGE, IO_MESSAGE, TIMEOUT_MESSAGE] {
            assert!(!message.contains("os error"));
            assert!(message.contains("索引服务"));
        }
    }
}
