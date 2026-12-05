import { reactive, watch } from 'vue'
import type { AppIconRequest, ProcessInfo } from '@shared/tasks'

/** 单次 IPC 请求的最大图标数量 */
export const APP_ICON_BATCH_SIZE = 24

/** 进程对应的图标缓存键：优先可执行文件路径，无路径时回退名称 */
export function appIconKey(process: ProcessInfo, platform: string): string {
  const windows = platform === 'win32'
  const exe = process.exe?.trim()
  if (exe) {
    return windows ? exe.toLowerCase() : exe
  }
  const name = process.name.trim()
  return `name:${windows ? name.toLowerCase() : name}`
}

/** 从进程列表计算尚未缓存的图标请求（去重并保持顺序） */
export function missingIconRequests(
  processes: ProcessInfo[],
  knownKeys: ReadonlySet<string>,
  platform: string
): AppIconRequest[] {
  const seen = new Set<string>()
  const requests: AppIconRequest[] = []
  for (const process of processes) {
    const key = appIconKey(process, platform)
    if (knownKeys.has(key) || seen.has(key)) {
      continue
    }
    seen.add(key)
    requests.push({
      key,
      name: process.name,
      exe: process.exe?.trim() || null
    })
  }
  return requests
}

/**
 * 按需批量加载进程应用图标。
 *
 * 进程快照每 2 秒更新一次，这里只请求尚未缓存的唯一应用键，并按批发送，
 * 避免把图标写入快照或对每个进程反复发起 IPC。
 */
export function useAppIcons(
  processes: () => ProcessInfo[],
  platform: () => string
): { iconOf: (process: ProcessInfo) => string | null } {
  const icons = reactive(new Map<string, string | null>())
  const pending = new Set<string>()
  let queue: Promise<void> = Promise.resolve()

  const loadBatch = async (requests: AppIconRequest[]): Promise<void> => {
    for (const request of requests) {
      pending.add(request.key)
    }
    try {
      const results = await window.api.tasks.getAppIcons(requests)
      const resultMap = new Map(
        results.map((result) => [result.key, result.icon])
      )
      for (const request of requests) {
        icons.set(request.key, resultMap.get(request.key) ?? null)
      }
    } catch {
      for (const request of requests) {
        icons.set(request.key, null)
      }
    } finally {
      for (const request of requests) {
        pending.delete(request.key)
      }
    }
  }

  const load = async (requests: AppIconRequest[]): Promise<void> => {
    for (let index = 0; index < requests.length; index += APP_ICON_BATCH_SIZE) {
      await loadBatch(requests.slice(index, index + APP_ICON_BATCH_SIZE))
    }
  }

  watch(
    [processes, platform],
    ([processList]) => {
      const known = new Set<string>([...icons.keys(), ...pending])
      const missing = missingIconRequests(processList, known, platform())
      if (missing.length === 0) {
        return
      }
      queue = queue.then(() => load(missing))
    },
    { immediate: true }
  )

  const iconOf = (process: ProcessInfo): string | null =>
    icons.get(appIconKey(process, platform())) ?? null

  return { iconOf }
}
