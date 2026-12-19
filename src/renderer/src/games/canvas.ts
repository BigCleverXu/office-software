// 像素风画布助手：两个小游戏共用，保持边缘清晰与半透明叠加行为一致。

/** 像素块：坐标统一取整，保证边缘清晰 */
export function fillPixel(
  context: CanvasRenderingContext2D,
  color: string,
  x: number,
  y: number,
  width: number,
  height: number,
  alpha = 1
): void {
  if (width <= 0 || height <= 0) return
  context.globalAlpha = alpha
  context.fillStyle = color
  context.fillRect(
    Math.round(x),
    Math.round(y),
    Math.round(width),
    Math.round(height)
  )
}

/** 挖出透明像素（如眼睛），跟随卡片背景 */
export function clearPixel(
  context: CanvasRenderingContext2D,
  x: number,
  y: number,
  width: number,
  height: number
): void {
  context.clearRect(
    Math.round(x),
    Math.round(y),
    Math.round(width),
    Math.round(height)
  )
}

/** 云朵：三块浅色像素拼成 */
export function drawCloud(
  context: CanvasRenderingContext2D,
  color: string,
  x: number,
  y: number,
  alpha: number
): void {
  fillPixel(context, color, x, y + 2, 14, 3, alpha)
  fillPixel(context, color, x + 3, y, 8, 3, alpha)
  fillPixel(context, color, x + 9, y + 1, 7, 2, alpha)
}
