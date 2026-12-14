import { resolve } from 'node:path'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'

export default defineConfig({
  plugins: [vue(), tailwindcss()],
  resolve: {
    alias: {
      '@': resolve('src/renderer/src'),
      '@renderer': resolve('src/renderer/src'),
      '@shared': resolve('src/shared')
    }
  },
  // 开发期固定预构建，避免依赖二次发现导致的整页刷新
  optimizeDeps: {
    include: [
      'vue',
      '@vueuse/core',
      'dayjs',
      'lucide-vue-next',
      'reka-ui',
      'lunar-typescript',
      '@tauri-apps/api/core',
      '@tauri-apps/api/event',
      'pdfjs-dist',
      'pdfjs-dist/legacy/build/pdf',
      'docx-preview',
      'xlsx'
    ]
  },
  // Tauri 需要固定端口，且忽略 target 目录的变更
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**']
    },
    // 开发首屏预热，缩短冷启动编译等待
    warmup: {
      clientFiles: [
        './src/renderer/src/main.ts',
        './src/renderer/src/bootstrap.ts',
        './src/renderer/src/App.vue',
        './src/renderer/src/components/AlarmPanel.vue'
      ]
    }
  },
  envPrefix: ['VITE_', 'TAURI_'],
  build: {
    target: process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari13',
    minify: process.env.TAURI_ENV_DEBUG ? false : 'esbuild',
    sourcemap: Boolean(process.env.TAURI_ENV_DEBUG),
    // 模块已按需拆分，入口约 237 kB、日历 chunk（含 lunar-typescript）约 360 kB，
    // 400 kB 作为回归告警阈值。
    chunkSizeWarningLimit: 400
  }
})
