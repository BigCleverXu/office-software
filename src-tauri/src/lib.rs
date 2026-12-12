mod db;
mod models;
mod modules;
mod state;

use db::{resolve_database_path, Db};
use models::{AppSettings, APP_MODULE_IDS};
use modules::alarms::AlarmStore;
use modules::calendar::{CalendarEventStore, CountdownStore, HolidayService};
use modules::convert::service::ConvertService;
use modules::devices::DeviceService;
use modules::files::FileService;
use modules::gold::{self, GoldService};
use modules::market::{self, MarketService};
use modules::news::NewsStore;
use modules::notes::NoteStore;
use modules::settings::SettingsStore;
use modules::sites::{QuickSiteGroupStore, QuickSiteStore};
use modules::tasks::TaskService;
use modules::update::{self, UpdateService};
use modules::water::WaterStore;
use modules::weather::{self, WeatherService};
use state::{platform_id, start_alarm_scheduler, AppState};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[tauri::command]
fn ping() -> String {
    "pong".to_string()
}

fn bootstrap_script(settings: &AppSettings) -> String {
    let payload = serde_json::json!({
        "platform": platform_id(),
        "arch": std::env::consts::ARCH,
        "initialTheme": settings.theme,
        "appVersion": env!("CARGO_PKG_VERSION")
    });
    format!("window.__APP_BOOTSTRAP__ = {payload};")
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let market = MenuItem::with_id(app, "market", "打开行情", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &market, &quit])?;
    // macOS 使用模板图（黑色 + 透明），menu bar 会按明暗主题自动反色；
    // 32px @2x 由 tray-icon 统一缩放到 18pt 高度，保证 Retina 清晰度。
    #[cfg(target_os = "macos")]
    let icon =
        tauri::image::Image::from_bytes(include_bytes!("../../resources/trayTemplate@2x.png"))?;
    // 其他平台沿用彩色应用图标，避免黑色模板在深色任务栏不可见。
    #[cfg(not(target_os = "macos"))]
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    let _tray = TrayIconBuilder::with_id("main")
        .icon(icon)
        .icon_as_template(true)
        .tooltip("定时提醒")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => show_main(tray.app_handle()),
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => show_main(tray.app_handle()),
            _ => {}
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "market" => {
                show_main(app);
                let _ = app.emit("market:navigate", "market");
            }
            "quit" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state
                        .quitting
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = APP_MODULE_IDS;
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            show_main(app);
        }))
        .register_asynchronous_uri_scheme_protocol("app-file", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let uri = request.uri().to_string();
            let range = request
                .headers()
                .get("range")
                .and_then(|value| value.to_str().ok())
                .map(|value| value.to_string());
            std::thread::spawn(move || {
                let (status, headers, body) =
                    modules::files::handle_app_file(&app, &uri, range.as_deref());
                let mut builder = tauri::http::Response::builder().status(status);
                for (key, value) in headers {
                    builder = builder.header(key, value);
                }
                let response = builder.body(body).unwrap_or_else(|_| {
                    tauri::http::Response::builder()
                        .status(500)
                        .body(Vec::new())
                        .unwrap()
                });
                responder.respond(response);
            });
        })
        .invoke_handler(tauri::generate_handler![
            ping,
            modules::alarms::alarms_list,
            modules::alarms::alarms_create,
            modules::alarms::alarms_update,
            modules::alarms::alarms_delete,
            modules::alarms::alarms_toggle,
            modules::notes::notes_list,
            modules::notes::notes_create,
            modules::notes::notes_update,
            modules::notes::notes_delete,
            modules::notes::notes_set_category,
            modules::notes::notes_rename_category,
            modules::notes::notes_remove_category,
            modules::calendar::calendar_list_countdowns,
            modules::calendar::calendar_create_countdown,
            modules::calendar::calendar_update_countdown,
            modules::calendar::calendar_remove_countdown,
            modules::calendar::calendar_get_holidays,
            modules::calendar::calendar_list_events,
            modules::water::water_get_state,
            modules::water::water_add_cup,
            modules::water::water_set_cup,
            modules::water::water_remove_last,
            modules::settings::settings_get,
            modules::settings::settings_update,
            modules::settings::settings_open_data_dir,
            modules::settings::settings_export_backup,
            modules::settings::settings_import_backup,
            modules::settings::settings_restart_app,
            modules::market::market_get_state,
            modules::market::market_add_watch,
            modules::market::market_update_position,
            modules::market::market_remove_watch,
            modules::market::market_add_alert,
            modules::market::market_remove_alert,
            modules::market::market_set_alert_enabled,
            modules::market::market_refresh_now,
            modules::market::market_set_paused,
            modules::market::market_set_last_page,
            modules::market::market_set_region,
            modules::gold::gold_get_state,
            modules::gold::gold_update_holding,
            modules::gold::gold_refresh_now,
            modules::weather::weather_get_state,
            modules::weather::weather_search,
            modules::weather::weather_select_city,
            modules::weather::weather_add_city,
            modules::weather::weather_remove_city,
            modules::weather::weather_refresh,
            modules::news::news_get,
            modules::news::news_set_platforms,
            modules::files::files_get_state,
            modules::files::files_search,
            modules::files::files_rescan,
            modules::files::files_preview,
            modules::files::files_open,
            modules::files::files_reveal,
            modules::files::files_service_status,
            modules::files::files_install_service,
            modules::files::files_uninstall_service,
            modules::convert::commands::convert_get_state,
            modules::convert::commands::convert_detect_engines,
            modules::convert::commands::convert_pick_files,
            modules::convert::commands::convert_pick_output_dir,
            modules::convert::commands::convert_enqueue,
            modules::convert::commands::convert_cancel_item,
            modules::convert::commands::convert_clear_finished,
            modules::convert::commands::convert_open_output,
            modules::convert::commands::convert_reveal_output,
            modules::convert::commands::convert_update_settings,
            modules::convert::commands::convert_engine_catalog,
            modules::convert::commands::convert_engine_install,
            modules::convert::commands::convert_engine_cancel_install,
            modules::convert::commands::convert_engine_uninstall,
            modules::convert::commands::convert_open_engine_source,
            modules::convert::commands::convert_check_targets,
            modules::sites::quick_sites_list,
            modules::sites::quick_sites_create,
            modules::sites::quick_sites_update,
            modules::sites::quick_sites_delete,
            modules::sites::quick_sites_open,
            modules::sites::quick_sites_list_browsers,
            modules::sites::quick_site_groups_list,
            modules::sites::quick_site_groups_create,
            modules::sites::quick_site_groups_update,
            modules::sites::quick_site_groups_delete,
            modules::sites::quick_site_groups_open,
            modules::devices::devices_get_state,
            modules::devices::devices_refresh,
            modules::tasks::tasks_get_state,
            modules::tasks::tasks_refresh,
            modules::tasks::tasks_reveal_path,
            modules::tasks::icons::tasks_get_app_icons,
            modules::tasks::tasks_kill_process,
            modules::tasks::tasks_kill_process_tree,
            modules::update::update_check,
            modules::update::update_download,
            modules::update::update_download_state,
            modules::update::update_cancel_download,
            modules::update::update_open_downloaded,
            modules::update::update_show_in_folder,
            modules::update::update_open_release_page
        ])
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            let db_path = resolve_database_path(&data_dir);
            eprintln!("[db] 使用数据库: {}", db_path.display());
            let storage_dir = db_path
                .parent()
                .map(|parent| parent.to_path_buf())
                .unwrap_or_else(|| data_dir.clone());
            let database = match Db::open(&db_path) {
                Ok(database) => Arc::new(database),
                Err(error) => {
                    eprintln!("打开数据库失败，回退到内存数据库: {error}");
                    Arc::new(Db::open_in_memory()?)
                }
            };
            let settings = SettingsStore::new(database.clone());
            let current_settings = settings.get();
            let market = Arc::new(MarketService::new(database.clone()));
            let gold = Arc::new(GoldService::new(database.clone()));
            let weather = Arc::new(WeatherService::new(database.clone()));
            let files = Arc::new(FileService::new(database.clone(), &storage_dir));
            let convert = Arc::new(ConvertService::new(database.clone(), storage_dir.clone()));
            let devices = Arc::new(DeviceService::new());
            let tasks = Arc::new(TaskService::new());
            let update = Arc::new(UpdateService::new(app.package_info().version.to_string()));
            let sites = QuickSiteStore::new(database.clone());
            let site_groups = QuickSiteGroupStore::new(database.clone());
            let state = AppState {
                db: database.clone(),
                data_dir: storage_dir,
                app_version: app.package_info().version.to_string(),
                quitting: Arc::new(AtomicBool::new(false)),
                settings,
                alarms: AlarmStore::new(database.clone()),
                notes: NoteStore::new(database.clone()),
                countdowns: CountdownStore::new(database.clone()),
                holidays: HolidayService::new(database.clone()),
                events: CalendarEventStore::new(database.clone()),
                water: WaterStore::new(database.clone()),
                market: market.clone(),
                gold: gold.clone(),
                weather: weather.clone(),
                news: NewsStore::new(database.clone()),
                files: files.clone(),
                convert,
                sites,
                site_groups,
                devices,
                tasks,
                update: update.clone(),
            };
            let alarm_store = state.alarms.clone();
            let file_service = state.files.clone();
            app.manage(state);

            let script = bootstrap_script(&current_settings);
            let theme = match current_settings.theme.as_str() {
                "light" => Some(tauri::Theme::Light),
                "dark" => Some(tauri::Theme::Dark),
                _ => None,
            };
            let mut builder =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title("定时提醒")
                    .inner_size(900.0, 670.0)
                    .min_inner_size(760.0, 560.0)
                    .center()
                    .visible(false)
                    .resizable(true)
                    .initialization_script(&script);
            if let Some(theme) = theme {
                builder = builder.theme(Some(theme));
            }
            #[cfg(target_os = "windows")]
            {
                builder = builder.decorations(false);
            }
            let window = builder
                .on_page_load(|_window, payload| {
                    if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                        eprintln!("[webview] 页面加载完成: {}", payload.url());
                    }
                })
                .build()?;
            let _ = window.show();

            build_tray(app.handle())?;
            start_alarm_scheduler(app.handle().clone(), alarm_store);
            market::start_schedulers(app.handle().clone(), market.clone());
            gold::start_scheduler(app.handle().clone(), gold.clone());
            weather::start_refresh_timer(app.handle().clone(), weather.clone());
            {
                let handle = app.handle().clone();
                let service = market.clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        market::update_tray(&handle, &service);
                        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    }
                });
            }
            {
                let handle = app.handle().clone();
                let service = weather.clone();
                tauri::async_runtime::spawn(async move {
                    service.refresh(&handle).await;
                });
            }
            file_service.startup(app.handle().clone());
            update::start_auto_check(app.handle().clone(), update);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let quitting = window
                    .try_state::<AppState>()
                    .map(|state| state.quitting.load(std::sync::atomic::Ordering::SeqCst))
                    .unwrap_or(false);
                if !quitting {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            if matches!(
                event,
                tauri::WindowEvent::Focused(true) | tauri::WindowEvent::Resized(_)
            ) {
                if let Some(state) = window.try_state::<AppState>() {
                    state.update.flush_pending(window.app_handle());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
