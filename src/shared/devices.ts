// 设备模块共享契约：类型 + 常量 + 纯函数
// 主进程 / preload / 渲染层共用，仅依赖语言内置能力与 ./market 的 formatClockTime

import { formatClockTime } from './market'

/** 设备类别 */
export type DeviceKind =
  | 'mouse'
  | 'keyboard'
  | 'headset'
  | 'speaker'
  | 'display'
  | 'gamepad'
  | 'other'

/** 设备连接方式；2.4G 无线使用 wireless_24g */
export type DeviceConnection =
  | 'bluetooth'
  | 'wireless_24g'
  | 'usb'
  | 'builtin'
  | 'unknown'

/** 连接方式判定证据来源 */
export type ConnectionEvidence =
  | 'system'
  | 'hidpp'
  | 'ble_gatt'
  | 'vendor_report'
  | 'unknown'

/** 连接方式判定置信度 */
export type ConnectionConfidence = 'high' | 'medium' | 'low'

/** 设备刷新范围 */
export type DeviceRefreshScope = 'full' | 'metrics' | 'peripherals'

/** 电池分级 */
export type BatteryTier = 'critical' | 'low' | 'medium' | 'high' | 'unknown'

/** 系统基础信息 */
export interface SystemInfo {
  osName: string | null
  osVersion: string | null
  kernelVersion: string | null
  hostName: string | null
  arch: string
  uptimeSeconds: number
}

/** 整机信息 */
export interface ComputerInfo {
  manufacturer: string | null
  model: string | null
  serial: string | null
}

/** 主板信息 */
export interface BaseboardInfo {
  manufacturer: string | null
  product: string | null
  version: string | null
  serial: string | null
}

/** BIOS 信息 */
export interface BiosInfo {
  vendor: string | null
  version: string | null
  releaseDate: string | null
}

/** CPU 信息 */
export interface CpuInfo {
  name: string | null
  vendor: string | null
  physicalCores: number | null
  logicalCores: number | null
  baseFrequencyMhz: number | null
  maxFrequencyMhz: number | null
  l2CacheKb: number | null
  l3CacheKb: number | null
  socket: string | null
}

/** 硬件信息聚合 */
export interface HardwareInfo {
  computer: ComputerInfo | null
  baseboard: BaseboardInfo | null
  bios: BiosInfo | null
  cpu: CpuInfo | null
}

/** 内存使用信息 */
export interface MemoryInfo {
  totalBytes: number
  usedBytes: number
  availableBytes: number
  usagePercent: number
  swapTotalBytes: number
  swapUsedBytes: number
}

/** 单个磁盘信息 */
export interface DiskInfo {
  mountPoint: string
  name: string
  fileSystem: string
  totalBytes: number
  availableBytes: number
  usedBytes: number
  usagePercent: number
  removable: boolean
}

/** 连接信息（类型 + 证据 + 置信度） */
export interface ConnectionInfo {
  type: DeviceConnection
  evidence: ConnectionEvidence
  confidence: ConnectionConfidence
}

/** 外设电量信息 */
export interface BatteryInfo {
  /** 电量百分比 0–100；不支持上报时为 null */
  percent: number | null
  /** 是否正在充电 */
  charging: boolean
  /** 电量来源标识（system_profiler / classic_bt / ble_gatt / hidpp 等） */
  source: string
  /** 电量读取时间戳（毫秒）；未知时为 null */
  updatedAt: number | null
  /** 是否为上一轮保留的最后已知值 */
  stale: boolean
}

/** 外接外设信息 */
export interface PeripheralInfo {
  id: string
  name: string
  kind: DeviceKind
  connection: ConnectionInfo
  /** 厂商；未知时为 null */
  vendor: string | null
  /** 型号；未知时为 null */
  model: string | null
  /** 序列号；未知时为 null */
  serial: string | null
  connected: boolean
  /** 电池信息；不支持或未读取到时为 null */
  battery: BatteryInfo | null
}

/** 设备页整体状态 */
export type DeviceStatus =
  | 'loading' // 首次加载且无数据
  | 'ready' // 全部数据就绪
  | 'partial' // 部分数据缺失或不可读
  | 'failed' // 读取失败

/** 推送给渲染层的完整快照 */
export interface DeviceSnapshot {
  platform: string
  supported: boolean
  status: DeviceStatus
  system: SystemInfo | null
  hardware: HardwareInfo | null
  memory: MemoryInfo | null
  disks: DiskInfo[]
  peripherals: PeripheralInfo[]
  /** 本次扫描被过滤掉的内部 / 虚拟设备容器数 */
  hiddenDeviceCount: number
  /** 本次读取的告警信息（平台限制等） */
  warnings: string[]
  /** 最近一次成功刷新的时间戳（毫秒） */
  updatedAt: number | null
  /** 'HH:mm:ss'；无则为 null */
  updatedAtLabel: string | null
}

export interface DeviceState {
  snapshot: DeviceSnapshot
}

/** IPC 通道 */
export const DEVICE_CHANNELS = {
  getState: 'devices:get-state',
  refresh: 'devices:refresh',
  stateChanged: 'devices:state-changed'
} as const

/** 设备类别名称映射 */
export const DEVICE_KIND_LABELS: Record<DeviceKind, string> = {
  mouse: '鼠标',
  keyboard: '键盘',
  headset: '耳机音箱',
  speaker: '音箱',
  display: '显示器',
  gamepad: '手柄',
  other: '其他'
}

/** 设备连接方式名称映射 */
export const DEVICE_CONNECTION_LABELS: Record<DeviceConnection, string> = {
  bluetooth: '蓝牙',
  wireless_24g: '2.4G 无线',
  usb: 'USB',
  builtin: '内置',
  unknown: '未知'
}

/**
 * 蓝牙外设中即使读不到电量也需要展示的类别。
 *
 * 显示器、其他类别通常不通过蓝牙作为外设使用，保持隐藏以免噪声。
 */
export const BLUETOOTH_BATTERY_KINDS: readonly DeviceKind[] = [
  'mouse',
  'keyboard',
  'headset',
  'speaker',
  'gamepad'
]

/** 电池分级名称映射 */
export const BATTERY_TIER_LABELS: Record<BatteryTier, string> = {
  critical: '电量严重不足',
  low: '电量偏低',
  medium: '电量正常',
  high: '电量充足',
  unknown: '不支持电量上报'
}

/** 电量严重不足的百分比上限（含） */
export const BATTERY_CRITICAL_MAX = 10
/** 电量偏低的百分比上限（含） */
export const BATTERY_LOW_MAX = 20
/** 电量正常的百分比上限（含） */
export const BATTERY_MEDIUM_MAX = 60

/** 设备电量轮询间隔（毫秒）：面板可见时同步已连接设备的电量 */
export const DEVICE_REFRESH_INTERVAL_MS = 5000

/** 平台不支持设备管理的提示文案 */
export const DEVICE_WARNING_UNSUPPORTED = '当前平台暂不支持设备管理'

/** 合法状态白名单，用于归一化校验 */
const DEVICE_STATUSES: readonly DeviceStatus[] = [
  'loading',
  'ready',
  'partial',
  'failed'
]

/** 合法连接证据白名单 */
const CONNECTION_EVIDENCES: readonly ConnectionEvidence[] = [
  'system',
  'hidpp',
  'ble_gatt',
  'vendor_report',
  'unknown'
]

/** 合法置信度白名单 */
const CONNECTION_CONFIDENCES: readonly ConnectionConfidence[] = [
  'high',
  'medium',
  'low'
]

/** preload 暴露给渲染层的设备 API */
export interface DeviceApi {
  getState(): Promise<DeviceState>
  refresh(scope?: DeviceRefreshScope): Promise<DeviceState>
  onStateChanged(callback: (state: DeviceState) => void): () => void
}

/**
 * 电池分级。
 *
 * battery 为 null 或 percent 非有限数时返回 'unknown'；percent 为负值按 0 处理，
 * 因此 0 一定落在 'critical'（不因假值判断走 unknown）；上限含等号：
 * ≤ 10 为 critical，≤ 20 为 low，≤ 60 为 medium，> 60 为 high。
 */
export function batteryTierOf(
  battery: { percent: number | null } | null
): BatteryTier {
  if (!battery) {
    return 'unknown'
  }
  const percent = battery.percent
  if (percent === null || !Number.isFinite(percent)) {
    return 'unknown'
  }
  const value = Math.max(0, percent)
  if (value <= BATTERY_CRITICAL_MAX) {
    return 'critical'
  }
  if (value <= BATTERY_LOW_MAX) {
    return 'low'
  }
  if (value <= BATTERY_MEDIUM_MAX) {
    return 'medium'
  }
  return 'high'
}

/**
 * 电池分级文案。
 *
 * critical / low 额外给出行动建议；medium / high / unknown 直接复用分层名称。
 */
export function batteryHintOf(tier: BatteryTier): string {
  switch (tier) {
    case 'critical':
      return '电量严重不足，请立即充电或更换电池'
    case 'low':
      return '电量偏低，建议尽快充电'
    case 'medium':
    case 'high':
    case 'unknown':
      return BATTERY_TIER_LABELS[tier]
  }
}

/**
 * 是否为需要展示的蓝牙外设（品类命中 BLUETOOTH_BATTERY_KINDS）。
 *
 * 仅判定连接方式与类别，不关心电量是否可读。
 */
export function isBluetoothPeripheral(peripheral: PeripheralInfo): boolean {
  return (
    peripheral.connection.type === 'bluetooth' &&
    BLUETOOTH_BATTERY_KINDS.includes(peripheral.kind)
  )
}

/**
 * 无真实电量时的连接状态文案。
 *
 * 蓝牙 / 2.4G / USB 说明设备已连接、仅电量不可用；其余连接方式只提示电量不可用。
 */
export function batteryUnavailableHintOf(
  connection: DeviceConnection
): string {
  switch (connection) {
    case 'bluetooth':
      return '蓝牙已连接，电量暂不可用'
    case 'wireless_24g':
      return '2.4G 已连接，电量暂不可用'
    case 'usb':
      return 'USB 已连接，电量暂不可用'
    default:
      return '电量暂不可用'
  }
}

/**
 * 外设电量卡片过滤。
 *
 * 保留 connected === true，且满足以下任一条件的设备：
 * - battery.percent 非空（正常上报电量）；
 * - battery.source === 'razer_hid'（Razer 2.4G 识别成功但电量读取失败，需降级展示）；
 * - 蓝牙鼠标 / 键盘 / 耳机音箱 / 手柄（电量可能为 null，仍展示连接状态）。
 * 其余无电量、非蓝牙、非 Razer 设备保持隐藏。输出保持入参顺序；
 * 非数组输入返回空数组，数组中的 null / 非对象元素直接跳过。
 */
export function batteryDevicesOf(
  peripherals: PeripheralInfo[]
): PeripheralInfo[] {
  if (!Array.isArray(peripherals)) {
    return []
  }
  return peripherals.filter((peripheral): peripheral is PeripheralInfo => {
    if (!peripheral || peripheral.connected !== true) {
      return false
    }
    if (isBluetoothPeripheral(peripheral)) {
      return true
    }
    const battery = peripheral.battery
    if (!battery) {
      return false
    }
    return battery.percent != null || battery.source === 'razer_hid'
  })
}

/**
 * USB 设备列表过滤（「USB 设备」信息区使用）。
 *
 * 只保留 connected === true 且 connection.type === 'usb' 的外设；跳过 null、
 * 非对象与名称为空（trim 后）的元素。按 id（trim 后）去重，id 为空时退化按
 * 小写名称去重，保持首次出现的条目；最终按名称（'zh-Hans-CN'）排序，名称相同
 * 再按 id 排序。非数组输入返回空数组。
 */
export function usbDevicesOf(peripherals: PeripheralInfo[]): PeripheralInfo[] {
  if (!Array.isArray(peripherals)) {
    return []
  }
  const seen = new Set<string>()
  const devices: PeripheralInfo[] = []
  for (const peripheral of peripherals) {
    if (!peripheral || typeof peripheral !== 'object') {
      continue
    }
    const name =
      typeof peripheral.name === 'string' ? peripheral.name.trim() : ''
    if (name.length === 0) {
      continue
    }
    if (
      peripheral.connected !== true ||
      peripheral.connection?.type !== 'usb'
    ) {
      continue
    }
    const id = typeof peripheral.id === 'string' ? peripheral.id.trim() : ''
    const key = id.length > 0 ? `id:${id}` : `name:${name.toLowerCase()}`
    if (seen.has(key)) {
      continue
    }
    seen.add(key)
    devices.push(peripheral)
  }
  return devices.sort((a, b) => {
    const byName = a.name.localeCompare(b.name, 'zh-Hans-CN')
    if (byName !== 0) {
      return byName
    }
    return a.id.localeCompare(b.id, 'zh-Hans-CN')
  })
}

/** 空设备快照：supported 默认为 true，时间戳与各数据段为 null / 空 */
export function createEmptyDeviceSnapshot(
  platform: string,
  status: DeviceStatus = 'loading'
): DeviceSnapshot {
  return {
    platform,
    supported: true,
    status,
    system: null,
    hardware: null,
    memory: null,
    disks: [],
    peripherals: [],
    hiddenDeviceCount: 0,
    warnings: [],
    updatedAt: null,
    updatedAtLabel: null
  }
}

/** 时间戳转本机时间 'HH:mm:ss'；null 或非有限数返回 null */
export function formatDeviceUpdatedLabel(ms: number | null): string | null {
  if (ms === null || !Number.isFinite(ms)) {
    return null
  }
  return formatClockTime(ms)
}

/** 字符串字段归一化：非字符串回退为 fallback */
function asString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

/** 可空字符串字段归一化：非字符串回退为 null */
function asNullableString(value: unknown): string | null {
  return typeof value === 'string' ? value : null
}

/** 布尔字段归一化：非布尔回退为 false */
function asBoolean(value: unknown): boolean {
  return typeof value === 'boolean' ? value : false
}

/** 非负有限数：否则返回 null */
function asNonNegativeNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0
    ? value
    : null
}

/** 非负整数：非有限数或负数返回 null，否则向下取整 */
function asNonNegativeInteger(value: unknown): number | null {
  const number = asNonNegativeNumber(value)
  return number === null ? null : Math.floor(number)
}

/** 百分比归一化：非有限数回退 0，其余限制在 0–100 */
function asPercent(value: unknown): number {
  const number = asNonNegativeNumber(value)
  if (number === null) {
    return 0
  }
  return Math.min(100, number)
}

/** 设备类别归一化：非法值回退为 'other' */
function asDeviceKind(value: unknown): DeviceKind {
  return typeof value === 'string' && value in DEVICE_KIND_LABELS
    ? (value as DeviceKind)
    : 'other'
}

/** 连接方式归一化：非法值回退为 'unknown' */
function asDeviceConnection(value: unknown): DeviceConnection {
  return typeof value === 'string' && value in DEVICE_CONNECTION_LABELS
    ? (value as DeviceConnection)
    : 'unknown'
}

/** 连接证据归一化：非法值回退为 'unknown' */
function asConnectionEvidence(value: unknown): ConnectionEvidence {
  return typeof value === 'string' &&
    (CONNECTION_EVIDENCES as readonly string[]).includes(value)
    ? (value as ConnectionEvidence)
    : 'unknown'
}

/** 置信度归一化：非法值回退为 'low' */
function asConnectionConfidence(value: unknown): ConnectionConfidence {
  return typeof value === 'string' &&
    (CONNECTION_CONFIDENCES as readonly string[]).includes(value)
    ? (value as ConnectionConfidence)
    : 'low'
}

/** 状态归一化：仅接受四个合法值，否则回退为 'failed' */
function asDeviceStatus(value: unknown): DeviceStatus {
  return typeof value === 'string' &&
    (DEVICE_STATUSES as readonly string[]).includes(value)
    ? (value as DeviceStatus)
    : 'failed'
}

/** 系统信息归一化：非对象返回 null */
function normalizeSystemInfo(raw: unknown): SystemInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof SystemInfo, unknown>>
  return {
    osName: asNullableString(source.osName),
    osVersion: asNullableString(source.osVersion),
    kernelVersion: asNullableString(source.kernelVersion),
    hostName: asNullableString(source.hostName),
    arch: asString(source.arch),
    uptimeSeconds: asNonNegativeNumber(source.uptimeSeconds) ?? 0
  }
}

/** 整机信息归一化：非对象返回 null */
function normalizeComputerInfo(raw: unknown): ComputerInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof ComputerInfo, unknown>>
  return {
    manufacturer: asNullableString(source.manufacturer),
    model: asNullableString(source.model),
    serial: asNullableString(source.serial)
  }
}

/** 主板信息归一化：非对象返回 null */
function normalizeBaseboardInfo(raw: unknown): BaseboardInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof BaseboardInfo, unknown>>
  return {
    manufacturer: asNullableString(source.manufacturer),
    product: asNullableString(source.product),
    version: asNullableString(source.version),
    serial: asNullableString(source.serial)
  }
}

/** BIOS 信息归一化：非对象返回 null */
function normalizeBiosInfo(raw: unknown): BiosInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof BiosInfo, unknown>>
  return {
    vendor: asNullableString(source.vendor),
    version: asNullableString(source.version),
    releaseDate: asNullableString(source.releaseDate)
  }
}

/** CPU 信息归一化：非法数值回退 null */
function normalizeCpuInfo(raw: unknown): CpuInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof CpuInfo, unknown>>
  return {
    name: asNullableString(source.name),
    vendor: asNullableString(source.vendor),
    physicalCores: asNonNegativeInteger(source.physicalCores),
    logicalCores: asNonNegativeInteger(source.logicalCores),
    baseFrequencyMhz: asNonNegativeNumber(source.baseFrequencyMhz),
    maxFrequencyMhz: asNonNegativeNumber(source.maxFrequencyMhz),
    l2CacheKb: asNonNegativeInteger(source.l2CacheKb),
    l3CacheKb: asNonNegativeInteger(source.l3CacheKb),
    socket: asNullableString(source.socket)
  }
}

/** 硬件信息归一化：非对象返回 null，各子段独立校验 */
function normalizeHardwareInfo(raw: unknown): HardwareInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof HardwareInfo, unknown>>
  return {
    computer: normalizeComputerInfo(source.computer),
    baseboard: normalizeBaseboardInfo(source.baseboard),
    bios: normalizeBiosInfo(source.bios),
    cpu: normalizeCpuInfo(source.cpu)
  }
}

/** 内存信息归一化：非法数值回退 0，使用率限制在 0–100 */
function normalizeMemoryInfo(raw: unknown): MemoryInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof MemoryInfo, unknown>>
  return {
    totalBytes: asNonNegativeNumber(source.totalBytes) ?? 0,
    usedBytes: asNonNegativeNumber(source.usedBytes) ?? 0,
    availableBytes: asNonNegativeNumber(source.availableBytes) ?? 0,
    usagePercent: asPercent(source.usagePercent),
    swapTotalBytes: asNonNegativeNumber(source.swapTotalBytes) ?? 0,
    swapUsedBytes: asNonNegativeNumber(source.swapUsedBytes) ?? 0
  }
}

/** 磁盘信息归一化：非对象元素返回 null（由调用方过滤） */
function normalizeDiskInfo(raw: unknown): DiskInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof DiskInfo, unknown>>
  return {
    mountPoint: asString(source.mountPoint),
    name: asString(source.name),
    fileSystem: asString(source.fileSystem),
    totalBytes: asNonNegativeNumber(source.totalBytes) ?? 0,
    availableBytes: asNonNegativeNumber(source.availableBytes) ?? 0,
    usedBytes: asNonNegativeNumber(source.usedBytes) ?? 0,
    usagePercent: asPercent(source.usagePercent),
    removable: asBoolean(source.removable)
  }
}

/** 连接信息归一化：始终返回合法对象，非法值回退 unknown / low */
function normalizeConnectionInfo(raw: unknown): ConnectionInfo {
  if (!raw || typeof raw !== 'object') {
    return { type: 'unknown', evidence: 'unknown', confidence: 'low' }
  }
  const source = raw as Partial<Record<keyof ConnectionInfo, unknown>>
  return {
    type: asDeviceConnection(source.type),
    evidence: asConnectionEvidence(source.evidence),
    confidence: asConnectionConfidence(source.confidence)
  }
}

/** 电量信息归一化：非对象返回 null，非法 percent 回退 null */
function normalizeBatteryInfo(raw: unknown): BatteryInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof BatteryInfo, unknown>>
  const percent =
    typeof source.percent === 'number' &&
    Number.isFinite(source.percent) &&
    source.percent >= 0 &&
    source.percent <= 100
      ? source.percent
      : null
  const updatedAt =
    typeof source.updatedAt === 'number' &&
    Number.isFinite(source.updatedAt) &&
    source.updatedAt > 0
      ? source.updatedAt
      : null
  return {
    percent,
    charging: asBoolean(source.charging),
    source: asString(source.source),
    updatedAt,
    stale: asBoolean(source.stale)
  }
}

/** 外设信息归一化：非对象元素返回 null（由调用方过滤） */
function normalizePeripheralInfo(raw: unknown): PeripheralInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof PeripheralInfo, unknown>>
  return {
    id: asString(source.id),
    name: asString(source.name),
    kind: asDeviceKind(source.kind),
    connection: normalizeConnectionInfo(source.connection),
    vendor: asNullableString(source.vendor),
    model: asNullableString(source.model),
    serial: asNullableString(source.serial),
    connected: asBoolean(source.connected),
    battery: normalizeBatteryInfo(source.battery)
  }
}

/**
 * 设备快照防御式归一化（渲染层兜底）。
 *
 * 非对象输入返回 createEmptyDeviceSnapshot(platform, 'failed')；其余字段逐个校验：
 * system / hardware / memory 非对象回退为 null，disks / peripherals 仅在数组时保留并
 * 过滤非法元素，warnings 过滤非字符串，hiddenDeviceCount 仅接受非负有限数并向下取整，
 * updatedAt 非正数或非有限数回退为 null 并由 formatClockTime 重新计算标签，
 * status 非法回退为 'failed'。platform 优先取原始数据中的非空字符串，否则用入参。
 */
export function normalizeDeviceSnapshot(
  raw: unknown,
  platform: string
): DeviceSnapshot {
  if (!raw || typeof raw !== 'object') {
    return createEmptyDeviceSnapshot(platform, 'failed')
  }
  const source = raw as Partial<Record<keyof DeviceSnapshot, unknown>>
  const platformValue = asString(source.platform)
  const disks: DiskInfo[] = []
  if (Array.isArray(source.disks)) {
    for (const item of source.disks) {
      const disk = normalizeDiskInfo(item)
      if (disk) {
        disks.push(disk)
      }
    }
  }
  const peripherals: PeripheralInfo[] = []
  if (Array.isArray(source.peripherals)) {
    for (const item of source.peripherals) {
      const peripheral = normalizePeripheralInfo(item)
      if (peripheral) {
        peripherals.push(peripheral)
      }
    }
  }
  const warnings: string[] = []
  if (Array.isArray(source.warnings)) {
    for (const item of source.warnings) {
      if (typeof item === 'string') {
        warnings.push(item)
      }
    }
  }
  const updatedAt =
    typeof source.updatedAt === 'number' &&
    Number.isFinite(source.updatedAt) &&
    source.updatedAt > 0
      ? source.updatedAt
      : null
  const hiddenDeviceCount =
    typeof source.hiddenDeviceCount === 'number' &&
    Number.isFinite(source.hiddenDeviceCount) &&
    source.hiddenDeviceCount >= 0
      ? Math.floor(source.hiddenDeviceCount)
      : 0
  return {
    platform: platformValue.length > 0 ? platformValue : platform,
    supported: asBoolean(source.supported),
    status: asDeviceStatus(source.status),
    system: normalizeSystemInfo(source.system),
    hardware: normalizeHardwareInfo(source.hardware),
    memory: normalizeMemoryInfo(source.memory),
    disks,
    peripherals,
    hiddenDeviceCount,
    warnings,
    updatedAt,
    updatedAtLabel: formatDeviceUpdatedLabel(updatedAt)
  }
}
