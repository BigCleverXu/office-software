// 全局快捷键共享契约：accelerator 解析 / 校验 / 展示纯函数
// 采用 Tauri 官方 global-hotkey 插件支持的解析语法，主进程与渲染层共用

/** 默认唤起主窗口的快捷键 */
export const DEFAULT_GLOBAL_SHORTCUT = 'CommandOrControl+Shift+Space'

/** 规范化的修饰键 */
export type ShortcutModifier = 'Control' | 'Alt' | 'Shift' | 'Super'

/** 录制按键失败的原因 */
export type ShortcutCaptureIssue =
  | 'modifier-only'
  | 'unsupported-key'
  | 'missing-primary-modifier'

/** 录制按键的结果 */
export type ShortcutCaptureResult =
  | { ok: true; accelerator: string }
  | { ok: false; reason: ShortcutCaptureIssue; message: string }

/** 快捷键校验问题 */
export type ShortcutIssue =
  | 'invalid-format'
  | 'missing-primary-modifier'
  | 'unsupported-key'
  | 'reserved'

/** 快捷键校验结果 */
export interface ShortcutValidationResult {
  ok: boolean
  issue?: ShortcutIssue
  message?: string
}

/** 与 KeyboardEvent 对齐的最小结构，便于测试注入 */
export interface ShortcutKeyEventLike {
  code: string
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
  metaKey: boolean
}

/** 修饰键规范化顺序：固定为 Control → Alt → Shift → Super */
const MODIFIER_ORDER: readonly ShortcutModifier[] = [
  'Control',
  'Alt',
  'Shift',
  'Super'
]

/** 修饰键别名 → 规范化修饰键（commandorcontrol 需按平台展开，单独处理） */
const MODIFIER_ALIASES: Record<string, ShortcutModifier> = {
  ctrl: 'Control',
  control: 'Control',
  alt: 'Alt',
  option: 'Alt',
  shift: 'Shift',
  super: 'Super',
  cmd: 'Super',
  command: 'Super',
  meta: 'Super'
}

/** 需要按平台展开的修饰键别名 */
const COMMAND_OR_CONTROL_ALIASES: readonly string[] = [
  'commandorcontrol',
  'cmdorctrl'
]

/** 连按两次的判定窗口（毫秒），前后端保持一致 */
export const DOUBLE_TAP_INTERVAL_MS = 400

/** 连按两次绑定的前缀 token */
const DOUBLE_TAP_PREFIX = 'DoubleTap'

/** 连按两次绑定的修饰键别名 → 规范化修饰键（额外支持 win） */
const DOUBLE_TAP_MODIFIER_ALIASES: Record<string, ShortcutModifier> = {
  ...MODIFIER_ALIASES,
  win: 'Super'
}

/** 具名主键别名 → 规范化 token */
const NAMED_KEYS: Record<string, string> = {
  space: 'Space',
  enter: 'Enter',
  return: 'Enter',
  tab: 'Tab',
  backspace: 'Backspace',
  delete: 'Delete',
  del: 'Delete',
  insert: 'Insert',
  ins: 'Insert',
  home: 'Home',
  end: 'End',
  pageup: 'PageUp',
  pgup: 'PageUp',
  pagedown: 'PageDown',
  pgdn: 'PageDown',
  up: 'ArrowUp',
  arrowup: 'ArrowUp',
  down: 'ArrowDown',
  arrowdown: 'ArrowDown',
  left: 'ArrowLeft',
  arrowleft: 'ArrowLeft',
  right: 'ArrowRight',
  arrowright: 'ArrowRight',
  escape: 'Escape',
  esc: 'Escape'
}

/** 只按下修饰键时的键位 code */
const MODIFIER_KEY_CODES: readonly string[] = [
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'ShiftLeft',
  'ShiftRight',
  'MetaLeft',
  'MetaRight'
]

/** 录制白名单内、可原样输出的主键 code */
const WHITELISTED_KEY_CODES: readonly string[] = [
  'Space',
  'Enter',
  'Tab',
  'Backspace',
  'Delete',
  'Insert',
  'Home',
  'End',
  'PageUp',
  'PageDown',
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight'
]

/** 系统保留快捷键（按平台区分） */
export const RESERVED_SHORTCUTS: Record<'darwin' | 'win32', readonly string[]> =
  {
    darwin: [
      'Super+Space',
      'Control+Space',
      'Super+Tab',
      'Super+Q',
      'Super+W',
      'Super+H',
      'Super+M',
      'Super+Alt+Escape',
      'Super+Control+Q',
      'Super+Shift+Q'
    ],
    win32: [
      'Alt+F4',
      'Alt+Tab',
      'Control+Escape',
      'Control+Alt+Delete',
      'Control+Shift+Escape',
      'Super+L',
      'Super+D',
      'Super+E',
      'Super+Tab',
      'Super+Space',
      'Control+Space'
    ]
  }

/** 是否为 macOS */
function isDarwin(platform: string): boolean {
  return platform === 'darwin'
}

/** 按平台取出保留组合清单 */
function reservedListFor(platform: string): readonly string[] {
  return isDarwin(platform) ? RESERVED_SHORTCUTS.darwin : RESERVED_SHORTCUTS.win32
}

/** 把单个主键 token（任意大小写 / 别名）规范化为标准 token，失败返回 null */
function normalizePrimaryToken(token: string): string | null {
  const lower = token.toLowerCase()
  const named = NAMED_KEYS[lower]
  if (named) return named
  if (/^[a-z]$/.test(lower)) return lower.toUpperCase()
  const keyCode = /^key([a-z])$/.exec(lower)
  if (keyCode) return keyCode[1].toUpperCase()
  if (/^[0-9]$/.test(lower)) return lower
  const digitCode = /^digit([0-9])$/.exec(lower)
  if (digitCode) return digitCode[1]
  const functionKey = /^f([1-9]|1[0-9]|2[0-4])$/.exec(lower)
  if (functionKey) return `F${functionKey[1]}`
  return null
}

/** 把主键 token 拼进快捷键字符串 */
function joinAccelerator(
  modifiers: readonly ShortcutModifier[],
  primary: string
): string {
  return [...modifiers, primary].join('+')
}

/** 从 KeyboardEvent.code 映射到规范主键 token，白名单外返回 null */
function codeToPrimaryToken(code: string): string | null {
  const letter = /^Key([A-Z])$/.exec(code)
  if (letter) return letter[1]
  const digit = /^Digit([0-9])$/.exec(code)
  if (digit) return digit[1]
  const functionKey = /^F([1-9]|1[0-9]|2[0-4])$/.exec(code)
  if (functionKey) return code
  return WHITELISTED_KEY_CODES.includes(code) ? code : null
}

/**
 * 把键盘事件转换为 accelerator：基于 event.code 白名单取值，
 * 字母输出 K 形式、数字输出 1 形式、其余输出标准 token。
 * 只按修饰键、白名单外主键、缺少 Ctrl / Alt / ⌘ 时返回失败原因。
 */
export function keyboardEventToAccelerator(
  event: ShortcutKeyEventLike
): ShortcutCaptureResult {
  if (MODIFIER_KEY_CODES.includes(event.code)) {
    return { ok: false, reason: 'modifier-only', message: '请继续按下主键' }
  }
  const primary = codeToPrimaryToken(event.code)
  if (!primary) {
    return {
      ok: false,
      reason: 'unsupported-key',
      message: '该按键不支持，请使用字母、数字、F1–F24、方向键或 Space 等'
    }
  }
  if (!event.ctrlKey && !event.altKey && !event.metaKey) {
    return {
      ok: false,
      reason: 'missing-primary-modifier',
      message: '快捷键需包含 Ctrl / Alt / ⌘（Win）中至少一个修饰键'
    }
  }
  const pressed = new Set<ShortcutModifier>()
  if (event.ctrlKey) pressed.add('Control')
  if (event.altKey) pressed.add('Alt')
  if (event.shiftKey) pressed.add('Shift')
  if (event.metaKey) pressed.add('Super')
  const modifiers = MODIFIER_ORDER.filter((modifier) => pressed.has(modifier))
  return { ok: true, accelerator: joinAccelerator(modifiers, primary) }
}

/** 首个 token 是否为 DoubleTap 前缀（大小写不敏感，允许首尾空白） */
function hasDoubleTapPrefix(accelerator: string): boolean {
  const first = accelerator.trim().split('+')[0]
  return first.trim().toLowerCase() === DOUBLE_TAP_PREFIX.toLowerCase()
}

/**
 * 规范化连按绑定：要求恰好两段 DoubleTap+<修饰键>，修饰键按别名归一。
 * 修饰键缺失、多段、非修饰键均返回 null。
 */
function normalizeDoubleTapAccelerator(accelerator: string): string | null {
  const parts = accelerator.trim().split('+')
  if (parts.length !== 2) return null
  const prefix = parts[0].trim().toLowerCase()
  const modifierToken = parts[1].trim().toLowerCase()
  if (prefix !== DOUBLE_TAP_PREFIX.toLowerCase()) return null
  if (modifierToken.length === 0) return null
  const modifier = DOUBLE_TAP_MODIFIER_ALIASES[modifierToken]
  if (!modifier) return null
  return `${DOUBLE_TAP_PREFIX}+${modifier}`
}

/** 是否为连按两次绑定（合法且带 DoubleTap+ 前缀） */
export function isDoubleTapAccelerator(accelerator: string): boolean {
  if (typeof accelerator !== 'string') return false
  return normalizeDoubleTapAccelerator(accelerator) !== null
}

/** 取连按绑定中的修饰键，非法返回 null */
export function doubleTapModifierOf(
  accelerator: string
): ShortcutModifier | null {
  if (typeof accelerator !== 'string') return null
  const normalized = normalizeDoubleTapAccelerator(accelerator)
  if (!normalized) return null
  return normalized.split('+')[1] as ShortcutModifier
}

/** 构造规范化连按绑定，如 buildDoubleTapAccelerator('Control') => 'DoubleTap+Control' */
export function buildDoubleTapAccelerator(modifier: ShortcutModifier): string {
  return `${DOUBLE_TAP_PREFIX}+${modifier}`
}

/**
 * 规范化 accelerator：接受任意大小写与常见别名，按固定顺序拼接修饰键与主键。
 * DoubleTap+<修饰键> 视为连按两次绑定并单独规范化。
 * 空串、未知 token、没有主键、超过一个主键均返回 null。
 */
export function normalizeAccelerator(
  accelerator: string,
  platform: string
): string | null {
  if (typeof accelerator !== 'string') return null
  if (hasDoubleTapPrefix(accelerator)) {
    return normalizeDoubleTapAccelerator(accelerator)
  }
  const parts = accelerator.split('+')
  const pressed = new Set<ShortcutModifier>()
  let primary: string | null = null
  for (const part of parts) {
    const token = part.trim()
    if (token.length === 0) return null
    const lower = token.toLowerCase()
    if (COMMAND_OR_CONTROL_ALIASES.includes(lower)) {
      pressed.add(isDarwin(platform) ? 'Super' : 'Control')
      continue
    }
    const modifier = MODIFIER_ALIASES[lower]
    if (modifier) {
      pressed.add(modifier)
      continue
    }
    const key = normalizePrimaryToken(token)
    if (!key || primary !== null) return null
    primary = key
  }
  if (primary === null) return null
  const modifiers = MODIFIER_ORDER.filter((modifier) => pressed.has(modifier))
  return joinAccelerator(modifiers, primary)
}

/** 是否为系统保留组合（比较前双方都先规范化） */
export function isReservedShortcut(
  accelerator: string,
  platform: string
): boolean {
  const normalized = normalizeAccelerator(accelerator, platform)
  if (!normalized) return false
  return reservedListFor(platform).some(
    (reserved) => normalizeAccelerator(reserved, platform) === normalized
  )
}

/**
 * 校验 accelerator：无法规范化 → invalid-format，合法连按绑定直接通过，
 * 缺少 Control / Alt / Super → missing-primary-modifier，
 * 命中系统保留组合 → reserved，否则通过。
 */
export function validateAccelerator(
  accelerator: string,
  platform: string
): ShortcutValidationResult {
  const normalized = normalizeAccelerator(accelerator, platform)
  if (!normalized) {
    return {
      ok: false,
      issue: 'invalid-format',
      message: '快捷键格式无效，请重新录制'
    }
  }
  // 连按两次是独立语义，不做系统保留组合与主修饰键校验
  if (doubleTapModifierOf(normalized) !== null) return { ok: true }
  const tokens = normalized.split('+')
  const hasPrimaryModifier = tokens.some(
    (token) => token === 'Control' || token === 'Alt' || token === 'Super'
  )
  if (!hasPrimaryModifier) {
    return {
      ok: false,
      issue: 'missing-primary-modifier',
      message: '快捷键需包含 Ctrl / Alt / ⌘（Win）中至少一个修饰键'
    }
  }
  if (isReservedShortcut(normalized, platform)) {
    return {
      ok: false,
      issue: 'reserved',
      message: '该组合为系统保留快捷键，请更换'
    }
  }
  return { ok: true }
}

/** 修饰键展示文案 */
function modifierLabel(modifier: ShortcutModifier, platform: string): string {
  if (isDarwin(platform)) {
    switch (modifier) {
      case 'Control':
        return '⌃'
      case 'Alt':
        return '⌥'
      case 'Shift':
        return '⇧'
      default:
        return '⌘'
    }
  }
  switch (modifier) {
    case 'Control':
      return 'Ctrl'
    case 'Alt':
      return 'Alt'
    case 'Shift':
      return 'Shift'
    default:
      return 'Win'
  }
}

/** 主键展示文案 */
function primaryLabel(token: string, platform: string): string {
  switch (token) {
    case 'Space':
      return 'Space'
    case 'ArrowUp':
      return '↑'
    case 'ArrowDown':
      return '↓'
    case 'ArrowLeft':
      return '←'
    case 'ArrowRight':
      return '→'
    case 'PageUp':
      return 'PgUp'
    case 'PageDown':
      return 'PgDn'
    case 'Enter':
      return isDarwin(platform) ? '↩' : 'Enter'
    case 'Tab':
      return isDarwin(platform) ? '⇥' : 'Tab'
    case 'Backspace':
      return isDarwin(platform) ? '⌫' : 'Backspace'
    case 'Escape':
      return 'Esc'
    default:
      return token
  }
}

/**
 * 把 accelerator 拆成展示用的片段：darwin 用 ⌃ ⌥ ⇧ ⌘，win32 用 Ctrl / Alt /
 * Shift / Win；连按绑定返回 ['连按两次', 修饰键标签]；
 * 无法规范化时返回原始字符串单元素数组。
 */
export function formatAcceleratorParts(
  accelerator: string,
  platform: string
): string[] {
  const normalized = normalizeAccelerator(accelerator, platform)
  if (!normalized) return [accelerator]
  const doubleTapModifier = doubleTapModifierOf(normalized)
  if (doubleTapModifier !== null) {
    return ['连按两次', modifierLabel(doubleTapModifier, platform)]
  }
  const tokens = normalized.split('+')
  const primary = tokens[tokens.length - 1]
  const modifiers = tokens
    .slice(0, -1)
    .filter((token): token is ShortcutModifier =>
      (MODIFIER_ORDER as readonly string[]).includes(token)
    )
  return [
    ...modifiers.map((modifier) => modifierLabel(modifier, platform)),
    primaryLabel(primary, platform)
  ]
}

/** 拼接展示文案，用于按钮 / aria-label */
export function formatAcceleratorLabel(
  accelerator: string,
  platform: string
): string {
  return formatAcceleratorParts(accelerator, platform).join(' ')
}

/** 按平台展示修饰键标签（录制时实时预览用） */
export function formatModifierLabels(
  modifiers: readonly ShortcutModifier[],
  platform: string
): string[] {
  const pressed = new Set(modifiers)
  return MODIFIER_ORDER.filter((modifier) => pressed.has(modifier)).map(
    (modifier) => modifierLabel(modifier, platform)
  )
}

/** 是否为默认快捷键（比较前双方都先规范化；连按绑定恒为 false） */
export function isDefaultAccelerator(
  accelerator: string,
  platform: string
): boolean {
  const normalized = normalizeAccelerator(accelerator, platform)
  if (!normalized) return false
  if (doubleTapModifierOf(normalized) !== null) return false
  return (
    normalized === normalizeAccelerator(DEFAULT_GLOBAL_SHORTCUT, platform)
  )
}

/** 连按两次的跟踪状态 */
export interface DoubleTapTrackerState {
  /** 最近一次按下的修饰键 */
  lastModifier: ShortcutModifier | null
  /** 最近一次按下的时间戳（毫秒） */
  lastPressedAt: number
  /** 该修饰键按下后是否已松开 */
  released: boolean
}

/** 连按两次的跟踪输入事件 */
export interface DoubleTapTrackerInput {
  /** null 表示非修饰键事件 */
  modifier: ShortcutModifier | null
  pressed: boolean
  at: number
}

/** 连按两次的跟踪结果 */
export interface DoubleTapTrackerResult {
  state: DoubleTapTrackerState
  /** 命中连按时为 DoubleTap+X，否则 null */
  captured: string | null
}

/** 创建初始连按跟踪状态 */
export function createDoubleTapTracker(): DoubleTapTrackerState {
  return { lastModifier: null, lastPressedAt: 0, released: false }
}

/**
 * 推进连按跟踪：
 * - 非修饰键事件重置状态；
 * - 同键已松开且在窗口内再次按下 → 命中并重置；
 * - 同键未松开（长按 / 自动重复）→ 不命中、不重置，继续等松开；
 * - 首次、不同修饰键、间隔超时 → 作为新的第一次按下。
 */
export function trackDoubleTap(
  state: DoubleTapTrackerState,
  input: DoubleTapTrackerInput
): DoubleTapTrackerResult {
  if (input.modifier === null) {
    return { state: createDoubleTapTracker(), captured: null }
  }
  const sameModifier = state.lastModifier === input.modifier
  if (input.pressed) {
    if (
      sameModifier &&
      state.released &&
      input.at - state.lastPressedAt <= DOUBLE_TAP_INTERVAL_MS
    ) {
      return {
        state: createDoubleTapTracker(),
        captured: buildDoubleTapAccelerator(input.modifier)
      }
    }
    if (sameModifier && !state.released) {
      return { state, captured: null }
    }
    return {
      state: {
        lastModifier: input.modifier,
        lastPressedAt: input.at,
        released: false
      },
      captured: null
    }
  }
  if (!sameModifier) return { state, captured: null }
  return { state: { ...state, released: true }, captured: null }
}

/** 当前绑定类型：组合键或连按两次 */
export type ShortcutMode = 'combo' | 'doubleTap'

/** 后端返回的快捷键运行状态 */
export interface ShortcutStatus {
  /** 当前（或最近一次尝试的）快捷键，后端规范化字符串 */
  accelerator: string
  /** 是否已在系统中注册成功 */
  registered: boolean
  /** 是否处于录制暂停态 */
  recording: boolean
  /** 最近一次失败原因，成功时为 null */
  error: string | null
  /** 当前绑定类型 */
  mode: ShortcutMode
  /** 当前绑定在当前平台是否需要辅助功能权限（仅 macOS + 连按为 true） */
  permissionRequired: boolean
  /** 权限是否已授予（Windows 恒为 true） */
  permissionGranted: boolean
}

/** 渲染层访问快捷键能力的 API */
export interface ShortcutApi {
  get(): Promise<ShortcutStatus>
  apply(accelerator: string): Promise<ShortcutStatus>
  reset(): Promise<ShortcutStatus>
  beginRecording(): Promise<void>
  cancelRecording(): Promise<ShortcutStatus>
  openAccessibilitySettings(): Promise<void>
  recheckPermission(): Promise<ShortcutStatus>
}
