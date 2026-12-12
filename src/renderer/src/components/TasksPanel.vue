<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useElementVisibility } from '@vueuse/core'
import {
  AlertCircle,
  MonitorOff,
  Pause,
  Play,
  RefreshCw,
  X
} from 'lucide-vue-next'
import {
  TASK_REFRESH_INTERVAL_MS,
  TASK_STATUS_COLORS,
  TASK_WARNING_UNSUPPORTED
} from '@shared/tasks'
import type { TaskRefreshScope } from '@shared/tasks'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import TaskPerformanceOverview from '@/components/TaskPerformanceOverview.vue'
import TaskProcessTable from '@/components/TaskProcessTable.vue'
import { useTasks } from '@/composables/useTasks'

type TasksTab = 'processes' | 'performance'

const TABS: readonly { value: TasksTab; label: string }[] = [
  { value: 'processes', label: '进程' },
  { value: 'performance', label: '性能' }
]

const {
  snapshot,
  loaded,
  refreshing,
  lastError,
  paused,
  setVisible,
  setScope,
  refresh,
  resume,
  pause,
  applySnapshot
} = useTasks()

/** 根节点用于可见性检测：面板常驻挂载，只能靠可见性控制轮询 */
const rootRef = ref<HTMLElement | null>(null)
const visible = useElementVisibility(rootRef)
const tab = ref<TasksTab>('processes')

/** 页签与刷新范围的映射：进程页只刷进程，性能页只刷指标 */
const scopeForTab = (value: TasksTab): TaskRefreshScope =>
  value === 'processes' ? 'processes' : 'metrics'

setScope(scopeForTab(tab.value))

/** 面板常驻挂载（v-show），可见性变化交由 composable 启停轮询 */
watch(
  visible,
  (value) => {
    setVisible(value)
  },
  { immediate: true }
)

/** 切换页签时更新轮询范围，并立即拉取当前页所需数据 */
watch(tab, (value) => {
  const scope = scopeForTab(value)
  setScope(scope)
  if (visible.value) {
    void refresh(scope)
  }
})

const handleRefresh = (): void => {
  void refresh('all')
}

const togglePause = (): void => {
  if (paused.value) {
    resume()
  } else {
    pause()
  }
}

const dismissError = (): void => {
  lastError.value = null
}

/** 顶部状态文案：暂停 / 刷新优先，其次按快照状态与更新时间组合 */
const updatedText = computed(() => {
  if (paused.value) {
    return '已暂停 · 保留最后快照'
  }
  if (refreshing.value) {
    return '刷新中…'
  }
  if (!loaded.value) {
    return '加载中…'
  }
  const { status, updatedAtLabel } = snapshot.value
  switch (status) {
    case 'loading':
      return '加载中…'
    case 'partial':
      return updatedAtLabel ? `部分可用 · 已更新 ${updatedAtLabel}` : '部分可用'
    case 'failed':
      return '读取失败'
    default:
      return updatedAtLabel ? `已更新 ${updatedAtLabel}` : '暂无数据'
  }
})

const statusTone = computed(() => {
  if (paused.value) {
    return 'text-muted-foreground'
  }
  return snapshot.value.status === 'partial'
    ? 'text-warning'
    : TASK_STATUS_COLORS[snapshot.value.status]
})

/** 告警条可关闭，但顶部状态行始终保留「部分可用」提示 */
const warningsDismissed = ref(false)

watch(
  () => snapshot.value.warnings.join('\n'),
  () => {
    warningsDismissed.value = false
  }
)

const showWarnings = computed(
  () => snapshot.value.warnings.length > 0 && !warningsDismissed.value
)

const visibleWarnings = computed(() => snapshot.value.warnings.slice(0, 3))

const extraWarningCount = computed(() =>
  Math.max(0, snapshot.value.warnings.length - 3)
)

const dismissWarnings = (): void => {
  warningsDismissed.value = true
}

const showSkeleton = computed(
  () =>
    !loaded.value ||
    (snapshot.value.status === 'loading' && lastError.value === null)
)

const hasTaskData = computed(
  () => snapshot.value.metrics !== null || snapshot.value.processes.length > 0
)

const showFailedEmpty = computed(
  () =>
    !showSkeleton.value &&
    snapshot.value.status === 'failed' &&
    !hasTaskData.value
)

const FOOTER_TEXT = `数据来源：系统进程与性能接口，每 ${TASK_REFRESH_INTERVAL_MS / 1000} 秒自动刷新；结束进程需要相应系统权限。`
</script>

<template>
  <div ref="rootRef" class="flex h-full flex-col">
    <div class="flex min-h-0 flex-1 flex-col">
      <div class="flex shrink-0 flex-col gap-3 px-6 py-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex min-w-0 items-center gap-2">
            <h1 class="text-sm font-semibold tracking-tight">任务</h1>
            <span class="text-caption truncate" :class="statusTone">
              {{ updatedText }}
            </span>
          </div>
          <div class="flex shrink-0 items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              :aria-label="paused ? '继续刷新' : '暂停刷新'"
              @click="togglePause"
            >
              <Play v-if="paused" data-icon="inline-start" aria-hidden="true" />
              <Pause v-else data-icon="inline-start" aria-hidden="true" />
              {{ paused ? '继续' : '暂停' }}
            </Button>
            <Button
              variant="outline"
              size="sm"
              :disabled="refreshing || !snapshot.supported"
              aria-label="刷新任务状态"
              @click="handleRefresh"
            >
              <RefreshCw
                data-icon="inline-start"
                aria-hidden="true"
                :class="{
                  'animate-spin motion-reduce:animate-none': refreshing
                }"
              />
              刷新
            </Button>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            v-for="item in TABS"
            :key="item.value"
            type="button"
            class="rounded-full border px-3 py-1 text-xs transition-colors"
            :class="
              tab === item.value
                ? 'bg-primary text-primary-foreground border-transparent'
                : 'border-border text-muted-foreground hover:bg-muted'
            "
            :aria-pressed="tab === item.value"
            @click="tab = item.value"
          >
            {{ item.label }}
          </button>
        </div>

        <div
          v-if="!snapshot.supported"
          class="bg-card shadow-soft empty-state text-muted-foreground animate-fade-in rounded-2xl border border-border/70 px-6 py-16"
        >
          <span class="empty-state-icon">
            <MonitorOff class="size-6" aria-hidden="true" />
          </span>
          <p class="text-sm">{{ TASK_WARNING_UNSUPPORTED }}</p>
        </div>

        <template v-else>
          <div
            v-if="showWarnings"
            class="border-warning/30 bg-warning/10 text-warning text-caption flex flex-wrap items-start gap-2 rounded-xl border px-4 py-2"
          >
            <AlertCircle class="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
            <div class="flex min-w-0 flex-1 flex-col gap-0.5">
              <span
                v-for="(warning, index) in visibleWarnings"
                :key="index"
                class="break-words"
              >
                {{ warning }}
              </span>
              <span v-if="extraWarningCount > 0" class="opacity-80">
                等 {{ extraWarningCount }} 项
              </span>
            </div>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              aria-label="关闭告警提示"
              @click="dismissWarnings"
            >
              <X aria-hidden="true" />
            </Button>
          </div>

          <div
            v-if="lastError"
            class="border-destructive/30 bg-destructive/10 text-destructive text-caption flex items-center justify-between gap-2 rounded-xl border px-4 py-2"
          >
            <span class="flex min-w-0 items-center gap-2">
              <AlertCircle class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="truncate">{{ lastError }}</span>
            </span>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              aria-label="关闭错误提示"
              @click="dismissError"
            >
              <X aria-hidden="true" />
            </Button>
          </div>
        </template>
      </div>

      <div class="min-h-0 flex-1">
        <div
          v-if="showSkeleton"
          class="flex flex-col gap-3 px-6 pb-6"
          role="status"
          aria-busy="true"
        >
          <span class="sr-only">正在加载任务信息</span>
          <Card class="skeleton-shimmer h-36" />
          <Card class="skeleton-shimmer h-56" />
        </div>

        <div
          v-else-if="showFailedEmpty"
          class="bg-card shadow-soft empty-state text-muted-foreground mx-6 animate-fade-in rounded-2xl border border-border/70 px-6 py-16"
        >
          <span class="empty-state-icon">
            <MonitorOff class="size-6" aria-hidden="true" />
          </span>
          <p class="text-sm">任务信息读取失败</p>
          <p class="text-caption">请检查系统权限后重新刷新</p>
          <Button
            variant="outline"
            size="sm"
            aria-label="重新加载任务信息"
            @click="handleRefresh"
          >
            <RefreshCw data-icon="inline-start" aria-hidden="true" />
            重新加载
          </Button>
        </div>

        <template v-else-if="snapshot.supported">
          <TaskProcessTable
            v-show="tab === 'processes'"
            class="h-full"
            :snapshot="snapshot"
            @applied="applySnapshot"
          />
          <TaskPerformanceOverview
            v-show="tab === 'performance'"
            class="h-full"
            :snapshot="snapshot"
          />
        </template>
      </div>
    </div>

    <footer
      class="bg-muted/40 border-border text-caption text-muted-foreground border-t px-6 py-2"
    >
      {{ FOOTER_TEXT }}
    </footer>
  </div>
</template>
