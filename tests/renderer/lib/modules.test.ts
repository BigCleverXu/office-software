import { describe, expect, it } from 'vitest'
import type { AppModuleId } from '../../../src/shared/navigation'
import { APP_MODULE_IDS } from '../../../src/shared/navigation'
import { MODULES, moduleById } from '../../../src/renderer/src/lib/modules'

/** 取异步组件内部暴露的加载函数，用于判断组件是否真正按需加载 */
function loaderOf(component: unknown): (() => Promise<unknown>) | undefined {
  return (component as { __asyncLoader?: () => Promise<unknown> })
    .__asyncLoader
}

describe('MODULES', () => {
  it('覆盖 APP_MODULE_IDS 全集且顺序一致', () => {
    expect(MODULES.map((module) => module.id)).toEqual([...APP_MODULE_IDS])
  })

  it('模块 id 不重复', () => {
    const ids = MODULES.map((module) => module.id)

    expect(new Set(ids).size).toBe(ids.length)
  })

  it('每个模块的 component 都是异步组件', () => {
    const staticIds = MODULES.filter(
      (module) => typeof loaderOf(module.component) !== 'function'
    ).map((module) => module.id)

    expect(
      staticIds,
      `以下模块的 component 不是异步组件：${staticIds.join('、')}`
    ).toEqual([])
  })

  it('label 与 description 为非空字符串且 icon 已定义', () => {
    for (const module of MODULES) {
      expect(module.label.trim(), `模块 ${module.id} 缺少 label`).not.toBe('')
      expect(
        module.description.trim(),
        `模块 ${module.id} 缺少 description`
      ).not.toBe('')
      expect(module.icon, `模块 ${module.id} 缺少 icon`).toBeDefined()
    }
  })
})

describe('moduleById', () => {
  it('命中已注册的模块', () => {
    const module = moduleById('alarms')

    expect(module.id).toBe('alarms')
    expect(module.label).toBe('提醒')
  })

  it('非法 id 回退到首个模块', () => {
    expect(moduleById('不存在的模块' as unknown as AppModuleId)).toBe(MODULES[0])
  })
})
