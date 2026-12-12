import { describe, expect, it } from 'vitest'
import { GAMES, gameById } from '../../../src/renderer/src/games/registry'

/** 取异步组件内部暴露的加载函数，用于判断游戏组件是否真正按需加载 */
function loaderOf(component: unknown): (() => Promise<unknown>) | undefined {
  return (component as { __asyncLoader?: () => Promise<unknown> })
    .__asyncLoader
}

describe('GAMES', () => {
  it('至少包含一个游戏且 id 不重复', () => {
    expect(GAMES.length).toBeGreaterThanOrEqual(1)

    const ids = GAMES.map((game) => game.id)
    expect(new Set(ids).size).toBe(ids.length)
  })

  it('每个游戏的 component 都是异步组件', () => {
    const staticIds = GAMES.filter(
      (game) => typeof loaderOf(game.component) !== 'function'
    ).map((game) => game.id)

    expect(
      staticIds,
      `以下游戏的 component 不是异步组件：${staticIds.join('、')}`
    ).toEqual([])
  })

  it('每个缩略图都是 8×8 的布尔矩阵', () => {
    for (const game of GAMES) {
      expect(game.thumbnail.length, `游戏 ${game.id} 缩略图行数不为 8`).toBe(8)

      for (const [rowIndex, row] of game.thumbnail.entries()) {
        expect(
          row.length,
          `游戏 ${game.id} 缩略图第 ${rowIndex + 1} 行列数不为 8`
        ).toBe(8)

        const nonBoolean = row.filter((pixel) => typeof pixel !== 'boolean')
        expect(
          nonBoolean,
          `游戏 ${game.id} 缩略图第 ${rowIndex + 1} 行存在非布尔值`
        ).toEqual([])
      }
    }
  })
})

describe('gameById', () => {
  it('命中恐龙快跑', () => {
    expect(gameById('dino-run').title).toBe('恐龙快跑')
  })

  it('非法 id 回退到首个游戏', () => {
    expect(gameById('不存在的游戏')).toBe(GAMES[0])
  })
})
