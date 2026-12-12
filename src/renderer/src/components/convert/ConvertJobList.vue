<script setup lang="ts">
import { computed } from 'vue'
import dayjs from 'dayjs'
import { FileCog } from 'lucide-vue-next'
import type { ConvertJob, ConvertStatus } from '@shared/convert'
import { progressPercent, statusLabel, summarizeJob } from '@shared/convert'
import type { BadgeVariants } from '@/components/ui/badge'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Progress } from '@/components/ui/progress'

const props = defineProps<{
  jobs: ConvertJob[]
  /** 格式 id → 显示名 */
  formatNames: Record<string, string>
}>()

const emit = defineEmits<{
  /** 清理已完成任务 */
  clear: []
  /** 取消排队或运行中的条目 */
  cancel: [jobId: string, itemId: string]
  /** 打开结果文件 */
  open: [path: string]
  /** 在文件管理器中定位结果文件 */
  reveal: [path: string]
}>()

/** 状态徽章配色 */
const STATUS_VARIANTS: Record<ConvertStatus, BadgeVariants['variant']> = {
  queued: 'secondary',
  running: 'info',
  done: 'success',
  failed: 'destructive',
  cancelled: 'outline'
}

/** 已有结束项时才允许清理 */
const finishedCount = computed(
  () =>
    props.jobs.filter((job) =>
      job.items.every(
        (item) => item.status !== 'queued' && item.status !== 'running'
      )
    ).length
)

function formatLabel(formatId: string | null): string {
  if (!formatId) return '未知格式'
  return props.formatNames[formatId] ?? formatId.toUpperCase()
}

function clockOf(ms: number): string {
  return dayjs(ms).format('HH:mm')
}

function isActive(status: ConvertStatus): boolean {
  return status === 'queued' || status === 'running'
}
</script>

<template>
  <section class="flex flex-col gap-3" aria-labelledby="convert-jobs-heading">
    <div class="flex items-center justify-between gap-2">
      <h2 id="convert-jobs-heading" class="text-heading">转换任务</h2>
      <Button
        variant="ghost"
        size="sm"
        :disabled="finishedCount === 0"
        aria-label="清空已完成任务"
        @click="emit('clear')"
      >
        清空已完成
      </Button>
    </div>

    <div
      v-if="jobs.length === 0"
      class="bg-card shadow-soft empty-state text-muted-foreground rounded-lg border border-border px-6 py-12"
    >
      <span class="empty-state-icon">
        <FileCog class="size-6" aria-hidden="true" />
      </span>
      <p class="text-caption">还没有转换任务</p>
    </div>

    <article
      v-for="job in jobs"
      :key="job.id"
      class="bg-card shadow-soft flex flex-col gap-2 rounded-lg border border-border p-3"
    >
      <header class="flex flex-wrap items-baseline justify-between gap-x-2">
        <span class="text-heading truncate">
          {{ formatLabel(job.targetFormat) }}
        </span>
        <span class="num text-caption text-muted-foreground shrink-0">
          {{ clockOf(job.createdAt) }} · 完成 {{ summarizeJob(job).done }}/{{
            job.items.length
          }}
        </span>
      </header>

      <div
        v-for="item in job.items"
        :key="item.id"
        class="border-border/60 flex min-w-0 flex-col gap-1 border-t pt-1.5 first:border-t-0 first:pt-0"
      >
        <div class="flex min-w-0 items-center gap-2">
          <span
            class="text-caption min-w-0 flex-1 truncate"
            :title="item.sourceName"
          >
            {{ item.sourceName }}
          </span>
          <span class="text-caption text-muted-foreground shrink-0">
            {{ formatLabel(item.fromFormat) }} →
            {{ formatLabel(job.targetFormat) }}
          </span>
          <Badge
            :variant="STATUS_VARIANTS[item.status]"
            class="text-micro shrink-0"
            :class="{ 'text-muted-foreground': item.status === 'cancelled' }"
          >
            {{ statusLabel(item.status) }}
          </Badge>
        </div>

        <Progress
          v-if="item.status === 'running'"
          :model-value="progressPercent(item.progress)"
          class="h-1.5"
          aria-label="转换进度"
        />

        <p
          v-if="item.error"
          class="text-destructive text-caption line-clamp-2 break-words"
        >
          {{ item.error }}
        </p>

        <div
          v-if="
            (item.status === 'done' && item.outputPath) || isActive(item.status)
          "
          class="flex items-center gap-1"
        >
          <template v-if="item.status === 'done' && item.outputPath">
            <Button
              variant="ghost"
              size="xs"
              aria-label="打开转换结果"
              @click="emit('open', item.outputPath)"
            >
              打开
            </Button>
            <Button
              variant="ghost"
              size="xs"
              aria-label="在文件管理器中定位转换结果"
              @click="emit('reveal', item.outputPath)"
            >
              定位
            </Button>
          </template>
          <Button
            v-else-if="isActive(item.status)"
            variant="ghost"
            size="xs"
            aria-label="取消该转换"
            @click="emit('cancel', job.id, item.id)"
          >
            取消
          </Button>
        </div>
      </div>
    </article>
  </section>
</template>
