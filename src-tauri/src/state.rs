use crate::db::Db;
use crate::models::{interval_ms, now_ms};
use crate::modules::alarms::{fire_key, should_fire, AlarmStore};
use crate::modules::calendar::{CalendarEventStore, CountdownStore, HolidayService};
use crate::modules::convert::service::ConvertService;
use crate::modules::deskmate::service::DeskMateService;
use crate::modules::devices::DeviceService;
use crate::modules::files::FileService;
use crate::modules::gold::GoldService;
use crate::modules::market::MarketService;
use crate::modules::news::NewsStore;
use crate::modules::notes::NoteStore;
use crate::modules::settings::SettingsStore;
use crate::modules::shortcuts::ShortcutService;
use crate::modules::sites::{QuickSiteGroupStore, QuickSiteStore};
use crate::modules::tasks::TaskService;
use crate::modules::tray::TrayService;
use crate::modules::update::UpdateService;
use crate::modules::water::WaterStore;
use crate::modules::weather::WeatherService;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

pub struct AppState {
    pub db: Arc<Db>,
    pub data_dir: PathBuf,
    pub app_version: String,
    pub quitting: Arc<std::sync::atomic::AtomicBool>,
    pub settings: SettingsStore,
    pub alarms: AlarmStore,
    pub notes: NoteStore,
    pub countdowns: CountdownStore,
    pub holidays: HolidayService,
    pub events: CalendarEventStore,
    pub water: WaterStore,
    pub market: Arc<MarketService>,
    pub gold: Arc<GoldService>,
    pub weather: Arc<WeatherService>,
    pub news: NewsStore,
    pub files: Arc<FileService>,
    pub convert: Arc<ConvertService>,
    pub sites: QuickSiteStore,
    pub site_groups: QuickSiteGroupStore,
    pub devices: Arc<DeviceService>,
    pub tasks: Arc<TaskService>,
    pub tray: Arc<TrayService>,
    pub update: Arc<UpdateService>,
    pub shortcuts: Arc<ShortcutService>,
    pub deskmate: Arc<DeskMateService>,
}

pub fn platform_id() -> String {
    match std::env::consts::OS {
        "macos" => "darwin".to_string(),
        "windows" => "win32".to_string(),
        other => other.to_string(),
    }
}

/// 启动提醒调度器：每 15 秒检查一次，按 id + 日期 + 分钟去重。
pub fn start_alarm_scheduler(app: AppHandle, store: AlarmStore) {
    tauri::async_runtime::spawn(async move {
        let mut fired: std::collections::HashSet<String> = std::collections::HashSet::new();
        loop {
            let now = now_ms();
            let today = crate::models::local_date_of(now);
            fired.retain(|key| key.split('|').nth(1) == Some(today.as_str()));
            let alarms = store.get_all();
            for alarm in &alarms {
                if !should_fire(alarm, now) {
                    continue;
                }
                let key = fire_key(alarm, now);
                if !fired.insert(key) {
                    continue;
                }
                if alarm.repeat == "interval" {
                    store.mark_fired(
                        &alarm.id,
                        now,
                        Some(now + interval_ms(alarm.interval_value, &alarm.interval_unit)),
                    );
                } else {
                    store.mark_fired(&alarm.id, now, None);
                    if alarm.repeat == "none" {
                        store.set_enabled(&alarm.id, false);
                    }
                }
                let _ = app
                    .notification()
                    .builder()
                    .title(alarm.label.clone())
                    .body(format!("提醒时间 {}", alarm.time))
                    .show();
                let _ = app.emit("alarms:changed", store.get_all());
            }
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
}
