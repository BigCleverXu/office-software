import { describe, expect, it } from 'vitest'
import {
  DEFAULT_GLOBAL_SHORTCUT,
  DOUBLE_TAP_INTERVAL_MS,
  RESERVED_SHORTCUTS,
  buildDoubleTapAccelerator,
  createDoubleTapTracker,
  doubleTapModifierOf,
  formatAcceleratorLabel,
  formatAcceleratorParts,
  isDefaultAccelerator,
  isDoubleTapAccelerator,
  isReservedShortcut,
  keyboardEventToAccelerator,
  normalizeAccelerator,
  trackDoubleTap,
  validateAccelerator,
  type DoubleTapTrackerState,
  type ShortcutKeyEventLike,
  type ShortcutModifier
} from '../../src/shared/shortcuts'

/** 构造键盘事件，未指定的修饰键默认未按下 */
function keyEvent(
  code: string,
  modifiers: Partial<
    Pick<
      ShortcutKeyEventLike,
      'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'
    >
  > = {}
): ShortcutKeyEventLike {
  return {
    code,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...modifiers
  }
}

describe('DEFAULT_GLOBAL_SHORTCUT', () => {
  it('默认为 CommandOrControl+Shift+Space', () => {
    expect(DEFAULT_GLOBAL_SHORTCUT).toBe('CommandOrControl+Shift+Space')
  })

  it('默认值不属于系统保留组合', () => {
    expect(isReservedShortcut(DEFAULT_GLOBAL_SHORTCUT, 'darwin')).toBe(false)
    expect(isReservedShortcut(DEFAULT_GLOBAL_SHORTCUT, 'win32')).toBe(false)
  })
})

describe('keyboardEventToAccelerator', () => {
  it('字母输出大写单字符', () => {
    expect(
      keyboardEventToAccelerator(keyEvent('KeyK', { ctrlKey: true }))
    ).toEqual({ ok: true, accelerator: 'Control+K' })
  })

  it('数字去掉 Digit 前缀', () => {
    expect(
      keyboardEventToAccelerator(keyEvent('Digit1', { ctrlKey: true }))
    ).toEqual({ ok: true, accelerator: 'Control+1' })
  })

  it('F 键保留 F 前缀', () => {
    expect(
      keyboardEventToAccelerator(keyEvent('F5', { altKey: true }))
    ).toEqual({ ok: true, accelerator: 'Alt+F5' })
  })

  it('方向键输出标准 token', () => {
    expect(
      keyboardEventToAccelerator(
        keyEvent('ArrowUp', { ctrlKey: true, shiftKey: true })
      )
    ).toEqual({ ok: true, accelerator: 'Control+Shift+ArrowUp' })
  })

  it('meta 映射为 Super，且修饰键按固定顺序排列', () => {
    expect(
      keyboardEventToAccelerator(keyEvent('KeyK', { metaKey: true }))
    ).toEqual({ ok: true, accelerator: 'Super+K' })
    expect(
      keyboardEventToAccelerator(
        keyEvent('KeyK', {
          ctrlKey: true,
          altKey: true,
          shiftKey: true,
          metaKey: true
        })
      )
    ).toEqual({ ok: true, accelerator: 'Control+Alt+Shift+Super+K' })
  })

  it('Space 等具名键原样输出', () => {
    expect(
      keyboardEventToAccelerator(keyEvent('Space', { altKey: true }))
    ).toEqual({ ok: true, accelerator: 'Alt+Space' })
  })

  it('只按修饰键时提示继续按下主键', () => {
    for (const code of [
      'ControlLeft',
      'ControlRight',
      'AltLeft',
      'AltRight',
      'ShiftLeft',
      'ShiftRight',
      'MetaLeft',
      'MetaRight'
    ]) {
      expect(
        keyboardEventToAccelerator(keyEvent(code, { ctrlKey: true }))
      ).toEqual({
        ok: false,
        reason: 'modifier-only',
        message: '请继续按下主键'
      })
    }
  })

  it('白名单外按键视为不支持', () => {
    for (const code of ['MediaPlayPause', 'Numpad1', 'F25', 'CapsLock']) {
      expect(
        keyboardEventToAccelerator(keyEvent(code, { ctrlKey: true }))
      ).toEqual({
        ok: false,
        reason: 'unsupported-key',
        message: '该按键不支持，请使用字母、数字、F1–F24、方向键或 Space 等'
      })
    }
  })

  it('缺少 Ctrl / Alt / ⌘ 时拒绝录制', () => {
    const message = '快捷键需包含 Ctrl / Alt / ⌘（Win）中至少一个修饰键'
    expect(keyboardEventToAccelerator(keyEvent('KeyQ'))).toEqual({
      ok: false,
      reason: 'missing-primary-modifier',
      message
    })
    expect(
      keyboardEventToAccelerator(keyEvent('KeyQ', { shiftKey: true }))
    ).toEqual({ ok: false, reason: 'missing-primary-modifier', message })
  })
})

describe('normalizeAccelerator', () => {
  it('兼容大小写与别名', () => {
    expect(normalizeAccelerator('ctrl+shift+k', 'win32')).toBe(
      'Control+Shift+K'
    )
    expect(normalizeAccelerator('COMMAND+ALT+SPACE', 'darwin')).toBe(
      'Alt+Super+Space'
    )
    expect(normalizeAccelerator('meta+option+keyk', 'darwin')).toBe(
      'Alt+Super+K'
    )
  })

  it('CommandOrControl 按平台展开', () => {
    expect(normalizeAccelerator('CommandOrControl+Shift+Space', 'darwin')).toBe(
      'Shift+Super+Space'
    )
    expect(normalizeAccelerator('CommandOrControl+Shift+Space', 'win32')).toBe(
      'Control+Shift+Space'
    )
    expect(normalizeAccelerator('cmdorctrl+1', 'win32')).toBe('Control+1')
    expect(normalizeAccelerator('cmDorCtrl+1', 'darwin')).toBe('Super+1')
  })

  it('主键别名规范化', () => {
    expect(normalizeAccelerator('alt+f5', 'win32')).toBe('Alt+F5')
    expect(normalizeAccelerator('ctrl+digit1', 'win32')).toBe('Control+1')
    expect(normalizeAccelerator('ctrl+up', 'win32')).toBe('Control+ArrowUp')
    expect(normalizeAccelerator('alt+pgdn', 'win32')).toBe('Alt+PageDown')
    expect(normalizeAccelerator('ctrl+esc', 'win32')).toBe('Control+Escape')
    expect(normalizeAccelerator('ctrl+return', 'win32')).toBe('Control+Enter')
  })

  it('修饰键顺序固定且去重', () => {
    expect(normalizeAccelerator('super+shift+ctrl+alt+k', 'darwin')).toBe(
      'Control+Alt+Shift+Super+K'
    )
    expect(normalizeAccelerator('shift+shift+k', 'win32')).toBe('Shift+K')
  })

  it('非法输入返回 null', () => {
    expect(normalizeAccelerator('', 'win32')).toBeNull()
    expect(normalizeAccelerator('Control+Shift', 'win32')).toBeNull()
    expect(normalizeAccelerator('ctrl+k+j', 'win32')).toBeNull()
    expect(normalizeAccelerator('ctrl+foo', 'win32')).toBeNull()
    expect(normalizeAccelerator('Control++K', 'win32')).toBeNull()
  })
})

describe('validateAccelerator', () => {
  it('命中系统保留组合', () => {
    expect(validateAccelerator('Super+Space', 'darwin')).toEqual({
      ok: false,
      issue: 'reserved',
      message: '该组合为系统保留快捷键，请更换'
    })
    expect(validateAccelerator('Control+Space', 'darwin')).toEqual({
      ok: false,
      issue: 'reserved',
      message: '该组合为系统保留快捷键，请更换'
    })
    expect(validateAccelerator('Alt+F4', 'win32')).toEqual({
      ok: false,
      issue: 'reserved',
      message: '该组合为系统保留快捷键，请更换'
    })
    expect(validateAccelerator('Super+L', 'win32')).toEqual({
      ok: false,
      issue: 'reserved',
      message: '该组合为系统保留快捷键，请更换'
    })
  })

  it('保留组合比较前先规范化', () => {
    expect(validateAccelerator('cmd+space', 'darwin').issue).toBe('reserved')
    expect(validateAccelerator('alt+f4', 'win32').issue).toBe('reserved')
  })

  it('合法组合通过校验', () => {
    expect(validateAccelerator(DEFAULT_GLOBAL_SHORTCUT, 'darwin')).toEqual({
      ok: true
    })
    expect(validateAccelerator(DEFAULT_GLOBAL_SHORTCUT, 'win32')).toEqual({
      ok: true
    })
    expect(validateAccelerator('Alt+Shift+K', 'win32')).toEqual({ ok: true })
  })

  it('缺少主修饰键与格式无效分别报错', () => {
    expect(validateAccelerator('Shift+K', 'win32')).toEqual({
      ok: false,
      issue: 'missing-primary-modifier',
      message: '快捷键需包含 Ctrl / Alt / ⌘（Win）中至少一个修饰键'
    })
    expect(validateAccelerator('', 'win32')).toEqual({
      ok: false,
      issue: 'invalid-format',
      message: '快捷键格式无效，请重新录制'
    })
  })
})

describe('formatAcceleratorParts', () => {
  it('darwin 使用符号展示', () => {
    expect(formatAcceleratorParts(DEFAULT_GLOBAL_SHORTCUT, 'darwin')).toEqual([
      '⇧',
      '⌘',
      'Space'
    ])
    expect(formatAcceleratorParts('ctrl+alt+shift+cmd+k', 'darwin')).toEqual([
      '⌃',
      '⌥',
      '⇧',
      '⌘',
      'K'
    ])
  })

  it('win32 使用文字展示', () => {
    expect(formatAcceleratorParts(DEFAULT_GLOBAL_SHORTCUT, 'win32')).toEqual([
      'Ctrl',
      'Shift',
      'Space'
    ])
    expect(formatAcceleratorParts('ctrl+alt+shift+meta+k', 'win32')).toEqual([
      'Ctrl',
      'Alt',
      'Shift',
      'Win',
      'K'
    ])
  })

  it('方向键与翻页键使用缩写', () => {
    expect(formatAcceleratorParts('alt+up', 'darwin')).toEqual(['⌥', '↑'])
    expect(formatAcceleratorParts('ctrl+down', 'win32')).toEqual([
      'Ctrl',
      '↓'
    ])
    expect(formatAcceleratorParts('ctrl+pagedown', 'win32')).toEqual([
      'Ctrl',
      'PgDn'
    ])
    expect(formatAcceleratorParts('alt+pageup', 'darwin')).toEqual([
      '⌥',
      'PgUp'
    ])
  })

  it('darwin 的 Enter / Tab / Backspace 使用符号', () => {
    expect(formatAcceleratorParts('ctrl+enter', 'darwin')).toEqual(['⌃', '↩'])
    expect(formatAcceleratorParts('ctrl+tab', 'win32')).toEqual([
      'Ctrl',
      'Tab'
    ])
    expect(formatAcceleratorParts('ctrl+backspace', 'darwin')).toEqual([
      '⌃',
      '⌫'
    ])
  })

  it('无法规范化时回退原始字符串', () => {
    expect(formatAcceleratorParts('not a shortcut', 'win32')).toEqual([
      'not a shortcut'
    ])
    expect(formatAcceleratorLabel('not a shortcut', 'win32')).toBe(
      'not a shortcut'
    )
  })

  it('label 用空格连接片段', () => {
    expect(formatAcceleratorLabel(DEFAULT_GLOBAL_SHORTCUT, 'darwin')).toBe(
      '⇧ ⌘ Space'
    )
    expect(formatAcceleratorLabel(DEFAULT_GLOBAL_SHORTCUT, 'win32')).toBe(
      'Ctrl Shift Space'
    )
  })
})

describe('isDefaultAccelerator', () => {
  it('识别默认值及其等价写法', () => {
    expect(isDefaultAccelerator(DEFAULT_GLOBAL_SHORTCUT, 'darwin')).toBe(true)
    expect(isDefaultAccelerator(DEFAULT_GLOBAL_SHORTCUT, 'win32')).toBe(true)
    // Rust 侧规范化后的形态：修饰键顺序不同、token 小写。
    expect(isDefaultAccelerator('shift+super+space', 'darwin')).toBe(true)
    expect(isDefaultAccelerator('shift+ctrl+space', 'win32')).toBe(true)
    // 真实注册日志中的形态：主键首字母大写（shift+super+Space）。
    expect(isDefaultAccelerator('shift+super+Space', 'darwin')).toBe(true)
    expect(formatAcceleratorParts('shift+super+Space', 'darwin')).toEqual([
      '⇧',
      '⌘',
      'Space'
    ])
  })

  it('其它组合与非法规格返回 false', () => {
    expect(isDefaultAccelerator('alt+k', 'win32')).toBe(false)
    expect(isDefaultAccelerator('Super+Space', 'darwin')).toBe(false)
    expect(isDefaultAccelerator('', 'win32')).toBe(false)
  })
})

describe('RESERVED_SHORTCUTS', () => {
  it('按平台提供保留组合清单', () => {
    expect(RESERVED_SHORTCUTS.darwin).toContain('Super+Space')
    expect(RESERVED_SHORTCUTS.darwin).toContain('Control+Space')
    expect(RESERVED_SHORTCUTS.win32).toContain('Alt+F4')
    expect(RESERVED_SHORTCUTS.win32).toContain('Super+L')
  })

  it('保留组合自身可被识别', () => {
    for (const accelerator of RESERVED_SHORTCUTS.darwin) {
      expect(isReservedShortcut(accelerator, 'darwin')).toBe(true)
    }
    for (const accelerator of RESERVED_SHORTCUTS.win32) {
      expect(isReservedShortcut(accelerator, 'win32')).toBe(true)
    }
  })
})

describe('DOUBLE_TAP_INTERVAL_MS', () => {
  it('判定窗口为 400ms', () => {
    expect(DOUBLE_TAP_INTERVAL_MS).toBe(400)
  })
})

describe('normalizeAccelerator 连按绑定', () => {
  it('规范化 DoubleTap+修饰键', () => {
    expect(normalizeAccelerator('DoubleTap+Control', 'darwin')).toBe(
      'DoubleTap+Control'
    )
    expect(normalizeAccelerator('doubletap+ctrl', 'win32')).toBe(
      'DoubleTap+Control'
    )
    expect(normalizeAccelerator('DoubleTap+win', 'win32')).toBe(
      'DoubleTap+Super'
    )
    expect(normalizeAccelerator('DoubleTap+cmd', 'darwin')).toBe(
      'DoubleTap+Super'
    )
    expect(normalizeAccelerator('doubletap+option', 'darwin')).toBe(
      'DoubleTap+Alt'
    )
    expect(normalizeAccelerator('DoubleTap+shift', 'win32')).toBe(
      'DoubleTap+Shift'
    )
  })

  it('前缀大小写不敏感且允许首尾空白', () => {
    expect(normalizeAccelerator('  DoubleTap+Control  ', 'darwin')).toBe(
      'DoubleTap+Control'
    )
    expect(normalizeAccelerator('dOuBlEtAp+cOnTrOl', 'darwin')).toBe(
      'DoubleTap+Control'
    )
    expect(normalizeAccelerator('\tdoubletap+super\n', 'darwin')).toBe(
      'DoubleTap+Super'
    )
  })

  it('非法连按绑定返回 null', () => {
    expect(normalizeAccelerator('DoubleTap+Space', 'darwin')).toBeNull()
    expect(normalizeAccelerator('DoubleTap+F5', 'win32')).toBeNull()
    expect(normalizeAccelerator('DoubleTap+', 'win32')).toBeNull()
    expect(normalizeAccelerator('DoubleTap+Control+Shift', 'win32')).toBeNull()
    expect(normalizeAccelerator('DoubleTap', 'win32')).toBeNull()
    expect(normalizeAccelerator('DoubleTap+KeyK', 'win32')).toBeNull()
  })

  it('不影响普通组合键解析', () => {
    expect(normalizeAccelerator('Control+Shift+Space', 'win32')).toBe(
      'Control+Shift+Space'
    )
  })
})

describe('validateAccelerator 连按绑定', () => {
  it('合法连按绑定直接通过', () => {
    expect(validateAccelerator('DoubleTap+Control', 'darwin')).toEqual({
      ok: true
    })
    expect(validateAccelerator('doubletap+alt', 'win32')).toEqual({ ok: true })
    expect(validateAccelerator('DoubleTap+Shift', 'win32')).toEqual({
      ok: true
    })
    expect(validateAccelerator('DoubleTap+Super', 'darwin')).toEqual({
      ok: true
    })
  })

  it('非修饰键返回 invalid-format', () => {
    expect(validateAccelerator('DoubleTap+Space', 'darwin')).toEqual({
      ok: false,
      issue: 'invalid-format',
      message: '快捷键格式无效，请重新录制'
    })
    expect(validateAccelerator('DoubleTap+F5', 'win32')).toEqual({
      ok: false,
      issue: 'invalid-format',
      message: '快捷键格式无效，请重新录制'
    })
  })

  it('连按绑定不做系统保留组合判定', () => {
    // Super+Space / Control+Space 在 darwin 属保留组合，连按则不受影响
    expect(validateAccelerator('DoubleTap+Super', 'darwin')).toEqual({
      ok: true
    })
    expect(validateAccelerator('DoubleTap+Control', 'darwin')).toEqual({
      ok: true
    })
    expect(validateAccelerator('DoubleTap+Alt', 'win32')).toEqual({ ok: true })
  })
})

describe('formatAcceleratorParts 连按绑定', () => {
  it('darwin 用符号展示修饰键', () => {
    expect(formatAcceleratorParts('DoubleTap+Control', 'darwin')).toEqual([
      '连按两次',
      '⌃'
    ])
    expect(formatAcceleratorParts('doubletap+alt', 'darwin')).toEqual([
      '连按两次',
      '⌥'
    ])
    expect(formatAcceleratorParts('DoubleTap+Shift', 'darwin')).toEqual([
      '连按两次',
      '⇧'
    ])
    expect(formatAcceleratorParts('DoubleTap+Super', 'darwin')).toEqual([
      '连按两次',
      '⌘'
    ])
  })

  it('win32 用文字展示修饰键', () => {
    expect(formatAcceleratorParts('DoubleTap+Control', 'win32')).toEqual([
      '连按两次',
      'Ctrl'
    ])
    expect(formatAcceleratorParts('DoubleTap+win', 'win32')).toEqual([
      '连按两次',
      'Win'
    ])
  })

  it('label 用空格连接片段', () => {
    expect(formatAcceleratorLabel('DoubleTap+Control', 'darwin')).toBe(
      '连按两次 ⌃'
    )
    expect(formatAcceleratorLabel('DoubleTap+Control', 'win32')).toBe(
      '连按两次 Ctrl'
    )
  })
})

describe('连按绑定辅助函数', () => {
  it('isDoubleTapAccelerator 判定合法与非法', () => {
    expect(isDoubleTapAccelerator('DoubleTap+Control')).toBe(true)
    expect(isDoubleTapAccelerator('  doubletap+ctrl ')).toBe(true)
    expect(isDoubleTapAccelerator('DoubleTap+Space')).toBe(false)
    expect(isDoubleTapAccelerator('Control+K')).toBe(false)
    expect(isDoubleTapAccelerator('')).toBe(false)
  })

  it('doubleTapModifierOf 取出修饰键', () => {
    expect(doubleTapModifierOf('DoubleTap+Control')).toBe('Control')
    expect(doubleTapModifierOf('doubletap+option')).toBe('Alt')
    expect(doubleTapModifierOf('DoubleTap+win')).toBe('Super')
    expect(doubleTapModifierOf('DoubleTap+Space')).toBeNull()
    expect(doubleTapModifierOf('Control+K')).toBeNull()
  })

  it('buildDoubleTapAccelerator 构造规范绑定', () => {
    const modifiers: ShortcutModifier[] = ['Control', 'Alt', 'Shift', 'Super']
    for (const modifier of modifiers) {
      expect(buildDoubleTapAccelerator(modifier)).toBe(`DoubleTap+${modifier}`)
      expect(doubleTapModifierOf(buildDoubleTapAccelerator(modifier))).toBe(
        modifier
      )
    }
  })
})

describe('isDefaultAccelerator 连按绑定', () => {
  it('连按绑定恒不为默认值', () => {
    expect(isDefaultAccelerator('DoubleTap+Super', 'darwin')).toBe(false)
    expect(isDefaultAccelerator('DoubleTap+Control', 'win32')).toBe(false)
    expect(isDefaultAccelerator('doubletap+shift', 'darwin')).toBe(false)
  })
})

/** 依次把事件喂给跟踪器，返回最后一次结果，便于断言 */
function feed(
  events: readonly {
    modifier: ShortcutModifier | null
    pressed: boolean
    at: number
  }[]
): { state: DoubleTapTrackerState; captured: string | null; hits: string[] } {
  let state = createDoubleTapTracker()
  let captured: string | null = null
  const hits: string[] = []
  for (const event of events) {
    const result = trackDoubleTap(state, event)
    state = result.state
    captured = result.captured
    if (result.captured) hits.push(result.captured)
  }
  return { state, captured, hits }
}

describe('trackDoubleTap', () => {
  it('初始状态为空', () => {
    expect(createDoubleTapTracker()).toEqual({
      lastModifier: null,
      lastPressedAt: 0,
      released: false
    })
  })

  it('窗口内同键两次且中间松开时命中', () => {
    const { hits, state, captured } = feed([
      { modifier: 'Control', pressed: true, at: 0 },
      { modifier: 'Control', pressed: false, at: 80 },
      { modifier: 'Control', pressed: true, at: 200 }
    ])
    expect(hits).toEqual(['DoubleTap+Control'])
    expect(captured).toBe('DoubleTap+Control')
    expect(state).toEqual(createDoubleTapTracker())
  })

  it('间隔恰好 400ms 命中、超过 400ms 不命中', () => {
    expect(
      feed([
        { modifier: 'Alt', pressed: true, at: 0 },
        { modifier: 'Alt', pressed: false, at: 10 },
        { modifier: 'Alt', pressed: true, at: 400 }
      ]).captured
    ).toBe('DoubleTap+Alt')

    const slow = feed([
      { modifier: 'Alt', pressed: true, at: 0 },
      { modifier: 'Alt', pressed: false, at: 10 },
      { modifier: 'Alt', pressed: true, at: 401 }
    ])
    expect(slow.captured).toBeNull()
    // 超时视为新的第一次按下
    expect(slow.state).toEqual({
      lastModifier: 'Alt',
      lastPressedAt: 401,
      released: false
    })
  })

  it('未松开（长按 / 自动重复）不命中且不重置', () => {
    const first = trackDoubleTap(createDoubleTapTracker(), {
      modifier: 'Shift',
      pressed: true,
      at: 0
    })
    const second = trackDoubleTap(first.state, {
      modifier: 'Shift',
      pressed: true,
      at: 100
    })
    expect(second.captured).toBeNull()
    expect(second.state).toEqual({
      lastModifier: 'Shift',
      lastPressedAt: 0,
      released: false
    })
    // 松开后再按仍可命中
    const released = trackDoubleTap(second.state, {
      modifier: 'Shift',
      pressed: false,
      at: 150
    })
    const hit = trackDoubleTap(released.state, {
      modifier: 'Shift',
      pressed: true,
      at: 200
    })
    expect(hit.captured).toBe('DoubleTap+Shift')
  })

  it('不同修饰键不命中', () => {
    const { captured, state } = feed([
      { modifier: 'Control', pressed: true, at: 0 },
      { modifier: 'Control', pressed: false, at: 50 },
      { modifier: 'Alt', pressed: true, at: 100 }
    ])
    expect(captured).toBeNull()
    expect(state).toEqual({
      lastModifier: 'Alt',
      lastPressedAt: 100,
      released: false
    })
  })

  it('非修饰键事件重置状态', () => {
    const reset = feed([
      { modifier: 'Control', pressed: true, at: 0 },
      { modifier: 'Control', pressed: false, at: 50 },
      { modifier: null, pressed: true, at: 100 }
    ])
    expect(reset.captured).toBeNull()
    expect(reset.state).toEqual(createDoubleTapTracker())

    const after = feed([
      { modifier: 'Control', pressed: true, at: 0 },
      { modifier: 'Control', pressed: false, at: 50 },
      { modifier: null, pressed: true, at: 100 },
      { modifier: 'Control', pressed: true, at: 150 }
    ])
    expect(after.captured).toBeNull()
  })

  it('仅松开事件不命中且不改写状态', () => {
    const initial = createDoubleTapTracker()
    const result = trackDoubleTap(initial, {
      modifier: 'Control',
      pressed: false,
      at: 100
    })
    expect(result.captured).toBeNull()
    expect(result.state).toEqual(createDoubleTapTracker())

    // 松开不同修饰键时状态不变
    const tracking = trackDoubleTap(createDoubleTapTracker(), {
      modifier: 'Control',
      pressed: true,
      at: 0
    }).state
    const other = trackDoubleTap(tracking, {
      modifier: 'Alt',
      pressed: false,
      at: 20
    })
    expect(other.state).toEqual(tracking)
  })
})
