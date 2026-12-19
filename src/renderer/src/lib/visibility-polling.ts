// 可见性轮询控制器：面板可见、页面可见且窗口有焦点时才运行定时器。
// 任务与设备面板共用，避免两份几乎相同的启停逻辑。

export interface VisibilityPollingOptions {
  /** 轮询间隔（毫秒） */
  intervalMs: number
  /** 额外的前置条件（如任务面板的暂停状态）；页面可见性与窗口焦点由控制器负责 */
  canPoll?: () => boolean
  /** 定时器首次启动前调用；保持调用方原有的首刷语义 */
  onStart: () => void
  /** 每个轮询周期调用，参数为当前轮询前置条件；是否跳过请求由调用方决定 */
  onTick: (canPoll: () => boolean) => void
}

export interface VisibilityPolling {
  /** 更新面板可见性并按需启停定时器 */
  setVisible: (visible: boolean) => void
  /** 按当前条件重新评估定时器 */
  sync: () => void
  /** 停止定时器 */
  stop: () => void
  /** 挂载页面可见性与窗口焦点监听 */
  attach: () => void
  /** 移除页面可见性与窗口焦点监听 */
  detach: () => void
  /** 当前是否满足轮询前置条件 */
  canPoll: () => boolean
}

export function createVisibilityPolling(
  options: VisibilityPollingOptions
): VisibilityPolling {
  let visible = false
  let timer: number | null = null

  const canPoll = (): boolean =>
    visible &&
    document.visibilityState === 'visible' &&
    document.hasFocus() &&
    (options.canPoll?.() ?? true)

  const stop = (): void => {
    if (timer !== null) {
      window.clearInterval(timer)
      timer = null
    }
  }

  const start = (): void => {
    if (timer !== null) {
      return
    }
    options.onStart()
    timer = window.setInterval(() => {
      options.onTick(canPoll)
    }, options.intervalMs)
  }

  const sync = (): void => {
    if (!canPoll()) {
      stop()
      return
    }
    start()
  }

  const handleWake = (): void => {
    sync()
  }

  const attach = (): void => {
    document.addEventListener('visibilitychange', handleWake)
    window.addEventListener('focus', handleWake)
    window.addEventListener('blur', handleWake)
  }

  const detach = (): void => {
    document.removeEventListener('visibilitychange', handleWake)
    window.removeEventListener('focus', handleWake)
    window.removeEventListener('blur', handleWake)
  }

  const setVisible = (next: boolean): void => {
    visible = next
    sync()
  }

  return { setVisible, sync, stop, attach, detach, canPoll }
}
