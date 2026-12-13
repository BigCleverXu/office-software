<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import {
  AppWindow,
  Check,
  Crop,
  Loader2,
  Monitor,
  Search
} from 'lucide-vue-next'
import type {
  DeskMateMonitor,
  DeskMateRegion,
  DeskMateSource,
  DeskMateWindow
} from '@shared/deskmate'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from '@/components/ui/select'
import { useDeskMate } from '@/composables/useDeskMate'

/** 画面源分类页签 */
type SourceTab = 'monitor' | 'window' | 'region'

const SOURCE_TABS: ReadonlyArray<{ value: SourceTab; label: string }> = [
  { value: 'monitor', label: '显示器' },
  { value: 'window', label: '窗口' },
  { value: 'region', label: '区域' }
]

/** 缩略图最大宽度（像素） */
const THUMBNAIL_WIDTH = 480

const selected = defineModel<DeskMateSource | null>('selected', {
  default: null
})

const { state, sources, loading, busy, startCasting } = useDeskMate()

const emit = defineEmits<{
  /** 请求在面板层打开区域框选弹窗 */
  'request-region': [monitor: DeskMateMonitor]
}>()

const activeTab = ref<SourceTab>('monitor')
const windowQuery = ref('')
/** 区域页签选中的显示器 id */
const regionMonitorId = ref('')

const monitors = computed<DeskMateMonitor[]>(() => sources.value?.monitors ?? [])
const windows = computed<DeskMateWindow[]>(() => sources.value?.windows ?? [])

/** 显示器缩略图缓存：显示器 id → data URL */
const thumbnails = reactive(new Map<string, string>())
/** 生成失败的显示器 id，避免反复重试 */
const thumbnailFailures = reactive(new Set<string>())
let thumbnailsLoading = false

const permissionDenied = computed(
  () => state.value?.screenPermission === 'denied'
)

/**
 * 逐个生成显示器缩略图：串行请求，避免一次性并发采集；
 * 失败时仅记录占位，不向全局错误条抛错。
 */
async function loadThumbnails(): Promise<void> {
  if (thumbnailsLoading) return
  thumbnailsLoading = true
  try {
    for (const monitor of monitors.value) {
      if (permissionDenied.value) break
      if (thumbnails.has(monitor.id) || thumbnailFailures.has(monitor.id)) {
        continue
      }
      let url = ''
      try {
        url = await window.api.deskmate.previewSource(
          { kind: 'monitor', id: monitor.id, label: monitor.name, region: null },
          THUMBNAIL_WIDTH
        )
      } catch {
        url = ''
      }
      if (url) {
        thumbnails.set(monitor.id, url)
      } else {
        thumbnailFailures.add(monitor.id)
      }
    }
  } finally {
    thumbnailsLoading = false
  }
}

watch(
  [activeTab, monitors, () => state.value?.screenPermission],
  ([, , permission]) => {
    if (permission === 'granted') {
      // 权限恢复后允许重新生成此前失败的缩略图
      thumbnailFailures.clear()
    }
    if (activeTab.value !== 'monitor') return
    void loadThumbnails()
  },
  { immediate: true }
)

/** 区域页签所用显示器，选择失效时回退到第一台 */
const regionMonitor = computed<DeskMateMonitor | null>(
  () =>
    monitors.value.find((item) => item.id === regionMonitorId.value) ??
    monitors.value[0] ??
    null
)

watch(
  monitors,
  (list) => {
    if (list.length === 0) {
      regionMonitorId.value = ''
      return
    }
    if (!list.some((item) => item.id === regionMonitorId.value)) {
      regionMonitorId.value = list[0].id
    }
  },
  { immediate: true }
)

function sameRegion(a: DeskMateRegion | null, b: DeskMateRegion | null): boolean {
  if (a === null || b === null) return a === b
  return (
    a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height
  )
}

/** 是否为当前选中的画面源 */
function isSelected(candidate: DeskMateSource): boolean {
  const current = selected.value
  if (!current) return false
  return (
    current.kind === candidate.kind &&
    current.id === candidate.id &&
    sameRegion(current.region, candidate.region)
  )
}

/** 显示器 / 窗口 → 画面源描述 */
function monitorSource(monitor: DeskMateMonitor): DeskMateSource {
  return {
    kind: 'monitor',
    id: monitor.id,
    label: monitor.name,
    region: null
  }
}

function windowSource(item: DeskMateWindow): DeskMateSource {
  return {
    kind: 'window',
    id: item.id,
    label: `${item.appName} — ${item.title}`,
    region: null
  }
}

function selectMonitor(monitor: DeskMateMonitor): void {
  selected.value = monitorSource(monitor)
}

function selectWindow(item: DeskMateWindow): void {
  selected.value = windowSource(item)
}

/** 已选中的区域（仅区域来源） */
const selectedRegion = computed<DeskMateRegion | null>(() =>
  selected.value?.region ? selected.value.region : null
)

const filteredWindows = computed<DeskMateWindow[]>(() => {
  const query = windowQuery.value.trim().toLowerCase()
  if (query === '') return windows.value
  return windows.value.filter((item) =>
    `${item.appName} ${item.title}`.toLowerCase().includes(query)
  )
})

function handleRegionMonitorChange(value: unknown): void {
  if (typeof value !== 'string') return
  if (!monitors.value.some((item) => item.id === value)) return
  regionMonitorId.value = value
}

function requestRegion(): void {
  const monitor = regionMonitor.value
  if (!monitor) return
  emit('request-region', monitor)
}

/** 当前选中的来源是否正是正在投射的来源 */
const sameAsActive = computed(() => {
  const active = state.value?.source
  return active ? isSelected(active) : false
})

const castLabel = computed(() =>
  state.value?.casting ? '切换到此画面源' : '投射此画面源'
)

const showCastButton = computed(
  () =>
    selected.value !== null &&
    state.value?.server === 'listening' &&
    (!state.value.casting || !sameAsActive.value)
)

const footerHint = computed(() => {
  const current = selected.value
  if (!current) return '请先选择画面源'
  if (state.value?.server !== 'listening') return '开启局域网服务后可开始投射'
  if (state.value.casting && sameAsActive.value) {
    return `正在投射「${current.label}」`
  }
  return `将投射「${current.label}」`
})

async function handleCast(): Promise<void> {
  const source = selected.value
  if (!source) return
  await startCasting(source)
}
</script>

<template>
  <section
    class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
    aria-labelledby="deskmate-sources-heading"
  >
    <h2 id="deskmate-sources-heading" class="text-heading">画面源</h2>

    <div
      class="bg-muted flex w-fit max-w-full flex-wrap items-center gap-1 rounded-lg p-1"
      role="tablist"
      aria-label="画面源类型"
    >
      <Button
        v-for="tab in SOURCE_TABS"
        :id="`deskmate-source-tab-${tab.value}`"
        :key="tab.value"
        role="tab"
        size="sm"
        variant="ghost"
        :aria-selected="activeTab === tab.value"
        :class="
          activeTab === tab.value
            ? 'bg-card text-foreground shadow-soft rounded-md'
            : 'text-muted-foreground hover:text-foreground'
        "
        @click="activeTab = tab.value"
      >
        {{ tab.label }}
      </Button>
    </div>

    <div
      v-if="loading"
      class="flex flex-col gap-2"
      role="status"
      aria-busy="true"
    >
      <span class="sr-only">正在读取可投射的画面源</span>
      <div
        v-for="index in 2"
        :key="index"
        class="bg-muted h-12 animate-pulse rounded-md motion-reduce:animate-none"
        aria-hidden="true"
      />
    </div>

    <template v-else>
      <div
        v-if="activeTab === 'monitor'"
        id="deskmate-source-monitor"
        role="tabpanel"
        aria-labelledby="deskmate-source-tab-monitor"
        class="flex flex-col gap-2"
      >
        <p
          v-if="monitors.length === 0"
          class="text-caption text-muted-foreground"
        >
          未检测到可采集的显示器，请检查屏幕录制权限。
        </p>
        <div v-else class="grid gap-2 sm:grid-cols-2">
          <button
            v-for="monitor in monitors"
            :key="monitor.id"
            type="button"
            class="focus-visible:ring-ring bg-card flex min-w-0 flex-col gap-1.5 rounded-md border p-2 text-left transition-colors outline-none focus-visible:ring-2"
            :class="
              isSelected(monitorSource(monitor))
                ? 'border-primary ring-2 ring-ring'
                : 'border-border hover:bg-accent'
            "
            :aria-pressed="isSelected(monitorSource(monitor))"
            @click="selectMonitor(monitor)"
          >
            <div
              class="bg-muted relative aspect-video w-full overflow-hidden rounded-md"
            >
              <img
                v-if="thumbnails.get(monitor.id)"
                :src="thumbnails.get(monitor.id)"
                alt=""
                class="size-full object-cover"
              />
              <span
                v-else
                class="text-muted-foreground flex size-full items-center justify-center"
              >
                <Monitor class="size-5" aria-hidden="true" />
              </span>
              <span
                v-if="isSelected(monitorSource(monitor))"
                class="bg-primary text-primary-foreground absolute top-1 right-1 flex size-4 items-center justify-center rounded-full"
              >
                <Check class="size-3" aria-hidden="true" />
              </span>
            </div>
            <div class="flex min-w-0 items-center gap-1.5">
              <span class="text-caption min-w-0 flex-1 truncate">
                {{ monitor.name }}
              </span>
              <Badge
                v-if="monitor.isPrimary"
                variant="secondary"
                class="text-micro shrink-0"
              >
                主屏
              </Badge>
            </div>
            <span class="num text-micro text-muted-foreground">
              {{ monitor.width }}×{{ monitor.height }}
            </span>
          </button>
        </div>
      </div>

      <div
        v-else-if="activeTab === 'window'"
        id="deskmate-source-window"
        role="tabpanel"
        aria-labelledby="deskmate-source-tab-window"
        class="flex flex-col gap-2"
      >
        <div class="relative">
          <Search
            class="text-muted-foreground pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2"
            aria-hidden="true"
          />
          <Input
            v-model="windowQuery"
            class="text-caption pl-7"
            placeholder="搜索窗口或应用"
            aria-label="搜索窗口或应用"
          />
        </div>

        <p v-if="permissionDenied" class="text-caption text-warning">
          macOS 需先授予屏幕录制权限才能读取窗口标题。
        </p>

        <p
          v-if="filteredWindows.length === 0"
          class="text-caption text-muted-foreground"
        >
          没有找到可投射的窗口
        </p>
        <div
          v-else
          class="border-border max-h-72 overflow-y-auto rounded-md border"
        >
          <button
            v-for="item in filteredWindows"
            :key="item.id"
            type="button"
            class="border-border focus-visible:ring-ring flex w-full min-w-0 items-center gap-2 border-b px-2.5 py-2 text-left transition-colors outline-none last:border-b-0 focus-visible:ring-2"
            :class="
              isSelected(windowSource(item))
                ? 'bg-primary/10 ring-2 ring-ring ring-inset'
                : 'hover:bg-accent'
            "
            :aria-pressed="isSelected(windowSource(item))"
            @click="selectWindow(item)"
          >
            <AppWindow
              class="text-muted-foreground size-4 shrink-0"
              aria-hidden="true"
            />
            <span class="flex min-w-0 flex-1 flex-col">
              <span class="text-caption text-muted-foreground truncate">
                {{ item.appName }}
              </span>
              <span class="min-w-0 truncate" :title="item.title">
                {{ item.title }}
              </span>
            </span>
            <span class="num text-micro text-muted-foreground shrink-0">
              {{ item.width }}×{{ item.height }}
            </span>
            <Check
              v-if="isSelected(windowSource(item))"
              class="text-primary size-3.5 shrink-0"
              aria-hidden="true"
            />
          </button>
        </div>
      </div>

      <div
        v-else
        id="deskmate-source-region"
        role="tabpanel"
        aria-labelledby="deskmate-source-tab-region"
        class="flex flex-col gap-2"
      >
        <span class="text-caption text-muted-foreground">选择显示器</span>
        <div class="flex flex-wrap items-center gap-2">
          <Select
            :model-value="regionMonitor?.id ?? ''"
            :disabled="monitors.length === 0"
            @update:model-value="handleRegionMonitorChange"
          >
            <SelectTrigger class="w-48" aria-label="框选所用显示器">
              <SelectValue placeholder="选择显示器" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem
                v-for="monitor in monitors"
                :key="monitor.id"
                :value="monitor.id"
              >
                {{ monitor.name }}
              </SelectItem>
            </SelectContent>
          </Select>
          <Button
            variant="outline"
            size="sm"
            class="shrink-0"
            :disabled="regionMonitor === null"
            @click="requestRegion"
          >
            <Crop aria-hidden="true" />
            {{ selectedRegion ? '重新框选' : '框选区域' }}
          </Button>
        </div>
        <span v-if="selectedRegion" class="num text-caption">
          区域 {{ selectedRegion.width }}×{{ selectedRegion.height }}
        </span>
        <span v-else class="text-caption text-muted-foreground">
          框选显示器的一部分作为投射画面。
        </span>
      </div>
    </template>

    <div
      class="border-border flex flex-wrap items-center justify-between gap-2 border-t pt-3"
    >
      <p class="text-caption text-muted-foreground min-w-0 truncate">
        {{ footerHint }}
      </p>
      <Button
        v-if="showCastButton"
        class="shrink-0"
        :disabled="busy !== null"
        :aria-busy="busy === 'start'"
        @click="handleCast"
      >
        <Loader2
          v-if="busy === 'start'"
          class="animate-spin motion-reduce:animate-none"
          aria-hidden="true"
        />
        {{ castLabel }}
      </Button>
    </div>
  </section>
</template>
