<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import type { Component } from 'vue'
import {
  Activity,
  ChevronDown,
  CircleSlash,
  Copy,
  FolderOpen,
  Layers,
  List,
  ListTree,
  Search,
  X
} from 'lucide-vue-next'
import {
  PROCESS_ROW_HEIGHT,
  PROCESS_ROW_OVERSCAN,
  PROCESS_VIEW_MODES,
  buildProcessTree,
  filterProcesses,
  flattenProcessTree,
  formatBytes,
  formatRate,
  groupProcessesByApp,
  processStatusLabel,
  sortProcesses
} from '@shared/tasks'
import type {
  ProcessAppGroup,
  ProcessInfo,
  ProcessSortKey,
  ProcessViewMode,
  SortDirection,
  TaskActionResult,
  TaskSnapshot
} from '@shared/tasks'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger
} from '@/components/ui/tooltip'
import { confirm } from '@/composables/useConfirm'
import { useAppIcons } from '@/composables/useAppIcons'

const props = defineProps<{
  snapshot: TaskSnapshot
}>()

const emit = defineEmits<{
  applied: [snapshot: TaskSnapshot]
}>()

const { iconOf } = useAppIcons(
  () => props.snapshot.processes,
  () => props.snapshot.platform
)

/** 进程图标；无图标时返回 undefined，由 Activity 占位 */
const processIcon = (process: ProcessInfo | undefined): string | undefined => {
  const first = process
  return first ? (iconOf(first) ?? undefined) : undefined
}

/** 应用分组图标：取组内首个进程 */
const groupIcon = (group: ProcessAppGroup | undefined): string | undefined => {
  const first = group?.processes[0]
  return first ? (iconOf(first) ?? undefined) : undefined
}

/** 视图模式图标 */
const VIEW_ICONS: Record<ProcessViewMode, Component> = {
  list: List,
  app: Layers,
  tree: ListTree
}

/** 可排序表头列 */
const SORT_COLUMNS: readonly {
  key: ProcessSortKey
  label: string
  align: 'start' | 'end'
}[] = [
  { key: 'pid', label: 'PID', align: 'end' },
  { key: 'cpu', label: 'CPU', align: 'end' },
  { key: 'memory', label: '内存', align: 'end' },
  { key: 'disk', label: '磁盘', align: 'end' },
  { key: 'status', label: '状态', align: 'start' }
]

/** 表头与数据行共用的响应式列模板：窄窗口 6 列，lg 增加磁盘，xl 增加用户 */
const PROCESS_GRID_CLASS =
  'grid-cols-[minmax(10rem,1fr)_3.5rem_3.25rem_4.5rem_3.75rem_8rem] lg:grid-cols-[minmax(10rem,1fr)_3.5rem_3.25rem_4.5rem_4.5rem_3.75rem_8rem] xl:grid-cols-[minmax(10rem,1fr)_3.5rem_3.25rem_4.5rem_4.5rem_3.75rem_4rem_8rem]'

const keyword = ref('')
const view = ref<ProcessViewMode>('list')
const sortKey = ref<ProcessSortKey>('cpu')
const sortDirection = ref<SortDirection>('desc')
/** 进程树中被折叠的 PID */
const collapsed = ref<Set<number>>(new Set())
const actionMessage = ref<{ tone: 'error' | 'info'; text: string } | null>(
  null
)

const filtered = computed(() =>
  filterProcesses(props.snapshot.processes, keyword.value)
)
const sorted = computed(() =>
  sortProcesses(filtered.value, sortKey.value, sortDirection.value)
)
const groups = computed(() => groupProcessesByApp(sorted.value))
const tree = computed(() => buildProcessTree(sorted.value))

interface TableRow {
  key: string
  kind: 'group' | 'process'
  group?: ProcessAppGroup
  process?: ProcessInfo
  depth: number
  hasChildren: boolean
  collapsed: boolean
}

/** 三种视图统一扁平化为固定行高的表格行 */
const rows = computed<TableRow[]>(() => {
  if (view.value === 'app') {
    return groups.value.flatMap((group) => [
      {
        key: `g:${group.key}`,
        kind: 'group' as const,
        group,
        depth: 0,
        hasChildren: false,
        collapsed: false
      },
      ...group.processes.map((process) => ({
        key: `p:${process.pid}`,
        kind: 'process' as const,
        process,
        depth: 1,
        hasChildren: false,
        collapsed: false
      }))
    ])
  }
  if (view.value === 'tree') {
    return flattenProcessTree(tree.value, collapsed.value).map((row) => ({
      key: `p:${row.process.pid}`,
      kind: 'process' as const,
      process: row.process,
      depth: row.depth,
      hasChildren: row.hasChildren,
      collapsed: row.collapsed
    }))
  }
  return sorted.value.map((process) => ({
    key: `p:${process.pid}`,
    kind: 'process' as const,
    process,
    depth: 0,
    hasChildren: false,
    collapsed: false
  }))
})

const totalProcessCount = computed(() => props.snapshot.processes.length)

const emptyHint = computed(() =>
  totalProcessCount.value === 0
    ? '暂未获取到进程列表'
    : '没有匹配的进程，换个关键词试试'
)

/** 固定行高虚拟滚动：只渲染视口与预渲染区的行 */
const containerRef = ref<HTMLElement | null>(null)
const scrollTop = ref(0)
const viewportHeight = ref(0)

const startIndex = computed(() =>
  Math.max(
    0,
    Math.floor(scrollTop.value / PROCESS_ROW_HEIGHT) - PROCESS_ROW_OVERSCAN
  )
)

const visibleCount = computed(
  () =>
    Math.ceil(viewportHeight.value / PROCESS_ROW_HEIGHT) +
    PROCESS_ROW_OVERSCAN * 2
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

const totalHeight = computed(() => rows.value.length * PROCESS_ROW_HEIGHT)

const onScroll = (): void => {
  scrollTop.value = containerRef.value?.scrollTop ?? 0
}

const resetScroll = (): void => {
  if (containerRef.value) {
    containerRef.value.scrollTop = 0
  }
  scrollTop.value = 0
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

watch([keyword, view, sortKey, sortDirection], resetScroll)

/** 切换排序：同一列翻转方向，不同列按字段类型给默认方向 */
const toggleSort = (key: ProcessSortKey): void => {
  if (sortKey.value === key) {
    sortDirection.value = sortDirection.value === 'asc' ? 'desc' : 'asc'
    return
  }
  sortKey.value = key
  sortDirection.value = key === 'name' || key === 'status' ? 'asc' : 'desc'
}

/** 进程树折叠 / 展开 */
const toggleCollapse = (process: ProcessInfo): void => {
  const next = new Set(collapsed.value)
  if (next.has(process.pid)) {
    next.delete(process.pid)
  } else {
    next.add(process.pid)
  }
  collapsed.value = next
}

/** PID 0 / 1 为系统关键进程，禁止在界面发起结束操作 */
const isProtected = (process: ProcessInfo): boolean =>
  process.pid === 0 || process.pid === 1

/** 操作 Tooltip：禁用时显示原因而非操作名 */
const killTooltip = (process: ProcessInfo): string =>
  isProtected(process) ? '系统关键进程不可结束' : '结束进程'

const killTreeTooltip = (process: ProcessInfo): string =>
  isProtected(process) ? '系统关键进程不可结束' : '结束进程树'

const revealTooltip = (process: ProcessInfo): string =>
  process.exe ? '打开文件位置' : '该进程没有可定位的可执行文件'

const showMessage = (tone: 'error' | 'info', text: string): void => {
  actionMessage.value = { tone, text }
}

const handleActionResult = (result: TaskActionResult): void => {
  if (result.snapshot) {
    emit('applied', result.snapshot)
  }
  if (!result.ok) {
    showMessage('error', result.error?.trim() || '操作失败，可能权限不足')
  }
}

const killProcess = async (
  process: ProcessInfo,
  killTree: boolean
): Promise<void> => {
  if (isProtected(process)) {
    showMessage('error', '系统关键进程不允许结束')
    return
  }
  const confirmed = await confirm({
    title: killTree ? '结束进程树' : '结束进程',
    description: killTree
      ? `确定结束「${process.name}」（PID ${process.pid}）及其所有子进程吗？未保存的数据可能丢失。`
      : `确定结束「${process.name}」（PID ${process.pid}）吗？未保存的数据可能丢失。`,
    confirmText: killTree ? '结束进程树' : '结束进程'
  })
  if (!confirmed) {
    return
  }
  try {
    const result = killTree
      ? await window.api.tasks.killProcessTree(process.pid, process.startTime)
      : await window.api.tasks.killProcess(process.pid, process.startTime)
    handleActionResult(result)
  } catch {
    showMessage('error', '结束进程失败，可能权限不足')
  }
}

const revealProcess = async (process: ProcessInfo): Promise<void> => {
  if (!process.exe) {
    return
  }
  try {
    await window.api.tasks.revealPath(process.exe)
  } catch {
    showMessage('error', '无法打开文件位置')
  }
}

const copyPid = async (process: ProcessInfo): Promise<void> => {
  try {
    await navigator.clipboard.writeText(String(process.pid))
    showMessage('info', `已复制 PID ${process.pid}`)
  } catch {
    showMessage('error', '复制 PID 失败')
  }
}

const dismissMessage = (): void => {
  actionMessage.value = null
}
</script>

<template>
  <div class="flex h-full min-h-0 flex-col gap-2 px-6 pb-4">
    <div class="flex flex-wrap items-center gap-2">
      <div class="relative w-full max-w-xs">
        <Search
          class="text-muted-foreground pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2"
          aria-hidden="true"
        />
        <Input
          v-model="keyword"
          class="pl-8"
          placeholder="搜索进程名称、PID 或路径…"
          aria-label="搜索进程名称、PID 或路径"
        />
      </div>

      <div class="ml-auto flex items-center gap-1">
        <Button
          v-for="mode in PROCESS_VIEW_MODES"
          :key="mode.value"
          variant="ghost"
          size="sm"
          :class="{
            'bg-muted text-foreground': view === mode.value
          }"
          :aria-pressed="view === mode.value"
          @click="view = mode.value"
        >
          <component
            :is="VIEW_ICONS[mode.value]"
            data-icon="inline-start"
            aria-hidden="true"
          />
          {{ mode.label }}
        </Button>
      </div>
    </div>

    <div
      class="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"
    >
      <span class="font-mono tabular-nums">
        共 {{ totalProcessCount }} 个进程
      </span>
      <span v-if="keyword.trim().length > 0" class="font-mono tabular-nums">
        已筛选 {{ filtered.length }} 个
      </span>
      <span v-if="view === 'tree'" class="text-xs">
        点击箭头折叠子进程
      </span>
    </div>

    <div
      v-if="actionMessage"
      class="flex items-center justify-between gap-2 rounded-xl border px-4 py-2 text-xs"
      :class="
        actionMessage.tone === 'error'
          ? 'border-destructive/30 bg-destructive/5 text-destructive'
          : 'border-primary/30 bg-primary/5 text-primary'
      "
    >
      <span class="truncate">{{ actionMessage.text }}</span>
      <Button
        variant="ghost"
        size="icon-xs"
        class="shrink-0"
        aria-label="关闭提示"
        @click="dismissMessage"
      >
        <X aria-hidden="true" />
      </Button>
    </div>

    <div
      class="text-muted-foreground grid h-8 shrink-0 items-center gap-2 rounded-t-xl border border-b-0 border-border/70 bg-muted/30 px-3 text-xs"
      :class="PROCESS_GRID_CLASS"
    >
      <button
        type="button"
        class="flex w-full items-center gap-1 whitespace-nowrap text-left transition-colors hover:text-foreground"
        :aria-sort="
          sortKey === 'name'
            ? sortDirection === 'asc'
              ? 'ascending'
              : 'descending'
            : 'none'
        "
        @click="toggleSort('name')"
      >
        名称
        <ChevronDown
          v-if="sortKey === 'name'"
          class="size-3 shrink-0 transition-transform"
          :class="{ 'rotate-180': sortDirection === 'asc' }"
          aria-hidden="true"
        />
      </button>

      <button
        v-for="column in SORT_COLUMNS"
        :key="column.key"
        type="button"
        class="w-full items-center gap-1 whitespace-nowrap transition-colors hover:text-foreground"
        :class="[
          column.align === 'end' ? 'justify-end' : 'justify-start',
          column.key === 'disk' ? 'hidden lg:flex' : 'flex'
        ]"
        :aria-sort="
          sortKey === column.key
            ? sortDirection === 'asc'
              ? 'ascending'
              : 'descending'
            : 'none'
        "
        @click="toggleSort(column.key)"
      >
        {{ column.label }}
        <ChevronDown
          v-if="sortKey === column.key"
          class="size-3 shrink-0 transition-transform"
          :class="{ 'rotate-180': sortDirection === 'asc' }"
          aria-hidden="true"
        />
      </button>

      <span class="hidden xl:block">用户</span>
      <span class="text-right">操作</span>
    </div>

    <div
      v-if="rows.length === 0"
      class="bg-card shadow-soft empty-state text-muted-foreground min-h-0 flex-1 rounded-b-xl border border-border/70 px-6 text-sm"
    >
      <span class="empty-state-icon">
        <Activity class="size-6" aria-hidden="true" />
      </span>
      <p>{{ emptyHint }}</p>
    </div>

    <div
      v-else
      ref="containerRef"
      class="min-h-0 flex-1 overflow-y-auto rounded-b-xl border border-border/70 [scrollbar-gutter:stable]"
      @scroll.passive="onScroll"
    >
      <div class="relative" :style="{ height: `${totalHeight}px` }">
        <div
          v-for="{ row, index } in visibleRows"
          :key="row.key"
          class="absolute inset-x-0"
          :style="{
            top: `${index * PROCESS_ROW_HEIGHT}px`,
            height: `${PROCESS_ROW_HEIGHT}px`
          }"
        >
          <div
            v-if="row.kind === 'group' && row.group"
            class="hover:bg-muted/40 flex h-full items-center gap-3 border-b border-border/40 px-3 text-xs"
          >
            <img
              v-if="groupIcon(row.group)"
              :src="groupIcon(row.group)"
              class="size-4 shrink-0 rounded-[3px] object-contain"
              alt=""
              aria-hidden="true"
            />
            <Layers
              v-else
              class="text-muted-foreground size-3.5 shrink-0"
              aria-hidden="true"
            />
            <span class="truncate font-medium">{{ row.group.label }}</span>
            <span class="text-muted-foreground font-mono tabular-nums">
              {{ row.group.processes.length }} 个进程
            </span>
            <span class="ml-auto font-mono tabular-nums">
              CPU {{ row.group.totalCpuPercent.toFixed(1) }}%
            </span>
            <span class="font-mono tabular-nums">
              {{ formatBytes(row.group.totalMemoryBytes) }}
            </span>
            <span class="text-muted-foreground font-mono tabular-nums">
              {{ formatRate(row.group.totalDiskBytesPerSec) }}
            </span>
          </div>

          <div
            v-else-if="row.process"
            class="group hover:bg-muted/40 grid h-full items-center gap-2 border-b border-border/40 px-3 text-xs"
            :class="PROCESS_GRID_CLASS"
          >
            <div
              class="flex min-w-0 items-center gap-1.5"
              :style="{ paddingLeft: `${row.depth * 14}px` }"
            >
              <button
                v-if="view === 'tree' && row.hasChildren"
                type="button"
                class="text-muted-foreground hover:text-foreground shrink-0 rounded transition-colors"
                :aria-label="row.collapsed ? '展开子进程' : '折叠子进程'"
                :aria-expanded="!row.collapsed"
                @click="toggleCollapse(row.process)"
              >
                <ChevronRight
                  class="size-3.5 transition-transform"
                  :class="{ 'rotate-90': !row.collapsed }"
                  aria-hidden="true"
                />
              </button>
              <span
                v-else-if="view === 'tree'"
                class="size-3.5 shrink-0"
                aria-hidden="true"
              />
              <img
                v-if="processIcon(row.process)"
                :src="processIcon(row.process)"
                class="size-4 shrink-0 rounded-[3px] object-contain"
                alt=""
                aria-hidden="true"
              />
              <Activity
                v-else
                class="text-muted-foreground size-3.5 shrink-0"
                aria-hidden="true"
              />
              <span
                class="truncate"
                :title="row.process.command ?? row.process.exe ?? row.process.name"
              >
                {{ row.process.name }}
              </span>
            </div>

            <span class="text-muted-foreground text-right font-mono tabular-nums">
              {{ row.process.pid }}
            </span>
            <span class="text-right font-mono tabular-nums">
              {{ row.process.cpuPercent.toFixed(1) }}%
            </span>
            <span
              class="text-right font-mono tabular-nums"
              :title="formatBytes(row.process.virtualMemoryBytes)"
            >
              {{ formatBytes(row.process.memoryBytes) }}
            </span>
            <span
              class="hidden text-right font-mono tabular-nums lg:block"
            >
              {{
                formatRate(
                  row.process.diskReadBytesPerSec +
                    row.process.diskWriteBytesPerSec
                )
              }}
            </span>
            <span class="text-muted-foreground truncate">
              {{ processStatusLabel(row.process.status) }}
            </span>
            <span class="text-muted-foreground hidden truncate xl:block">
              {{ row.process.user || '—' }}
            </span>

            <span
              class="flex items-center justify-end gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100"
            >
              <Tooltip>
                <TooltipTrigger as-child>
                  <span
                    v-if="isProtected(row.process)"
                    class="inline-flex"
                    tabindex="0"
                  >
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      class="text-destructive"
                      aria-label="结束进程"
                      disabled
                      @click.stop="killProcess(row.process, false)"
                    >
                      <CircleSlash aria-hidden="true" />
                    </Button>
                  </span>
                  <Button
                    v-else
                    variant="ghost"
                    size="icon-xs"
                    class="text-destructive"
                    aria-label="结束进程"
                    @click.stop="killProcess(row.process, false)"
                  >
                    <CircleSlash aria-hidden="true" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{{ killTooltip(row.process) }}</TooltipContent>
              </Tooltip>

              <Tooltip>
                <TooltipTrigger as-child>
                  <span
                    v-if="isProtected(row.process)"
                    class="inline-flex"
                    tabindex="0"
                  >
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      class="text-destructive"
                      aria-label="结束进程树"
                      disabled
                      @click.stop="killProcess(row.process, true)"
                    >
                      <ListTree aria-hidden="true" />
                    </Button>
                  </span>
                  <Button
                    v-else
                    variant="ghost"
                    size="icon-xs"
                    class="text-destructive"
                    aria-label="结束进程树"
                    @click.stop="killProcess(row.process, true)"
                  >
                    <ListTree aria-hidden="true" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{{ killTreeTooltip(row.process) }}</TooltipContent>
              </Tooltip>

              <Tooltip>
                <TooltipTrigger as-child>
                  <span
                    v-if="!row.process.exe"
                    class="inline-flex"
                    tabindex="0"
                  >
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      aria-label="打开文件位置"
                      disabled
                      @click.stop="revealProcess(row.process)"
                    >
                      <FolderOpen aria-hidden="true" />
                    </Button>
                  </span>
                  <Button
                    v-else
                    variant="ghost"
                    size="icon-xs"
                    aria-label="打开文件位置"
                    @click.stop="revealProcess(row.process)"
                  >
                    <FolderOpen aria-hidden="true" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{{ revealTooltip(row.process) }}</TooltipContent>
              </Tooltip>

              <Tooltip>
                <TooltipTrigger as-child>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    aria-label="复制 PID"
                    @click.stop="copyPid(row.process)"
                  >
                    <Copy aria-hidden="true" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>复制 PID</TooltipContent>
              </Tooltip>
            </span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
