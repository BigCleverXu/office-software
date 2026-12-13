<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { Loader2 } from 'lucide-vue-next'
import type {
  DeskMateMonitor,
  DeskMateRegion,
  DeskMateSource
} from '@shared/deskmate'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { useDeskMate } from '@/composables/useDeskMate'

const open = defineModel<boolean>('open', { default: false })

const props = defineProps<{
  /** 要框选的显示器，缺失时无法预览 */
  monitor: DeskMateMonitor | null
}>()

const emit = defineEmits<{
  select: [source: DeskMateSource]
}>()

/** 框选区域的最小边长（自然像素） */
const MIN_REGION_SIZE = 32
/** 预览图最大宽度（像素） */
const PREVIEW_WIDTH = 1280

const { previewSource } = useDeskMate()

/** 预览图 data URL 与加载状态 */
const previewUrl = ref('')
const loading = ref(false)
const loadError = ref('')

/** 显示坐标下的框选矩形，原点为预览图左上角 */
interface DisplayRect {
  x: number
  y: number
  width: number
  height: number
}

const selection = ref<DisplayRect | null>(null)
/** 拖拽起点（显示坐标），为空表示未在拖拽 */
const dragOrigin = ref<{ x: number; y: number } | null>(null)
const imageRef = ref<HTMLImageElement | null>(null)
/** 接收指针事件的容器，用于 setPointerCapture */
const surfaceRef = ref<HTMLElement | null>(null)

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max)
}

/** 显示坐标 → 自然像素，四舍五入、限制在图片范围内并保证最小边长 */
const naturalRegion = computed<DeskMateRegion | null>(() => {
  const image = imageRef.value
  const area = selection.value
  if (!image || !area) return null
  const { naturalWidth, naturalHeight, clientWidth, clientHeight } = image
  if (
    naturalWidth <= 0 ||
    naturalHeight <= 0 ||
    clientWidth <= 0 ||
    clientHeight <= 0
  ) {
    return null
  }
  const scaleX = naturalWidth / clientWidth
  const scaleY = naturalHeight / clientHeight
  const x = clamp(
    Math.round(area.x * scaleX),
    0,
    Math.max(0, naturalWidth - MIN_REGION_SIZE)
  )
  const y = clamp(
    Math.round(area.y * scaleY),
    0,
    Math.max(0, naturalHeight - MIN_REGION_SIZE)
  )
  return {
    x,
    y,
    width: clamp(
      Math.round(area.width * scaleX),
      MIN_REGION_SIZE,
      naturalWidth - x
    ),
    height: clamp(
      Math.round(area.height * scaleY),
      MIN_REGION_SIZE,
      naturalHeight - y
    )
  }
})

const canConfirm = computed(
  () => naturalRegion.value !== null && props.monitor !== null
)

/** 遮罩四块：框外区域压暗，框内保持原图 */
const overlayStyles = computed(() => {
  const area = selection.value
  if (!area) return null
  const bottom = area.y + area.height
  const right = area.x + area.width
  return {
    top: { left: '0px', top: '0px', width: '100%', height: `${area.y}px` },
    bottom: {
      left: '0px',
      top: `${bottom}px`,
      width: '100%',
      height: `calc(100% - ${bottom}px)`
    },
    left: {
      left: '0px',
      top: `${area.y}px`,
      width: `${area.x}px`,
      height: `${area.height}px`
    },
    right: {
      left: `${right}px`,
      top: `${area.y}px`,
      right: '0px',
      height: `${area.height}px`
    }
  }
})

/** 选框矩形样式（显示像素） */
const selectionStyle = computed(() => {
  const area = selection.value
  if (!area) return null
  return {
    left: `${area.x}px`,
    top: `${area.y}px`,
    width: `${area.width}px`,
    height: `${area.height}px`
  }
})

/** 取指针相对预览图的坐标，超出图片时夹到边界 */
function pointFromEvent(event: PointerEvent): { x: number; y: number } | null {
  const image = imageRef.value
  if (!image) return null
  const box = image.getBoundingClientRect()
  if (box.width <= 0 || box.height <= 0) return null
  return {
    x: clamp(event.clientX - box.left, 0, box.width),
    y: clamp(event.clientY - box.top, 0, box.height)
  }
}

function handlePointerDown(event: PointerEvent): void {
  if (event.button !== 0 || previewUrl.value === '') return
  const origin = pointFromEvent(event)
  if (!origin) return
  event.preventDefault()
  dragOrigin.value = origin
  selection.value = { x: origin.x, y: origin.y, width: 0, height: 0 }
  surfaceRef.value?.setPointerCapture(event.pointerId)
}

function handlePointerMove(event: PointerEvent): void {
  const origin = dragOrigin.value
  if (!origin) return
  const current = pointFromEvent(event)
  if (!current) return
  selection.value = {
    x: Math.min(origin.x, current.x),
    y: Math.min(origin.y, current.y),
    width: Math.abs(current.x - origin.x),
    height: Math.abs(current.y - origin.y)
  }
}

function handlePointerUp(event: PointerEvent): void {
  if (!dragOrigin.value) return
  dragOrigin.value = null
  const surface = surfaceRef.value
  if (surface?.hasPointerCapture(event.pointerId)) {
    surface.releasePointerCapture(event.pointerId)
  }
  const area = selection.value
  if (area && area.width < 1 && area.height < 1) {
    selection.value = null
  }
}

/** 拉取当前显示器的预览图，失败展示重试 */
async function loadPreview(): Promise<void> {
  selection.value = null
  dragOrigin.value = null
  previewUrl.value = ''
  loadError.value = ''
  const monitor = props.monitor
  if (!monitor) {
    loadError.value = '无法获取画面预览'
    return
  }
  loading.value = true
  const url = await previewSource(
    { kind: 'monitor', id: monitor.id, label: monitor.name, region: null },
    PREVIEW_WIDTH
  )
  loading.value = false
  if (!url) {
    loadError.value = '无法获取画面预览'
    return
  }
  previewUrl.value = url
  await nextTick()
}

watch(
  [open, () => props.monitor?.id],
  () => {
    if (!open.value) return
    void loadPreview()
  },
  { immediate: true }
)

function handleConfirm(): void {
  const region = naturalRegion.value
  const monitor = props.monitor
  if (!region || !monitor) return
  emit('select', {
    kind: 'region',
    id: monitor.id,
    label: `区域 ${region.width}×${region.height}`,
    region
  })
  open.value = false
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-3xl">
      <DialogHeader>
        <DialogTitle>框选投射区域</DialogTitle>
        <DialogDescription>
          在显示器预览上拖动，框选要投射到平板的区域。
        </DialogDescription>
      </DialogHeader>

      <div
        v-if="loading"
        class="bg-muted flex h-48 items-center justify-center rounded-md"
        role="status"
      >
        <Loader2
          class="text-muted-foreground size-5 animate-spin motion-reduce:animate-none"
          aria-hidden="true"
        />
        <span class="sr-only">正在获取画面预览</span>
      </div>

      <div
        v-else-if="loadError"
        class="bg-destructive/10 border-destructive/25 text-destructive text-caption flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-2"
      >
        <span class="min-w-0 break-words">{{ loadError }}</span>
        <Button variant="ghost" size="sm" class="shrink-0" @click="loadPreview">
          重试
        </Button>
      </div>

      <div v-else class="flex justify-center">
        <div
          ref="surfaceRef"
          class="relative inline-block overflow-hidden rounded-md select-none touch-none"
          @pointerdown="handlePointerDown"
          @pointermove="handlePointerMove"
          @pointerup="handlePointerUp"
          @pointercancel="handlePointerUp"
        >
          <img
            ref="imageRef"
            :src="previewUrl"
            alt="显示器画面预览"
            class="max-h-[60vh] w-auto max-w-full select-none"
            draggable="false"
          />
          <template v-if="overlayStyles && selectionStyle">
            <div
              class="bg-background/60 pointer-events-none absolute"
              :style="overlayStyles.top"
            />
            <div
              class="bg-background/60 pointer-events-none absolute"
              :style="overlayStyles.bottom"
            />
            <div
              class="bg-background/60 pointer-events-none absolute"
              :style="overlayStyles.left"
            />
            <div
              class="bg-background/60 pointer-events-none absolute"
              :style="overlayStyles.right"
            />
            <div
              class="border-primary pointer-events-none absolute border-2"
              :style="selectionStyle"
            >
              <span
                v-if="naturalRegion"
                class="bg-card text-foreground text-micro num absolute top-1 left-1 rounded-sm px-1 py-0.5"
              >
                {{ naturalRegion.width }}×{{ naturalRegion.height }}
              </span>
            </div>
          </template>
        </div>
      </div>

      <p
        v-if="!loading && !loadError"
        class="text-caption text-muted-foreground"
      >
        按住鼠标拖动框选区域，松开后点击「使用该区域」。
      </p>

      <DialogFooter>
        <Button variant="outline" @click="open = false">取消</Button>
        <Button :disabled="!canConfirm" @click="handleConfirm">
          使用该区域
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
