// 任务模块共享契约：类型 + 常量 + 纯函数
// 主进程 / preload / 渲染层共用，仅依赖 ./market 的 formatClockTime

import { formatClockTime } from './market'

/** 任务快照状态 */
export type TaskStatus =
  | 'loading' // 首次加载且无数据
  | 'ready' // 全部数据就绪
  | 'partial' // 部分数据缺失或不可读
  | 'failed' // 读取失败

/** 任务刷新范围 */
export type TaskRefreshScope = 'all' | 'metrics' | 'processes'

/** 进程表视图模式：列表 / 按应用 / 进程树 */
export type ProcessViewMode = 'list' | 'app' | 'tree'

/** 进程表排序字段 */
export type ProcessSortKey =
  | 'name'
  | 'pid'
  | 'cpu'
  | 'memory'
  | 'disk'
  | 'status'

/** 排序方向 */
export type SortDirection = 'asc' | 'desc'

/** 单核心 CPU 指标 */
export interface CoreMetric {
  index: number
  usagePercent: number
  frequencyMhz: number | null
}

/** CPU 汇总指标 */
export interface CpuMetrics {
  usagePercent: number
  perCore: CoreMetric[]
  frequencyMhz: number | null
  loadAverage: [number, number, number] | null
}

/** 内存指标 */
export interface MemoryMetrics {
  totalBytes: number
  usedBytes: number
  availableBytes: number
  usagePercent: number
}

/** 交换分区指标 */
export interface SwapMetrics {
  totalBytes: number
  usedBytes: number
}

/** 磁盘指标 */
export interface DiskMetric {
  name: string
  mountPoint: string
  fileSystem: string
  totalBytes: number
  availableBytes: number
  readBytesPerSec: number
  writeBytesPerSec: number
}

/** 网络指标 */
export interface NetworkMetric {
  interface: string
  receivedBytesPerSec: number
  transmittedBytesPerSec: number
  totalReceivedBytes: number
  totalTransmittedBytes: number
}

/** GPU 指标；不可得字段为 null */
export interface GpuMetric {
  name: string | null
  vendor: string | null
  usagePercent: number | null
  memoryTotalBytes: number | null
  memoryUsedBytes: number | null
}

/** 系统性能指标聚合 */
export interface SystemMetrics {
  cpu: CpuMetrics
  memory: MemoryMetrics
  swap: SwapMetrics
  disks: DiskMetric[]
  networks: NetworkMetric[]
  gpus: GpuMetric[]
}

/** 进程信息 */
export interface ProcessInfo {
  pid: number
  parentPid: number | null
  name: string
  exe: string | null
  command: string | null
  user: string | null
  status: string
  cpuPercent: number
  memoryBytes: number
  virtualMemoryBytes: number
  diskReadBytesPerSec: number
  diskWriteBytesPerSec: number
  startTime: number
  runTimeSecs: number
}

/** 任务模块完整快照 */
export interface TaskSnapshot {
  platform: string
  supported: boolean
  status: TaskStatus
  updatedAt: number | null
  updatedAtLabel: string | null
  metrics: SystemMetrics | null
  processes: ProcessInfo[]
  processCount: number
  warnings: string[]
}

export interface TaskState {
  snapshot: TaskSnapshot
}

/** 结束进程 / 结束进程树的结果 */
export interface TaskActionResult {
  ok: boolean
  error?: string | null
  snapshot: TaskSnapshot
}

/** 应用图标查询请求 */
export interface AppIconRequest {
  key: string
  name: string
  exe: string | null
}

/** 应用图标查询结果 */
export interface AppIconResult {
  key: string
  icon: string | null
}

/** preload 暴露给渲染层的任务 API */
export interface TaskApi {
  getState(): Promise<TaskState>
  refresh(scope?: TaskRefreshScope): Promise<TaskState>
  killProcess(pid: number, startTime: number): Promise<TaskActionResult>
  killProcessTree(pid: number, startTime: number): Promise<TaskActionResult>
  revealPath(path: string): Promise<void>
  getAppIcons(requests: AppIconRequest[]): Promise<AppIconResult[]>
  onStateChanged(callback: (state: TaskState) => void): () => void
}

/** IPC 通道 */
export const TASK_CHANNELS = {
  getState: 'tasks:get-state',
  refresh: 'tasks:refresh',
  getAppIcons: 'tasks:get-app-icons',
  stateChanged: 'tasks:state-changed'
} as const

/** 面板可见时的刷新间隔（毫秒） */
export const TASK_REFRESH_INTERVAL_MS = 2000

/** 性能页 sparkline 保留的点数 */
export const TASK_SPARKLINE_POINTS = 60

/** 进程表固定行高（像素） */
export const PROCESS_ROW_HEIGHT = 36

/** 进程表预渲染行数 */
export const PROCESS_ROW_OVERSCAN = 8

/** 进程表视图模式及其中文名称 */
export const PROCESS_VIEW_MODES: readonly {
  value: ProcessViewMode
  label: string
}[] = [
  { value: 'list', label: '列表' },
  { value: 'app', label: '按应用' },
  { value: 'tree', label: '进程树' }
]

/** 任务状态中文名称 */
export const TASK_STATUS_LABELS: Record<TaskStatus, string> = {
  loading: '加载中',
  ready: '已就绪',
  partial: '部分可用',
  failed: '读取失败'
}

/** 任务状态对应的文字颜色类 */
export const TASK_STATUS_COLORS: Record<TaskStatus, string> = {
  loading: 'text-muted-foreground',
  ready: 'text-muted-foreground',
  partial: 'text-amber-600 dark:text-amber-400',
  failed: 'text-destructive'
}

/** 平台不支持任务管理的提示文案 */
export const TASK_WARNING_UNSUPPORTED = '当前平台暂不支持任务管理'

/** 进程状态中文名称；键为小写 */
const PROCESS_STATUS_LABELS: Record<string, string> = {
  run: '运行中',
  running: '运行中',
  r: '运行中',
  sleep: '休眠',
  sleeping: '休眠',
  s: '休眠',
  idle: '空闲',
  i: '空闲',
  zombie: '僵尸',
  z: '僵尸',
  stopped: '已停止',
  stop: '已停止',
  t: '已停止',
  dead: '已退出',
  x: '已退出',
  unknown: '未知'
}

/** 合法任务状态白名单 */
const TASK_STATUSES: readonly TaskStatus[] = [
  'loading',
  'ready',
  'partial',
  'failed'
]

/** 字节单位 */
const BYTE_UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'] as const

/** 任务状态中文标签；非法值回退「未知」 */
export function statusLabel(status: TaskStatus | string): string {
  return TASK_STATUS_LABELS[status as TaskStatus] ?? '未知'
}

/** 进程状态中文标签；未知状态原样返回（空值回退「未知」） */
export function processStatusLabel(status: string): string {
  const text = typeof status === 'string' ? status.trim() : ''
  if (text.length === 0) {
    return '未知'
  }
  return PROCESS_STATUS_LABELS[text.toLowerCase()] ?? text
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

/** 可空百分比：非有限数返回 null，其余限制在 0–100 */
function asNullablePercent(value: unknown): number | null {
  const number = asNonNegativeNumber(value)
  if (number === null) {
    return null
  }
  return Math.min(100, number)
}

/** 三元负载均值：非数组、长度不足或含非法值时返回 null */
function asLoadAverage(value: unknown): [number, number, number] | null {
  if (!Array.isArray(value) || value.length < 3) {
    return null
  }
  const first = asNonNegativeNumber(value[0])
  const second = asNonNegativeNumber(value[1])
  const third = asNonNegativeNumber(value[2])
  if (first === null || second === null || third === null) {
    return null
  }
  return [first, second, third]
}

/** 任务状态归一化：仅接受四个合法值，否则回退为 'failed' */
function asTaskStatus(value: unknown): TaskStatus {
  return typeof value === 'string' &&
    (TASK_STATUSES as readonly string[]).includes(value)
    ? (value as TaskStatus)
    : 'failed'
}

/** 单核心指标归一化：非对象返回 null（由调用方过滤） */
function normalizeCoreMetric(raw: unknown, fallbackIndex: number): CoreMetric | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof CoreMetric, unknown>>
  return {
    index: asNonNegativeInteger(source.index) ?? fallbackIndex,
    usagePercent: asPercent(source.usagePercent),
    frequencyMhz: asNonNegativeNumber(source.frequencyMhz)
  }
}

/** CPU 指标归一化：非对象返回空指标 */
function normalizeCpuMetrics(raw: unknown): CpuMetrics {
  if (!raw || typeof raw !== 'object') {
    return {
      usagePercent: 0,
      perCore: [],
      frequencyMhz: null,
      loadAverage: null
    }
  }
  const source = raw as Partial<Record<keyof CpuMetrics, unknown>>
  const perCore: CoreMetric[] = []
  if (Array.isArray(source.perCore)) {
    source.perCore.forEach((item, index) => {
      const core = normalizeCoreMetric(item, index)
      if (core) {
        perCore.push(core)
      }
    })
  }
  return {
    usagePercent: asPercent(source.usagePercent),
    perCore,
    frequencyMhz: asNonNegativeNumber(source.frequencyMhz),
    loadAverage: asLoadAverage(source.loadAverage)
  }
}

/** 内存指标归一化：使用率缺失时按已用 / 总量推算 */
function normalizeMemoryMetrics(raw: unknown): MemoryMetrics {
  if (!raw || typeof raw !== 'object') {
    return {
      totalBytes: 0,
      usedBytes: 0,
      availableBytes: 0,
      usagePercent: 0
    }
  }
  const source = raw as Partial<Record<keyof MemoryMetrics, unknown>>
  const totalBytes = asNonNegativeNumber(source.totalBytes) ?? 0
  const usedBytes = asNonNegativeNumber(source.usedBytes) ?? 0
  const availableBytes = asNonNegativeNumber(source.availableBytes) ?? 0
  const usagePercent =
    asNonNegativeNumber(source.usagePercent) === null && totalBytes > 0
      ? Math.min(100, (usedBytes / totalBytes) * 100)
      : asPercent(source.usagePercent)
  return { totalBytes, usedBytes, availableBytes, usagePercent }
}

/** 交换分区指标归一化：已用不超过总量 */
function normalizeSwapMetrics(raw: unknown): SwapMetrics {
  if (!raw || typeof raw !== 'object') {
    return { totalBytes: 0, usedBytes: 0 }
  }
  const source = raw as Partial<Record<keyof SwapMetrics, unknown>>
  const totalBytes = asNonNegativeNumber(source.totalBytes) ?? 0
  const usedBytes = Math.min(
    asNonNegativeNumber(source.usedBytes) ?? 0,
    totalBytes
  )
  return { totalBytes, usedBytes }
}

/** 磁盘指标归一化：非对象返回 null */
function normalizeDiskMetric(raw: unknown): DiskMetric | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof DiskMetric, unknown>>
  return {
    name: asString(source.name),
    mountPoint: asString(source.mountPoint),
    fileSystem: asString(source.fileSystem),
    totalBytes: asNonNegativeNumber(source.totalBytes) ?? 0,
    availableBytes: asNonNegativeNumber(source.availableBytes) ?? 0,
    readBytesPerSec: asNonNegativeNumber(source.readBytesPerSec) ?? 0,
    writeBytesPerSec: asNonNegativeNumber(source.writeBytesPerSec) ?? 0
  }
}

/** 网络指标归一化：非对象返回 null */
function normalizeNetworkMetric(raw: unknown): NetworkMetric | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof NetworkMetric, unknown>>
  return {
    interface: asString(source.interface),
    receivedBytesPerSec: asNonNegativeNumber(source.receivedBytesPerSec) ?? 0,
    transmittedBytesPerSec:
      asNonNegativeNumber(source.transmittedBytesPerSec) ?? 0,
    totalReceivedBytes: asNonNegativeNumber(source.totalReceivedBytes) ?? 0,
    totalTransmittedBytes:
      asNonNegativeNumber(source.totalTransmittedBytes) ?? 0
  }
}

/** GPU 指标归一化：非对象返回 null */
function normalizeGpuMetric(raw: unknown): GpuMetric | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof GpuMetric, unknown>>
  return {
    name: asNullableString(source.name),
    vendor: asNullableString(source.vendor),
    usagePercent: asNullablePercent(source.usagePercent),
    memoryTotalBytes: asNonNegativeNumber(source.memoryTotalBytes),
    memoryUsedBytes: asNonNegativeNumber(source.memoryUsedBytes)
  }
}

/** 进程信息归一化：非对象返回 null */
function normalizeProcessInfo(raw: unknown): ProcessInfo | null {
  if (!raw || typeof raw !== 'object') {
    return null
  }
  const source = raw as Partial<Record<keyof ProcessInfo, unknown>>
  const pid = asNonNegativeInteger(source.pid)
  if (pid === null) {
    return null
  }
  return {
    pid,
    parentPid: asNonNegativeInteger(source.parentPid),
    name: asString(source.name, '未知进程') || '未知进程',
    exe: asNullableString(source.exe),
    command: asNullableString(source.command),
    user: asNullableString(source.user),
    status: asString(source.status, 'unknown') || 'unknown',
    cpuPercent: asNonNegativeNumber(source.cpuPercent) ?? 0,
    memoryBytes: asNonNegativeNumber(source.memoryBytes) ?? 0,
    virtualMemoryBytes: asNonNegativeNumber(source.virtualMemoryBytes) ?? 0,
    diskReadBytesPerSec: asNonNegativeNumber(source.diskReadBytesPerSec) ?? 0,
    diskWriteBytesPerSec:
      asNonNegativeNumber(source.diskWriteBytesPerSec) ?? 0,
    startTime: asNonNegativeInteger(source.startTime) ?? 0,
    runTimeSecs: asNonNegativeInteger(source.runTimeSecs) ?? 0
  }
}

/**
 * 系统性能指标防御式归一化。
 *
 * 非对象输入返回 null；其余字段逐段校验：cpu / memory / swap 始终返回合法对象，
 * disks / networks / gpus 仅在数组时保留并过滤非法元素。
 */
export function normalizeSystemMetrics(raw: unknown): SystemMetrics | null {
  try {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
      return null
    }
    const source = raw as Partial<Record<keyof SystemMetrics, unknown>>
    const disks: DiskMetric[] = []
    if (Array.isArray(source.disks)) {
      for (const item of source.disks) {
        const disk = normalizeDiskMetric(item)
        if (disk) {
          disks.push(disk)
        }
      }
    }
    const networks: NetworkMetric[] = []
    if (Array.isArray(source.networks)) {
      for (const item of source.networks) {
        const network = normalizeNetworkMetric(item)
        if (network) {
          networks.push(network)
        }
      }
    }
    const gpus: GpuMetric[] = []
    if (Array.isArray(source.gpus)) {
      for (const item of source.gpus) {
        const gpu = normalizeGpuMetric(item)
        if (gpu) {
          gpus.push(gpu)
        }
      }
    }
    return {
      cpu: normalizeCpuMetrics(source.cpu),
      memory: normalizeMemoryMetrics(source.memory),
      swap: normalizeSwapMetrics(source.swap),
      disks,
      networks,
      gpus
    }
  } catch {
    return null
  }
}

/** 空任务快照：supported 默认 true，时间戳与指标为 null / 空 */
export function createEmptyTaskSnapshot(
  platform: string,
  status: TaskStatus = 'loading'
): TaskSnapshot {
  return {
    platform,
    supported: true,
    status,
    updatedAt: null,
    updatedAtLabel: null,
    metrics: null,
    processes: [],
    processCount: 0,
    warnings: []
  }
}

/**
 * 任务快照防御式归一化（渲染层兜底）。
 *
 * 非对象输入返回 createEmptyTaskSnapshot(platform, 'failed')；其余字段逐个校验：
 * metrics 非对象回退 null，processes 仅在数组时保留并过滤非法元素，
 * processCount 非非负有限数时回退为进程数组长度，warnings 过滤非字符串，
 * updatedAt 非正数或非有限数回退 null 并由 formatClockTime 重新计算标签，
 * status 非法回退 'failed'。platform 优先取原始数据中的非空字符串，否则用入参。
 */
export function normalizeTaskSnapshot(
  raw: unknown,
  platform = 'unknown'
): TaskSnapshot {
  try {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
      return createEmptyTaskSnapshot(platform, 'failed')
    }
    const source = raw as Partial<Record<keyof TaskSnapshot, unknown>>
    const processes: ProcessInfo[] = []
    if (Array.isArray(source.processes)) {
      for (const item of source.processes) {
        const process = normalizeProcessInfo(item)
        if (process) {
          processes.push(process)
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
    const platformValue = asString(source.platform)
    return {
      platform: platformValue.length > 0 ? platformValue : platform,
      supported: asBoolean(source.supported),
      status: asTaskStatus(source.status),
      updatedAt,
      updatedAtLabel: updatedAt === null ? null : formatClockTime(updatedAt),
      metrics: normalizeSystemMetrics(source.metrics),
      processes,
      processCount:
        asNonNegativeInteger(source.processCount) ?? processes.length,
      warnings
    }
  } catch {
    return createEmptyTaskSnapshot(platform, 'failed')
  }
}

/** 进程树节点 */
export interface ProcessTreeNode {
  process: ProcessInfo
  children: ProcessTreeNode[]
}

/** 进程树扁平化后的行 */
export interface ProcessTreeRow {
  process: ProcessInfo
  depth: number
  hasChildren: boolean
  collapsed: boolean
}

/**
 * 由进程列表构建进程树。
 *
 * 父进程不存在、父子相同或形成环时视为根节点；重复 PID 只保留首个。
 * 节点顺序保持进程列表中的出现顺序，不抛异常。
 */
export function buildProcessTree(processes: ProcessInfo[]): ProcessTreeNode[] {
  const nodes = new Map<number, ProcessTreeNode>()
  for (const process of processes) {
    if (!nodes.has(process.pid)) {
      nodes.set(process.pid, { process, children: [] })
    }
  }

  const parentOf = new Map<number, number>()
  for (const [pid, node] of nodes) {
    const parentPid = node.process.parentPid
    if (parentPid !== null && parentPid !== pid && nodes.has(parentPid)) {
      parentOf.set(pid, parentPid)
    }
  }

  // 打断环：从每个节点向上追溯，一旦重回已访问节点，就断开当前节点的父链
  for (const pid of nodes.keys()) {
    const seen = new Set<number>()
    let current: number | undefined = pid
    while (current !== undefined && !seen.has(current)) {
      seen.add(current)
      current = parentOf.get(current)
    }
    if (current !== undefined) {
      parentOf.delete(pid)
    }
  }

  const roots: ProcessTreeNode[] = []
  for (const node of nodes.values()) {
    const parentPid = parentOf.get(node.process.pid)
    const parent = parentPid === undefined ? undefined : nodes.get(parentPid)
    if (parent) {
      parent.children.push(node)
    } else {
      roots.push(node)
    }
  }
  return roots
}

/**
 * 将进程树按深度优先扁平化为表格行，折叠节点的子节点不输出。
 * collapsed 为被折叠的 PID 集合；重复访问的节点会被跳过，避免异常数据导致死循环。
 */
export function flattenProcessTree(
  nodes: ProcessTreeNode[],
  collapsed: ReadonlySet<number> = new Set()
): ProcessTreeRow[] {
  const rows: ProcessTreeRow[] = []
  const visited = new Set<number>()

  const walk = (list: ProcessTreeNode[], depth: number): void => {
    for (const node of list) {
      const pid = node.process.pid
      if (visited.has(pid)) {
        continue
      }
      visited.add(pid)
      const hasChildren = node.children.length > 0
      const isCollapsed = collapsed.has(pid)
      rows.push({ process: node.process, depth, hasChildren, collapsed: isCollapsed })
      if (hasChildren && !isCollapsed) {
        walk(node.children, depth + 1)
      }
    }
  }

  walk(nodes, 0)
  return rows
}

/** 按应用分组结果 */
export interface ProcessAppGroup {
  key: string
  label: string
  processes: ProcessInfo[]
  totalCpuPercent: number
  totalMemoryBytes: number
  totalDiskBytesPerSec: number
}

/** 取路径最后一段；无路径时返回空串 */
function baseName(path: string): string {
  const normalized = path.replace(/[\\/]+$/, '')
  const index = Math.max(
    normalized.lastIndexOf('/'),
    normalized.lastIndexOf('\\')
  )
  return index >= 0 ? normalized.slice(index + 1) : normalized
}

/** 进程所属应用标识：优先可执行文件名，其次进程名 */
function appKeyOf(process: ProcessInfo): string {
  const exeBase = process.exe ? baseName(process.exe) : ''
  const key = exeBase || process.name
  return key.toLowerCase().replace(/\.exe$/i, '')
}

/** 应用展示名称：优先可执行文件名，其次进程名 */
function appLabelOf(process: ProcessInfo): string {
  const exeBase = process.exe ? baseName(process.exe) : ''
  const label = exeBase || process.name
  return label.replace(/\.exe$/i, '') || '未知应用'
}

/**
 * 按应用（可执行文件名 / 进程名）分组并聚合 CPU、内存与磁盘速率。
 * 分组按总内存降序、名称升序排列；组内保持输入顺序。
 */
export function groupProcessesByApp(
  processes: ProcessInfo[]
): ProcessAppGroup[] {
  const groups = new Map<string, ProcessAppGroup>()
  for (const process of processes) {
    const key = appKeyOf(process)
    const group = groups.get(key)
    if (group) {
      group.processes.push(process)
      group.totalCpuPercent += process.cpuPercent
      group.totalMemoryBytes += process.memoryBytes
      group.totalDiskBytesPerSec +=
        process.diskReadBytesPerSec + process.diskWriteBytesPerSec
      continue
    }
    groups.set(key, {
      key,
      label: appLabelOf(process),
      processes: [process],
      totalCpuPercent: process.cpuPercent,
      totalMemoryBytes: process.memoryBytes,
      totalDiskBytesPerSec:
        process.diskReadBytesPerSec + process.diskWriteBytesPerSec
    })
  }
  return [...groups.values()].sort((left, right) => {
    if (right.totalMemoryBytes !== left.totalMemoryBytes) {
      return right.totalMemoryBytes - left.totalMemoryBytes
    }
    return compareText(left.label, right.label)
  })
}

/** 纯文本比较：小写后按字典序，避免受本地化差异影响 */
function compareText(left: string, right: string): number {
  const a = left.toLowerCase()
  const b = right.toLowerCase()
  if (a === b) {
    return 0
  }
  return a < b ? -1 : 1
}

/**
 * 按关键词过滤进程：匹配名称、PID、可执行文件路径与命令行，不区分大小写。
 * 关键词为空时返回原数组的浅拷贝。
 */
export function filterProcesses(
  processes: ProcessInfo[],
  keyword: string
): ProcessInfo[] {
  const query = keyword.trim().toLowerCase()
  if (query.length === 0) {
    return [...processes]
  }
  return processes.filter((process) => {
    if (process.name.toLowerCase().includes(query)) {
      return true
    }
    if (String(process.pid).includes(query)) {
      return true
    }
    if (process.exe && process.exe.toLowerCase().includes(query)) {
      return true
    }
    if (process.command && process.command.toLowerCase().includes(query)) {
      return true
    }
    return false
  })
}

/** 排序字段取值；磁盘按读 + 写速率合计 */
function sortValueOf(process: ProcessInfo, key: ProcessSortKey): number | string {
  switch (key) {
    case 'name':
      return process.name
    case 'pid':
      return process.pid
    case 'cpu':
      return process.cpuPercent
    case 'memory':
      return process.memoryBytes
    case 'disk':
      return process.diskReadBytesPerSec + process.diskWriteBytesPerSec
    case 'status':
      return process.status
  }
}

/**
 * 进程排序：不修改入参，返回新数组。
 * 数值字段按大小比较，文本字段忽略大小写比较；相等时按 PID 升序保持稳定。
 */
export function sortProcesses(
  processes: ProcessInfo[],
  key: ProcessSortKey,
  direction: SortDirection = 'asc'
): ProcessInfo[] {
  const factor = direction === 'desc' ? -1 : 1
  return [...processes].sort((left, right) => {
    const a = sortValueOf(left, key)
    const b = sortValueOf(right, key)
    let result = 0
    if (typeof a === 'number' && typeof b === 'number') {
      result = a - b
    } else {
      result = compareText(String(a), String(b))
    }
    if (result !== 0) {
      return result * factor
    }
    return left.pid - right.pid
  })
}

/** 字节格式化：B / KB / MB / GB / TB / PB；非法值显示占位符 */
export function formatBytes(bytes: number | null | undefined): string {
  if (
    bytes === null ||
    bytes === undefined ||
    !Number.isFinite(bytes) ||
    bytes < 0
  ) {
    return '—'
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} B`
  }
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < BYTE_UNITS.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  return `${value.toFixed(1)} ${BYTE_UNITS[unitIndex]}`
}

/** 速率格式化：字节 / 秒；非法值显示占位符 */
export function formatRate(bytesPerSec: number | null | undefined): string {
  if (
    bytesPerSec === null ||
    bytesPerSec === undefined ||
    !Number.isFinite(bytesPerSec) ||
    bytesPerSec < 0
  ) {
    return '—'
  }
  return `${formatBytes(bytesPerSec)}/s`
}

/** 时长格式化：秒 → 「X 天 X 小时 / X 小时 X 分 / X 分 X 秒 / X 秒」 */
export function formatUptime(seconds: number | null | undefined): string {
  if (
    seconds === null ||
    seconds === undefined ||
    !Number.isFinite(seconds) ||
    seconds < 0
  ) {
    return '—'
  }
  const total = Math.floor(seconds)
  if (total < 60) {
    return `${total} 秒`
  }
  if (total < 3600) {
    const minutes = Math.floor(total / 60)
    const restSeconds = total % 60
    return restSeconds > 0 ? `${minutes} 分 ${restSeconds} 秒` : `${minutes} 分`
  }
  if (total < 86400) {
    const hours = Math.floor(total / 3600)
    const minutes = Math.floor((total % 3600) / 60)
    return minutes > 0 ? `${hours} 小时 ${minutes} 分` : `${hours} 小时`
  }
  const days = Math.floor(total / 86400)
  const hours = Math.floor((total % 86400) / 3600)
  return hours > 0 ? `${days} 天 ${hours} 小时` : `${days} 天`
}
