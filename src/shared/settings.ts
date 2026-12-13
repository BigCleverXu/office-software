// 设置模块共享契约：类型 + 校验纯函数 + IPC 通道
// 仅依赖语言内置能力，主进程 / preload / 渲染层共用

import { APP_MODULE_IDS, isAppModuleId, type AppModuleId } from './navigation'
import { DEFAULT_GLOBAL_SHORTCUT } from './shortcuts'

/** 主题模式：跟随系统 / 浅色 / 深色 */
export type AppTheme = 'system' | 'light' | 'dark'

/** 托盘电量刷新间隔可选档位（秒） */
export const TRAY_REFRESH_INTERVAL_OPTIONS = [15, 30, 60, 120] as const
export type TrayRefreshIntervalSec =
  (typeof TRAY_REFRESH_INTERVAL_OPTIONS)[number]

/** 低电量通知阈值可选档位（百分比） */
export const TRAY_LOW_BATTERY_OPTIONS = [10, 20, 30] as const
export type TrayLowBatteryThreshold =
  (typeof TRAY_LOW_BATTERY_OPTIONS)[number]

export const DEFAULT_TRAY_REFRESH_INTERVAL_SEC: TrayRefreshIntervalSec = 30
export const DEFAULT_TRAY_LOW_BATTERY_THRESHOLD: TrayLowBatteryThreshold = 20

/** 全局应用设置 */
export interface AppSettings {
  /** 是否开机自启 */
  launchAtLogin: boolean
  /** 主题模式 */
  theme: AppTheme
  /** 侧边栏显示的模块 id，顺序不影响展示顺序 */
  visibleModules: AppModuleId[]
  /** 是否在系统托盘显示外设电量 */
  trayBatteryEnabled: boolean
  /** 托盘电量刷新间隔（秒） */
  trayBatteryRefreshSec: TrayRefreshIntervalSec
  /** 低电量通知阈值（百分比） */
  trayLowBatteryThreshold: TrayLowBatteryThreshold
  /** 是否发送低电量系统通知 */
  trayLowBatteryNotify: boolean
  /** 唤起主窗口的全局快捷键，持久化 accelerator */
  globalShortcut: string
}

/** 默认设置（也是非法数据的兜底值） */
export const DEFAULT_APP_SETTINGS: AppSettings = {
  launchAtLogin: false,
  theme: 'system',
  visibleModules: [...APP_MODULE_IDS],
  trayBatteryEnabled: true,
  trayBatteryRefreshSec: DEFAULT_TRAY_REFRESH_INTERVAL_SEC,
  trayLowBatteryThreshold: DEFAULT_TRAY_LOW_BATTERY_THRESHOLD,
  trayLowBatteryNotify: true,
  globalShortcut: DEFAULT_GLOBAL_SHORTCUT
}

/** 合法主题集合 */
const APP_THEMES: readonly AppTheme[] = ['system', 'light', 'dark']

/** 全局快捷键字符串最大长度（与后端 globalShortcut 截断长度一致） */
const GLOBAL_SHORTCUT_MAX_LENGTH = 64

/** 是否为合法主题值 */
function isAppTheme(value: unknown): value is AppTheme {
  return (
    typeof value === 'string' &&
    (APP_THEMES as readonly string[]).includes(value)
  )
}

/**
 * 规范化可见模块列表：只接受数组，过滤未知 id 与重复项，
 * 结果按 APP_MODULE_IDS 的固定顺序排列；空数组或全部非法时回退为全部模块。
 */
export function normalizeVisibleModules(raw: unknown): AppModuleId[] {
  if (!Array.isArray(raw)) {
    return [...APP_MODULE_IDS]
  }
  const picked = new Set<AppModuleId>()
  for (const value of raw) {
    if (isAppModuleId(value)) {
      picked.add(value)
    }
  }
  const ordered = APP_MODULE_IDS.filter((id) => picked.has(id))
  return ordered.length > 0 ? [...ordered] : [...APP_MODULE_IDS]
}

/**
 * 归一化托盘刷新间隔：只接受白名单档位，其余（含缺失、类型错误）回退默认 30 秒。
 */
export function normalizeTrayRefreshSec(value: unknown): TrayRefreshIntervalSec {
  return typeof value === 'number' &&
    (TRAY_REFRESH_INTERVAL_OPTIONS as readonly number[]).includes(value)
    ? (value as TrayRefreshIntervalSec)
    : DEFAULT_TRAY_REFRESH_INTERVAL_SEC
}

/**
 * 归一化低电量阈值：只接受白名单档位，其余（含缺失、类型错误）回退默认 20%。
 */
export function normalizeTrayLowBatteryThreshold(
  value: unknown
): TrayLowBatteryThreshold {
  return typeof value === 'number' &&
    (TRAY_LOW_BATTERY_OPTIONS as readonly number[]).includes(value)
    ? (value as TrayLowBatteryThreshold)
    : DEFAULT_TRAY_LOW_BATTERY_THRESHOLD
}

/**
 * 逐字段校验设置：只接受普通对象，布尔字段非 boolean 回退默认，
 * theme 仅接受三个枚举值否则回退 'system'，visibleModules 逐项校验并回退全部模块，
 * 托盘字段按白名单档位校验并回退默认值，globalShortcut 仅接受非空字符串并截断，
 * 未知字段忽略。
 * 任何异常都返回默认设置（数组为新副本），不向调用方抛出。
 */
export function normalizeAppSettings(raw: unknown): AppSettings {
  try {
    if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
      return { ...DEFAULT_APP_SETTINGS, visibleModules: [...APP_MODULE_IDS] }
    }
    const record = raw as Record<string, unknown>
    return {
      launchAtLogin:
        typeof record.launchAtLogin === 'boolean'
          ? record.launchAtLogin
          : DEFAULT_APP_SETTINGS.launchAtLogin,
      theme: isAppTheme(record.theme)
        ? record.theme
        : DEFAULT_APP_SETTINGS.theme,
      visibleModules: normalizeVisibleModules(record.visibleModules),
      trayBatteryEnabled:
        typeof record.trayBatteryEnabled === 'boolean'
          ? record.trayBatteryEnabled
          : DEFAULT_APP_SETTINGS.trayBatteryEnabled,
      trayBatteryRefreshSec: normalizeTrayRefreshSec(
        record.trayBatteryRefreshSec
      ),
      trayLowBatteryThreshold: normalizeTrayLowBatteryThreshold(
        record.trayLowBatteryThreshold
      ),
      trayLowBatteryNotify:
        typeof record.trayLowBatteryNotify === 'boolean'
          ? record.trayLowBatteryNotify
          : DEFAULT_APP_SETTINGS.trayLowBatteryNotify,
      globalShortcut:
        typeof record.globalShortcut === 'string' &&
        record.globalShortcut.trim().length > 0
          ? record.globalShortcut.trim().slice(0, GLOBAL_SHORTCUT_MAX_LENGTH)
          : DEFAULT_APP_SETTINGS.globalShortcut
    }
  } catch {
    return { ...DEFAULT_APP_SETTINGS, visibleModules: [...APP_MODULE_IDS] }
  }
}

/** 设置相关 IPC 通道 */
export const SETTINGS_CHANNELS = {
  get: 'settings:get',
  update: 'settings:update',
  changed: 'settings:changed',
  open: 'settings:open',
  openDataDir: 'settings:open-data-dir',
  exportBackup: 'settings:export-backup',
  importBackup: 'settings:import-backup',
  transferProgress: 'settings:transfer-progress',
  restartApp: 'settings:restart-app'
} as const

/** 设置页需要的完整状态 */
export interface SettingsViewState {
  settings: AppSettings
  /** 当前应用版本号 */
  appVersion: string
  /** 应用数据目录 */
  dataDir: string
  /** 当前平台是否支持开机自启 */
  autoLaunchSupported: boolean
  /** 平台标识，如 'win32' / 'darwin' / 'linux' */
  platform: string
}

/** 打开数据目录的结果 */
export interface OpenDataDirResult {
  ok: boolean
  error?: string
}

/** 导出数据库备份的结果 */
export interface ExportBackupResult {
  canceled: boolean
  filePath?: string
  error?: string
}

/** 导入冲突策略：合并 / 覆盖 */
export type ImportConflictStrategy = 'merge' | 'replace'

/** 默认导入冲突策略 */
export const DEFAULT_IMPORT_STRATEGY: ImportConflictStrategy = 'merge'

/** 规范化导入冲突策略：仅接受 'replace'，其余回退 'merge' */
export function normalizeImportStrategy(value: unknown): ImportConflictStrategy {
  return value === 'replace' ? 'replace' : DEFAULT_IMPORT_STRATEGY
}

/** 数据库传输操作类型 */
export type DatabaseTransferOperation = 'export' | 'import'

/** 数据库传输阶段 */
export type DatabaseTransferStage =
  | 'preparing'
  | 'validating'
  | 'backing-up'
  | 'transferring'
  | 'importing'
  | 'finalizing'
  | 'completed'
  | 'failed'

/** 数据库导入/导出进度 */
export interface DatabaseTransferProgress {
  operation: DatabaseTransferOperation
  stage: DatabaseTransferStage
  percent: number
  message: string
}

/** 导入数据库备份的请求参数 */
export interface ImportBackupRequest {
  strategy: ImportConflictStrategy
}

/** 单表导入结果 */
export interface ImportTableReport {
  table: string
  imported: number
  skipped: number
}

/** 导入数据库备份的结果 */
export interface ImportBackupResult {
  canceled: boolean
  filePath?: string
  backupPath?: string
  strategy?: ImportConflictStrategy
  imported: number
  skipped: number
  tables: ImportTableReport[]
  ignoredTables: string[]
  needsRestart: boolean
  error?: string
}

/** preload 暴露给渲染层的设置 API */
export interface SettingsApi {
  /** 启动首帧使用的主题，避免闪烁 */
  initialTheme: AppTheme
  get(): Promise<SettingsViewState>
  update(patch: Partial<AppSettings>): Promise<SettingsViewState>
  openDataDir(): Promise<OpenDataDirResult>
  exportBackup(): Promise<ExportBackupResult>
  importBackup(request: ImportBackupRequest): Promise<ImportBackupResult>
  onChanged(callback: (state: SettingsViewState) => void): () => void
  /** 托盘菜单请求打开设置页 */
  onOpenRequest(callback: () => void): () => void
  onTransferProgress(
    callback: (progress: DatabaseTransferProgress) => void
  ): () => void
  restartApp(): Promise<void>
}
