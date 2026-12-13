import { describe, expect, it } from 'vitest'
import { APP_MODULE_IDS } from '../../src/shared/navigation'
import {
  DEFAULT_APP_SETTINGS,
  DEFAULT_IMPORT_STRATEGY,
  DEFAULT_TRAY_LOW_BATTERY_THRESHOLD,
  DEFAULT_TRAY_REFRESH_INTERVAL_SEC,
  SETTINGS_CHANNELS,
  TRAY_LOW_BATTERY_OPTIONS,
  TRAY_REFRESH_INTERVAL_OPTIONS,
  normalizeAppSettings,
  normalizeImportStrategy,
  normalizeTrayLowBatteryThreshold,
  normalizeTrayRefreshSec,
  normalizeVisibleModules,
  type ImportBackupResult
} from '../../src/shared/settings'
import { DEFAULT_GLOBAL_SHORTCUT } from '../../src/shared/shortcuts'

describe('DEFAULT_APP_SETTINGS.visibleModules', () => {
  it('默认显示全部模块，且不是 APP_MODULE_IDS 的同一引用', () => {
    expect(DEFAULT_APP_SETTINGS.visibleModules).toEqual([...APP_MODULE_IDS])
    expect(DEFAULT_APP_SETTINGS.visibleModules).not.toBe(APP_MODULE_IDS)
  })
})

describe('normalizeVisibleModules', () => {
  it('子集按固定模块顺序排列', () => {
    expect(normalizeVisibleModules(['weather', 'alarms'])).toEqual([
      'alarms',
      'weather'
    ])
  })

  it('过滤未知 id、非字符串值与重复项', () => {
    expect(normalizeVisibleModules(['water', 'water', 'nope', 123])).toEqual([
      'water'
    ])
  })

  it('空数组回退为全部模块', () => {
    expect(normalizeVisibleModules([])).toEqual([...APP_MODULE_IDS])
  })

  it('非数组值回退为全部模块', () => {
    expect(normalizeVisibleModules(null)).toEqual([...APP_MODULE_IDS])
    expect(normalizeVisibleModules('water')).toEqual([...APP_MODULE_IDS])
    expect(normalizeVisibleModules({ 0: 'water' })).toEqual([...APP_MODULE_IDS])
    expect(normalizeVisibleModules(undefined)).toEqual([...APP_MODULE_IDS])
  })

  it('全部为非法项时回退为全部模块', () => {
    expect(normalizeVisibleModules(['nope', 1, null])).toEqual([
      ...APP_MODULE_IDS
    ])
  })
})

describe('normalizeAppSettings.visibleModules', () => {
  it('保留合法子集并补全其它默认字段', () => {
    expect(
      normalizeAppSettings({ theme: 'dark', visibleModules: ['notes'] })
    ).toEqual({
      launchAtLogin: false,
      theme: 'dark',
      visibleModules: ['notes'],
      trayBatteryEnabled: true,
      trayBatteryRefreshSec: 30,
      trayLowBatteryThreshold: 20,
      trayLowBatteryNotify: true,
      globalShortcut: 'CommandOrControl+Shift+Space'
    })
  })

  it('缺少 visibleModules 时回退为全部模块', () => {
    expect(normalizeAppSettings({ theme: 'light' })).toEqual({
      launchAtLogin: false,
      theme: 'light',
      visibleModules: [...APP_MODULE_IDS],
      trayBatteryEnabled: true,
      trayBatteryRefreshSec: 30,
      trayLowBatteryThreshold: 20,
      trayLowBatteryNotify: true,
      globalShortcut: 'CommandOrControl+Shift+Space'
    })
  })

  it('原始值为 undefined 时返回默认设置', () => {
    const normalized = normalizeAppSettings(undefined)
    expect(normalized).toEqual(DEFAULT_APP_SETTINGS)
    expect(normalized.visibleModules).toEqual([...APP_MODULE_IDS])
    expect(normalized.visibleModules).not.toBe(
      DEFAULT_APP_SETTINGS.visibleModules
    )
  })
})

describe('托盘电量设置', () => {
  it('默认开启、30 秒、20% 且通知开启', () => {
    expect(DEFAULT_APP_SETTINGS.trayBatteryEnabled).toBe(true)
    expect(DEFAULT_TRAY_REFRESH_INTERVAL_SEC).toBe(30)
    expect(DEFAULT_TRAY_LOW_BATTERY_THRESHOLD).toBe(20)
    expect(DEFAULT_APP_SETTINGS.trayLowBatteryNotify).toBe(true)
    expect(TRAY_REFRESH_INTERVAL_OPTIONS).toEqual([15, 30, 60, 120])
    expect(TRAY_LOW_BATTERY_OPTIONS).toEqual([10, 20, 30])
  })

  it('保留白名单内的自定义值', () => {
    const settings = normalizeAppSettings({
      trayBatteryEnabled: false,
      trayBatteryRefreshSec: 120,
      trayLowBatteryThreshold: 10,
      trayLowBatteryNotify: false
    })
    expect(settings.trayBatteryEnabled).toBe(false)
    expect(settings.trayBatteryRefreshSec).toBe(120)
    expect(settings.trayLowBatteryThreshold).toBe(10)
    expect(settings.trayLowBatteryNotify).toBe(false)
  })

  it('非白名单档位与错误类型回退默认值', () => {
    const settings = normalizeAppSettings({
      trayBatteryEnabled: 'yes',
      trayBatteryRefreshSec: 45,
      trayLowBatteryThreshold: 25,
      trayLowBatteryNotify: 1
    })
    expect(settings.trayBatteryEnabled).toBe(true)
    expect(settings.trayBatteryRefreshSec).toBe(30)
    expect(settings.trayLowBatteryThreshold).toBe(20)
    expect(settings.trayLowBatteryNotify).toBe(true)
  })

  it('刷新间隔归一化只接受四个档位', () => {
    expect(normalizeTrayRefreshSec(15)).toBe(15)
    expect(normalizeTrayRefreshSec(60)).toBe(60)
    expect(normalizeTrayRefreshSec(120)).toBe(120)
    expect(normalizeTrayRefreshSec(30)).toBe(30)
    expect(normalizeTrayRefreshSec(45)).toBe(30)
    expect(normalizeTrayRefreshSec('60')).toBe(30)
    expect(normalizeTrayRefreshSec(null)).toBe(30)
    expect(normalizeTrayRefreshSec(undefined)).toBe(30)
  })

  it('低电量阈值归一化只接受三个档位', () => {
    expect(normalizeTrayLowBatteryThreshold(10)).toBe(10)
    expect(normalizeTrayLowBatteryThreshold(20)).toBe(20)
    expect(normalizeTrayLowBatteryThreshold(30)).toBe(30)
    expect(normalizeTrayLowBatteryThreshold(25)).toBe(20)
    expect(normalizeTrayLowBatteryThreshold('20')).toBe(20)
    expect(normalizeTrayLowBatteryThreshold({})).toBe(20)
  })
})

describe('全局快捷键设置', () => {
  it('默认值来自 DEFAULT_GLOBAL_SHORTCUT', () => {
    expect(DEFAULT_APP_SETTINGS.globalShortcut).toBe(DEFAULT_GLOBAL_SHORTCUT)
    expect(DEFAULT_GLOBAL_SHORTCUT).toBe('CommandOrControl+Shift+Space')
  })

  it('保留合法自定义值并去除首尾空白', () => {
    expect(
      normalizeAppSettings({ globalShortcut: '  Alt+Shift+K  ' }).globalShortcut
    ).toBe('Alt+Shift+K')
  })

  it('非字符串与空白串回退默认值', () => {
    expect(normalizeAppSettings({ globalShortcut: 42 }).globalShortcut).toBe(
      DEFAULT_GLOBAL_SHORTCUT
    )
    expect(normalizeAppSettings({ globalShortcut: null }).globalShortcut).toBe(
      DEFAULT_GLOBAL_SHORTCUT
    )
    expect(normalizeAppSettings({ globalShortcut: '   ' }).globalShortcut).toBe(
      DEFAULT_GLOBAL_SHORTCUT
    )
  })

  it('超长值截断到 64 字符', () => {
    const normalized = normalizeAppSettings({ globalShortcut: 'A'.repeat(80) })
    expect(normalized.globalShortcut).toBe('A'.repeat(64))
  })
})

describe('normalizeImportStrategy', () => {
  it('默认值为 merge', () => {
    expect(DEFAULT_IMPORT_STRATEGY).toBe('merge')
  })

  it('接受 replace 与 merge', () => {
    expect(normalizeImportStrategy('replace')).toBe('replace')
    expect(normalizeImportStrategy('merge')).toBe('merge')
  })

  it('非法值全部回退为 merge', () => {
    expect(normalizeImportStrategy(null)).toBe('merge')
    expect(normalizeImportStrategy(undefined)).toBe('merge')
    expect(normalizeImportStrategy(42)).toBe('merge')
    expect(normalizeImportStrategy('overwrite')).toBe('merge')
    expect(normalizeImportStrategy({})).toBe('merge')
  })

  it('ImportBackupResult 保持 camelCase 契约', () => {
    const result: ImportBackupResult = {
      canceled: false,
      filePath: '/tmp/source.db',
      backupPath: '/tmp/backup.db',
      strategy: 'merge',
      imported: 3,
      skipped: 1,
      tables: [{ table: 'notes', imported: 3, skipped: 1 }],
      ignoredTables: ['file_index'],
      needsRestart: true,
      error: undefined
    }

    expect(result.filePath).toBe('/tmp/source.db')
    expect(result.backupPath).toBe('/tmp/backup.db')
    expect(result.strategy).toBe('merge')
    expect(result.imported).toBe(3)
    expect(result.skipped).toBe(1)
    expect(result.tables).toEqual([{ table: 'notes', imported: 3, skipped: 1 }])
    expect(result.ignoredTables).toEqual(['file_index'])
    expect(result.needsRestart).toBe(true)
  })
})

describe('数据库导入导出 IPC 契约', () => {
  it('通道名保持稳定', () => {
    expect(SETTINGS_CHANNELS.exportBackup).toBe('settings:export-backup')
    expect(SETTINGS_CHANNELS.importBackup).toBe('settings:import-backup')
    expect(SETTINGS_CHANNELS.transferProgress).toBe(
      'settings:transfer-progress'
    )
    expect(SETTINGS_CHANNELS.restartApp).toBe('settings:restart-app')
    expect(SETTINGS_CHANNELS.open).toBe('settings:open')
  })

  it('normalizeImportStrategy 区分大小写', () => {
    expect(normalizeImportStrategy('REPLACE')).toBe('merge')
    expect(normalizeImportStrategy('Replace')).toBe('merge')
  })
})
