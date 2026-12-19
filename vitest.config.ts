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
    exclude: ['node_modules/**'],
    env: {
      TZ: 'Asia/Shanghai'
    }
  }
})
