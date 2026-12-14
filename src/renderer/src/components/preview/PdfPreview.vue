<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import {
  ChevronLeft,
  ChevronRight,
  FileWarning,
  Loader2
} from 'lucide-vue-next'
import { GlobalWorkerOptions, getDocument } from 'pdfjs-dist/legacy/build/pdf'
import type { PDFDocumentProxy, PDFPageProxy, RenderTask } from 'pdfjs-dist'
// legacy 构建对应较低的浏览器 target；worker 由 Vite 作为静态资源输出
import workerSrc from 'pdfjs-dist/legacy/build/pdf.worker.min.js?url'
import { Button } from '@/components/ui/button'

GlobalWorkerOptions.workerSrc = workerSrc

const props = defineProps<{ url: string }>()

/** 缩放区间：过小不可读，过大超出容器 */
const MIN_SCALE = 0.4
const MAX_SCALE = 2.5

const canvasRef = ref<HTMLCanvasElement | null>(null)
/** 滚动容器内的可用宽度基准：减去内边距，避免出现横向滚动条 */
const measureRef = ref<HTMLElement | null>(null)
const loading = ref(true)
const error = ref(false)
const pageCount = ref(0)
const pageNumber = ref(1)

let doc: PDFDocumentProxy | null = null
let renderTask: RenderTask | null = null
/** 递增代号：URL 变化或卸载后，过期任务不再操作 DOM */
let generation = 0
let disposed = false

/** 取消进行中的渲染并等其 promise 结束，避免同一 canvas 并发 render */
const stopRender = async (): Promise<void> => {
  const task = renderTask
  if (!task) return
  renderTask = null
  try {
    task.cancel()
    await task.promise
  } catch {
    // 主动取消会以 RenderingCancelledException reject，属预期
  }
}

/** 释放文档并取消未完成的渲染 */
const releaseDocument = async (): Promise<void> => {
  await stopRender()
  const current = doc
  doc = null
  if (!current) return
  try {
    await current.destroy()
  } catch {
    // 已销毁的文档再次释放会抛错，忽略
  }
}

/** 渲染指定页：宽度贴合容器，按 devicePixelRatio 放大画布保证清晰 */
const renderPage = async (target: number): Promise<void> => {
  const current = doc
  const canvas = canvasRef.value
  if (!current || !canvas || disposed) return
  const token = generation
  await stopRender()
  if (token !== generation || disposed) return

  let page: PDFPageProxy | null = null
  try {
    page = await current.getPage(target)
    if (token !== generation || disposed) return

    const baseViewport = page.getViewport({ scale: 1 })
    const available = (measureRef.value?.clientWidth ?? 0) - 2
    // 容器尚未测量到宽度时先按原始尺寸渲染
    const fitWidth = available > 0 ? available : baseViewport.width
    const scale = Math.min(
      MAX_SCALE,
      Math.max(MIN_SCALE, fitWidth / baseViewport.width)
    )
    const viewport = page.getViewport({ scale })
    const context = canvas.getContext('2d')
    if (!context) return

    const ratio = window.devicePixelRatio || 1
    canvas.width = Math.max(1, Math.floor(viewport.width * ratio))
    canvas.height = Math.max(1, Math.floor(viewport.height * ratio))
    canvas.style.width = `${Math.floor(viewport.width)}px`
    canvas.style.height = `${Math.floor(viewport.height)}px`

    const task = page.render({
      canvasContext: context,
      viewport,
      transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0]
    })
    renderTask = task
    await task.promise
    if (renderTask === task) {
      renderTask = null
    }
  } catch (err) {
    // 过期任务与主动取消都不算失败
    if (token !== generation || disposed) return
    if (err instanceof Error && err.name === 'RenderingCancelledException') {
      return
    }
    error.value = true
  } finally {
    page?.cleanup()
  }
}

/** 加载文档：一次性取全量字节，禁用分块与流式请求 */
const load = async (): Promise<void> => {
  generation += 1
  const token = generation
  loading.value = true
  error.value = false
  pageCount.value = 0
  pageNumber.value = 1
  await releaseDocument()
  if (token !== generation || disposed) return

  try {
    const response = await fetch(props.url)
    if (!response.ok) throw new Error('预览请求失败')
    const data = await response.arrayBuffer()
    if (token !== generation || disposed) return

    const task = getDocument({
      data: new Uint8Array(data),
      // CSP 下禁用 new Function 求值，避免运行时被拦截
      isEvalSupported: false,
      disableRange: true,
      disableStream: true,
      disableAutoFetch: true
    })
    const loaded = await task.promise
    if (token !== generation || disposed) {
      void loaded.destroy()
      return
    }
    doc = loaded
    pageCount.value = loaded.numPages
    loading.value = false
    // 等 canvas 真正挂载后再测量宽度并绘制
    await nextTick()
    await renderPage(1)
  } catch {
    if (token !== generation || disposed) return
    loading.value = false
    error.value = true
  }
}

const goToPage = (delta: number): void => {
  const next = pageNumber.value + delta
  if (next < 1 || next > pageCount.value) return
  pageNumber.value = next
  void renderPage(next)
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
  void releaseDocument()
})
</script>

<template>
  <div
    v-if="loading"
    class="text-muted-foreground text-caption flex items-center justify-center gap-2 py-12"
  >
    <Loader2 class="size-4 animate-spin" aria-hidden="true" />
    正在加载预览…
  </div>

  <div v-else-if="error" class="empty-state py-12">
    <span class="empty-state-icon"><FileWarning class="size-6" /></span>
    <p class="text-destructive text-caption">
      无法预览该 PDF，请使用默认程序打开
    </p>
  </div>

  <div v-else class="flex flex-col gap-2">
    <div
      class="bg-muted/40 max-h-[60vh] overflow-auto rounded-lg p-3"
    >
      <div ref="measureRef" class="flex justify-center">
        <canvas ref="canvasRef" class="bg-white shadow-sm" />
      </div>
    </div>

    <div class="flex items-center justify-center gap-2">
      <Button
        variant="outline"
        size="icon-sm"
        aria-label="上一页"
        :disabled="pageNumber <= 1"
        @click="goToPage(-1)"
      >
        <ChevronLeft aria-hidden="true" />
      </Button>
      <span class="text-muted-foreground text-caption num">
        第 {{ pageNumber }} / {{ pageCount }} 页
      </span>
      <Button
        variant="outline"
        size="icon-sm"
        aria-label="下一页"
        :disabled="pageNumber >= pageCount"
        @click="goToPage(1)"
      >
        <ChevronRight aria-hidden="true" />
      </Button>
    </div>
  </div>
</template>
