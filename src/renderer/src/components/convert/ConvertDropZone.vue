<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { useElementVisibility } from '@vueuse/core'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { UploadCloud } from 'lucide-vue-next'
import { fileBaseName } from '@shared/convert'
import { Button } from '@/components/ui/button'

const props = defineProps<{
  /** 有写操作进行中时禁止重复添加 */
  disabled?: boolean
}>()

const emit = defineEmits<{
  /** 拖入或选择到的文件路径 */
  paths: [paths: string[]]
  /** 请求打开系统文件选择器 */
  pick: []
}>()

/** 根节点用于可见性检测：面板常驻挂载，只有可见时才响应拖放 */
const rootRef = ref<HTMLElement | null>(null)
const visible = useElementVisibility(rootRef)

const dragging = ref(false)
const hint = ref('')

let unlisten: (() => void) | null = null
let disposed = false

/**
 * 前端无法读取文件系统，按「文件名不含点」粗略判断目录，
 * 仅用于拖入文件夹时的即时提示；真实校验仍由后端 enqueue 负责。
 */
function isLikelyDirectory(path: string): boolean {
  const name = fileBaseName(path)
  return name !== '' && !name.includes('.')
}

function handleDrop(paths: string[]): void {
  const files: string[] = []
  let folders = 0
  for (const path of paths) {
    if (isLikelyDirectory(path)) {
      folders += 1
    } else {
      files.push(path)
    }
  }
  hint.value = folders > 0 ? '暂不支持文件夹，请选择文件' : ''
  if (files.length > 0) {
    emit('paths', files)
  }
}

onMounted(() => {
  void getCurrentWebview()
    .onDragDropEvent((event) => {
      if (!visible.value) return
      switch (event.payload.type) {
        case 'enter':
        case 'over':
          dragging.value = true
          break
        case 'leave':
          dragging.value = false
          break
        case 'drop':
          dragging.value = false
          if (!props.disabled) {
            handleDrop(event.payload.paths)
          }
          break
      }
    })
    .then((fn) => {
      if (disposed) {
        fn()
        return
      }
      unlisten = fn
    })
    .catch(() => {
      hint.value = '当前环境不支持拖拽，请点击选择文件'
    })
})

onUnmounted(() => {
  disposed = true
  unlisten?.()
  unlisten = null
})
</script>

<template>
  <div
    ref="rootRef"
    class="flex flex-col items-center gap-2 rounded-lg border-2 border-dashed p-8 text-center transition-colors"
    :class="
      dragging && !disabled
        ? 'border-primary/50 bg-accent/40'
        : 'border-border bg-card/60'
    "
  >
    <UploadCloud class="text-muted-foreground size-8" aria-hidden="true" />
    <p class="text-heading">拖入文件到这里</p>
    <p class="text-caption text-muted-foreground">
      支持图片、音视频与文档；也可点击选择文件
    </p>
    <Button
      variant="outline"
      size="sm"
      :disabled="disabled"
      aria-label="选择要转换的文件"
      @click="emit('pick')"
    >
      选择文件
    </Button>
    <p v-if="hint" class="text-caption text-warning">{{ hint }}</p>
  </div>
</template>
