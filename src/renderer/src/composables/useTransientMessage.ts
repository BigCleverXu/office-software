import { ref } from 'vue'
import { useTimeoutFn } from '@vueuse/core'

/** 瞬时提示：展示后默认 3 秒自动清空。 */
export function useTransientMessage(durationMs = 3000) {
  const message = ref('')
  const { start } = useTimeoutFn(
    () => {
      message.value = ''
    },
    durationMs,
    { immediate: false }
  )

  const show = (next: string): void => {
    message.value = next
    start()
  }

  /** 立即清空；挂起的定时器仍会按时把空串再写一次，与直接改 ref 等价 */
  const clear = (): void => {
    message.value = ''
  }

  return { message, show, clear }
}
