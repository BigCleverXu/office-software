// Tauri 桥接层：以原 Electron preload 的 window.api 形态暴露同一套接口。
// 所有方法映射到 src-tauri 中的同名命令；事件沿用原 IPC 通道名。
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { AlarmApi, AlarmDraft } from '@shared/types'
import type {
  MarketApi,
  MarketPosition,
  MarketRegion,
  MarketState,
  PriceAlertDraft
} from '@shared/market'
import type { AppModuleId } from '@shared/navigation'
import type { GoldApi, GoldState } from '@shared/gold'
import type { WaterApi, WaterState } from '@shared/water'
import type {
  OpenDownloadedResult,
  ReleaseAsset,
  UpdateApi,
  UpdateCheckResult,
  UpdateDownloadProgress,
  UpdateDownloadResult,
  UpdateDownloadSnapshot
} from '@shared/update'
import type { NoteApi, NoteDraft } from '@shared/notes'
import type {
  CalendarApi,
  CalendarEvent,
  Countdown,
  CountdownDraft,
  HolidayYear
} from '@shared/calendar'
import type { NewsApi, NewsPlatformId, NewsState } from '@shared/news'
import type {
  AppSettings,
  AppTheme,
  DatabaseTransferProgress,
  ExportBackupResult,
  ImportBackupRequest,
  ImportBackupResult,
  OpenDataDirResult,
  SettingsApi,
  SettingsViewState
} from '@shared/settings'
import type {
  WeatherApi,
  WeatherCity,
  WeatherSearchResult,
  WeatherViewState
} from '@shared/weather'
import type {
  FileActionResult,
  FilePreviewResult,
  FileScanProgress,
  FileSearchApi,
  FileSearchQuery,
  FileSearchResult,
  FileSearchState,
  FileServiceStatus
} from '@shared/files'
import type {
  BrowserScanResult,
  OpenQuickSiteGroupResult,
  OpenQuickSiteResult,
  QuickSite,
  QuickSiteApi,
  QuickSiteDraft,
  QuickSiteGroup,
  QuickSiteGroupDraft,
  QuickSiteGroupSaveResult,
  QuickSiteSaveResult
} from '@shared/quick-sites'
import type {
  DeviceApi,
  DeviceRefreshScope,
  DeviceState
} from '@shared/devices'
import type {
  AppIconResult,
  TaskActionResult,
  TaskApi,
  TaskRefreshScope,
  TaskState
} from '@shared/tasks'
import type {
  ConvertApi,
  ConvertJob,
  ConvertState,
  ConvertTargetCheck,
  EngineCatalogEntry,
  EngineInstallProgress
} from '@shared/convert'
import type { ShortcutApi, ShortcutStatus } from '@shared/shortcuts'
import { DESKMATE_EVENTS } from '@shared/deskmate'
import type {
  DeskMateApi,
  DeskMateMetrics,
  DeskMateQuality,
  DeskMateSource,
  DeskMateSources,
  DeskMateState
} from '@shared/deskmate'

/** 启动引导数据（由 Rust initialization_script 注入） */
const bootstrap = window.__APP_BOOTSTRAP__ ?? {
  platform: 'unknown',
  arch: 'unknown',
  initialTheme: 'system' as AppTheme,
  appVersion: '3.0.0'
}

/** 调用 Tauri 命令；字符串错误统一转 Error，便于 composable 捕获 */
async function call<T>(
  command: string,
  args?: Record<string, unknown>
): Promise<T> {
  try {
    return await invoke<T>(command, args)
  } catch (error) {
    if (error instanceof Error) {
      throw error
    }
    throw new Error(typeof error === 'string' ? error : JSON.stringify(error))
  }
}

/**
 * 订阅事件并返回同步取消函数。
 * listen 本身是异步的，若在完成前就取消，会在完成后立即解绑。
 */
function subscribe<T>(
  event: string,
  callback: (payload: T) => void
): () => void {
  let unlisten: UnlistenFn | null = null
  let disposed = false
  void listen<T>(event, (payload) => {
    callback(payload.payload)
  })
    .then((fn) => {
      unlisten = fn
      if (disposed) {
        fn()
      }
    })
    .catch((error) => {
      console.error(`[bridge] 订阅 ${event} 失败`, error)
    })
  return () => {
    disposed = true
    unlisten?.()
    unlisten = null
  }
}

const alarms: AlarmApi = {
  list: () => call('alarms_list'),
  create: (draft: AlarmDraft) => call('alarms_create', { draft }),
  update: (id: string, draft: AlarmDraft) =>
    call('alarms_update', { id, draft }),
  remove: (id: string) => call('alarms_delete', { id }),
  toggle: (id: string, enabled: boolean) =>
    call('alarms_toggle', { id, enabled }),
  onChanged: (callback) => subscribe('alarms:changed', callback)
}

const market: MarketApi = {
  getState: (): Promise<MarketState> => call('market_get_state'),
  addWatch: (code: string, position?: MarketPosition) =>
    call('market_add_watch', { code, position }),
  updatePosition: (symbol: string, position: MarketPosition) =>
    call('market_update_position', { symbol, position }),
  removeWatch: (symbol: string) => call('market_remove_watch', { symbol }),
  addAlert: (draft: PriceAlertDraft) => call('market_add_alert', { draft }),
  removeAlert: (id: string) => call('market_remove_alert', { id }),
  setAlertEnabled: (id: string, enabled: boolean) =>
    call('market_set_alert_enabled', { id, enabled }),
  refreshNow: () => call('market_refresh_now'),
  setPaused: (paused: boolean) => call('market_set_paused', { paused }),
  setLastPage: (page: AppModuleId) => call('market_set_last_page', { page }),
  setRegion: (region: MarketRegion) => call('market_set_region', { region }),
  onStateChanged: (callback) => subscribe('market:state-changed', callback),
  onNavigate: (callback) => subscribe('market:navigate', callback)
}

const gold: GoldApi = {
  getState: () => call<GoldState>('gold_get_state'),
  updateHolding: (holding) => call('gold_update_holding', { holding }),
  refreshNow: () => call('gold_refresh_now'),
  onStateChanged: (callback) => subscribe('gold:state-changed', callback)
}

const water: WaterApi = {
  getState: () => call<WaterState>('water_get_state'),
  addCup: () => call<WaterState>('water_add_cup'),
  setCupMl: (cupMl: number) =>
    call<WaterState | null>('water_set_cup', { cupMl }),
  removeLast: () => call<WaterState>('water_remove_last')
}

const update: UpdateApi = {
  platform: bootstrap.platform,
  arch: bootstrap.arch,
  check: () => call<UpdateCheckResult>('update_check'),
  onAvailable: (callback) => subscribe('update:available', callback),
  download: (asset: ReleaseAsset) =>
    call<UpdateDownloadResult>('update_download', { asset }),
  getDownloadState: () => call<UpdateDownloadSnapshot>('update_download_state'),
  onDownloadProgress: (callback) =>
    subscribe<UpdateDownloadProgress>('update:download-progress', callback),
  cancelDownload: () => call('update_cancel_download'),
  openDownloaded: (filePath: string) =>
    call<OpenDownloadedResult>('update_open_downloaded', { filePath }),
  showInFolder: (filePath: string) =>
    call('update_show_in_folder', { filePath }),
  openReleasePage: (url: string) => call('update_open_release_page', { url })
}

const notes: NoteApi = {
  list: () => call('notes_list'),
  create: (draft: NoteDraft) => call('notes_create', { draft }),
  update: (id: string, draft: NoteDraft) => call('notes_update', { id, draft }),
  remove: (id: string) => call('notes_delete', { id }),
  setCategory: (ids: string[], category: string) =>
    call('notes_set_category', { ids, category }),
  renameCategory: (from: string, to: string) =>
    call('notes_rename_category', { from, to }),
  removeCategory: (name: string) => call('notes_remove_category', { name }),
  onChanged: (callback) => subscribe('notes:changed', callback)
}

const calendar: CalendarApi = {
  listCountdowns: () => call<Countdown[]>('calendar_list_countdowns'),
  createCountdown: (draft: CountdownDraft) =>
    call<Countdown>('calendar_create_countdown', { draft }),
  updateCountdown: (id: string, draft: CountdownDraft) =>
    call<Countdown | null>('calendar_update_countdown', { id, draft }),
  removeCountdown: (id: string) => call('calendar_remove_countdown', { id }),
  getHolidays: (year: number) =>
    call<HolidayYear>('calendar_get_holidays', { year }),
  onCountdownsChanged: (callback) =>
    subscribe('calendar:countdowns:changed', callback),
  onHolidaysChanged: (callback) =>
    subscribe('calendar:holidays:changed', callback),
  listEvents: (from: string, to: string) =>
    call<CalendarEvent[]>('calendar_list_events', { from, to }),
  onEventsChanged: (callback) => subscribe('calendar:events:changed', callback)
}

const news: NewsApi = {
  get: () => call<NewsState>('news_get'),
  setPlatforms: (platforms: NewsPlatformId[]) =>
    call<NewsState>('news_set_platforms', { platforms }),
  onChanged: (callback) => subscribe('news:changed', callback)
}

const weather: WeatherApi = {
  getState: () => call<WeatherViewState>('weather_get_state'),
  search: (keyword: string) =>
    call<WeatherSearchResult>('weather_search', { keyword }),
  selectCity: (cityId: string) =>
    call<WeatherViewState>('weather_select_city', { cityId }),
  addCity: (city: WeatherCity) =>
    call<WeatherViewState>('weather_add_city', { city }),
  removeCity: (cityId: string) =>
    call<WeatherViewState>('weather_remove_city', { cityId }),
  refresh: () => call<WeatherViewState>('weather_refresh'),
  onStateChanged: (callback) => subscribe('weather:state-changed', callback)
}

const settings: SettingsApi = {
  initialTheme: bootstrap.initialTheme,
  get: () => call<SettingsViewState>('settings_get'),
  update: (patch: Partial<AppSettings>) =>
    call<SettingsViewState>('settings_update', { patch }),
  openDataDir: () => call<OpenDataDirResult>('settings_open_data_dir'),
  exportBackup: () => call<ExportBackupResult>('settings_export_backup'),
  importBackup: (request: ImportBackupRequest) =>
    call<ImportBackupResult>('settings_import_backup', { request }),
  onChanged: (callback) => subscribe('settings:changed', callback),
  onOpenRequest: (callback) => subscribe<null>('settings:open', () => callback()),
  onTransferProgress: (callback) =>
    subscribe<DatabaseTransferProgress>('settings:transfer-progress', callback),
  restartApp: () => call('settings_restart_app')
}

const files: FileSearchApi = {
  getState: () => call<FileSearchState>('files_get_state'),
  search: (query: FileSearchQuery) =>
    call<FileSearchResult>('files_search', { query }),
  rescan: () => call<FileSearchState>('files_rescan'),
  preview: (path: string) => call<FilePreviewResult>('files_preview', { path }),
  open: (path: string) => call<FileActionResult>('files_open', { path }),
  reveal: (path: string) => call<FileActionResult>('files_reveal', { path }),
  serviceStatus: () => call<FileServiceStatus>('files_service_status'),
  installService: () => call<FileActionResult>('files_install_service'),
  uninstallService: () => call<FileActionResult>('files_uninstall_service'),
  onStateChanged: (callback) => subscribe('files:state-changed', callback),
  onScanProgress: (callback) =>
    subscribe<FileScanProgress>('files:scan-progress', callback)
}

const convert: ConvertApi = {
  getState: () => call<ConvertState>('convert_get_state'),
  detectEngines: () => call<ConvertState>('convert_detect_engines'),
  pickFiles: () => call<string[]>('convert_pick_files'),
  pickOutputDir: () => call<string | null>('convert_pick_output_dir'),
  enqueue: (paths: string[], targetFormat: string) =>
    call<ConvertJob>('convert_enqueue', { paths, targetFormat }),
  cancelItem: (jobId: string, itemId: string) =>
    call<void>('convert_cancel_item', { jobId, itemId }),
  clearFinished: () => call<ConvertState>('convert_clear_finished'),
  openOutput: (path: string) => call<void>('convert_open_output', { path }),
  revealOutput: (path: string) => call<void>('convert_reveal_output', { path }),
  updateSettings: (patch) => call('convert_update_settings', { patch }),
  engineCatalog: () => call<EngineCatalogEntry[]>('convert_engine_catalog'),
  installEngine: (engineId: string) =>
    call<void>('convert_engine_install', { engineId }),
  cancelEngineInstall: (engineId: string) =>
    call<void>('convert_engine_cancel_install', { engineId }),
  uninstallEngine: (engineId: string) =>
    call<void>('convert_engine_uninstall', { engineId }),
  openEngineSource: (engineId: string) =>
    call<void>('convert_open_engine_source', { engineId }),
  checkTargets: (paths: string[]) =>
    call<ConvertTargetCheck[]>('convert_check_targets', { paths }),
  onChanged: (callback) => subscribe('convert:state-changed', callback),
  onProgress: (callback) => subscribe('convert:item-progress', callback),
  onEngineProgress: (callback) =>
    subscribe<EngineInstallProgress>('convert:engine-progress', callback)
}

const quickSites: QuickSiteApi = {
  list: () => call<QuickSite[]>('quick_sites_list'),
  create: (draft: QuickSiteDraft) =>
    call<QuickSiteSaveResult>('quick_sites_create', { draft }),
  update: (id: string, draft: QuickSiteDraft) =>
    call<QuickSiteSaveResult>('quick_sites_update', { id, draft }),
  remove: (id: string) => call('quick_sites_delete', { id }),
  open: (id: string) => call<OpenQuickSiteResult>('quick_sites_open', { id }),
  listBrowsers: () => call<BrowserScanResult>('quick_sites_list_browsers'),
  onChanged: (callback) => subscribe('quick-sites:changed', callback),
  listGroups: () => call<QuickSiteGroup[]>('quick_site_groups_list'),
  createGroup: (draft: QuickSiteGroupDraft) =>
    call<QuickSiteGroupSaveResult>('quick_site_groups_create', { draft }),
  updateGroup: (id: string, draft: QuickSiteGroupDraft) =>
    call<QuickSiteGroupSaveResult>('quick_site_groups_update', { id, draft }),
  removeGroup: (id: string) => call('quick_site_groups_delete', { id }),
  openGroup: (id: string) =>
    call<OpenQuickSiteGroupResult>('quick_site_groups_open', { id }),
  onGroupsChanged: (callback) =>
    subscribe('quick-site-groups:changed', callback)
}

const devices: DeviceApi = {
  getState: () => call<DeviceState>('devices_get_state'),
  refresh: (scope: DeviceRefreshScope = 'full') =>
    call<DeviceState>('devices_refresh', { scope }),
  onStateChanged: (callback) => subscribe('devices:state-changed', callback)
}

const tasks: TaskApi = {
  getState: () => call<TaskState>('tasks_get_state'),
  refresh: (scope: TaskRefreshScope = 'all') =>
    call<TaskState>('tasks_refresh', { scope }),
  killProcess: (pid: number, startTime: number) =>
    call<TaskActionResult>('tasks_kill_process', { pid, startTime }),
  killProcessTree: (pid: number, startTime: number) =>
    call<TaskActionResult>('tasks_kill_process_tree', { pid, startTime }),
  revealPath: (path: string) => call<void>('tasks_reveal_path', { path }),
  getAppIcons: (requests) =>
    call<AppIconResult[]>('tasks_get_app_icons', { requests }),
  onStateChanged: (callback) => subscribe('tasks:state-changed', callback)
}

const shortcuts: ShortcutApi = {
  get: () => call<ShortcutStatus>('shortcuts_get'),
  apply: (accelerator: string) =>
    call<ShortcutStatus>('shortcuts_apply', { accelerator }),
  reset: () => call<ShortcutStatus>('shortcuts_reset'),
  beginRecording: () => call<void>('shortcuts_begin_recording'),
  cancelRecording: () => call<ShortcutStatus>('shortcuts_cancel_recording'),
  openAccessibilitySettings: () =>
    call<void>('shortcuts_open_accessibility_settings'),
  recheckPermission: () => call<ShortcutStatus>('shortcuts_recheck_permission')
}

const deskmate: DeskMateApi = {
  getState: () => call<DeskMateState>('deskmate_get_state'),
  listSources: () => call<DeskMateSources>('deskmate_list_sources'),
  previewSource: (source: DeskMateSource, maxWidth?: number) =>
    call<string>('deskmate_preview_source', { source, maxWidth }),
  prepare: () => call<DeskMateState>('deskmate_prepare'),
  start: (source: DeskMateSource, quality?: DeskMateQuality) =>
    call<DeskMateState>('deskmate_start', { source, quality }),
  stop: () => call<DeskMateState>('deskmate_stop'),
  closeServer: () => call<DeskMateState>('deskmate_close_server'),
  setQuality: (quality: DeskMateQuality) =>
    call<DeskMateState>('deskmate_set_quality', { quality }),
  refreshPairing: () => call<DeskMateState>('deskmate_refresh_pairing'),
  disconnectViewer: (id: string) =>
    call<DeskMateState>('deskmate_disconnect_viewer', { id }),
  removePairedDevice: (id: string) =>
    call<DeskMateState>('deskmate_remove_paired_device', { id }),
  openPermissionSettings: (kind: 'screen' | 'localNetwork') =>
    call<void>('deskmate_open_permission_settings', { kind }),
  onStateChanged: (callback) =>
    subscribe<DeskMateState>(DESKMATE_EVENTS.stateChanged, callback),
  onMetrics: (callback) =>
    subscribe<DeskMateMetrics>(DESKMATE_EVENTS.metrics, callback)
}

/** 安装 window.api；重复调用保持幂等 */
export function installBridge(): void {
  window.api = {
    alarms,
    market,
    gold,
    water,
    update,
    notes,
    calendar,
    settings,
    news,
    weather,
    files,
    convert,
    quickSites,
    devices,
    tasks,
    shortcuts,
    deskmate
  }
}
