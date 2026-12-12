<script setup lang="ts">
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Minus, Square, X } from 'lucide-vue-next'

/** 仅 Windows 使用无边框窗口，需要自绘窗口控件；macOS / Linux 保留原生标题栏 */
const isWindows = window.api.update.platform === 'win32'
const current = getCurrentWindow()

const minimize = (): void => {
  void current.minimize()
}

const toggleMaximize = (): void => {
  void current.toggleMaximize()
}

const close = (): void => {
  void current.close()
}
</script>

<template>
  <div
    v-if="isWindows"
    class="app-no-drag fixed top-0 right-0 z-50 flex h-14 items-stretch"
  >
    <button
      type="button"
      aria-label="最小化"
      class="text-muted-foreground hover:bg-muted hover:text-foreground flex w-12 items-center justify-center transition-colors"
      @click="minimize"
    >
      <Minus class="size-4" />
    </button>
    <button
      type="button"
      aria-label="最大化"
      class="text-muted-foreground hover:bg-muted hover:text-foreground flex w-12 items-center justify-center transition-colors"
      @click="toggleMaximize"
    >
      <Square class="size-3.5" />
    </button>
    <button
      type="button"
      aria-label="关闭"
      class="text-muted-foreground hover:bg-destructive hover:text-background flex w-12 items-center justify-center transition-colors"
      @click="close"
    >
      <X class="size-4" />
    </button>
  </div>
</template>
