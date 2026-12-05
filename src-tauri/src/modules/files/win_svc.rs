//! Windows 索引服务客户端：通过命名管道请求卷枚举与 USN 变更。

#![cfg(windows)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const PIPE: &str = r"\\.\pipe\reminder-index";

fn request(payload: Value) -> Result<Value, String> {
    let text = payload.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<Value, String> {
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(PIPE)
                .map_err(|error| error.to_string())?;
            file.write_all(text.as_bytes())
                .map_err(|error| error.to_string())?;
            file.write_all(b"\n").map_err(|error| error.to_string())?;
            let mut reader = BufReader::new(file);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            serde_json::from_str(&line).map_err(|error| error.to_string())
        })();
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_millis(3000))
        .map_err(|_| "索引服务连接超时".to_string())?
}

pub fn ping() -> bool {
    matches!(request(json!({ "cmd": "ping" })), Ok(value) if value.get("ok") == Some(&json!(true)))
}

pub fn volumes() -> Result<Vec<String>, String> {
    let value = request(json!({ "cmd": "volumes" }))?;
    if value.get("ok") != Some(&json!(true)) {
        return Err(value
            .get("error")
            .and_then(|item| item.as_str())
            .unwrap_or("索引服务不可用")
            .to_string());
    }
    Ok(value
        .get("volumes")
        .and_then(|item| item.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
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
