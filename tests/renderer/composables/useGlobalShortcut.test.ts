import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEFAULT_GLOBAL_SHORTCUT,
  normalizeAccelerator
} from '../../../src/shared/shortcuts'
import type { ShortcutStatus } from '../../../src/shared/shortcuts'
import {
  resetGlobalShortcutForTests,
  useGlobalShortcut
} from '../../../src/renderer/src/composables/useGlobalShortcut'

/** 默认快捷键在 macOS 下的规范化结果，作为后端返回值的期望 */
const DEFAULT_NORMALIZED =
  normalizeAccelerator(DEFAULT_GLOBAL_SHORTCUT, 'darwin') ?? ''

/** 模拟的快捷键命令，用例内按需覆写返回值 */
const getApi = vi.fn<() => Promise<ShortcutStatus>>()
const applyApi = vi.fn<(accelerator: string) => Promise<ShortcutStatus>>()
const resetApi = vi.fn<() => Promise<ShortcutStatus>>()
const beginRecordingApi = vi.fn<() => Promise<void>>()
const cancelRecordingApi = vi.fn<() => Promise<ShortcutStatus>>()
const openAccessibilitySettingsApi = vi.fn<() => Promise<void>>()
const recheckPermissionApi = vi.fn<() => Promise<ShortcutStatus>>()

/** 构造后端状态，未指定字段取默认值 */
function makeStatus(patch: Partial<ShortcutStatus> = {}): ShortcutStatus {
  const defaults: ShortcutStatus = {
    accelerator: DEFAULT_NORMALIZED,
    registered: true,
    recording: false,
    error: null,
    mode: 'combo',
    permissionRequired: false,
    permissionGranted: true
  }
  return { ...defaults, ...patch }
}

/** 模拟桥接层暴露的 shortcuts API */
function stubShortcutApi(): void {
  vi.stubGlobal('window', {
    api: {
      shortcuts: {
        get: getApi,
        apply: applyApi,
        reset: resetApi,
        beginRecording: beginRecordingApi,
        cancelRecording: cancelRecordingApi,
        openAccessibilitySettings: openAccessibilitySettingsApi,
        recheckPermission: recheckPermissionApi
      }
    }
  })
}

/** 冲刷微任务，让加载与命令 Promise 落地 */
async function flush(): Promise<void> {
  await new Promise<void>((resolve) => setTimeout(resolve, 0))
}

beforeEach(() => {
  getApi.mockReset()
  getApi.mockResolvedValue(makeStatus())
  applyApi.mockReset()
  applyApi.mockResolvedValue(makeStatus())
  resetApi.mockReset()
  resetApi.mockResolvedValue(makeStatus())
  beginRecordingApi.mockReset()
  beginRecordingApi.mockResolvedValue(undefined)
  cancelRecordingApi.mockReset()
  cancelRecordingApi.mockResolvedValue(makeStatus())
  openAccessibilitySettingsApi.mockReset()
  openAccessibilitySettingsApi.mockResolvedValue(undefined)
  recheckPermissionApi.mockReset()
  recheckPermissionApi.mockResolvedValue(makeStatus())
  resetGlobalShortcutForTests()
  stubShortcutApi()
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('useGlobalShortcut 加载', () => {
  it('首次调用自动加载状态', async () => {
    const shortcut = useGlobalShortcut()

    expect(shortcut.loading.value).toBe(true)
    await flush()

    expect(shortcut.loading.value).toBe(false)
    expect(shortcut.error.value).toBe('')
    expect(shortcut.status.value).toEqual(makeStatus())
  })

  it('多次调用只请求一次', async () => {
    useGlobalShortcut()
    await flush()

    useGlobalShortcut()
    await flush()

    expect(getApi).toHaveBeenCalledTimes(1)
  })
})

describe('useGlobalShortcut 应用与重置', () => {
  it('apply 成功写入新状态并返回 true', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    const next = makeStatus({ accelerator: 'Control+Alt+K' })
    applyApi.mockResolvedValue(next)

    await expect(shortcut.apply('Control+Alt+K')).resolves.toBe(true)

    expect(applyApi).toHaveBeenCalledWith('Control+Alt+K')
    expect(shortcut.status.value).toEqual(next)
    expect(shortcut.error.value).toBe('')
    expect(shortcut.applying.value).toBe(false)
  })

  it('apply 失败返回 false、写入后端文案并保留旧状态', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    const before = shortcut.status.value

    applyApi.mockRejectedValue(
      new Error('该快捷键已被系统或其他应用占用，请更换组合')
    )

    await expect(shortcut.apply('Control+Alt+K')).resolves.toBe(false)

    expect(shortcut.error.value).toBe(
      '该快捷键已被系统或其他应用占用，请更换组合'
    )
    expect(shortcut.status.value).toBe(before)
    expect(shortcut.applying.value).toBe(false)
  })

  it('apply 失败且异常为空字符串时回退默认提示', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    applyApi.mockRejectedValue('')

    await expect(shortcut.apply('Control+Alt+K')).resolves.toBe(false)

    expect(shortcut.error.value).toBe('快捷键设置失败，请重试')
  })

  it('reset 成功写入默认规范化值', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    shortcut.status.value = makeStatus({ accelerator: 'Control+Alt+K' })

    const next = makeStatus({ accelerator: DEFAULT_NORMALIZED })
    resetApi.mockResolvedValue(next)

    await expect(shortcut.reset()).resolves.toBe(true)

    expect(resetApi).toHaveBeenCalledTimes(1)
    expect(shortcut.status.value?.accelerator).toBe(DEFAULT_NORMALIZED)
    expect(shortcut.error.value).toBe('')
  })
})

describe('useGlobalShortcut 录制', () => {
  it('beginRecording 成功返回 true 且不产生错误', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    await expect(shortcut.beginRecording()).resolves.toBe(true)

    expect(beginRecordingApi).toHaveBeenCalledTimes(1)
    expect(shortcut.error.value).toBe('')
  })

  it('beginRecording 失败返回 false 并写入后端文案', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    beginRecordingApi.mockRejectedValue('无法暂停当前快捷键')

    await expect(shortcut.beginRecording()).resolves.toBe(false)

    expect(shortcut.error.value).toBe('无法暂停当前快捷键')
  })

  it('cancelRecording 成功后状态恢复为已注册', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    shortcut.status.value = makeStatus({
      registered: false,
      recording: true,
      error: null
    })

    cancelRecordingApi.mockResolvedValue(
      makeStatus({ registered: true, recording: false, error: null })
    )

    await shortcut.cancelRecording()

    expect(cancelRecordingApi).toHaveBeenCalledTimes(1)
    expect(shortcut.status.value).toEqual(
      makeStatus({ registered: true, recording: false, error: null })
    )
    expect(shortcut.error.value).toBe('')
  })

  it('cancelRecording 失败时写入错误文案并保留旧状态', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    const before = shortcut.status.value

    cancelRecordingApi.mockRejectedValue(new Error('恢复快捷键失败'))

    await shortcut.cancelRecording()

    expect(shortcut.error.value).toBe('恢复快捷键失败')
    expect(shortcut.status.value).toBe(before)
  })
})

describe('useGlobalShortcut 权限', () => {
  it('recheckPermission 成功刷新状态并返回 true', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    const next = makeStatus({
      accelerator: 'DoubleTap+Control',
      mode: 'doubleTap',
      permissionRequired: true,
      permissionGranted: true,
      registered: true
    })
    recheckPermissionApi.mockResolvedValue(next)

    await expect(shortcut.recheckPermission()).resolves.toBe(true)

    expect(recheckPermissionApi).toHaveBeenCalledTimes(1)
    expect(shortcut.status.value).toEqual(next)
    expect(shortcut.error.value).toBe('')
    expect(shortcut.checkingPermission.value).toBe(false)
  })

  it('recheckPermission 失败返回 false 并写入兜底文案', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    const before = shortcut.status.value

    recheckPermissionApi.mockRejectedValue(new Error(''))

    await expect(shortcut.recheckPermission()).resolves.toBe(false)

    expect(shortcut.error.value).toBe('重新检测权限失败，请重试')
    expect(shortcut.status.value).toBe(before)
    expect(shortcut.checkingPermission.value).toBe(false)
  })

  it('openAccessibilitySettings 失败写入指定文案并保留状态', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    const before = shortcut.status.value

    openAccessibilitySettingsApi.mockRejectedValue(new Error(''))

    await shortcut.openAccessibilitySettings()

    expect(openAccessibilitySettingsApi).toHaveBeenCalledTimes(1)
    expect(shortcut.error.value).toBe(
      '打开系统设置失败，请手动前往「隐私与安全性 → 辅助功能」'
    )
    expect(shortcut.status.value).toBe(before)
  })

  it('openAccessibilitySettings 成功不产生错误', async () => {
    const shortcut = useGlobalShortcut()
    await flush()

    await shortcut.openAccessibilitySettings()

    expect(openAccessibilitySettingsApi).toHaveBeenCalledTimes(1)
    expect(shortcut.error.value).toBe('')
  })

  it('resetGlobalShortcutForTests 重置 checkingPermission', async () => {
    const shortcut = useGlobalShortcut()
    await flush()
    shortcut.checkingPermission.value = true

    resetGlobalShortcutForTests()

    expect(shortcut.checkingPermission.value).toBe(false)
  })
})
