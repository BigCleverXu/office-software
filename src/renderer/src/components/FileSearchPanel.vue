<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useEventListener, useTimeoutFn } from '@vueuse/core'
import {
  FolderSearch,
  HardDrive,
  RefreshCw,
  Search,
  SearchX
} from 'lucide-vue-next'
import { ALL_KIND_LABEL, FILE_KINDS, FILE_KIND_LABELS } from '@shared/files'
import type { FileEntry, FileKindFilter } from '@shared/files'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Progress } from '@/components/ui/progress'
import FilePreviewDialog from '@/components/FilePreviewDialog.vue'
import FileResultList from '@/components/FileResultList.vue'
import FileRootsDialog from '@/components/FileRootsDialog.vue'
import { useFileSearch } from '@/composables/useFileSearch'
import { formatCount, formatModifiedAt } from '@/lib/file-format'

const {
  state,
  loading,
  keyword,
  activeKind,
  result,
  selectedIndex,
  selectedEntry,
  visibleCounts,
  hasKeyword,
  scanningProgress,
  rescan,
  moveSelection,
  setSelectedIndex
} = useFileSearch()

const searchInput = ref<InstanceType<typeof Input> | null>(null)
/** 面板根节点：模块隐藏时（v-show）不响应全局键盘 */
const panelRef = ref<HTMLElement | null>(null)

const previewOpen = ref(false)
const previewPath = ref('')
const previewEntry = ref<FileEntry | null>(null)
const rootsOpen = ref(false)
const hint = ref('')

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

interface KindTab {
  value: FileKindFilter
  label: string
  count: number
}

/** 分类标签：全部 + 各类型，数量为 0 的类型也展示 */
const kindTabs = computed<KindTab[]>(() => [
  {
    value: 'all',
    label: ALL_KIND_LABEL,
    count: visibleCounts.value.all
  },
  ...FILE_KINDS.map((kind) => ({
    value: kind,
    label: FILE_KIND_LABELS[kind],
    count: visibleCounts.value[kind]
  }))
])

const indexedLabel = computed<string>(() =>
  formatCount(state.value.indexedCount)
)

const lastScanLabel = computed<string>(() =>
  formatModifiedAt(state.value.indexedAt ?? 0)
)

const scannedLabel = computed<string>(() =>
  formatCount(scanningProgress.value.scanned)
)

const currentScanDir = computed<string>(() => scanningProgress.value.currentDir)

/** 任一弹窗打开时不做全局键盘响应 */
const overlayOpen = computed<boolean>(
  () => previewOpen.value || rootsOpen.value
)

const handlePreview = (entry: FileEntry): void => {
  if (entry.kind === 'folder') {
    void handleOpen(entry)
    return
  }
  previewPath.value = entry.path
  previewEntry.value = entry
  previewOpen.value = true
}

const handleOpen = async (entry: FileEntry): Promise<void> => {
  try {
    const res = await window.api.files.open(entry.path)
    if (!res.ok) {
      showHint(res.error ?? '无法用默认程序打开该文件')
    }
  } catch {
    showHint('无法用默认程序打开该文件')
  }
}

const handleReveal = async (entry: FileEntry): Promise<void> => {
  try {
    const res = await window.api.files.reveal(entry.path)
    if (!res.ok) {
      showHint(res.error ?? '无法在文件夹中显示该文件')
    }
  } catch {
    showHint('无法在文件夹中显示该文件')
  }
}

const handleRescan = async (): Promise<void> => {
  const ok = await rescan()
  showHint(ok ? '已发起重新扫描' : '重新扫描失败')
}

/** 引擎 / 服务 / 扫描异常的简要提示 */
const statusNotice = computed<string>(() => {
  const current = state.value
  return current.scanError ?? current.serviceError ?? ''
})

/** 索引规模软阈值提示：非阻断，与错误提示分开渲染 */
const indexWarning = computed<string>(
  () => state.value.indexWarning?.trim() ?? ''
)

const engineLabel = computed<string>(() => {
  if (state.value.scanning) return '正在建立全盘索引'
  return state.value.engine === 'ntfs' ? 'NTFS 快速索引' : '普通遍历'
})

/** 进度百分比：总数未知（统计阶段）时为 0，使用不定态动画 */
const scanPercent = computed<number>(() => {
  const total = scanningProgress.value.total || state.value.scanTotal
  if (total <= 0) return 0
  const scanned = scanningProgress.value.scanned
  return Math.min(100, Math.max(0, Math.round((scanned / total) * 100)))
})

const scanTotalLabel = computed<string>(() =>
  (scanningProgress.value.total || state.value.scanTotal).toLocaleString(
    'zh-CN'
  )
)

const scanPhaseLabel = computed<string>(() => {
  if ((scanningProgress.value.phase || state.value.scanPhase) === 'counting') {
    return '正在统计文件总数'
  }
  return '正在建立全盘索引'
})

const scanSummary = computed<string>(() => {
  const total = scanningProgress.value.total || state.value.scanTotal
  if (total <= 0) return `已统计 ${scannedLabel.value} 个文件与文件夹`
  return `已处理 ${scannedLabel.value} / 共 ${scanTotalLabel.value}（${scanPercent.value}%）`
})

/** 焦点在文本输入区域：空格保持普通输入 */
const isTextEntry = (target: EventTarget | null): boolean => {
  if (!(target instanceof HTMLElement)) return false
  if (target.isContentEditable) return true
  return target.tagName === 'INPUT' || target.tagName === 'TEXTAREA'
}

/** 焦点在结果行内操作按钮或其他控件：空格交给控件自身处理 */
const isOtherControl = (target: EventTarget | null): boolean => {
  if (!(target instanceof Element)) return false
  if (target.closest('[data-file-action]')) return true
  const control = target.closest(
    'button, a[href], select, [role="button"], [role="tab"]'
  )
  return control !== null && control.closest('[data-file-row]') === null
}

const handleKeydown = (event: KeyboardEvent): void => {
  if (overlayOpen.value || event.isComposing) return
  if (!panelRef.value?.offsetParent) return

  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    moveSelection(event.key === 'ArrowDown' ? 1 : -1)
    return
  }

  const entry = selectedEntry.value
  if (!entry) return

  // 空格预览：搜索框等输入区域、行内按钮与其他控件不拦截
  if (event.key === ' ' || event.key === 'Spacebar') {
    if (isTextEntry(event.target) || isOtherControl(event.target)) return
    event.preventDefault()
    handlePreview(entry)
    return
  }

  if (event.key !== 'Enter') return

  event.preventDefault()
  if (event.ctrlKey || event.metaKey) {
    void handleOpen(entry)
    return
  }
  handlePreview(entry)
}

useEventListener(window, 'keydown', handleKeydown)

onMounted(() => {
  const el = searchInput.value?.$el
  if (el instanceof HTMLInputElement) {
    el.focus()
  }
})
</script>

<template>
  <div ref="panelRef" class="flex h-full flex-col">
    <div class="flex shrink-0 flex-col gap-3 px-6 py-4">
      <div class="flex items-center justify-between gap-3">
        <div class="relative w-full max-w-sm">
          <Search
            class="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2"
            aria-hidden="true"
          />
          <Input
            ref="searchInput"
            v-model="keyword"
            class="pl-8"
            placeholder="搜索文件或文件夹…"
            aria-label="搜索文件或文件夹名称"
          />
        </div>

        <div class="flex shrink-0 items-center gap-2">
          <Button variant="outline" size="sm" @click="rootsOpen = true">
            <HardDrive data-icon="inline-start" />
            索引状态
          </Button>
          <Button
            variant="outline"
            size="sm"
            :disabled="state.scanning"
            @click="handleRescan"
          >
            <RefreshCw
              data-icon="inline-start"
              class="motion-reduce:animate-none"
              :class="{ 'animate-spin': state.scanning }"
            />
            重新扫描
          </Button>
        </div>
      </div>

      <div class="flex flex-col gap-1">
        <p class="text-muted-foreground text-caption">
          共索引
          <span class="num text-foreground font-medium">{{
            indexedLabel
          }}</span>
          个文件与文件夹 · {{ engineLabel }} ·
          <span class="num">{{ state.roots.length }}</span> 个本地磁盘 · 更新于
          <span class="num">{{ lastScanLabel }}</span>
        </p>

        <p
          v-if="statusNotice"
          class="bg-destructive/10 text-destructive border-destructive/25 text-caption rounded-md border px-3 py-1.5"
        >
          {{ statusNotice }}
        </p>

        <p
          v-if="indexWarning"
          class="bg-warning/10 text-warning border-warning/25 text-caption rounded-md border px-3 py-1.5"
        >
          {{ indexWarning }}
        </p>

        <p v-if="loading" class="text-muted-foreground text-caption">搜索中…</p>

        <div v-if="state.scanning" class="flex flex-col gap-1.5">
          <Progress
            :model-value="scanPercent"
            class="h-1.5"
            :class="{
              'animate-pulse': scanPercent === 0
            }"
          />
          <div
            class="text-muted-foreground text-caption flex items-center gap-2"
          >
            <span class="num shrink-0">{{ scanSummary }}</span>
            <span class="min-w-0 flex-1 truncate" :title="currentScanDir">
              {{ currentScanDir }}
            </span>
          </div>
        </div>

        <p
          v-if="hint"
          class="bg-primary/10 text-primary border-primary/25 text-caption rounded-md border px-3 py-1.5"
        >
          {{ hint }}
        </p>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          v-for="tab in kindTabs"
          :key="tab.value"
          type="button"
          class="text-caption rounded-full border px-3 py-1 transition-colors"
          :class="
            activeKind === tab.value
              ? 'bg-primary/10 text-primary border-primary/30'
              : 'bg-card border-border text-muted-foreground hover:bg-muted'
          "
          :aria-pressed="activeKind === tab.value"
          @click="activeKind = tab.value"
        >
          {{ tab.label }}
          <span class="num ml-0.5 opacity-70">{{ tab.count }}</span>
        </button>
      </div>
    </div>

    <div class="min-h-0 flex-1 overflow-hidden px-3 pt-2 pb-6">
      <FileResultList
        v-if="hasKeyword && result.entries.length > 0"
        :entries="result.entries"
        :selected-index="selectedIndex"
        :keyword="keyword"
        @select="setSelectedIndex"
        @preview="handlePreview"
        @open="handleOpen"
        @reveal="handleReveal"
      />

      <div v-else class="empty-state text-muted-foreground h-full px-6">
        <template v-if="state.roots.length === 0">
          <span class="empty-state-icon"><HardDrive class="size-6" /></span>
          <div class="flex flex-col gap-1">
            <p class="text-foreground text-heading">未检测到可索引的本地磁盘</p>
            <p class="text-caption">请确认磁盘已挂载，稍后会自动重试</p>
          </div>
        </template>

        <template v-else-if="state.scanning && !hasKeyword">
          <span class="empty-state-icon">
            <RefreshCw class="size-6 animate-spin motion-reduce:animate-none" />
          </span>
          <div class="flex flex-col gap-1">
            <p class="text-foreground text-heading">
              {{ scanPhaseLabel }}
            </p>
            <p class="text-caption">
              {{ scanSummary }}，扫描过程中也可以直接搜索
            </p>
          </div>
        </template>

        <template v-else-if="hasKeyword">
          <span class="empty-state-icon"><SearchX class="size-6" /></span>
          <div class="flex flex-col gap-1">
            <p class="text-foreground text-heading">没有匹配的文件或文件夹</p>
            <p class="text-caption">换个关键词试试</p>
          </div>
        </template>

        <template v-else>
          <span class="empty-state-icon"><FolderSearch class="size-6" /></span>
          <div class="flex flex-col gap-1">
            <p class="text-foreground text-heading">
              输入文件名或文件夹名开始搜索
            </p>
            <p class="text-caption">
              支持按类型筛选，空格或 Enter 预览，Ctrl/Cmd+Enter 打开
            </p>
          </div>
        </template>
      </div>
    </div>

    <FilePreviewDialog
      v-model:open="previewOpen"
      :path="previewPath"
      :entry="previewEntry"
    />
    <FileRootsDialog v-model:open="rootsOpen" />
  </div>
</template>
