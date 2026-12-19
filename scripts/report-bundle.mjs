// 分析 dist 产物体积：从 index.html 解析入口资源，按首屏集合汇总并校验体积预算。
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { gzipSync } from 'node:zlib'

const projectRoot = join(dirname(fileURLToPath(import.meta.url)), '..')
const distDir = join(projectRoot, 'dist')
const assetsDir = join(distDir, 'assets')
const htmlPath = join(distDir, 'index.html')

const KB = 1024

// 体积预算（字节，1 kB = 1024 B）。
// 总量基线 3.4 MB：文件预览（pdf.js worker、docx-preview、xlsx）均为懒加载，
// 不进入首屏，但会落入 dist/assets，因此单独计账并纳入总量。
const BUDGETS = {
  bootstrap: 300 * KB,
  firstScreenJs: 400 * KB,
  maxChunk: 400 * KB,
  workerScript: 1200 * KB,
  firstScreenCss: 130 * KB,
  assetsTotal: 3400 * KB
}

// Web Worker 由 Vite 以静态资源形式拷贝（如 pdf.worker.min-<hash>.js），
// 不属于模块 chunk，不参与单 chunk 阈值。
const isWorkerScript = (name) => /\.worker(\.[\w-]+)?\.js$/.test(name)

// 首屏资源前缀：bootstrap 为启动时同步加载的引导代码，
// AlarmPanel 为默认模块 alarms 的面板，二者都会随首屏一起加载。
const FIRST_SCREEN_PREFIXES = ['bootstrap-', 'AlarmPanel-']

/** 数字统一换算为 kB，保留 1 位小数。 */
const toKb = (bytes) => (bytes / KB).toFixed(1)

/** 全角字符按 2 个显示宽度计算，保证表格对齐。 */
const displayWidth = (text) =>
  [...text].reduce((sum, char) => sum + (char.codePointAt(0) > 0x2e80 ? 2 : 1), 0)

const pad = (text, width) => text + ' '.repeat(Math.max(0, width - displayWidth(text)))

/** 把 index.html 中的 `/assets/xxx.js` 映射为 dist 下的实际路径。 */
const toDistPath = (url) => join(distDir, url.split(/[?#]/)[0].replace(/^\/+/, ''))

/** 取 `<script type="module">` 的 src 列表。 */
function readEntryScripts(html) {
  const sources = []
  for (const [tag] of html.matchAll(/<script\b[^>]*>/gi)) {
    const src = /\bsrc="([^"]+)"/i.exec(tag)
    if (!src) continue
    const type = /\btype="([^"]+)"/i.exec(tag)
    // Vite 产物固定带 type="module"，缺失时同样按模块入口处理
    if (type && type[1].toLowerCase() !== 'module') continue
    sources.push(src[1])
  }
  return sources
}

/** 取 `<link rel="stylesheet">` 的 href 列表。 */
function readEntryStyles(html) {
  const hrefs = []
  for (const [tag] of html.matchAll(/<link\b[^>]*>/gi)) {
    const rel = /\brel="([^"]+)"/i.exec(tag)
    const href = /\bhref="([^"]+)"/i.exec(tag)
    if (!rel || !href) continue
    if (!rel[1].toLowerCase().split(/\s+/).includes('stylesheet')) continue
    hrefs.push(href[1])
  }
  return hrefs
}

/** 读取 dist/assets 下的全部 .js / .css，统计原始与 gzip 字节。 */
function readAssets(dir) {
  if (!existsSync(dir)) return []
  return readdirSync(dir)
    .filter((name) => name.endsWith('.js') || name.endsWith('.css'))
    .sort()
    .map((name) => {
      const path = join(dir, name)
      const content = readFileSync(path)
      return {
        name: name.split(/[?#]/)[0],
        kind: name.endsWith('.css') ? 'css' : 'js',
        raw: statSync(path).size,
        gzip: gzipSync(content).length
      }
    })
}

if (!existsSync(htmlPath)) {
  console.log('未找到 dist/index.html，请先执行 pnpm build:app')
  process.exit(1)
}

const html = readFileSync(htmlPath, 'utf8')
const entryJsNames = readEntryScripts(html).map((src) => basename(toDistPath(src)))
const entryCssNames = readEntryStyles(html).map((href) => basename(toDistPath(href)))

const assets = readAssets(assetsDir).map((asset) => ({
  ...asset,
  firstScreen:
    (asset.kind === 'js' ? entryJsNames : entryCssNames).includes(asset.name) ||
    FIRST_SCREEN_PREFIXES.some((prefix) => asset.name.startsWith(prefix))
}))

const sum = (list, key) => list.reduce((total, item) => total + item[key], 0)

const firstScreenJs = assets.filter((asset) => asset.kind === 'js' && asset.firstScreen)
const firstScreenCss = assets.filter((asset) => asset.kind === 'css' && asset.firstScreen)
const bootstrapJs = assets.filter(
  (asset) => asset.kind === 'js' && asset.name.startsWith('bootstrap-')
)
const jsAssets = assets.filter((asset) => asset.kind === 'js')
const workerAssets = jsAssets.filter((asset) => isWorkerScript(asset.name))
const chunkAssets = jsAssets.filter((asset) => !isWorkerScript(asset.name))
// 兜底对象与 asset 保持同一结构，避免 chunkAssets 为空时出现字段缺失的异构对象
const maxChunk = chunkAssets.reduce((max, asset) => (asset.raw > max.raw ? asset : max), {
  name: '-',
  kind: 'js',
  raw: 0,
  gzip: 0,
  firstScreen: false
})

console.log(`产物分析：${distDir}`)
console.log(`入口 JS：${entryJsNames.join(', ') || '未在 index.html 中找到'}`)
console.log(`入口 CSS：${entryCssNames.join(', ') || '未在 index.html 中找到'}`)
console.log(
  `首屏判定：入口资源 + ${FIRST_SCREEN_PREFIXES.map((prefix) => `${prefix}*`).join(' + ')}` +
    '（AlarmPanel 为默认模块 alarms 的面板）'
)

// 按原始体积降序输出明细
const rows = [...assets].sort((a, b) => b.raw - a.raw)
const nameWidth = Math.max(displayWidth('文件'), ...rows.map((row) => displayWidth(row.name)))
const rawWidth = Math.max(
  displayWidth('raw（kB）'),
  ...rows.map((row) => toKb(row.raw).length + 2)
)
const gzipWidth = Math.max(
  displayWidth('gzip（kB）'),
  ...rows.map((row) => toKb(row.gzip).length + 2)
)

console.log('')
console.log(
  `${pad('文件', nameWidth)}  ${pad('raw（kB）', rawWidth)}  ${pad('gzip（kB）', gzipWidth)}  是否首屏`
)
for (const row of rows) {
  console.log(
    `${pad(row.name, nameWidth)}  ${pad(toKb(row.raw), rawWidth)}  ` +
      `${pad(toKb(row.gzip), gzipWidth)}  ${row.firstScreen ? '是' : ''}`
  )
}

console.log('')
console.log(
  `首屏 JS 合计 = ${toKb(sum(firstScreenJs, 'raw'))} kB / gzip ${toKb(sum(firstScreenJs, 'gzip'))} kB`
)
console.log(
  `首屏 CSS 合计 = ${toKb(sum(firstScreenCss, 'raw'))} kB / gzip ${toKb(sum(firstScreenCss, 'gzip'))} kB`
)
console.log(
  `首屏合计 = ${toKb(sum([...firstScreenJs, ...firstScreenCss], 'raw'))} kB / gzip ` +
    `${toKb(sum([...firstScreenJs, ...firstScreenCss], 'gzip'))} kB`
)
console.log(
  `dist/assets 总量 = ${toKb(sum(assets, 'raw'))} kB / gzip ${toKb(sum(assets, 'gzip'))} kB`
)
console.log(
  `worker 脚本合计 = ${toKb(sum(workerAssets, 'raw'))} kB / gzip ${toKb(sum(workerAssets, 'gzip'))} kB`
)
console.log(`文件数 = ${assets.length}（JS ${jsAssets.length}，CSS ${assets.length - jsAssets.length}）`)

const checks = [
  {
    label: 'bootstrap-*.js',
    actual: sum(bootstrapJs, 'raw'),
    limit: BUDGETS.bootstrap
  },
  {
    label: `首屏 JS 合计（${firstScreenJs.length} 个文件）`,
    actual: sum(firstScreenJs, 'raw'),
    limit: BUDGETS.firstScreenJs
  },
  {
    label: `单个 chunk 最大值（${maxChunk.name}）`,
    actual: maxChunk.raw,
    limit: BUDGETS.maxChunk
  },
  {
    label: `worker 脚本合计（${workerAssets.length} 个文件）`,
    actual: sum(workerAssets, 'raw'),
    limit: BUDGETS.workerScript
  },
  {
    label: `首屏 CSS 合计（${firstScreenCss.length} 个文件）`,
    actual: sum(firstScreenCss, 'raw'),
    limit: BUDGETS.firstScreenCss
  },
  {
    label: 'dist/assets 总量',
    actual: sum(assets, 'raw'),
    limit: BUDGETS.assetsTotal
  }
]

let failures = 0
console.log('\n体积预算')
for (const check of checks) {
  const ok = check.actual <= check.limit
  if (!ok) failures += 1
  console.log(
    `${ok ? '✓' : '✗'} ${check.label} = ${toKb(check.actual)} kB (≤ ${toKb(check.limit)} kB)`
  )
}

if (failures > 0) {
  console.log(`\n✗ 未达标 ${failures} 项，请检查对应 chunk 的拆分与依赖引入`)
  process.exitCode = 1
} else {
  console.log('\n✓ 全部体积预算通过')
}
