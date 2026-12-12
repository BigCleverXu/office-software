<script setup lang="ts">
import { computed } from 'vue'
import type { EngineInstallProgress } from '@shared/convert'
import {
  engineInstallPhaseLabel,
  formatEta,
  formatFileSize,
  formatSpeed,
  installPercent,
  progressSourceLabel
} from '@shared/convert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Progress } from '@/components/ui/progress'

const props = defineProps<{
  progress: EngineInstallProgress
}>()

const emit = defineEmits<{
  /** 失败后重新安装 */
  retry: []
}>()

/** 百分比未知时展示「计算中」，不显示数字 */
const percentText = computed(() => {
  const percent = installPercent(props.progress)
  return percent === null ? '计算中' : `${percent}%`
})

/** 下载中附带速度与剩余时间，其它阶段只显示字节数 */
const detailText = computed(() => {
  const size = `${formatFileSize(props.progress.receivedBytes)} / ${formatFileSize(props.progress.totalBytes)}`
  if (props.progress.phase !== 'downloading') {
    return size
  }
  return `${size} · ${formatSpeed(props.progress.bytesPerSecond)} · ${formatEta(props.progress.etaSeconds)}`
})

/** 下载阶段展示来源徽章与尝试次数 */
const downloading = computed(() => props.progress.phase === 'downloading')

const sourceText = computed(() => progressSourceLabel(props.progress))

const attemptText = computed(() =>
  props.progress.attempt > 0 ? `第 ${props.progress.attempt} 次尝试` : ''
)

const failed = computed(() => props.progress.phase === 'failed')
</script>

<template>
  <div
    class="border-border flex flex-col gap-2 rounded-md border px-3 py-2.5"
    role="status"
  >
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex min-w-0 flex-wrap items-center gap-1.5">
        <p class="text-caption">
          {{ engineInstallPhaseLabel(progress.phase) }}
        </p>
        <Badge v-if="downloading && sourceText" variant="secondary">
          {{ sourceText }}
        </Badge>
        <span
          v-if="downloading && attemptText"
          class="text-muted-foreground text-caption num"
        >
          {{ attemptText }}
        </span>
      </div>
      <p class="text-muted-foreground text-caption num">{{ percentText }}</p>
    </div>

    <Progress :model-value="installPercent(progress) ?? 0" />

    <p class="text-muted-foreground text-caption num">{{ detailText }}</p>

    <div
      v-if="failed"
      class="flex flex-wrap items-center justify-between gap-2"
    >
      <p class="text-destructive min-w-0 text-caption break-words">
        {{ progress.error ?? '安装失败，请重试' }}
      </p>
      <Button variant="outline" size="sm" @click="emit('retry')">重试</Button>
    </div>
  </div>
</template>
