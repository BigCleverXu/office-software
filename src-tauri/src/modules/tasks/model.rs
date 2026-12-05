//! 任务模块的数据传输对象。
//!
//! 字段契约与前端保持一致：不可得的指标以 `None` / 空数组返回，
//! 由前端结合 `warnings` 展示降级说明；后端不伪造系统数据。

use serde::{Deserialize, Serialize};

/// 刷新范围：全量、性能指标、进程列表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRefreshScope {
    All,
    Metrics,
    Processes,
}

impl TaskRefreshScope {
    /// 解析命令参数，缺省或非法值回退为 `all`。
    pub fn parse(value: Option<&str>) -> Self {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("metrics") => Self::Metrics,
            Some("processes") => Self::Processes,
            _ => Self::All,
        }
    }

    pub fn includes_metrics(self) -> bool {
        matches!(self, Self::All | Self::Metrics)
    }

    pub fn includes_processes(self) -> bool {
        matches!(self, Self::All | Self::Processes)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoreMetric {
    pub index: usize,
    pub usage_percent: f32,
    pub frequency_mhz: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CpuMetrics {
    pub usage_percent: f32,
    pub per_core: Vec<CoreMetric>,
    pub frequency_mhz: Option<u64>,
    pub load_average: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub usage_percent: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SwapMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DiskMetric {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub read_bytes_per_sec: u64,
    pub write_bytes_per_sec: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkMetric {
    pub interface: String,
    pub received_bytes_per_sec: u64,
    pub transmitted_bytes_per_sec: u64,
    pub total_received_bytes: u64,
    pub total_transmitted_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GpuMetric {
    pub name: Option<String>,
    pub vendor: Option<String>,
    pub usage_percent: Option<f32>,
    pub memory_total_bytes: Option<u64>,
    pub memory_used_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemMetrics {
    pub cpu: CpuMetrics,
    pub memory: MemoryMetrics,
    pub swap: SwapMetrics,
    pub disks: Vec<DiskMetric>,
    pub networks: Vec<NetworkMetric>,
    pub gpus: Vec<GpuMetric>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub exe: Option<String>,
    pub command: Option<String>,
    pub user: Option<String>,
    pub status: String,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub virtual_memory_bytes: u64,
    pub disk_read_bytes_per_sec: u64,
    pub disk_write_bytes_per_sec: u64,
    pub start_time: u64,
    pub run_time_secs: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskSnapshot {
    pub platform: String,
    pub supported: bool,
    pub status: String,
    pub updated_at: Option<i64>,
    pub updated_at_label: Option<String>,
    pub metrics: Option<SystemMetrics>,
    pub processes: Vec<ProcessInfo>,
    pub process_count: i64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskState {
    pub snapshot: TaskSnapshot,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskActionResult {
    pub ok: bool,
    pub error: Option<String>,
    pub snapshot: TaskSnapshot,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_scope_parsing() {
        assert_eq!(TaskRefreshScope::parse(None), TaskRefreshScope::All);
        assert_eq!(
            TaskRefreshScope::parse(Some(" ALL ")),
            TaskRefreshScope::All
        );
        assert_eq!(
            TaskRefreshScope::parse(Some("metrics")),
            TaskRefreshScope::Metrics
        );
        assert_eq!(
            TaskRefreshScope::parse(Some("PROCESSES")),
            TaskRefreshScope::Processes
        );
        assert_eq!(
            TaskRefreshScope::parse(Some("unknown")),
            TaskRefreshScope::All
        );
    }

    #[test]
    fn refresh_scope_includes_sections() {
        assert!(TaskRefreshScope::All.includes_metrics());
        assert!(TaskRefreshScope::All.includes_processes());
        assert!(TaskRefreshScope::Metrics.includes_metrics());
        assert!(!TaskRefreshScope::Metrics.includes_processes());
        assert!(TaskRefreshScope::Processes.includes_processes());
        assert!(!TaskRefreshScope::Processes.includes_metrics());
    }

    #[test]
    fn snapshot_serializes_camel_case_contract() {
        let snapshot = TaskSnapshot {
            platform: "darwin".to_string(),
            supported: true,
            status: "ready".to_string(),
            updated_at: Some(1),
            updated_at_label: Some("00:00:01".to_string()),
            ..TaskSnapshot::default()
        };
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(value["updatedAt"], 1);
        assert_eq!(value["updatedAtLabel"], "00:00:01");
        assert_eq!(value["processCount"], 0);
        assert!(value["metrics"].is_null());
        assert!(value["processes"].is_array());
        assert!(value["warnings"].is_array());
    }
}
