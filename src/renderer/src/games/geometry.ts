// 小游戏引擎共用的几何与随机工具：纯函数，与 DOM / Canvas 无关。

/** 轴对齐矩形 */
export interface Rect {
  x: number
  y: number
  width: number
  height: number
}

/** 生成整数随机值，闭区间 [min, max] */
export function randomInt(min: number, max: number): number {
  return min + Math.floor(Math.random() * (max - min + 1))
}

/** 两个矩形是否相交（AABB） */
export function intersects(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.width &&
    b.x < a.x + a.width &&
    a.y < b.y + b.height &&
    b.y < a.y + a.height
  )
}
