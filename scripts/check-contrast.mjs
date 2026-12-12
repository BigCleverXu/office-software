// 校验设计令牌的 WCAG 对比度：直接解析 main.css 的 :root / .dark 块，不复刻色值。
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const projectRoot = join(dirname(fileURLToPath(import.meta.url)), '..')
const cssPath = join(projectRoot, 'src/renderer/src/assets/main.css')

const TEXT_MIN = 4.5
const NON_TEXT_MIN = 3

const clamp01 = (value) => (value < 0 ? 0 : value > 1 ? 1 : value)

/** 取出 selector 对应的顶层块内容，按大括号配对截断。 */
function readBlock(css, headerPattern) {
  const header = headerPattern.exec(css)
  if (!header) throw new Error(`未在 main.css 中找到 ${headerPattern}`)
  const start = css.indexOf('{', header.index) + 1
  let depth = 1
  for (let i = start; i < css.length; i += 1) {
    if (css[i] === '{') depth += 1
    else if (css[i] === '}') {
      depth -= 1
      if (depth === 0) return css.slice(start, i)
    }
  }
  throw new Error(`main.css 中 ${headerPattern} 块未闭合`)
}

/** 解析 `--name: value;`，支持跨行取值。 */
function readDeclarations(body) {
  const declarations = new Map()
  const source = body.replace(/\/\*[\s\S]*?\*\//g, '')
  const pattern = /(--[a-z0-9-]+)\s*:\s*([^;]+);/gi
  for (const match of source.matchAll(pattern)) {
    declarations.set(match[1].trim(), match[2].trim())
  }
  return declarations
}

/** oklch(L C H / A) → { l, c, h, alpha } */
function parseOklch(name, value) {
  const match =
    /^oklch\(\s*(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s*(?:\/\s*(-?[\d.]+)(%?)\s*)?\)$/i.exec(
      value
    )
  if (!match) throw new Error(`令牌 ${name} 不是 oklch 颜色：${value}`)
  const alpha = match[4]
    ? match[5]
      ? Number(match[4]) / 100
      : Number(match[4])
    : 1
  return {
    l: Number(match[1]),
    c: Number(match[2]),
    h: Number(match[3]),
    alpha: clamp01(alpha)
  }
}

/** OKLCH → OKLab → 线性 sRGB，结果裁剪到 [0, 1]。 */
function oklchToLinearRgb({ l, c, h }) {
  const rad = (h * Math.PI) / 180
  const a = c * Math.cos(rad)
  const b = c * Math.sin(rad)
  const lp = l + 0.3963377774 * a + 0.2158037573 * b
  const mp = l - 0.1055613458 * a - 0.0638541728 * b
  const sp = l - 0.0894841775 * a - 1.291485548 * b
  const lc = lp ** 3
  const mc = mp ** 3
  const sc = sp ** 3
  return [
    clamp01(4.0767416621 * lc - 3.3077115913 * mc + 0.2309699292 * sc),
    clamp01(-1.2684380046 * lc + 2.6097574011 * mc - 0.3413193965 * sc),
    clamp01(-0.0041960863 * lc - 0.7034186147 * mc + 1.707614701 * sc)
  ]
}

const linearToSrgb = (value) =>
  value <= 0.0031308 ? value * 12.92 : 1.055 * value ** (1 / 2.4) - 0.055

const srgbToLinear = (value) =>
  value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4

/** WCAG 相对亮度（输入为线性 sRGB）。 */
const relativeLuminance = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b

function contrastRatio(a, b) {
  const la = relativeLuminance(a)
  const lb = relativeLuminance(b)
  const lighter = Math.max(la, lb)
  const darker = Math.min(la, lb)
  return (lighter + 0.05) / (darker + 0.05)
}

/** 把解析后的令牌整理成可直接参与计算的 sRGB / 线性两套取值。 */
function buildTokens(body) {
  const tokens = new Map()
  for (const [name, value] of readDeclarations(body)) {
    if (!value.startsWith('oklch(')) continue
    const color = parseOklch(name, value)
    const linear = oklchToLinearRgb(color)
    tokens.set(name.replace(/^--/, ''), {
      alpha: color.alpha,
      linear,
      srgb: linear.map(linearToSrgb)
    })
  }
  return tokens
}

/**
 * 解析一个"绘制层"：{ token, alpha?, over? }。
 * 带透明度时按 sRGB（gamma 编码）空间合成到不透明底层上，与浏览器渲染一致。
 */
function resolvePaint(paint, tokens) {
  const base = tokens.get(paint.token)
  if (!base) throw new Error(`未找到颜色令牌 --${paint.token}`)
  const alpha = paint.alpha ?? base.alpha
  if (alpha >= 1) return base.linear
  const overName = paint.over ?? 'card'
  if (overName === paint.token) throw new Error(`${overName} 不能作为自身底色`)
  const over = resolvePaint({ token: overName }, tokens).map(linearToSrgb)
  return base.srgb.map((channel, index) =>
    srgbToLinear(clamp01(channel * alpha + over[index] * (1 - alpha)))
  )
}

const soft = (token, over = 'card') => ({ token, alpha: 0.1, over })

const CHECKS = [
  // 正文与次要文字
  {
    label: 'foreground / background',
    fg: { token: 'foreground' },
    bg: { token: 'background' },
    min: TEXT_MIN
  },
  {
    label: 'foreground / card',
    fg: { token: 'foreground' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'muted-foreground / card',
    fg: { token: 'muted-foreground' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'muted-foreground / background',
    fg: { token: 'muted-foreground' },
    bg: { token: 'background' },
    min: TEXT_MIN
  },
  {
    label: 'muted-foreground / muted',
    fg: { token: 'muted-foreground' },
    bg: { token: 'muted', over: 'card' },
    min: TEXT_MIN
  },
  // 主色
  {
    label: 'primary-foreground / primary',
    fg: { token: 'primary-foreground' },
    bg: { token: 'primary' },
    min: TEXT_MIN
  },
  // 危险
  {
    label: 'destructive / card',
    fg: { token: 'destructive' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'destructive / destructive 10% on card',
    fg: { token: 'destructive' },
    bg: soft('destructive'),
    min: TEXT_MIN
  },
  // 涨跌
  {
    label: 'up / card',
    fg: { token: 'up' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'up / up 10% on card',
    fg: { token: 'up' },
    bg: soft('up'),
    min: TEXT_MIN
  },
  {
    label: 'down / card',
    fg: { token: 'down' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'down / down 10% on card',
    fg: { token: 'down' },
    bg: soft('down'),
    min: TEXT_MIN
  },
  // 状态语义色
  {
    label: 'success / card',
    fg: { token: 'success' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'success / success 10% on card',
    fg: { token: 'success' },
    bg: soft('success'),
    min: TEXT_MIN
  },
  {
    label: 'warning / card',
    fg: { token: 'warning' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'warning / warning 10% on card',
    fg: { token: 'warning' },
    bg: soft('warning'),
    min: TEXT_MIN
  },
  {
    label: 'holiday / card',
    fg: { token: 'holiday' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'holiday / background',
    fg: { token: 'holiday' },
    bg: { token: 'background' },
    min: TEXT_MIN
  },
  {
    label: 'holiday / accent',
    fg: { token: 'holiday' },
    bg: { token: 'accent', over: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'info / card',
    fg: { token: 'info' },
    bg: { token: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'info / info 10% on card',
    fg: { token: 'info' },
    bg: soft('info'),
    min: TEXT_MIN
  },
  // 轻强调与次按钮
  {
    label: 'accent-foreground / accent',
    fg: { token: 'accent-foreground' },
    bg: { token: 'accent', over: 'card' },
    min: TEXT_MIN
  },
  {
    label: 'secondary-foreground / secondary',
    fg: { token: 'secondary-foreground' },
    bg: { token: 'secondary', over: 'card' },
    min: TEXT_MIN
  },
  // 侧边栏
  {
    label: 'sidebar-foreground / sidebar',
    fg: { token: 'sidebar-foreground' },
    bg: { token: 'sidebar' },
    min: TEXT_MIN
  },
  {
    label: 'sidebar-accent-foreground / sidebar-accent',
    fg: { token: 'sidebar-accent-foreground' },
    bg: { token: 'sidebar-accent', over: 'sidebar' },
    min: TEXT_MIN
  },
  // 焦点环：非文字对比度
  {
    label: 'ring / background',
    fg: { token: 'ring' },
    bg: { token: 'background' },
    min: NON_TEXT_MIN
  },
  {
    label: 'ring / card',
    fg: { token: 'ring' },
    bg: { token: 'card' },
    min: NON_TEXT_MIN
  }
]

// 参考项：仅观察，不参与判定。
const REFERENCE = [
  {
    label: 'input / card',
    fg: { token: 'input', over: 'card' },
    bg: { token: 'card' }
  },
  {
    label: 'border / background',
    fg: { token: 'border', over: 'background' },
    bg: { token: 'background' }
  }
]

const MODES = [
  { label: '浅色', pattern: /(^|\n):root\s*\{/ },
  { label: '深色', pattern: /(^|\n)\.dark\s*\{/ }
]

const css = readFileSync(cssPath, 'utf8')

function formatLine(prefix, label, ratio, min) {
  const ok = ratio >= min
  const mark = ok ? '✓' : '✗'
  return `${prefix} ${label} = ${ratio.toFixed(2)}:1 ${mark} (≥${min})`
}

let failures = 0
console.log(`对比度校验：${cssPath}`)
console.log(
  '阈值：文字 ≥4.5:1，焦点环/控件边界 ≥3:1；带 alpha 的颜色合成到对应不透明底色'
)

for (const mode of MODES) {
  const tokens = buildTokens(readBlock(css, mode.pattern))
  const prefix = `[${mode.label}]`
  console.log(`\n${prefix} 必检项`)
  for (const check of CHECKS) {
    const ratio = contrastRatio(
      resolvePaint(check.fg, tokens),
      resolvePaint(check.bg, tokens)
    )
    if (ratio < check.min) failures += 1
    console.log(formatLine(prefix, check.label, ratio, check.min))
  }
  console.log(`${prefix} 参考项（不参与判定）`)
  for (const item of REFERENCE) {
    const ratio = contrastRatio(
      resolvePaint(item.fg, tokens),
      resolvePaint(item.bg, tokens)
    )
    console.log(`${prefix} ${item.label} = ${ratio.toFixed(2)}:1`)
  }
}

if (failures > 0) {
  console.log(`\n✗ 未达标 ${failures} 项，请调整 main.css 语义色令牌`)
  process.exitCode = 1
} else {
  console.log(`\n✓ 全部 ${CHECKS.length * MODES.length} 项达标`)
}
