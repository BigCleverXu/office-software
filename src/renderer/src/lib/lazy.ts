// 渲染层按需加载：统一异步组件的加载占位、失败兜底与重试策略

import { defineAsyncComponent, type Component } from 'vue'
import AsyncFallback from '@/components/AsyncFallback.vue'

/**
 * 最大重试次数。
 * Vue 传入的 attempts 是「第几次失败」且从 1 开始，因此 attempts 为 1、2 时继续重试，
 * 第 3 次失败放弃：最多 3 次加载尝试，即 2 次重试。
 */
const MAX_RETRY = 2

/** 重试间隔（毫秒） */
const RETRY_DELAY = 300

/** 异步组件加载器：返回模块的默认导出组件 */
export type LazyLoader = () => Promise<{ default: Component }>

/**
 * 创建按需加载的异步组件。
 * 统一走此入口，便于模块面板、游戏与弹窗共享加载/错误兜底与重试策略。
 */
export function lazy(loader: LazyLoader): Component {
  return defineAsyncComponent({
    loader,
    loadingComponent: AsyncFallback,
    errorComponent: AsyncFallback,
    onError(_error, retry, fail, attempts) {
      // attempts 取值 1～MAX_RETRY 时重试，之后放弃
      if (attempts <= MAX_RETRY) {
        setTimeout(retry, RETRY_DELAY)
        return
      }
      fail()
    }
  })
}
