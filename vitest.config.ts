process.env.TZ = 'Asia/Shanghai'

import { resolve } from 'node:path'
import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  // 测试需直接导入依赖 .vue 组件（如懒加载占位组件）的模块
  plugins: [vue()],
  resolve: {
    alias: {
      '@': resolve('src/renderer/src'),
      '@renderer': resolve('src/renderer/src'),
      '@shared': resolve('src/shared')
    }
  },
  test: {
    include: ['tests/**/*.test.ts'],
    // Electron 主进程实现已由 Rust 后端替代，对应测试改为 cargo test 覆盖
    exclude: ['tests/main/**', 'tests/scripts/**', 'node_modules/**'],
    env: {
      TZ: 'Asia/Shanghai'
    }
  }
})
