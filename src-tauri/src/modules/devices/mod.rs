//! 设备模块：快照缓存、分级刷新与 Tauri 命令。
//!
//! 采集逻辑位于 `collectors`，本模块负责组织快照、静态硬件缓存、电量缓存、
//! 并发保护、分段告警与状态汇总。

pub mod battery_cache;
pub mod collectors;
pub mod model;

pub use model::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use battery_cache::BatteryCache;
use collectors::peripherals::PeripheralScan;
use collectors::Section;

use crate::models::{local_clock_seconds, now_ms};
use crate::state::AppState;
use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, State};

pub const DEVICE_WARNING_UNSUPPORTED: &str = "当前平台暂不支持设备管理";

/// 静态硬件（系统/主板/CPU）缓存时长：5 分钟。
pub const STATIC_CACHE_TTL_MS: i64 = 300_000;

/// 刷新范围：全量、动态指标（内存/磁盘）、外设。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRefreshScope {
    Full,
    Metrics,
    Peripherals,
}

impl DeviceRefreshScope {
    /// 解析命令参数，缺省或非法值回退为 `full`。
    pub fn parse(value: Option<&str>) -> Self {
        match value
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("metrics") => Self::Metrics,
            Some("peripherals") => Self::Peripherals,
            _ => Self::Full,
        }
    }
}

fn is_supported_platform(platform: &str) -> bool {
    matches!(platform, "darwin" | "win32")
}

fn loading_snapshot(platform: &str) -> DeviceSnapshot {
    DeviceSnapshot {
        platform: platform.to_string(),
        supported: is_supported_platform(platform),
        status: "loading".to_string(),
        system: None,
        hardware: None,
        memory: None,
        disks: Vec::new(),
        peripherals: Vec::new(),
        hidden_device_count: 0,
        warnings: Vec::new(),
        updated_at: None,
        updated_at_label: None,
    }
}

fn unsupported_snapshot(platform: &str, now: i64) -> DeviceSnapshot {
    DeviceSnapshot {
        platform: platform.to_string(),
        supported: false,
        status: "partial".to_string(),
        warnings: vec![DEVICE_WARNING_UNSUPPORTED.to_string()],
        updated_at: Some(now),
        updated_at_label: local_clock_seconds(now),
        ..loading_snapshot(platform)
    }
}

/// 快照分段的稳定键，用于保存最近一次采集结果摘要。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SectionKey {
    System,
    Hardware,
    Memory,
    Disks,
    Peripherals,
}

impl SectionKey {
    const ALL: [SectionKey; 5] = [
        SectionKey::System,
        SectionKey::Hardware,
        SectionKey::Memory,
        SectionKey::Disks,
        SectionKey::Peripherals,
    ];
}

/// 单段的最近一次采集摘要；`present = false, failed = false` 表示尚未采集。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SectionReport {
    present: bool,
    failed: bool,
    warnings: Vec<String>,
}

fn record_section<T>(
    sections: &mut BTreeMap<SectionKey, SectionReport>,
    key: SectionKey,
    section: &Section<T>,
) {
    sections.insert(
        key,
        SectionReport {
            present: section.data.is_some(),
            failed: section.failed,
            warnings: section.warnings.clone(),
        },
    );
}

/// 根据整份快照的分段摘要重算状态：
/// 全部失败 → `failed`；全部成功 → `ready`；其余（含未采集/不可用）→ `partial`。
fn recompute_status(reports: &[SectionReport]) -> &'static str {
    if reports.is_empty() {
        return "loading";
    }
    if reports
        .iter()
        .all(|report| report.failed && !report.present)
    {
        return "failed";
    }
    if reports
        .iter()
        .all(|report| report.present && !report.failed)
    {
        return "ready";
    }
    "partial"
}

/// 去除空串、首尾空白与重复告警，保留首次出现顺序。
fn normalize_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    warnings
        .into_iter()
        .map(|warning| warning.trim().to_string())
        .filter(|warning| !warning.is_empty() && seen.insert(warning.clone()))
        .collect()
}

/// 采集入口抽象：生产实现调用真实系统采集，测试注入固定结果与时钟。
trait CollectorSet {
    fn platform(&self) -> String;
    fn now(&self) -> i64;
    fn system(&self) -> Section<SystemInfo>;
    fn hardware(&self) -> Section<HardwareInfo>;
    fn memory(&self) -> Section<MemoryInfo>;
    fn disks(&self) -> Section<Vec<DiskInfo>>;
    fn peripherals(&self) -> Section<PeripheralScan>;
}

struct PlatformCollectors;

impl CollectorSet for PlatformCollectors {
    fn platform(&self) -> String {
        crate::state::platform_id()
    }

    fn now(&self) -> i64 {
        now_ms()
    }

    fn system(&self) -> Section<SystemInfo> {
        collectors::system()
    }

    fn hardware(&self) -> Section<HardwareInfo> {
        collectors::hardware()
    }

    fn memory(&self) -> Section<MemoryInfo> {
        collectors::memory()
    }

    fn disks(&self) -> Section<Vec<DiskInfo>> {
        collectors::disks()
    }

    fn peripherals(&self) -> Section<PeripheralScan> {
        collectors::peripherals()
    }
}

/// 系统/硬件的静态采集结果缓存。
#[derive(Debug, Clone)]
struct StaticCache {
    system: Section<SystemInfo>,
    hardware: Section<HardwareInfo>,
    captured_at: i64,
}

/// 刷新并发保护：离开作用域（含 panic）时释放。
struct RefreshGuard<'a> {
    refreshing: &'a AtomicBool,
}

impl Drop for RefreshGuard<'_> {
    fn drop(&mut self) {
        self.refreshing.store(false, Ordering::Release);
    }
}

pub struct DeviceService {
    snapshot: Mutex<DeviceSnapshot>,
    sections: Mutex<BTreeMap<SectionKey, SectionReport>>,
    static_cache: Mutex<Option<StaticCache>>,
    battery_cache: Mutex<BatteryCache>,
    refreshing: AtomicBool,
}

impl Default for DeviceService {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceService {
    pub fn new() -> Self {
        let platform = crate::state::platform_id();
        let mut sections = BTreeMap::new();
        for key in SectionKey::ALL {
            sections.insert(key, SectionReport::default());
        }
        Self {
            snapshot: Mutex::new(loading_snapshot(&platform)),
            sections: Mutex::new(sections),
            static_cache: Mutex::new(None),
            battery_cache: Mutex::new(BatteryCache::default()),
            refreshing: AtomicBool::new(false),
        }
    }

    pub fn state(&self) -> DeviceState {
        DeviceState {
            snapshot: self.snapshot.lock().clone(),
        }
    }

    pub fn refresh(&self, scope: DeviceRefreshScope) -> DeviceSnapshot {
        self.refresh_with(&PlatformCollectors, scope)
    }

    /// 尝试取得刷新权；已有刷新进行中时返回 `None`。
    fn try_begin_refresh(&self) -> Option<RefreshGuard<'_>> {
        self.refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| RefreshGuard {
                refreshing: &self.refreshing,
            })
    }

    fn refresh_with<C: CollectorSet>(
        &self,
        collectors: &C,
        scope: DeviceRefreshScope,
    ) -> DeviceSnapshot {
        // 并发/重复刷新：直接返回当前快照，不叠加采集。
        let Some(_guard) = self.try_begin_refresh() else {
            return self.snapshot.lock().clone();
        };

        let platform = collectors.platform();
        let now = collectors.now();

        if !is_supported_platform(&platform) {
            let unsupported = unsupported_snapshot(&platform, now);
            *self.sections.lock() = BTreeMap::new();
            *self.snapshot.lock() = unsupported.clone();
            return unsupported;
        }

        let mut snapshot = self.snapshot.lock().clone();
        snapshot.platform = platform;
        snapshot.supported = true;
        let mut sections = self.sections.lock().clone();

        match scope {
            DeviceRefreshScope::Full => {
                let (system, hardware) = self.static_sections(collectors, now);
                record_section(&mut sections, SectionKey::System, &system);
                record_section(&mut sections, SectionKey::Hardware, &hardware);
                snapshot.system = system.data;
                snapshot.hardware = hardware.data;

                let memory = collectors.memory();
                record_section(&mut sections, SectionKey::Memory, &memory);
                snapshot.memory = memory.data;

                let disks = collectors.disks();
                record_section(&mut sections, SectionKey::Disks, &disks);
                snapshot.disks = disks.data.unwrap_or_default();

                let (devices, hidden) = self.collect_peripherals(collectors, &mut sections, now);
                snapshot.peripherals = devices;
                snapshot.hidden_device_count = hidden;
            }
            DeviceRefreshScope::Metrics => {
                let memory = collectors.memory();
                record_section(&mut sections, SectionKey::Memory, &memory);
                snapshot.memory = memory.data;

                let disks = collectors.disks();
                record_section(&mut sections, SectionKey::Disks, &disks);
                snapshot.disks = disks.data.unwrap_or_default();
            }
            DeviceRefreshScope::Peripherals => {
                let (devices, hidden) = self.collect_peripherals(collectors, &mut sections, now);
                snapshot.peripherals = devices;
                snapshot.hidden_device_count = hidden;
            }
        }

        let reports: Vec<SectionReport> = sections.values().cloned().collect();
        snapshot.status = recompute_status(&reports).to_string();
        snapshot.warnings = normalize_warnings(
            sections
                .values()
                .flat_map(|report| report.warnings.iter().cloned())
                .collect(),
        );
        snapshot.updated_at = Some(now);
        snapshot.updated_at_label = local_clock_seconds(now);

        *self.sections.lock() = sections;
        *self.snapshot.lock() = snapshot.clone();
        snapshot
    }

    /// 取系统/硬件静态数据：缓存新鲜时复用，避免重复 `system_profiler` / WMI。
    fn static_sections<C: CollectorSet>(
        &self,
        collectors: &C,
        now: i64,
    ) -> (Section<SystemInfo>, Section<HardwareInfo>) {
        if let Some(cached) = self.static_cache.lock().as_ref() {
            if now.saturating_sub(cached.captured_at) < STATIC_CACHE_TTL_MS {
                return (cached.system.clone(), cached.hardware.clone());
            }
        }

        let system = collectors.system();
        let hardware = collectors.hardware();
        // 只在成功时写入缓存，避免把一次临时失败固定 5 分钟。
        if !system.failed && !hardware.failed {
            *self.static_cache.lock() = Some(StaticCache {
                system: system.clone(),
                hardware: hardware.clone(),
                captured_at: now,
            });
        }
        (system, hardware)
    }

    /// 采集外设并应用电量缓存（本轮无读数时回填最后已知值）。
    fn collect_peripherals<C: CollectorSet>(
        &self,
        collectors: &C,
        sections: &mut BTreeMap<SectionKey, SectionReport>,
        now: i64,
    ) -> (Vec<PeripheralInfo>, i64) {
        let section = collectors.peripherals();
        record_section(sections, SectionKey::Peripherals, &section);

        let mut scan = section.data.unwrap_or_default();
        self.battery_cache.lock().apply(&mut scan.devices, now);
        (scan.devices, scan.hidden_device_count)
    }
}

#[tauri::command]
pub fn devices_get_state(state: State<'_, AppState>) -> DeviceState {
    state.devices.state()
}

#[tauri::command]
pub async fn devices_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<String>,
) -> Result<DeviceState, String> {
    let scope = DeviceRefreshScope::parse(scope.as_deref());
    let service = state.devices.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || service.refresh(scope))
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: snapshot.clone(),
        },
    );
    Ok(DeviceState { snapshot })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::devices::model::{BatteryInfo, DiskInfo, MemoryInfo};
    use std::cell::{Cell, RefCell};

    fn report(present: bool, failed: bool) -> SectionReport {
        SectionReport {
            present,
            failed,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn status_summary() {
        assert_eq!(recompute_status(&[]), "loading");
        assert_eq!(
            recompute_status(&[report(true, false), report(true, false)]),
            "ready"
        );
        assert_eq!(
            recompute_status(&[report(true, false), report(false, true)]),
            "partial"
        );
        assert_eq!(
            recompute_status(&[report(false, true), report(false, true)]),
            "failed"
        );
        // 尚未采集的分段让快照保持 partial，而不是错误地显示 ready。
        assert_eq!(
            recompute_status(&[report(true, false), report(false, false)]),
            "partial"
        );
    }

    #[test]
    fn warnings_are_trimmed_and_deduplicated() {
        let warnings = normalize_warnings(vec![
            "读取蓝牙设备失败".to_string(),
            " 内存信息采集尚未实现 ".to_string(),
            "读取蓝牙设备失败".to_string(),
            "内存信息采集尚未实现".to_string(),
            "   ".to_string(),
        ]);
        assert_eq!(
            warnings,
            vec![
                "读取蓝牙设备失败".to_string(),
                "内存信息采集尚未实现".to_string()
            ]
        );
    }

    #[test]
    fn unsupported_platform_snapshot() {
        assert!(is_supported_platform("darwin"));
        assert!(is_supported_platform("win32"));
        assert!(!is_supported_platform("linux"));

        let snapshot = unsupported_snapshot("linux", 1_700_000_000_000);
        assert!(!snapshot.supported);
        assert_eq!(snapshot.status, "partial");
        assert_eq!(
            snapshot.warnings,
            vec![DEVICE_WARNING_UNSUPPORTED.to_string()]
        );
        assert!(snapshot.system.is_none());
        assert!(snapshot.hardware.is_none());
        assert!(snapshot.memory.is_none());
        assert!(snapshot.disks.is_empty());
        assert!(snapshot.peripherals.is_empty());
        assert_eq!(snapshot.updated_at, Some(1_700_000_000_000));
    }

    #[test]
    fn refresh_scope_parsing() {
        assert_eq!(DeviceRefreshScope::parse(None), DeviceRefreshScope::Full);
        assert_eq!(
            DeviceRefreshScope::parse(Some("full")),
            DeviceRefreshScope::Full
        );
        assert_eq!(
            DeviceRefreshScope::parse(Some(" METRICS ")),
            DeviceRefreshScope::Metrics
        );
        assert_eq!(
            DeviceRefreshScope::parse(Some("peripherals")),
            DeviceRefreshScope::Peripherals
        );
        assert_eq!(
            DeviceRefreshScope::parse(Some("unknown")),
            DeviceRefreshScope::Full
        );
    }

    fn sample_device(id: &str, battery: Option<BatteryInfo>) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: "MX Master 3".to_string(),
            kind: "mouse".to_string(),
            connection: crate::modules::devices::model::ConnectionInfo {
                kind: "wireless_24g".to_string(),
                evidence: "hidpp".to_string(),
                confidence: "high".to_string(),
            },
            vendor: Some("Logitech".to_string()),
            connected: true,
            battery,
            ..PeripheralInfo::default()
        }
    }

    /// 可注入时钟与采集结果的假采集器；计数用于断言缓存/刷新行为。
    #[derive(Default)]
    struct FakeCollectors {
        now: Cell<i64>,
        system_calls: Cell<usize>,
        hardware_calls: Cell<usize>,
        memory_calls: Cell<usize>,
        disks_calls: Cell<usize>,
        peripherals_calls: Cell<usize>,
        memory_failed: Cell<bool>,
        fail_all: Cell<bool>,
        hardware_warning: RefCell<Option<String>>,
        peripherals: RefCell<Option<Section<PeripheralScan>>>,
    }

    impl FakeCollectors {
        fn at(now: i64) -> Self {
            let fake = Self::default();
            fake.now.set(now);
            fake
        }
    }

    impl CollectorSet for FakeCollectors {
        fn platform(&self) -> String {
            "darwin".to_string()
        }

        fn now(&self) -> i64 {
            self.now.get()
        }

        fn system(&self) -> Section<SystemInfo> {
            self.system_calls.set(self.system_calls.get() + 1);
            if self.fail_all.get() {
                return Section::failed("系统信息采集失败");
            }
            Section::ready(SystemInfo {
                os_name: Some("macOS".to_string()),
                arch: "aarch64".to_string(),
                ..SystemInfo::default()
            })
        }

        fn hardware(&self) -> Section<HardwareInfo> {
            self.hardware_calls.set(self.hardware_calls.get() + 1);
            if self.fail_all.get() {
                return Section::failed("硬件信息采集失败");
            }
            let mut section = Section::ready(HardwareInfo::default());
            if let Some(warning) = self.hardware_warning.borrow().clone() {
                section.warnings.push(warning);
            }
            section
        }

        fn memory(&self) -> Section<MemoryInfo> {
            self.memory_calls.set(self.memory_calls.get() + 1);
            if self.memory_failed.get() || self.fail_all.get() {
                return Section::failed("内存信息采集失败");
            }
            Section::ready(MemoryInfo {
                total_bytes: 16 * 1024 * 1024 * 1024,
                used_bytes: 8 * 1024 * 1024 * 1024,
                available_bytes: 8 * 1024 * 1024 * 1024,
                usage_percent: 50.0,
                ..MemoryInfo::default()
            })
        }

        fn disks(&self) -> Section<Vec<DiskInfo>> {
            self.disks_calls.set(self.disks_calls.get() + 1);
            if self.fail_all.get() {
                return Section::failed("磁盘信息采集失败");
            }
            Section::ready(vec![DiskInfo {
                mount_point: "/".to_string(),
                name: "Macintosh HD".to_string(),
                total_bytes: 1000,
                available_bytes: 500,
                used_bytes: 500,
                usage_percent: 50.0,
                ..DiskInfo::default()
            }])
        }

        fn peripherals(&self) -> Section<PeripheralScan> {
            self.peripherals_calls.set(self.peripherals_calls.get() + 1);
            if self.fail_all.get() {
                return Section::failed("外设信息采集失败");
            }
            if let Some(section) = self.peripherals.borrow().clone() {
                return section;
            }
            Section::ready(PeripheralScan {
                devices: vec![sample_device("id-1", None)],
                hidden_device_count: 0,
            })
        }
    }

    #[test]
    fn full_refresh_reuses_fresh_static_cache() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);

        let first = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert_eq!(first.status, "ready");
        assert_eq!(fake.system_calls.get(), 1);
        assert_eq!(fake.hardware_calls.get(), 1);
        assert_eq!(fake.memory_calls.get(), 1);
        assert_eq!(fake.peripherals_calls.get(), 1);

        let second = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert_eq!(second.status, "ready");
        // 静态段命中缓存，不重复执行 system_profiler / WMI。
        assert_eq!(fake.system_calls.get(), 1);
        assert_eq!(fake.hardware_calls.get(), 1);
        // 动态与外设段仍会刷新。
        assert_eq!(fake.memory_calls.get(), 2);
        assert_eq!(fake.peripherals_calls.get(), 2);
    }

    #[test]
    fn static_cache_expires_after_ttl() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);
        service.refresh_with(&fake, DeviceRefreshScope::Full);

        fake.now.set(1_700_000_000_000 + STATIC_CACHE_TTL_MS);
        service.refresh_with(&fake, DeviceRefreshScope::Full);

        assert_eq!(fake.system_calls.get(), 2);
        assert_eq!(fake.hardware_calls.get(), 2);
    }

    #[test]
    fn metrics_only_refreshes_memory_and_disks() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);
        service.refresh_with(&fake, DeviceRefreshScope::Full);

        let snapshot = service.refresh_with(&fake, DeviceRefreshScope::Metrics);

        assert_eq!(fake.system_calls.get(), 1);
        assert_eq!(fake.hardware_calls.get(), 1);
        assert_eq!(fake.peripherals_calls.get(), 1);
        assert_eq!(fake.memory_calls.get(), 2);
        assert_eq!(fake.disks_calls.get(), 2);
        assert!(snapshot.system.is_some());
        assert!(snapshot.hardware.is_some());
        assert_eq!(snapshot.status, "ready");
    }

    #[test]
    fn metrics_failure_recomputes_snapshot_status() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);
        assert_eq!(
            service.refresh_with(&fake, DeviceRefreshScope::Full).status,
            "ready"
        );

        fake.memory_failed.set(true);
        let snapshot = service.refresh_with(&fake, DeviceRefreshScope::Metrics);

        // 只失败内存段：整份快照为 partial，其他段数据保留。
        assert_eq!(snapshot.status, "partial");
        assert!(snapshot.memory.is_none());
        assert!(snapshot.system.is_some());
        assert!(snapshot.hardware.is_some());
        assert_eq!(snapshot.peripherals.len(), 1);
        assert!(snapshot
            .warnings
            .iter()
            .any(|warning| warning.contains("内存")));
    }

    #[test]
    fn warnings_are_replaced_per_section() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);
        *fake.hardware_warning.borrow_mut() = Some("硬件信息降级".to_string());
        let first = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert!(first
            .warnings
            .iter()
            .any(|warning| warning == "硬件信息降级"));

        // 缓存过期后重新采集硬件，旧告警应被替换而不是累积。
        fake.now.set(1_700_000_000_000 + STATIC_CACHE_TTL_MS);
        *fake.hardware_warning.borrow_mut() = Some("硬件信息不可用".to_string());
        let second = service.refresh_with(&fake, DeviceRefreshScope::Full);

        assert!(!second
            .warnings
            .iter()
            .any(|warning| warning == "硬件信息降级"));
        assert!(second
            .warnings
            .iter()
            .any(|warning| warning == "硬件信息不可用"));
        assert_eq!(
            second
                .warnings
                .iter()
                .filter(|warning| warning.contains("硬件信息"))
                .count(),
            1
        );
    }

    #[test]
    fn all_sections_failed_yields_failed_status() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_700_000_000_000);
        fake.fail_all.set(true);

        let snapshot = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert_eq!(snapshot.status, "failed");
        assert!(snapshot.system.is_none());
        assert!(snapshot.hardware.is_none());
        assert!(snapshot.memory.is_none());
        assert!(snapshot.disks.is_empty());
        assert!(snapshot.peripherals.is_empty());
    }

    #[test]
    fn unsupported_platform_refresh_skips_collectors() {
        struct Unsupported;
        impl CollectorSet for Unsupported {
            fn platform(&self) -> String {
                "linux".to_string()
            }
            fn now(&self) -> i64 {
                1_700_000_000_000
            }
            fn system(&self) -> Section<SystemInfo> {
                panic!("unsupported platform must not collect")
            }
            fn hardware(&self) -> Section<HardwareInfo> {
                panic!("unsupported platform must not collect")
            }
            fn memory(&self) -> Section<MemoryInfo> {
                panic!("unsupported platform must not collect")
            }
            fn disks(&self) -> Section<Vec<DiskInfo>> {
                panic!("unsupported platform must not collect")
            }
            fn peripherals(&self) -> Section<PeripheralScan> {
                panic!("unsupported platform must not collect")
            }
        }

        let service = DeviceService::new();
        let snapshot = service.refresh_with(&Unsupported, DeviceRefreshScope::Full);
        assert!(!snapshot.supported);
        assert_eq!(snapshot.status, "partial");
        assert_eq!(
            snapshot.warnings,
            vec![DEVICE_WARNING_UNSUPPORTED.to_string()]
        );
    }

    #[test]
    fn concurrent_refresh_returns_current_snapshot_without_collecting() {
        let service = DeviceService::new();
        let guard = service.try_begin_refresh().expect("first refresh acquires");
        let fake = FakeCollectors::at(1_700_000_000_000);

        let snapshot = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert_eq!(snapshot.status, "loading");
        assert_eq!(fake.system_calls.get(), 0);
        assert_eq!(fake.peripherals_calls.get(), 0);

        drop(guard);
        let snapshot = service.refresh_with(&fake, DeviceRefreshScope::Full);
        assert_eq!(snapshot.status, "ready");
        assert_eq!(fake.system_calls.get(), 1);
    }

    #[test]
    fn peripherals_refresh_backfills_stale_battery() {
        let service = DeviceService::new();
        let fake = FakeCollectors::at(1_000);
        *fake.peripherals.borrow_mut() = Some(Section::ready(PeripheralScan {
            devices: vec![sample_device(
                "id-1",
                Some(BatteryInfo {
                    percent: Some(75.0),
                    charging: false,
                    source: "hidpp".to_string(),
                    updated_at: Some(1_000),
                    stale: false,
                }),
            )],
            hidden_device_count: 0,
        }));
        let first = service.refresh_with(&fake, DeviceRefreshScope::Peripherals);
        let battery = first.peripherals[0].battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(75.0));
        assert!(!battery.stale);

        // 下一轮设备休眠：没有读数，应回填缓存并标记 stale、保留原 updatedAt。
        fake.now.set(2_000);
        *fake.peripherals.borrow_mut() = Some(Section::ready(PeripheralScan {
            devices: vec![sample_device("id-1", None)],
            hidden_device_count: 0,
        }));
        let second = service.refresh_with(&fake, DeviceRefreshScope::Peripherals);
        let battery = second.peripherals[0]
            .battery
            .as_ref()
            .expect("cached battery");
        assert_eq!(battery.percent, Some(75.0));
        assert!(battery.stale);
        assert_eq!(battery.updated_at, Some(1_000));
    }
}
