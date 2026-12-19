import { computed, ref, watch } from 'vue'

/**
 * 可关闭告警条：告警内容变化时自动重新展开，最多展示 3 条。
 * 设备与任务面板共用，避免收起与重置逻辑各写一份。
 */
export function useDismissibleWarnings(getWarnings: () => string[]) {
  const warningsDismissed = ref(false)

  watch(
    () => getWarnings().join('\n'),
    () => {
      warningsDismissed.value = false
    }
  )

  const showWarnings = computed(
    () => getWarnings().length > 0 && !warningsDismissed.value
  )

  const visibleWarnings = computed(() => getWarnings().slice(0, 3))

  const extraWarningCount = computed(() =>
    Math.max(0, getWarnings().length - 3)
  )

  const dismissWarnings = (): void => {
    warningsDismissed.value = true
  }

  return { showWarnings, visibleWarnings, extraWarningCount, dismissWarnings }
}
