// 文件格式转换模块共享契约：类型 + 常量 + 纯函数
// 与 Rust 侧 DTO 同构（camelCase），渲染层与主进程契约共用

/** 单个文件的转换状态 */
export type ConvertStatus =
  'queued' | 'running' | 'done' | 'failed' | 'cancelled'

/** 格式类别 */
export type ConvertCategory =
  'image' | 'audio' | 'video' | 'document' | 'pdf' | 'other'

/** 格式目录中的一种格式（转换图的节点） */
export interface ConvertFormat {
  /** 格式 id，如 jpg / docx，与扩展名主形式一致 */
  id: string
  /** 展示名，如 JPG */
  displayName: string
  category: ConvertCategory
  /** 可识别的扩展名（小写、不含点） */
  extensions: string[]
  /** 是否有引擎可以写出该格式 */
  writable: boolean
  /** 支持写出该格式的引擎 id */
  engineIds: string[]
}

/** 转换引擎的可用状态 */
export interface ConvertEngine {
  id: string
  displayName: string
  available: boolean
  /** 探测到的版本号，未安装或未探测到为 null */
  version: string | null
  /** 不可用原因（中文），可用时为 null */
  reason: string | null
}

/** 引擎来源：内置 / 应用内安装 / 系统安装 / 未安装 */
export type EngineSource = 'builtin' | 'managed' | 'system' | 'missing'

/** 设置「转换引擎」分区中的一项 */
export interface EngineCatalogEntry {
  id: string
  displayName: string
  description: string
  available: boolean
  version: string | null
  source: EngineSource
  /** 应用内托管的版本，未托管为 null */
  managedVersion: string | null
  /** 托管安装占用的字节数，未托管为 null */
  installedBytes: number | null
  /** 当前平台安装包版本，无可用安装包为 null */
  packageVersion: string | null
  /** 当前平台安装包字节数，无可用安装包为 null */
  packageSize: number | null
  /** 安装包对应的平台标识，如 darwin-arm64 */
  platform: string | null
  license: string | null
  sourceUrl: string | null
  /** 当前平台是否支持应用内安装 */
  installable: boolean
  /** 不支持应用内安装的原因（中文） */
  unsupportedReason: string | null
  /** 是否有该引擎的安装正在进行 */
  installing: boolean
}

/** 引擎安装阶段 */
export type EngineInstallPhase =
  | 'downloading'
  | 'verifying'
  | 'extracting'
  | 'installing'
  | 'done'
  | 'failed'
  | 'cancelled'

/** 引擎安装进度事件载荷 */
export interface EngineInstallProgress {
  engineId: string
  phase: EngineInstallPhase
  receivedBytes: number
  totalBytes: number
  /** 0..100；未知总大小为 null */
  percent: number | null
  bytesPerSecond: number | null
  etaSeconds: number | null
  /** 失败原因（中文），非失败为 null */
  error: string | null
  /** 当前下载来源，未知或未开始下载为 null */
  source: 'official' | 'mirror' | null
  /** 来源展示名：官方源 / 国内加速 / 清华镜像，未知为 null */
  sourceLabel: string | null
  /** 第几次下载尝试，1 起；未开始为 0 */
  attempt: number
}

/** 某个目标格式对当前待转换文件的可转换性 */
export interface ConvertTargetCheck {
  formatId: string
  supported: boolean
  reason: string | null
}

/** 任务中的单个文件 */
export interface ConvertItem {
  id: string
  sourcePath: string
  sourceName: string
  /** 识别出的源格式 id，无法识别为 null */
  fromFormat: string | null
  status: ConvertStatus
  /** 进度 0..1 */
  progress: number
  outputPath: string | null
  error: string | null
}

/** 一次转换任务：一批文件 + 一个目标格式 */
export interface ConvertJob {
  id: string
  targetFormat: string
  /** 创建时间戳（毫秒） */
  createdAt: number
  items: ConvertItem[]
}

/** 引擎下载源偏好：自动（镜像优先并回退）/ 仅官方 / 优先国内镜像 */
export type ConvertDownloadSource = 'auto' | 'official' | 'mirror'

/** 输出与质量设置 */
export interface ConvertSettings {
  /** source：与源文件同目录；custom：写入 outputDir */
  outputMode: 'source' | 'custom'
  outputDir: string | null
  /** 图片质量 1..100 */
  imageQuality: number
  /** 引擎安装下载源，默认自动 */
  downloadSource: ConvertDownloadSource
}

/** 转换模块整体状态 */
export interface ConvertState {
  engines: ConvertEngine[]
  formats: ConvertFormat[]
  settings: ConvertSettings
  /** 本次会话最近的任务 */
  jobs: ConvertJob[]
}

/** 单项转换进度事件 */
export interface ConvertProgress {
  jobId: string
  itemId: string
  /** 进度 0..1 */
  progress: number
}

/** 渲染进程可用的转换 API */
export interface ConvertApi {
  getState: () => Promise<ConvertState>
  detectEngines: () => Promise<ConvertState>
  pickFiles: () => Promise<string[]>
  pickOutputDir: () => Promise<string | null>
  enqueue: (paths: string[], targetFormat: string) => Promise<ConvertJob>
  cancelItem: (jobId: string, itemId: string) => Promise<void>
  clearFinished: () => Promise<ConvertState>
  openOutput: (path: string) => Promise<void>
  revealOutput: (path: string) => Promise<void>
  updateSettings: (patch: Partial<ConvertSettings>) => Promise<ConvertSettings>
  /** 引擎目录（设置 → 转换引擎） */
  engineCatalog: () => Promise<EngineCatalogEntry[]>
  /** 启动应用内安装，进度通过 onEngineProgress 推送 */
  installEngine: (engineId: string) => Promise<void>
  /** 取消进行中的安装 */
  cancelEngineInstall: (engineId: string) => Promise<void>
  /** 卸载应用内托管的引擎 */
  uninstallEngine: (engineId: string) => Promise<void>
  /** 在系统浏览器中打开该引擎的官方页面 */
  openEngineSource: (engineId: string) => Promise<void>
  /** 检查各可写目标格式对给定源文件的可转换性 */
  checkTargets: (paths: string[]) => Promise<ConvertTargetCheck[]>
  onChanged: (callback: (state: ConvertState) => void) => () => void
  onProgress: (callback: (progress: ConvertProgress) => void) => () => void
  onEngineProgress: (
    callback: (progress: EngineInstallProgress) => void
  ) => () => void
}

/** 目标格式分组展示顺序 */
export const CONVERT_CATEGORY_ORDER: readonly ConvertCategory[] = [
  'image',
  'video',
  'audio',
  'document',
  'pdf',
  'other'
]

/** 类别中文名 */
export const CONVERT_CATEGORY_LABELS: Record<ConvertCategory, string> = {
  image: '图片',
  audio: '音频',
  video: '视频',
  document: '文档',
  pdf: 'PDF',
  other: '其他'
}

/** 状态中文名 */
export const CONVERT_STATUS_LABELS: Record<ConvertStatus, string> = {
  queued: '排队中',
  running: '转换中',
  done: '已完成',
  failed: '失败',
  cancelled: '已取消'
}

/** 引擎来源中文名 */
export const ENGINE_SOURCE_LABELS: Record<EngineSource, string> = {
  builtin: '内置',
  managed: '应用内安装',
  system: '系统安装',
  missing: '未安装'
}

/** 安装阶段中文名 */
export const ENGINE_INSTALL_PHASE_LABELS: Record<EngineInstallPhase, string> = {
  downloading: '下载中',
  verifying: '校验中',
  extracting: '解压中',
  installing: '安装中',
  done: '已完成',
  failed: '失败',
  cancelled: '已取消'
}

/** 目标格式检查缺失时的默认原因 */
export const TARGET_CHECK_MISSING_REASON = '暂不可用'

/** 体积单位，按 1024 进制递增 */
const SIZE_UNITS = ['B', 'KB', 'MB', 'GB'] as const

/** 下载源中文名 */
export const CONVERT_DOWNLOAD_SOURCE_LABELS: Record<
  ConvertDownloadSource,
  string
> = {
  auto: '自动',
  official: '官方源',
  mirror: '国内镜像'
}

/** 下载源说明 */
export const CONVERT_DOWNLOAD_SOURCE_HINTS: Record<
  ConvertDownloadSource,
  string
> = {
  auto: '优先国内镜像，失败回退官方',
  official: '仅使用官方地址',
  mirror: '优先国内镜像'
}

/** 默认设置：源目录输出、无自定义目录、图片质量 90、自动下载源 */
export const DEFAULT_CONVERT_SETTINGS: ConvertSettings = {
  outputMode: 'source',
  outputDir: null,
  imageQuality: 90,
  downloadSource: 'auto'
}

/** 加载完成前的初始状态 */
export const EMPTY_CONVERT_STATE: ConvertState = {
  engines: [],
  formats: [],
  settings: { ...DEFAULT_CONVERT_SETTINGS },
  jobs: []
}

/** 任务汇总：总数与各状态数量 */
export interface ConvertJobSummary {
  total: number
  done: number
  failed: number
  running: number
}

/** 类别 → 中文名 */
export function formatCategoryLabel(category: ConvertCategory): string {
  return CONVERT_CATEGORY_LABELS[category]
}

/** 状态 → 中文名 */
export function statusLabel(status: ConvertStatus): string {
  return CONVERT_STATUS_LABELS[status]
}

/** 0..1 进度 → 0..100 整数百分比，超出范围按边界截断 */
export function progressPercent(progress: number): number {
  if (!Number.isFinite(progress)) {
    return 0
  }
  return Math.round(Math.min(1, Math.max(0, progress)) * 100)
}

/** 取路径最后一段（兼容 / 与 \ 分隔符） */
export function fileBaseName(path: string): string {
  const segments = path.split(/[\\/]/)
  return segments[segments.length - 1] ?? ''
}

/** 统计任务中完成 / 失败 / 运行中的项数 */
export function summarizeJob(job: ConvertJob): ConvertJobSummary {
  let done = 0
  let failed = 0
  let running = 0
  for (const item of job.items) {
    if (item.status === 'done') {
      done += 1
    } else if (item.status === 'failed') {
      failed += 1
    } else if (item.status === 'running') {
      running += 1
    }
  }
  return { total: job.items.length, done, failed, running }
}

/**
 * 可选目标格式：仅保留「可写出且至少有一个可用引擎」的格式，按类别顺序排序。
 * 源格式兼容性不在此处判断——真正的路由由后端 enqueue 校验并返回具体错误，
 * 避免前端重复实现转换图；sourceFormats 仅用于调用方表达意图，暂不参与过滤。
 */
export function pickTargetFormats(
  state: ConvertState,
  _sourceFormats: (string | null)[]
): ConvertFormat[] {
  const availableEngines = new Set(
    state.engines
      .filter((engine) => engine.available)
      .map((engine) => engine.id)
  )
  return state.formats
    .filter(
      (format) =>
        format.writable &&
        format.engineIds.some((engineId) => availableEngines.has(engineId))
    )
    .sort(
      (left, right) =>
        CONVERT_CATEGORY_ORDER.indexOf(left.category) -
        CONVERT_CATEGORY_ORDER.indexOf(right.category)
    )
}

/** 指定引擎是否可用 */
export function isEngineAvailable(
  state: ConvertState,
  engineId: string
): boolean {
  return state.engines.some(
    (engine) => engine.id === engineId && engine.available
  )
}

/** 引擎来源 → 中文名 */
export function engineSourceLabel(source: EngineSource): string {
  return ENGINE_SOURCE_LABELS[source]
}

/** 安装阶段 → 中文名 */
export function engineInstallPhaseLabel(phase: EngineInstallPhase): string {
  return ENGINE_INSTALL_PHASE_LABELS[phase]
}

/** 下载源 → 中文名 */
export function downloadSourceLabel(source: ConvertDownloadSource): string {
  return CONVERT_DOWNLOAD_SOURCE_LABELS[source]
}

/** 下载源 → 说明文案 */
export function downloadSourceHint(source: ConvertDownloadSource): string {
  return CONVERT_DOWNLOAD_SOURCE_HINTS[source]
}

/**
 * 安装进度的来源展示名：优先后端给出的 sourceLabel（官方源 / 国内加速 / 清华镜像），
 * 其次按 source 回退，未知来源返回 null。
 */
export function progressSourceLabel(
  progress: EngineInstallProgress
): string | null {
  const label = progress.sourceLabel?.trim()
  if (label) {
    return label
  }
  if (progress.source === 'official') {
    return '官方源'
  }
  if (progress.source === 'mirror') {
    return '国内加速'
  }
  return null
}

/**
 * 字节数 → 可读体积：B / KB / MB / GB，KB 以上保留 1 位小数。
 * null 或非法值显示 `--`。
 */
export function formatFileSize(bytes: number | null): string {
  if (bytes === null || !Number.isFinite(bytes) || bytes < 0) {
    return '--'
  }
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < SIZE_UNITS.length - 1) {
    value /= 1024
    unitIndex += 1
  }
  if (unitIndex === 0) {
    return `${Math.round(value)} ${SIZE_UNITS[0]}`
  }
  return `${value.toFixed(1)} ${SIZE_UNITS[unitIndex]}`
}

/** 下载速度：`3.4 MB/s`；null 或非法值显示 `--` */
export function formatSpeed(bytesPerSecond: number | null): string {
  if (
    bytesPerSecond === null ||
    !Number.isFinite(bytesPerSecond) ||
    bytesPerSecond < 0
  ) {
    return '--'
  }
  return `${formatFileSize(bytesPerSecond)}/s`
}

/**
 * 剩余时间：`剩余 10 秒` / `剩余 1 分 20 秒` / `剩余 1 小时 2 分`；
 * 秒数未知时显示 `剩余时间计算中`。
 */
export function formatEta(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) {
    return '剩余时间计算中'
  }
  const total = Math.round(seconds)
  if (total < 60) {
    return `剩余 ${total} 秒`
  }
  if (total < 3600) {
    const minutes = Math.floor(total / 60)
    const rest = total % 60
    return rest === 0 ? `剩余 ${minutes} 分` : `剩余 ${minutes} 分 ${rest} 秒`
  }
  const hours = Math.floor(total / 3600)
  const minutes = Math.floor((total % 3600) / 60)
  return minutes === 0
    ? `剩余 ${hours} 小时`
    : `剩余 ${hours} 小时 ${minutes} 分`
}

/**
 * 安装进度百分比：优先使用后端 percent，其次按已下载 / 总字节计算；
 * 结果 clamp 到 0..100 取整，总大小未知返回 null。
 */
export function installPercent(progress: EngineInstallProgress): number | null {
  const percent = progress.percent
  if (typeof percent === 'number' && Number.isFinite(percent)) {
    return Math.round(Math.min(100, Math.max(0, percent)))
  }
  const total = progress.totalBytes
  if (!Number.isFinite(total) || total <= 0) {
    return null
  }
  const received =
    Number.isFinite(progress.receivedBytes) && progress.receivedBytes > 0
      ? progress.receivedBytes
      : 0
  return Math.round(Math.min(1, received / total) * 100)
}

/** 弹窗中的一种目标格式及其可用状态 */
export interface ConvertTargetOption {
  format: ConvertFormat
  supported: boolean
  /** 不可用原因（中文），可用为 null */
  reason: string | null
}

/** 按类别分组的可写目标格式 */
export interface ConvertTargetGroup {
  category: ConvertCategory
  label: string
  items: ConvertTargetOption[]
}

/**
 * 按类别顺序分组目标格式：只保留 writable 格式；
 * 后端未返回检查结果的格式视为不可用，原因「暂不可用」。
 */
export function groupTargetChecks(
  checks: ConvertTargetCheck[],
  formats: ConvertFormat[]
): ConvertTargetGroup[] {
  const byId = new Map(checks.map((check) => [check.formatId, check]))
  const groups: ConvertTargetGroup[] = []
  for (const category of CONVERT_CATEGORY_ORDER) {
    const items: ConvertTargetOption[] = formats
      .filter((format) => format.writable && format.category === category)
      .map((format) => {
        const check = byId.get(format.id)
        return {
          format,
          supported: check?.supported ?? false,
          reason: check ? check.reason : TARGET_CHECK_MISSING_REASON
        }
      })
    if (items.length > 0) {
      groups.push({
        category,
        label: CONVERT_CATEGORY_LABELS[category],
        items
      })
    }
  }
  return groups
}

/** 弹窗默认选中的目标格式：第一个可用的可写格式，全部不可用返回 null */
export function defaultTargetId(
  checks: ConvertTargetCheck[],
  formats: ConvertFormat[]
): string | null {
  for (const group of groupTargetChecks(checks, formats)) {
    const option = group.items.find((item) => item.supported)
    if (option) {
      return option.format.id
    }
  }
  return null
}
