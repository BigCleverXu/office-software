import { describe, expect, it } from 'vitest'
import { nextTick, ref } from 'vue'
import { useDismissibleWarnings } from '../../../src/renderer/src/composables/useDismissibleWarnings'

describe('useDismissibleWarnings', () => {
  it('无告警时不展示', () => {
    const warnings = ref<string[]>([])
    const { showWarnings, visibleWarnings, extraWarningCount } =
      useDismissibleWarnings(() => warnings.value)

    expect(showWarnings.value).toBe(false)
    expect(visibleWarnings.value).toEqual([])
    expect(extraWarningCount.value).toBe(0)
  })

  it('最多展示 3 条并统计剩余数量', () => {
    const warnings = ref(['a', 'b', 'c', 'd', 'e'])
    const { showWarnings, visibleWarnings, extraWarningCount } =
      useDismissibleWarnings(() => warnings.value)

    expect(showWarnings.value).toBe(true)
    expect(visibleWarnings.value).toEqual(['a', 'b', 'c'])
    expect(extraWarningCount.value).toBe(2)
  })

  it('收起后隐藏，告警内容变化后重新展示', async () => {
    const warnings = ref(['a', 'b'])
    const { showWarnings, dismissWarnings } = useDismissibleWarnings(
      () => warnings.value
    )

    dismissWarnings()
    expect(showWarnings.value).toBe(false)

    warnings.value = ['a', 'b', 'c']
    await nextTick()
    expect(showWarnings.value).toBe(true)
  })

  it('告警内容不变时保持收起', async () => {
    const warnings = ref(['a', 'b'])
    const { showWarnings, dismissWarnings } = useDismissibleWarnings(
      () => warnings.value
    )

    dismissWarnings()
    warnings.value = ['a', 'b']
    await nextTick()
    expect(showWarnings.value).toBe(false)
  })
})
