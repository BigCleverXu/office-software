import dayjs from 'dayjs'
import { formatBytes as formatSharedBytes } from '@shared/update'

/** 文件名高亮分段：match 为真时按命中部分渲染 */
export interface HighlightSegment {
  text: string
  match: boolean
}

/** 千分位格式化器，复用实例避免重复创建 */
const COUNT_FORMATTER = new Intl.NumberFormat('zh-CN')

/**
 * 文件大小：B / KB / MB / GB，保留一位小数。
 * 空文件与非法值显示 0 B，单位换算复用更新模块的实现。
 */
export function formatBytes(size: number): string {
  if (!Number.isFinite(size) || size <= 0) {
    return '0 B'
  }
  return formatSharedBytes(size)
}

/**
 * 本地时区 `YYYY-MM-DD HH:mm`。
 * 时间戳为 0 或非法值时返回占位符 `--`。
 */
export function formatModifiedAt(timestamp: number): string {
  if (!Number.isFinite(timestamp) || timestamp <= 0) {
    return '--'
  }
  return dayjs(timestamp).format('YYYY-MM-DD HH:mm')
}

/**
 * 按关键词做不区分大小写的分段，供模板用 v-for 渲染高亮（禁止 v-html）。
 * 关键词为空时返回整段非命中。
 */
export function splitHighlight(
  name: string,
  keyword: string
): HighlightSegment[] {
  const query = keyword.trim().toLowerCase()
  if (!query) {
    return [{ text: name, match: false }]
  }

  const lowerName = name.toLowerCase()
  const segments: HighlightSegment[] = []
  let cursor = 0
  let index = lowerName.indexOf(query)

  while (index !== -1) {
    if (index > cursor) {
      segments.push({ text: name.slice(cursor, index), match: false })
    }
    segments.push({
      text: name.slice(index, index + query.length),
      match: true
    })
    cursor = index + query.length
    index = lowerName.indexOf(query, cursor)
  }

  if (cursor < name.length) {
    segments.push({ text: name.slice(cursor), match: false })
  }

  return segments.length > 0 ? segments : [{ text: name, match: false }]
}

/**
 * 路径中间省略：保留盘符（或 POSIX 根）与末尾目录，中间折叠为 `…`。
 * 头部在分隔符边界截断，尾部从分隔符之后开始，避免出现半个目录名。
 */
export function truncatePathMiddle(path: string, maxLength = 64): string {
  if (!path || path.length <= maxLength) {
    return path
  }

  const separator = path.includes('\\') ? '\\' : '/'
  // 省略号占 1 个字符，剩余长度按头部 1/3、尾部 2/3 分配
  const available = Math.max(2, maxLength - 1)
  const headBudget = Math.max(1, Math.floor(available / 3))
  const tailBudget = Math.max(1, available - headBudget)

  // 头部：回退到最近的分隔符边界，保证不出现半个目录名且不以分隔符结尾
  const headCut = path.slice(0, headBudget).lastIndexOf(separator)
  const head = headCut > 0 ? path.slice(0, headCut) : ''

  // 尾部：对齐到分隔符之后，保证从完整目录名开始
  const tailSlice = path.slice(path.length - tailBudget)
  const tailOffset = tailSlice.indexOf(separator)
  if (tailOffset === -1) {
    // 路径中无可用分隔符（超长单文件名）：退化为定长首尾切片
    return path.slice(0, headBudget) + '…' + path.slice(-tailBudget)
  }

  const tail = tailSlice.slice(tailOffset + 1)
  return `${head}${separator}…${separator}${tail}`
}

/** 数值千分位，非法值按 0 处理 */
export function formatCount(value: number): string {
  if (!Number.isFinite(value)) {
    return '0'
  }
  return COUNT_FORMATTER.format(value)
}
