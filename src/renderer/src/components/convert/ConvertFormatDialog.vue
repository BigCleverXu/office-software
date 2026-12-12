<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { Loader2 } from 'lucide-vue-next'
import type {
  ConvertFormat,
  ConvertTargetCheck,
  ConvertTargetGroup
} from '@shared/convert'
import {
  defaultTargetId,
  fileBaseName,
  groupTargetChecks
} from '@shared/convert'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogScrollContent,
  DialogTitle
} from '@/components/ui/dialog'
import { Slider } from '@/components/ui/slider'
import { useConvert } from '@/composables/useConvert'

const open = defineModel<boolean>('open', { default: false })

const props = withDefaults(
  defineProps<{
    /** 待转换文件路径，用于向后端检查可写目标格式 */
    paths: string[]
    /** 全部格式定义 */
    formats: ConvertFormat[]
    /** 已保存的图片质量，作为滑块初始值 */
    defaultQuality: number
    /** 入队进行中 */
    submitting?: boolean
    /** 入队失败原因（中文） */
    error?: string
  }>(),
  {
    submitting: false,
    error: ''
  }
)

const emit = defineEmits<{
  confirm: [payload: { formatId: string; quality: number }]
}>()

const { error: convertError, checkTargets } = useConvert()

/** 目标格式检查结果与加载状态 */
const checks = ref<ConvertTargetCheck[]>([])
const loading = ref(false)
const loadError = ref('')
/** 当前选中的目标格式 id */
const selected = ref<string | null>(null)
const quality = ref(props.defaultQuality)
/** 格式按钮容器，打开时聚焦第一个可用项 */
const optionsRef = ref<HTMLElement | null>(null)

/** 仅图片压缩类格式支持质量调节 */
const QUALITY_FORMATS: readonly string[] = ['jpg', 'webp']

/** 扩展名 → 显示名，用于源格式摘要 */
const extensionLabels = computed(() => {
  const map = new Map<string, string>()
  for (const format of props.formats) {
    for (const extension of format.extensions) {
      map.set(extension.toLowerCase(), format.displayName)
    }
  }
  return map
})

/** 源文件格式显示名去重 */
const sourceLabels = computed<string[]>(() => {
  const labels = new Set<string>()
  for (const path of props.paths) {
    const name = fileBaseName(path)
    const dot = name.lastIndexOf('.')
    if (dot <= 0) continue
    const extension = name.slice(dot + 1).toLowerCase()
    labels.add(extensionLabels.value.get(extension) ?? extension.toUpperCase())
  }
  return [...labels]
})

const groups = computed<ConvertTargetGroup[]>(() =>
  groupTargetChecks(checks.value, props.formats)
)

const showQuality = computed(
  () => selected.value !== null && QUALITY_FORMATS.includes(selected.value)
)

const canConfirm = computed(
  () => !loading.value && !props.submitting && selected.value !== null
)

/** 分组内不可用格式及原因，作为按钮下方补充说明 */
function groupReasons(group: ConvertTargetGroup): string {
  return group.items
    .filter((item) => !item.supported)
    .map(
      (item) =>
        `${item.format.displayName}：${item.reason === null ? '暂不可用' : item.reason}`
    )
    .join('；')
}

function optionClass(formatId: string, supported: boolean): string {
  if (!supported) {
    return 'bg-card border-border opacity-50 cursor-not-allowed'
  }
  if (selected.value === formatId) {
    return 'bg-primary text-primary-foreground border-primary'
  }
  return 'bg-card border-border hover:border-primary/40 hover:bg-accent'
}

/** 调用后端检查目标格式，并默认选中第一个可用格式 */
async function loadChecks(): Promise<void> {
  loading.value = true
  loadError.value = ''
  checks.value = []
  selected.value = null
  const result = await checkTargets(props.paths)
  loading.value = false
  if (!result) {
    loadError.value = convertError.value || '检查可用格式失败，请重试'
    return
  }
  checks.value = result
  selected.value = defaultTargetId(result, props.formats)
  await nextTick()
  optionsRef.value
    ?.querySelector<HTMLButtonElement>('button:not(:disabled)')
    ?.focus()
}

watch(
  () => open.value,
  (isOpen) => {
    if (!isOpen) return
    quality.value = props.defaultQuality
    void loadChecks()
  }
)

function handleConfirm(): void {
  if (!canConfirm.value || selected.value === null) return
  emit('confirm', { formatId: selected.value, quality: quality.value })
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogScrollContent class="sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>选择转换格式</DialogTitle>
        <DialogDescription
          >选择一个目标格式，确认后开始转换。</DialogDescription
        >
      </DialogHeader>

      <p class="text-caption text-muted-foreground num min-w-0 break-words">
        共 {{ paths.length }} 个文件
        <template v-if="sourceLabels.length > 0">
          · {{ sourceLabels.join('、') }}
        </template>
      </p>

      <div
        v-if="loading"
        class="flex flex-col gap-3"
        role="status"
        aria-live="polite"
      >
        <p class="text-caption text-muted-foreground">正在检查可用格式…</p>
        <div
          v-for="index in 3"
          :key="index"
          class="bg-muted h-8 animate-pulse rounded-md motion-reduce:animate-none"
          aria-hidden="true"
        />
      </div>

      <div
        v-else-if="loadError"
        class="bg-destructive/10 border-destructive/25 text-destructive text-caption flex items-center justify-between gap-2 rounded-md border px-3 py-2"
      >
        <span class="min-w-0 break-words">{{ loadError }}</span>
        <Button variant="ghost" size="sm" class="shrink-0" @click="loadChecks">
          重试
        </Button>
      </div>

      <div v-else ref="optionsRef" class="flex flex-col gap-4">
        <p
          v-if="groups.length === 0"
          class="text-caption text-muted-foreground"
        >
          当前没有可用的目标格式，请先安装转换引擎。
        </p>

        <div
          v-for="group in groups"
          :key="group.category"
          class="flex flex-col gap-1.5"
        >
          <h3 class="text-micro text-muted-foreground">{{ group.label }}</h3>
          <div class="flex flex-wrap gap-1.5">
            <button
              v-for="option in group.items"
              :key="option.format.id"
              type="button"
              class="text-caption rounded-full border px-2.5 py-0.5 transition-colors"
              :class="optionClass(option.format.id, option.supported)"
              :disabled="!option.supported || submitting"
              :aria-pressed="selected === option.format.id"
              :title="
                option.supported
                  ? option.format.displayName
                  : (option.reason ?? '暂不可用')
              "
              @click="selected = option.format.id"
            >
              {{ option.format.displayName }}
            </button>
          </div>
          <p
            v-if="groupReasons(group) !== ''"
            class="text-micro text-muted-foreground"
          >
            {{ groupReasons(group) }}
          </p>
        </div>
      </div>

      <div v-if="showQuality" class="flex flex-col gap-1.5">
        <div class="flex items-baseline justify-between gap-2">
          <span class="text-caption text-muted-foreground">质量</span>
          <span class="num text-caption">{{ quality }}</span>
        </div>
        <Slider
          v-model="quality"
          :min="1"
          :max="100"
          :step="1"
          :disabled="submitting"
          aria-label="图片质量"
        />
      </div>

      <p v-if="error" class="text-destructive text-caption">{{ error }}</p>

      <DialogFooter>
        <Button variant="outline" @click="open = false">取消</Button>
        <Button :disabled="!canConfirm" @click="handleConfirm">
          <Loader2
            v-if="submitting"
            data-icon="inline-start"
            class="animate-spin motion-reduce:animate-none"
            aria-hidden="true"
          />
          {{ submitting ? '转换中…' : '开始转换' }}
        </Button>
      </DialogFooter>
    </DialogScrollContent>
  </Dialog>
</template>
