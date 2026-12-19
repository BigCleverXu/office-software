// 任务 / 设备快照的状态文案：多处面板共用，保证文案一致。

/** 快照状态；任务与设备的状态联合一致 */
export type SnapshotStatus = 'loading' | 'ready' | 'partial' | 'failed'

export interface SnapshotStatusInput {
  /** 任务面板支持暂停：暂停时优先展示暂停提示 */
  paused?: boolean
  refreshing: boolean
  loaded: boolean
  status: SnapshotStatus
  updatedAtLabel: string | null
}

/** 顶部状态文案：暂停 / 刷新优先，其次按快照状态与更新时间组合 */
export function snapshotStatusText(input: SnapshotStatusInput): string {
  if (input.paused) {
    return '已暂停 · 保留最后快照'
  }
  if (input.refreshing) {
    return '刷新中…'
  }
  if (!input.loaded) {
    return '加载中…'
  }
  const { status, updatedAtLabel } = input
  switch (status) {
    case 'loading':
      return '加载中…'
    case 'partial':
      return updatedAtLabel ? `部分可用 · 已更新 ${updatedAtLabel}` : '部分可用'
    case 'failed':
      return '读取失败'
    default:
      return updatedAtLabel ? `已更新 ${updatedAtLabel}` : '暂无数据'
  }
}
