# 功能映射文档

本文档记录原 Vue/Electron 项目（`/Users/jackxu/Desktop/code/vue/office-software`，v2.11.6）与 Rust/Tauri 版本的逐模块映射，供功能核对、维护与二次开发使用。

## 1. 总览

| 层 | 原实现 | Rust 版实现 |
| --- | --- | --- |
| 应用外壳 | Electron BrowserWindow + Vue App.vue | Tauri `WebviewWindow`（900×670，最小 760×560） + 复用 App.vue |
| 进程通信 | preload `contextBridge` + `ipcMain.handle` | Tauri commands + `window.api` 桥接（`src/renderer/src/bridge`） |
| 事件 | `webContents.send` | `AppHandle::emit`，事件名保持不变 |
| 持久化 | `node:sqlite` + `office-software.db`（schema v13） | `rusqlite`（bundled），同一 schema 与文件 |
| 托盘 | Electron Tray | Tauri `TrayIcon`（显示主窗口 / 打开行情 / 退出） |
| 通知 | Electron Notification | `tauri-plugin-notification` |
| 自启 | `app.setLoginItemSettings` | `tauri-plugin-autostart` |
| 文件预览 | `app-file://` 自定义协议 | Tauri 自定义协议 `app-file`（Range + 目录白名单） |
| 更新 | Electron 下载器 | reqwest 下载 + GitHub Releases API |

## 2. 启动与数据

| 项目 | 原实现 | Rust 版 |
| --- | --- | --- |
| 数据库定位 | `app.getPath('userData')/office-software.db` | 优先 Electron 旧 userData（`reminder-app`），否则 Tauri app data |
| 建表/迁移 | `SCHEMA_VERSION = 13`，逐版本升级 | `src-tauri/src/db.rs`，同样的 14 张表与索引，`PRAGMA user_version = 13` |
| 旧 JSON 导入 | `alarms.json` / `market.json` → 表，成功后 `.bak` | `Db::migrate_legacy`，行为一致 |
| 设置存储 | `settings` 表，`key = 'app'` 单 JSON | `SettingsStore`，同一 key 与字段 |
| 页面记忆 | `settings.lastPage` | 同左（`market_set_last_page`） |

## 3. 逐模块映射

### 3.1 提醒

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `components/AlarmPanel.vue`、`AlarmCard.vue`、`AlarmFormDialog.vue` | `modules/alarms.rs` | `alarms_list/create/update/delete/toggle`、`alarms:changed` | `alarms` |
| `main/alarm-store.ts` | `AlarmStore` | 同上 | `alarms` |
| `main/scheduler.ts` | `state::start_alarm_scheduler` | 内部 15s 轮询 | `alarms.next_fire_at` |
| `main/notifier.ts` | `start_alarm_scheduler` + notification 插件 | 系统通知 | — |

关键规则：`none/daily/weekly/weekdays/interval`；同一 `id + 日期 + 分钟` 去重；单次触发后停用；间隔触发后 `nextFireAt` 前移。

### 3.2 日历 / 节假日 / 倒计日

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `CalendarPanel.vue`、`MonthCalendar.vue`、`Countdown*.vue`、`DayDetailDialog.vue`、`HolidayOverview.vue` | `modules/calendar.rs` + 复用前端 | `calendar_list_countdowns/create/update/remove`、`calendar_get_holidays`、`calendar_list_events`、`calendar:countdowns:changed`、`calendar:holidays:changed`、`calendar:events:changed` | `countdowns`、`holiday_cache`、`calendar_events` |
| `main/countdown-store.ts` | `CountdownStore` | 同上 | `countdowns` |
| `main/holiday-service.ts` / `holiday-provider.ts` | `HolidayService` | 缓存 7 天、后台刷新、`timor.tech` | `holiday_cache` |
| `shared/holidays-2026.ts` | `builtin_holidays` | 离线兜底（39 条） | — |

农历 / 节气 / 节日标签由前端 `lunar-typescript` 计算，与 Electron 版完全一致；Rust 只负责节假日与日程事件。

### 3.3 喝水

| 原文件 | Rust 文件 | 命令 | 数据表 |
| --- | --- | --- | --- |
| `WaterPanel.vue`、`WaterGlass.vue` | 复用前端 | — | — |
| `main/water-store.ts` | `modules/water.rs` | `water_get_state/add_cup/set_cup/remove_last/sync_calendar` | `water_settings`、`water_records`、`calendar_events` |
| `main/ipc/water.ts` | 同文件命令层 | 同上 | 同上 |

默认 500ml，预设 300/500/750/1000，范围 50–2000；同步按 `source_id` 去重；撤销最近一杯时联动删除日历事件。

### 3.4 行情与价格提醒

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `MarketPanel.vue`、`IndexCard.vue`、`WatchPanel.vue`、`AddWatchDialog.vue`、`PositionDialog.vue`、`PositionSummary.vue`、`PriceAlertDialog.vue`、`MarketSwitch.vue` | 复用前端 | — | — |
| `main/quote-provider.ts` / `us-quote-provider.ts` | `modules/market.rs`（`parse_quote_response` / `fetch_quotes`） | 腾讯行情批量请求、GBK 解码 | — |
| `main/market-store.ts` | `MarketStore` | `market_get_state/add_watch/update_position/remove_watch` | `watchlist` |
| `main/market-alert-store.ts` / `market-alert-service.ts` | `MarketAlertStore` + `evaluate_alerts` | `market_add_alert/remove_alert/set_alert_enabled` | `market_alerts` |
| `main/market-scheduler.ts` | CN 调度循环 | `market_set_paused/refresh_now`、`market:state-changed` | `settings`（paused/lastPage/region） |
| `main/us-market-scheduler.ts` | US 调度循环 | 同上 | 同上 |

刷新：A 股交易日 3s、美股美东 09:30–16:00 每 5s；失败 3 次退避 30s；午休 / 收盘 / 周末只展示状态；节假日数据停滞 60s 判定休市。价格提醒仅在交易时段判定，命中后停用并通知。

### 3.5 积存金

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `GoldPanel.vue`、`GoldHoldingDialog.vue` | 复用前端 | — | — |
| `main/gold-provider.ts` | `modules/gold.rs`（`parse_gold_response`） | 新浪金价批量请求 | — |
| `main/gold-store.ts` | `GoldStore` | `gold_get_state/update_holding/refresh_now`、`gold:state-changed` | `gold_holding` |
| `main/gold-scheduler.ts` | `start_scheduler` | 10s 刷新，3 次失败 30s 退避 | — |

### 3.6 天气

| 原文件 | Rust 文件 | 命令 / 事件 | 数据 |
| --- | --- | --- | --- |
| `WeatherPanel.vue`、`WeatherScene.vue`、`WeatherCurve.vue` | 复用前端 | — | — |
| `main/weather-provider.ts` | `modules/weather.rs`（`request_forecast` / `search_cities`） | Open-Meteo、songzixian 城市联想 | — |
| `main/weather-store.ts` | `WeatherService` 持久化 | `weather_get_state/search/select_city/add_city/remove_city/refresh`、`weather:state-changed` | `settings`（`weatherCities`、`weatherCurrentCity`） |
| `main/weather-service.ts` | `WeatherService` | 10 分钟刷新、请求序号丢弃过期响应、最多 12 城、默认北京 | 同上 |

### 3.7 热点新闻

| 原文件 | Rust 文件 | 命令 / 事件 | 数据 |
| --- | --- | --- | --- |
| `NewsPanel.vue`、`NewsCard.vue`、`NewsPlatformDialog.vue` | 复用前端 | — | — |
| `main/news-provider.ts` | `modules/news.rs`（`fetch_section`） | 22 平台批量拉取 | — |
| `main/news-store.ts` | `NewsStore` | `news_get/set_platforms`、`news:changed` | `settings.newsPlatforms` |

默认订阅百度、微博、知乎、36氪；单平台失败只影响该分组。

### 3.8 便签

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `NotesPanel.vue`、`NoteCard.vue`、`NoteFormDialog.vue`、`NoteCategoryPicker.vue` | 复用前端 | — | — |
| `main/note-store.ts` | `modules/notes.rs` | `notes_list/create/update/delete/set_category/rename_category/remove_category`、`notes:changed` | `notes` |

颜色白名单 5 种；分类最多 12 字；批量改分类不改 `updated_at`；删除分类回落未分类。

### 3.9 文件搜索

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `FileSearchPanel.vue`、`FileResultList.vue`、`FilePreviewDialog.vue`、`FileRootsDialog.vue` | 复用前端 | — | — |
| `main/file-index-store.ts` | `modules/files/index.rs`（内存索引 + 快照） | `files_search` | 快照 `files-index/index.bin` |
| `main/file-scanner.ts` | `modules/files/providers`（walkdir / notify / NTFS 服务）+ `disks.rs` 自动磁盘枚举 | `files_rescan`、`files:scan-progress` | 快照 `files-index/index.bin` |
| `main/file-search-service.ts` | `FileService`（启动自动全盘索引、自动确保服务） | `files_get_state/rescan/preview/open/reveal`、`files:state-changed`、`files_service_status/install/uninstall` | 设置 `files_service_install_declined` |
| `main/file-protocol.ts` | `handle_app_file` + `parse_range` | `app-file` 协议 | — |

跳过隐藏目录、`node_modules`、`.git` 等；搜索不区分大小写、完全匹配/前缀/包含排序、上限 200；预览文本 >200KB 截断、二进制嗅探 8KB；目录外返回 403。

### 3.10 设备

| 原文件 | Rust 文件 | 命令 / 事件 |
| --- | --- | --- |
| `DevicesPanel.vue`、`DeviceBatteryCard.vue`、`DeviceSettingsSection.vue` | 复用前端 | — |
| `main/devices/macos.ts`、`parse.ts` | `modules/devices.rs`（`scan_macos`） | `devices_get_state/refresh` |
| `main/devices/windows.ts` | `scan_windows`（PowerShell） | 同上 |
| `main/devices/service.ts` | `DeviceService` | `devices_set_master_volume/set_output_volume/set_muted/set_pointer_speed/reset`、`devices:state-changed` |

macOS：`system_profiler` 枚举蓝牙 / USB / 显示器，`osascript` 调节音量，`defaults` 调节指针速度；10s 轮询由前端 `useDevices` 按可见性驱动。

### 3.11 快捷网站

| 原文件 | Rust 文件 | 命令 / 事件 | 数据表 |
| --- | --- | --- | --- |
| `QuickSitePanel.vue`、`QuickSiteCard.vue`、`QuickSiteGroup*`、`QuickSiteFormDialog.vue`、`QuickSiteTargetEditor.vue` | 复用前端 | — | — |
| `main/quick-site-store.ts` | `QuickSiteStore` | `quick_sites_list/create/update/delete/open/list_browsers`、`quick-sites:changed` | `quick_sites` |
| `main/quick-site-group-store.ts` | `QuickSiteGroupStore` | `quick_site_groups_list/create/update/delete/open`、`quick-site-groups:changed` | `quick_site_groups` |
| `main/browser-detector.ts` | `detect_browsers` | 同上 | — |
| `main/quick-site-opener.ts` | `open_sites` | 同上 | — |

URL 仅接受 http/https；名称回退域名；目标按浏览器 + 角色去重；批量打开统计 opened/fallback/failed。

### 3.12 游戏

`GamesPanel.vue` 与 `games/dino`、`games/flappy` 原样复用，无 Rust 依赖；canvas 与键盘 / 触控交互保持一致。

### 3.13 设置 / 系统 / 更新

| 原文件 | Rust 文件 | 命令 / 事件 |
| --- | --- | --- |
| `SettingsPanel.vue`、`SettingsRow.vue` | 复用前端 | — |
| `main/settings-store.ts` | `modules/settings.rs` | `settings_get/update/open_data_dir/export_backup`、`settings:changed` |
| `main/tray.ts` | `lib.rs::build_tray` | 托盘菜单 / tooltip |
| `main/update-checker.ts` / `release-provider.ts` / `update-downloader.ts` | `modules/update.rs` | `update_check/download/download_state/cancel_download/open_downloaded/show_in_folder`、`update:available`、`update:download-progress` |

设置项：开机自启、主题（system/light/dark）、模块显隐（至少保留 1 个）、数据目录、备份导出、版本与检查更新。

## 4. 桥接命令清单

完整命令名见 `src/renderer/src/bridge/index.ts` 与 `src-tauri/src/lib.rs` 的 `generate_handler!`。命名规则：`模块_动作`，例如：

- `alarms_*`、`notes_*`、`calendar_*`、`water_*`
- `market_*`、`gold_*`、`weather_*`、`news_*`
- `files_*`、`quick_sites_*`、`quick_site_groups_*`、`devices_*`
- `update_*`、`settings_*`

事件名与原项目一致：`alarms:changed`、`market:state-changed`、`market:navigate`、`gold:state-changed`、`notes:changed`、`calendar:countdowns:changed`、`calendar:holidays:changed`、`calendar:events:changed`、`settings:changed`、`news:changed`、`weather:state-changed`、`files:state-changed`、`files:scan-progress`、`quick-sites:changed`、`quick-site-groups:changed`、`devices:state-changed`、`update:available`、`update:download-progress`。

## 5. 测试映射

| 原测试 | Rust 版覆盖 |
| --- | --- |
| `tests/shared/*.test.ts` | 保留并全部通过（其余纯函数 / 类型契约） |
| `tests/renderer/lib/*`、`composables/*`、`games/*` | 保留并全部通过 |
| `tests/main/*`（依赖 Electron 主进程） | 由 `src-tauri` 模块内单元测试替代（34 项） |
| 手工功能对照 | `docs/PARITY-TEST-REPORT.md` |
