<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import type { Component } from 'vue'
import {
  ExternalLink,
  File,
  FileArchive,
  FileAudio,
  FileCode,
  FileText,
  FileVideo,
  Folder,
  FolderOpen,
  Image
} from 'lucide-vue-next'
import type { FileEntry, FileKind } from '@shared/files'
import {
  formatBytes,
  formatModifiedAt,
  splitHighlight
} from '@/lib/file-format'

const props = defineProps<{
  entries: FileEntry[]
  selectedIndex: number
  keyword: string
}>()

const emit = defineEmits<{
  select: [index: number]
  preview: [entry: FileEntry]
  open: [entry: FileEntry]
  reveal: [entry: FileEntry]
}>()

/** 文件类型对应的图标 */
const KIND_ICONS: Record<FileKind, Component> = {
  folder: Folder,
  image: Image,
  document: FileText,
  video: FileVideo,
  audio: FileAudio,
  archive: FileArchive,
  code: FileCode,
  other: File
}

interface ResultRow {
  entry: FileEntry
  icon: Component
  segments: ReturnType<typeof splitHighlight>
  sizeLabel: string
  modifiedLabel: string
}

/** 预计算行内展示数据，模板中不再调用格式化函数 */
const rows = computed<ResultRow[]>(() =>
  props.entries.map((entry) => ({
    entry,
    icon: KIND_ICONS[entry.kind] ?? File,
    segments: splitHighlight(entry.name, props.keyword),
    sizeLabel: entry.kind === 'folder' ? '—' : formatBytes(entry.size),
    modifiedLabel: formatModifiedAt(entry.modifiedAt)
  }))
)

/** 固定行高虚拟滚动：只渲染视口与预渲染区的行 */
const ITEM_HEIGHT = 58
const OVERSCAN = 6
const containerRef = ref<HTMLElement | null>(null)
const scrollTop = ref(0)
const viewportHeight = ref(0)

const startIndex = computed(() =>
  Math.max(0, Math.floor(scrollTop.value / ITEM_HEIGHT) - OVERSCAN)
)

const visibleCount = computed(
  () => Math.ceil(viewportHeight.value / ITEM_HEIGHT) + OVERSCAN * 2
)

const endIndex = computed(() =>
  Math.min(
    rows.value.length,
    startIndex.value + Math.max(visibleCount.value, 1)
  )
)

const visibleRows = computed(() =>
  rows.value
    .slice(startIndex.value, endIndex.value)
    .map((row, offset) => ({ row, index: startIndex.value + offset }))
)

const totalHeight = computed(() => rows.value.length * ITEM_HEIGHT)

const onScroll = (): void => {
  scrollTop.value = containerRef.value?.scrollTop ?? 0
}

const ensureVisible = (index: number): void => {
  const container = containerRef.value
  if (!container || index < 0) return
  const top = index * ITEM_HEIGHT
  const bottom = top + ITEM_HEIGHT
  if (top < container.scrollTop) {
    container.scrollTop = top
  } else if (bottom > container.scrollTop + container.clientHeight) {
    container.scrollTop = bottom - container.clientHeight
  }
}

let observer: ResizeObserver | null = null

onMounted(() => {
  const container = containerRef.value
  if (!container) return
  viewportHeight.value = container.clientHeight
  observer = new ResizeObserver(() => {
    viewportHeight.value = container.clientHeight
  })
  observer.observe(container)
})

onUnmounted(() => {
  observer?.disconnect()
  observer = null
})

/** 结果集变化时回到顶部，避免停留在旧滚动位置 */
watch(
  () => props.entries,
  () => {
    if (containerRef.value) {
      containerRef.value.scrollTop = 0
    }
    scrollTop.value = 0
  }
)

watch(
  () => props.selectedIndex,
  async (index) => {
    await nextTick()
    ensureVisible(index)
  }
)
</script>

<template>
  <div
    ref="containerRef"
    class="h-full overflow-y-auto px-1 py-1 [scrollbar-gutter:stable]"
    @scroll.passive="onScroll"
  >
    <div class="relative" :style="{ height: `${totalHeight}px` }">
      <button
        v-for="{ row, index } in visibleRows"
        :key="row.entry.path"
        type="button"
        class="group hover:bg-muted/60 absolute inset-x-0 flex items-center gap-3 rounded-md px-3 text-left transition-colors"
        :style="{
          top: `${index * ITEM_HEIGHT}px`,
          height: `${ITEM_HEIGHT - 6}px`
        }"
        :class="{
          'bg-accent text-accent-foreground': index === selectedIndex
        }"
        :aria-current="index === selectedIndex ? 'true' : undefined"
        data-file-row
        aria-keyshortcuts="Enter Space"
        @click="emit('select', index)"
        @dblclick="emit('preview', row.entry)"
      >
        <component
          :is="row.icon"
          class="text-muted-foreground size-4 shrink-0"
          aria-hidden="true"
        />

        <span class="flex min-w-0 flex-1 flex-col gap-0.5">
          <span class="truncate text-sm">
            <template
              v-for="(segment, segmentIndex) in row.segments"
              :key="segmentIndex"
            >
              <span v-if="segment.match" class="text-primary font-semibold">{{
                segment.text
              }}</span>
              <span v-else>{{ segment.text }}</span>
            </template>
          </span>
          <span
            class="text-muted-foreground text-caption truncate"
            :title="row.entry.dir"
          >
            {{ row.entry.dir }}
          </span>
        </span>

        <span
          class="text-muted-foreground num text-caption flex shrink-0 items-center gap-1.5"
        >
          <span>{{ row.sizeLabel }}</span>
          <span aria-hidden="true">·</span>
          <span>{{ row.modifiedLabel }}</span>
        </span>

        <span
          class="flex shrink-0 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100"
        >
          <button
            type="button"
            class="hover:bg-muted rounded-md p-1 transition-colors"
            data-file-action
            aria-label="用默认程序打开"
            @click.stop="emit('open', row.entry)"
          >
            <ExternalLink class="size-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            class="hover:bg-muted rounded-md p-1 transition-colors"
            data-file-action
            aria-label="在文件夹中显示"
            @click.stop="emit('reveal', row.entry)"
          >
            <FolderOpen class="size-3.5" aria-hidden="true" />
          </button>
        </span>
      </button>
    </div>
  </div>
</template>
