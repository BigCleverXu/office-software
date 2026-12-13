// 局域网第二屏模块共享契约：类型 + 常量 + 纯函数
// 与 Rust 侧 DTO 同构（camelCase），渲染层与主进程契约共用

/** 采集来源类别：整块显示器 / 单个窗口 / 自定义区域 */
export type DeskMateSourceKind = 'monitor' | 'window' | 'region'

/** 采集区域（屏幕坐标系，单位为物理像素） */
export interface DeskMateRegion {
  x: number
  y: number
  width: number
  height: number
}

/** 当前选择的采集来源：区域裁剪仅对 monitor / window 有意义 */
export interface DeskMateSource {
  kind: DeskMateSourceKind
  /** 显示器 id 或窗口 id */
  id: string
  /** 展示名，如「内建显示器」或「Safari — 文档」 */
  label: string
  /** 自定义裁剪区域，整屏采集为 null */
  region: DeskMateRegion | null
}

/** 画质档位：自动按阶梯降档，其余为固定档 */
export type DeskMateQuality = 'auto' | 'high' | 'balanced' | 'saver'

/** 可采集的显示器 */
export interface DeskMateMonitor {
  id: string
  name: string
  width: number
  height: number
  isPrimary: boolean
  scaleFactor: number
}

/** 可采集的窗口 */
export interface DeskMateWindow {
  id: string
  appName: string
  title: string
  width: number
  height: number
}

/** 一次枚举得到的全部采集来源 */
export interface DeskMateSources {
  monitors: DeskMateMonitor[]
  windows: DeskMateWindow[]
}

/** 当前在线的观看端（平板浏览器） */
export interface DeskMateViewer {
  id: string
  /** 由 User-Agent 推断的设备名，如「iPad · Safari」 */
  name: string
  /** 对端 IP 地址 */
  address: string
  /** 连接建立时间戳（毫秒） */
  connectedAt: number
  /** 往返延迟毫秒，尚未测得为 null */
  rttMs: number | null
  fps: number
  droppedFrames: number
  /** 传输模式：WebSocket 传输 H.264 低延迟流，或 HTTP 轮询 JPEG */
  mode: 'h264' | 'jpeg'
  /** 当前实际画质档位，如 `1080p30 / 5 Mbps` */
  quality: string
}

/** 已配对设备：允许免配对码再次连接 */
export interface DeskMatePairedDevice {
  id: string
  name: string
  createdAt: number
  lastSeenAt: number | null
  online: boolean
}

/** 编码与传输的实时指标 */
export interface DeskMateMetrics {
  fps: number
  /** 码率，单位 bps */
  bitrate: number
  /** 单帧编码耗时（毫秒） */
  encodeMs: number
  viewers: number
  /** 端到端延迟毫秒，未测得为 null */
  latencyMs: number | null
  droppedFrames: number
}

/** 局域网服务状态 */
export type DeskMateServerState = 'stopped' | 'starting' | 'listening' | 'error'

/** 系统屏幕录制权限状态 */
export type DeskMatePermission = 'unknown' | 'granted' | 'denied'

/** 模块整体状态 */
export interface DeskMateState {
  server: DeskMateServerState
  /** 监听端口，未启动为 null */
  port: number | null
  /** 全部可用局域网地址 */
  addresses: string[]
  /** 优先展示的局域网地址（用于生成二维码链接） */
  primaryAddress: string | null
  /** 当前配对码，未生成或已过期为 null */
  pairingCode: string | null
  /** 配对码过期时间戳（毫秒） */
  pairingCodeExpiresAt: number | null
  /** 配对链接的二维码（data URL） */
  qrDataUrl: string | null
  source: DeskMateSource | null
  /** 是否正在推送画面 */
  casting: boolean
  /** 是否暂停推送（保持连接） */
  paused: boolean
  quality: DeskMateQuality
  viewers: DeskMateViewer[]
  pairedDevices: DeskMatePairedDevice[]
  metrics: DeskMateMetrics | null
  screenPermission: DeskMatePermission
  /** 失败原因（中文），无错误为 null */
  error: string | null
  maxViewers: number
  /** 当前平台是否支持采集（macOS / Windows 为 true） */
  supported: boolean
  /** 平台标识，如 darwin-arm64 */
  platform: string
}

/** 渲染进程可用的第二屏 API */
export interface DeskMateApi {
  getState(): Promise<DeskMateState>
  listSources(): Promise<DeskMateSources>
  /** 生成来源预览图（data URL）；maxWidth 为预览最大宽度（像素），省略时由后端取默认值 */
  previewSource(source: DeskMateSource, maxWidth?: number): Promise<string>
  /** 预检权限并分配端口，不开始推流 */
  prepare(): Promise<DeskMateState>
  start(
    source: DeskMateSource,
    quality?: DeskMateQuality
  ): Promise<DeskMateState>
  /** 停止推流，保留服务与配对 */
  stop(): Promise<DeskMateState>
  /** 关闭服务并断开全部观看端 */
  closeServer(): Promise<DeskMateState>
  setQuality(quality: DeskMateQuality): Promise<DeskMateState>
  refreshPairing(): Promise<DeskMateState>
  disconnectViewer(id: string): Promise<DeskMateState>
  removePairedDevice(id: string): Promise<DeskMateState>
  openPermissionSettings(kind: 'screen' | 'localNetwork'): Promise<void>
  onStateChanged(callback: (state: DeskMateState) => void): () => void
  onMetrics(callback: (metrics: DeskMateMetrics) => void): () => void
}

/** 第二屏模块广播事件名 */
export const DESKMATE_EVENTS = {
  stateChanged: 'deskmate:state-changed',
  metrics: 'deskmate:metrics'
} as const

/** 端口分配区间起始值（含） */
export const DESKMATE_PORT_START = 47820

/** 端口分配区间结束值（含） */
export const DESKMATE_PORT_END = 47829

/** 同时在线观看端上限 */
export const DESKMATE_MAX_VIEWERS = 4

/** 已配对设备上限 */
export const DESKMATE_MAX_PAIRED_DEVICES = 8

/** 默认画质：自动 */
export const DEFAULT_DESKMATE_QUALITY: DeskMateQuality = 'auto'

/** 画质档位选项 */
export const DESKMATE_QUALITY_OPTIONS: ReadonlyArray<{
  value: DeskMateQuality
  label: string
  description: string
}> = [
  {
    value: 'auto',
    label: '自动',
    description: '根据网络状况自动升降画质'
  },
  {
    value: 'saver',
    label: '流畅',
    description: '低带宽优先，适合无线网络较差时使用'
  },
  {
    value: 'balanced',
    label: '均衡',
    description: '画面与延迟平衡，适合日常演示'
  },
  {
    value: 'high',
    label: '高清',
    description: '优先画质，适合同一路由器下的近距离观看'
  }
]

/** 自动模式的画质阶梯：从高到低依次尝试，拥塞时逐级下降 */
export const DESKMATE_QUALITY_LADDER: ReadonlyArray<{
  height: 1080 | 720 | 540
  fps: 30 | 24 | 20
  /** 目标码率，单位 bps */
  bitrate: number
}> = [
  { height: 1080, fps: 30, bitrate: 8_000_000 },
  { height: 1080, fps: 30, bitrate: 5_000_000 },
  { height: 720, fps: 30, bitrate: 4_000_000 },
  { height: 720, fps: 24, bitrate: 2_500_000 },
  { height: 540, fps: 20, bitrate: 1_200_000 }
]

/** 设备平台识别规则：按特异性从高到低排列 */
const VIEWER_PLATFORMS: ReadonlyArray<{ pattern: RegExp; label: string }> = [
  { pattern: /iPad/i, label: 'iPad' },
  { pattern: /iPhone|iPod/i, label: 'iPhone' },
  { pattern: /Android/i, label: 'Android 平板' },
  { pattern: /Macintosh|Mac OS X/i, label: 'Mac' },
  { pattern: /Windows/i, label: 'Windows' }
]

/**
 * 浏览器识别规则：Edge 的 UA 同时包含 Chrome，Chrome 又包含 Safari，
 * 因此必须按 Edge → 国产浏览器 → Chrome → Firefox → Safari 的顺序匹配。
 */
const VIEWER_BROWSERS: ReadonlyArray<{ pattern: RegExp; label: string }> = [
  { pattern: /Edg[A-Z]?\//i, label: 'Edge' },
  { pattern: /HuaweiBrowser|HarmonyOS/i, label: '华为浏览器' },
  { pattern: /MiuiBrowser|XiaoMi|MiBro/i, label: '小米浏览器' },
  { pattern: /Chrome|CriOS/i, label: 'Chrome' },
  { pattern: /Firefox|FxiOS/i, label: 'Firefox' },
  { pattern: /Safari/i, label: 'Safari' }
]

/** 画质白名单 */
const DESKMATE_QUALITIES: readonly DeskMateQuality[] = [
  'auto',
  'high',
  'balanced',
  'saver'
]

/** 非法或缺失时的设备名 */
const UNKNOWN_VIEWER_NAME = '未知设备'

/** 画质白名单校验：非法值回退为自动 */
export function normalizeDeskMateQuality(value: unknown): DeskMateQuality {
  return typeof value === 'string' &&
    (DESKMATE_QUALITIES as readonly string[]).includes(value)
    ? (value as DeskMateQuality)
    : DEFAULT_DESKMATE_QUALITY
}

/**
 * 由 User-Agent 推断观看端名称：`iPad · Safari`。
 * 平台或浏览器缺一不可时只显示识别到的一项，全部无法识别返回「未知设备」。
 */
export function describeViewerName(userAgent: string): string {
  const agent = typeof userAgent === 'string' ? userAgent.trim() : ''
  if (!agent) {
    return UNKNOWN_VIEWER_NAME
  }
  const platform = VIEWER_PLATFORMS.find((item) => item.pattern.test(agent))
  const browser = VIEWER_BROWSERS.find((item) => item.pattern.test(agent))
  if (platform && browser) {
    return `${platform.label} · ${browser.label}`
  }
  return platform?.label ?? browser?.label ?? UNKNOWN_VIEWER_NAME
}

/** 码率 → 可读文案：`8.0 Mbps` / `1.2 Kbps` / `0 bps`；非法或负数返回 `0 bps` */
export function formatBitrate(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) {
    return '0 bps'
  }
  if (bps >= 1_000_000) {
    return `${(bps / 1_000_000).toFixed(1)} Mbps`
  }
  if (bps >= 1_000) {
    return `${(bps / 1_000).toFixed(1)} Kbps`
  }
  return `${Math.round(bps)} bps`
}

/** IPv4 四段字面量 */
const IPV4_PATTERN = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/

/**
 * 是否为局域网私有地址：10/8、172.16-31/12、192.168/16 与回环 127/8
 * （回环视为私有，便于本机联调）；169.254 链路本地与其他地址一律返回 false。
 */
export function isPrivateAddress(address: string): boolean {
  const match = IPV4_PATTERN.exec(address.trim())
  if (!match) {
    return false
  }
  const octets = match.slice(1).map((part) => Number.parseInt(part, 10))
  if (octets.some((octet) => octet > 255)) {
    return false
  }
  const [first, second] = octets
  if (first === 10 || first === 127) {
    return true
  }
  if (first === 172) {
    return second >= 16 && second <= 31
  }
  if (first === 192) {
    return second === 168
  }
  return false
}
