<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import { FileWarning, Loader2 } from 'lucide-vue-next'
import { renderAsync } from 'docx-preview'

const props = defineProps<{ url: string }>()

const containerRef = ref<HTMLElement | null>(null)
const loading = ref(true)
const error = ref(false)

/** 递增代号：URL 变化或卸载后不再更新状态 */
let generation = 0
let disposed = false

const load = async (): Promise<void> => {
  generation += 1
  const token = generation
  loading.value = true
  error.value = false

  try {
    const response = await fetch(props.url)
    if (!response.ok) throw new Error('预览请求失败')
    const buffer = await response.arrayBuffer()
    if (token !== generation || disposed) return

    const container = containerRef.value
    if (!container) throw new Error('预览容器不可用')
    // useBase64URL：内嵌图片转 data: URL，避开 blob 的 CSP 限制
    await renderAsync(buffer, container, undefined, {
      inWrapper: true,
      breakPages: false,
      ignoreWidth: true,
      ignoreHeight: true,
      useBase64URL: true
    })
    if (token !== generation || disposed) return
    loading.value = false
  } catch {
    if (token !== generation || disposed) return
    loading.value = false
    error.value = true
  }
}

watch(
  () => props.url,
  () => {
    void load()
  },
  { immediate: true }
)

onBeforeUnmount(() => {
  disposed = true
  generation += 1
})
</script>

<template>
  <div class="relative">
    <!-- 白底保真渲染，深色主题下也保持文档原貌 -->
    <div
      ref="containerRef"
      v-show="!error"
      class="docx-container max-h-[60vh] overflow-auto rounded-lg bg-white p-3"
    />

    <div
      v-if="loading"
      class="bg-background/70 text-muted-foreground text-caption absolute inset-0 flex items-center justify-center gap-2 rounded-lg"
    >
      <Loader2 class="size-4 animate-spin" aria-hidden="true" />
      正在加载预览…
    </div>

    <div v-if="error" class="empty-state py-12">
      <span class="empty-state-icon"><FileWarning class="size-6" /></span>
      <p class="text-destructive text-caption">
        无法预览该文档，请使用默认程序打开
      </p>
    </div>
  </div>
</template>

<style scoped>
/* docx-preview 默认给 wrapper 灰底 + 30px 内边距，这里收敛掉 */
.docx-container :deep(.docx-wrapper) {
  display: block;
  background: transparent;
  padding: 0;
}

.docx-container :deep(.docx-wrapper > section.docx) {
  margin: 0 auto 12px;
  box-shadow: none;
}

.docx-container :deep(.docx-wrapper > section.docx:last-child) {
  margin-bottom: 0;
}
</style>
