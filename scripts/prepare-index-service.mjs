// 构建 Windows 索引服务并复制到打包资源目录；非 Windows 平台跳过。
import { spawnSync } from 'node:child_process'
import { copyFileSync, mkdirSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

if (process.platform !== 'win32') {
  console.log('[index-service] 非 Windows 平台，跳过索引服务构建')
  process.exit(0)
}

const projectRoot = join(dirname(fileURLToPath(import.meta.url)), '..')
const debug = process.argv.includes('--debug')
const args = [
  'build',
  '--manifest-path',
  'src-tauri/index-service/Cargo.toml'
]
if (!debug) {
  args.splice(1, 0, '--release')
}
const result = spawnSync('cargo', args, {
  cwd: projectRoot,
  stdio: 'inherit',
  shell: true
})
if (result.status !== 0) {
  process.exit(result.status ?? 1)
}

const source = join(
  projectRoot,
  'src-tauri',
  'index-service',
  'target',
  debug ? 'debug' : 'release',
  'reminder-index-svc.exe'
)
const targetDir = join(projectRoot, 'src-tauri', 'binaries')
mkdirSync(targetDir, { recursive: true })
copyFileSync(source, join(targetDir, 'reminder-index-svc.exe'))
console.log('[index-service] 已复制到 src-tauri/binaries/reminder-index-svc.exe')
