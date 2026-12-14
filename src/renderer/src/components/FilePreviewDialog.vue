<script setup lang="ts">
import { computed, defineAsyncComponent, ref, watch } from 'vue'
import { useTimeoutFn } from '@vueuse/core'
import {
  ExternalLink,
  File,
  FileWarning,
  FolderOpen,
  Loader2
} from 'lucide-vue-next'
import { FILE_KIND_LABELS } from '@shared/files'
import type { FileEntry, FilePreview } from '@shared/files'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import {
  formatBytes,
  formatModifiedAt,
  truncatePathMiddle
} from '@/lib/file-format'

// 文档解析依赖较重，按需加载，避免首屏 bundle 变大
const PdfPreview = defineAsyncComponent(
  () => import('./preview/PdfPreview.vue')
)
const DocxPreview = defineAsyncComponent(
  () => import('./preview/DocxPreview.vue')
)
const SheetPreview = defineAsyncComponent(
  () => import('./preview/SheetPreview.vue')
)

const open = defineModel<boolean>('open', { default: false })

const props = defineProps<{
  path: string
  /** 搜索结果中的元数据：打开瞬间渲染头部，内容区独立加载 */
  entry?: FileEntry | null
}>()

/** 成功预览缓存：key 为 path|size|modifiedAt，最多 20 条，TTL 60 秒 */
interface CachedPreview {
  entry: FileEntry | null
  preview: FilePreview
  storedAt: number
}

const PREVIEW_CACHE_LIMIT = 20
const PREVIEW_CACHE_TTL_MS = 60_000
/** 模块级缓存：弹窗关闭不清空，按写入顺序淘汰最早的条目 */
const previewCache = new Map<string, CachedPreview>()

const cacheKeyOf = (path: string, entry: FileEntry | null): string =>
  entry ? `${path}|${entry.size}|${entry.modifiedAt}` : path

const readCachedPreview = (key: string): CachedPreview | null => {
  const hit = previewCache.get(key)
  if (!hit) return null
  if (Date.now() - hit.storedAt > PREVIEW_CACHE_TTL_MS) {
    previewCache.delete(key)
    return null
  }
  return hit
}

const writeCachedPreview = (
  key: string,
  entry: FileEntry | null,
  preview: FilePreview
): void => {
  previewCache.delete(key)
  if (previewCache.size >= PREVIEW_CACHE_LIMIT) {
    const oldest = previewCache.keys().next().value
    if (oldest !== undefined) {
      previewCache.delete(oldest)
    }
  }
  previewCache.set(key, { entry, preview, storedAt: Date.now() })
}

const loading = ref(false)
const error = ref('')
const hint = ref('')
const entry = ref<FileEntry | null>(null)
const preview = ref<FilePreview | null>(null)
const mediaError = ref<boolean>(false)

/** 递增请求号：关闭或换文件时丢弃过期响应 */
let requestId = 0

const { start: startHintTimer } = useTimeoutFn(
  () => {
    hint.value = ''
  },
  3000,
  { immediate: false }
)

const showHint = (message: string): void => {
  hint.value = message
  startHintTimer()
}

/** 预览失败时展示的错误文案 */
const errorText = computed<string>(() => error.value || '无法预览该文件')

/** 当前预览是否为媒体类型 */
const isMediaPreview = computed<boolean>(() => {
  const type = preview.value?.type
  return type === 'image' || type === 'audio' || type === 'video'
})

/** 后端给出的不支持原因（如体积超限），优先展示 */
const unsupportedReason = computed<string | undefined>(() =>
  preview.value?.type === 'unsupported' ? preview.value.reason : undefined
)

/** 图片/音频/视频加载失败 */
const handleMediaError = (): void => {
  mediaError.value = true
}

const fileName = computed<string>(() => {
  if (entry.value) return entry.value.name
  return props.path.split(/[\\/]/).pop() || props.path
})

const kindLabel = computed<string>(() =>
  entry.value ? FILE_KIND_LABELS[entry.value.kind] : '文件'
)

const dirLabel = computed<string>(() => entry.value?.dir ?? '')

/** 长路径中间省略，避免撑破弹窗；完整路径仍保留在 title 中 */
const displayDir = computed<string>(() => truncatePathMiddle(dirLabel.value))

const sizeLabel = computed<string>(() =>
  entry.value ? formatBytes(entry.value.size) : ''
)

const modifiedLabel = computed<string>(() =>
  entry.value ? formatModifiedAt(entry.value.modifiedAt) : ''
)

const resetState = (): void => {
  requestId += 1
  loading.value = false
  error.value = ''
  hint.value = ''
  mediaError.value = false
  entry.value = null
  preview.value = null
}

/** 打开时的请求键：与缓存 key 一致，元数据变化才重新加载 */
const requestKey = computed<string>(() =>
  cacheKeyOf(props.path, props.entry ?? null)
)

const load = async (): Promise<void> => {
  const current = ++requestId
  const seed = props.entry ?? null
  error.value = ''
  hint.value = ''
  mediaError.value = false
  preview.value = null
  // 先保留传入的元数据，头部立即渲染；仅内容区显示加载态
  entry.value = seed

  if (!props.path) {
    error.value = '无法预览该文件'
    loading.value = false
    return
  }

  const key = cacheKeyOf(props.path, seed)
  const cached = readCachedPreview(key)
  if (cached) {
    entry.value = cached.entry ?? seed
    preview.value = cached.preview
    loading.value = false
    return
  }

  loading.value = true
  try {
    const result = await window.api.files.preview(props.path)
    if (current !== requestId) return
    // 后端返回的元数据更准确，覆盖传入值；缺失时保留种子元数据
    if (result.entry) {
      entry.value = result.entry
    }
    if (!result.ok || !result.preview) {
      error.value = result.error ?? ''
      return
    }
    preview.value = result.preview
    writeCachedPreview(key, entry.value, result.preview)
  } catch {
    if (current !== requestId) return
    error.value = ''
  } finally {
    if (current === requestId) {
      loading.value = false
    }
  }
}

watch([open, requestKey], ([isOpen]) => {
  if (isOpen) {
    void load()
    return
  }
  mediaError.value = false
  resetState()
})

const handleOpen = async (): Promise<void> => {
  try {
    const result = await window.api.files.open(props.path)
    if (!result.ok) {
      showHint(result.error ?? '无法用默认程序打开该文件')
    }
  } catch {
    showHint('无法用默认程序打开该文件')
  }
}

const handleReveal = async (): Promise<void> => {
  try {
    const result = await window.api.files.reveal(props.path)
    if (!result.ok) {
      showHint(result.error ?? '无法在文件夹中显示该文件')
    }
  } catch {
    showHint('无法在文件夹中显示该文件')
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-3xl">
      <DialogHeader class="min-w-0">
        <DialogTitle class="flex min-w-0 items-center gap-2 pr-8">
          <span class="truncate" :title="path">{{ fileName }}</span>
          <Badge variant="secondary" class="shrink-0">{{ kindLabel }}</Badge>
        </DialogTitle>
        <DialogDescription
          class="text-muted-foreground text-caption flex min-w-0 flex-col gap-0.5"
        >
          <span
            v-if="dirLabel"
            class="min-w-0 w-full truncate"
            :title="dirLabel"
          >
            {{ displayDir }}
          </span>
          <span class="flex items-center gap-1.5">
            <span v-if="sizeLabel">{{ sizeLabel }}</span>
            <span v-if="sizeLabel && modifiedLabel" aria-hidden="true">·</span>
            <span v-if="modifiedLabel">{{ modifiedLabel }}</span>
          </span>
        </DialogDescription>
      </DialogHeader>

      <div class="min-h-24">
        <div
          v-if="loading"
          class="text-muted-foreground text-caption flex items-center justify-center gap-2 py-12"
        >
          <Loader2 class="size-4 animate-spin" aria-hidden="true" />
          正在加载预览…
        </div>

        <div v-else-if="error" class="empty-state py-12">
          <span class="empty-state-icon"><FileWarning class="size-6" /></span>
          <p class="text-destructive text-caption">{{ errorText }}</p>
          <p class="text-muted-foreground text-caption">
            可以尝试用默认程序打开
          </p>
        </div>

        <template v-else-if="preview">
          <div v-if="isMediaPreview && mediaError" class="empty-state py-12">
            <span class="empty-state-icon"><FileWarning class="size-6" /></span>
            <p class="text-destructive text-caption">无法加载预览内容</p>
            <p class="text-muted-foreground text-caption">
              请使用默认程序打开该文件
            </p>
          </div>

          <div
            v-else-if="preview.type === 'image'"
            class="bg-muted/40 flex items-center justify-center rounded-lg p-4"
          >
            <img
              :src="preview.url"
              alt="文件预览"
              decoding="async"
              class="max-h-[60vh] w-auto object-contain"
              @error="handleMediaError"
            />
          </div>

          <div v-else-if="preview.type === 'text'" class="flex flex-col gap-2">
            <p
              v-if="preview.truncated"
              class="text-muted-foreground bg-muted/40 text-caption rounded-md px-3 py-1.5"
            >
              文件较大，仅展示前 200 KB
            </p>
            <pre
              class="bg-muted/40 text-caption max-h-[60vh] overflow-auto rounded-lg p-3 font-mono break-all whitespace-pre-wrap select-text"
              >{{ preview.content }}</pre
            >
          </div>

          <div
            v-else-if="preview.type === 'audio'"
            class="bg-muted/40 rounded-lg p-4"
          >
            <audio
              :src="preview.url"
              controls
              class="w-full"
              @error="handleMediaError"
            >
              当前环境不支持音频播放
            </audio>
          </div>

          <div
            v-else-if="preview.type === 'video'"
            class="bg-muted/40 flex justify-center rounded-lg p-2"
          >
            <video
              :src="preview.url"
              controls
              class="max-h-[60vh] w-full rounded-md bg-foreground/5"
              @error="handleMediaError"
            >
              当前环境不支持视频播放
            </video>
          </div>

          <PdfPreview v-else-if="preview.type === 'pdf'" :url="preview.url" />
          <DocxPreview
            v-else-if="preview.type === 'docx'"
            :url="preview.url"
          />
          <SheetPreview
            v-else-if="preview.type === 'sheet'"
            :url="preview.url"
          />

          <div v-else class="empty-state py-12">
            <span class="empty-state-icon"><File class="size-6" /></span>
            <p class="text-foreground text-heading">
              {{ unsupportedReason ?? '该类型暂不支持内嵌预览' }}
            </p>
            <p class="text-muted-foreground text-caption">
              请使用默认程序打开该文件
            </p>
          </div>
        </template>
      </div>

      <p v-if="hint" class="text-destructive text-caption">{{ hint }}</p>

      <DialogFooter>
        <Button variant="outline" @click="open = false">关闭</Button>
        <Button variant="outline" @click="handleReveal">
          <FolderOpen data-icon="inline-start" />
          在文件夹中显示
        </Button>
        <Button @click="handleOpen">
          <ExternalLink data-icon="inline-start" />
          用默认程序打开
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
