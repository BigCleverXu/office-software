<script setup lang="ts">
import { computed, ref } from 'vue'
import { X } from 'lucide-vue-next'
import type { ConvertSettings } from '@shared/convert'
import { fileBaseName } from '@shared/convert'
import ConvertDropZone from '@/components/convert/ConvertDropZone.vue'
import ConvertFormatDialog from '@/components/convert/ConvertFormatDialog.vue'
import ConvertJobList from '@/components/convert/ConvertJobList.vue'
import ConvertSettingsCard from '@/components/convert/ConvertSettingsCard.vue'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { useConvert } from '@/composables/useConvert'

/** 待转换文件：源格式无法识别时 formatLabel 为 null */
interface PendingFile {
  path: string
  name: string
  formatLabel: string | null
}

const {
  state,
  loading,
  error,
  busy,
  pickFiles,
  pickOutputDir,
  enqueue,
  cancelItem,
  clearFinished,
  openOutput,
  revealOutput,
  updateSettings
} = useConvert()

const pending = ref<PendingFile[]>([])
/** 格式弹窗开关与提交状态 */
const formatDialogOpen = ref(false)
const dialogSubmitting = ref(false)
const dialogError = ref('')

/** 扩展名 → 格式显示名，用于识别源格式 */
const extensionLabels = computed(() => {
  const map = new Map<string, string>()
  for (const format of state.value?.formats ?? []) {
    for (const extension of format.extensions) {
      map.set(extension.toLowerCase(), format.displayName)
    }
  }
  return map
})

/** 格式 id → 显示名，供任务列表展示 */
const formatNames = computed(() => {
  const map: Record<string, string> = {}
  for (const format of state.value?.formats ?? []) {
    map[format.id] = format.displayName
  }
  return map
})

/** 待转换文件路径，供格式弹窗做兼容性检查 */
const pendingPaths = computed(() => pending.value.map((file) => file.path))

const headerText = computed(() => {
  if (loading.value) {
    return '正在加载转换能力…'
  }
  if (pending.value.length === 0) {
    return '拖入文件后点击开始转换'
  }
  return `共 ${pending.value.length} 个待转换文件`
})

function detectLabel(path: string): string | null {
  const name = fileBaseName(path)
  const dot = name.lastIndexOf('.')
  if (dot <= 0) return null
  return extensionLabels.value.get(name.slice(dot + 1).toLowerCase()) ?? null
}

/** 追加文件：同一路径只保留一份 */
function addPaths(paths: string[]): void {
  const seen = new Set(pending.value.map((file) => file.path))
  for (const path of paths) {
    if (!path || seen.has(path)) continue
    seen.add(path)
    pending.value.push({
      path,
      name: fileBaseName(path),
      formatLabel: detectLabel(path)
    })
  }
}

const handleAddPaths = (paths: string[]): void => {
  addPaths(paths)
}

const handlePickFiles = async (): Promise<void> => {
  const paths = await pickFiles()
  addPaths(paths)
}

const handleRemove = (path: string): void => {
  pending.value = pending.value.filter((file) => file.path !== path)
}

const handleClearPending = (): void => {
  pending.value = []
}

const handleUpdateSettings = (patch: Partial<ConvertSettings>): void => {
  void updateSettings(patch)
}

const handleSelectDirectory = async (): Promise<void> => {
  const dir = await pickOutputDir()
  if (!dir) return
  await updateSettings({ outputMode: 'custom', outputDir: dir })
}

/** 打开格式弹窗：格式与质量在弹窗内确认 */
const handleStart = (): void => {
  if (pending.value.length === 0) return
  dialogError.value = ''
  formatDialogOpen.value = true
}

/** 弹窗确认：先落库质量设置，再入队；失败保留弹窗与选择 */
const handleConfirmTarget = async (payload: {
  formatId: string
  quality: number
}): Promise<void> => {
  dialogSubmitting.value = true
  dialogError.value = ''
  try {
    if (payload.quality !== state.value?.settings.imageQuality) {
      await updateSettings({ imageQuality: payload.quality })
    }
    const job = await enqueue(pendingPaths.value, payload.formatId)
    if (!job) {
      dialogError.value = error.value || '转换失败，请重试'
      return
    }
    formatDialogOpen.value = false
    pending.value = []
  } finally {
    dialogSubmitting.value = false
  }
}

const handleClearFinished = (): void => {
  void clearFinished()
}

const handleCancel = (jobId: string, itemId: string): void => {
  void cancelItem(jobId, itemId)
}

const handleOpen = (path: string): void => {
  void openOutput(path)
}

const handleReveal = (path: string): void => {
  void revealOutput(path)
}

const dismissError = (): void => {
  error.value = ''
}
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="shrink-0 px-6 py-4">
      <p class="text-caption text-muted-foreground num min-w-0">
        {{ headerText }}
      </p>
    </div>

    <div class="min-h-0 flex-1 overflow-y-auto px-6 pb-6">
      <div
        v-if="error"
        class="bg-destructive/10 border-destructive/25 text-destructive text-caption mb-4 flex items-center justify-between gap-2 rounded-md border px-3 py-2"
      >
        <span class="min-w-0 break-words">{{ error }}</span>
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

      <div class="grid gap-4 xl:grid-cols-[minmax(0,1fr)_minmax(340px,400px)]">
        <div class="flex min-w-0 flex-col gap-4">
          <ConvertDropZone
            :disabled="busy"
            @paths="handleAddPaths"
            @pick="handlePickFiles"
          />

          <section
            v-if="pending.length > 0"
            class="flex flex-col gap-2"
            aria-labelledby="convert-pending-heading"
          >
            <div class="flex items-center justify-between gap-2">
              <h2 id="convert-pending-heading" class="text-heading">
                待转换文件
              </h2>
              <Button
                variant="ghost"
                size="sm"
                aria-label="清空待转换文件"
                @click="handleClearPending"
              >
                清空
              </Button>
            </div>
            <div class="flex flex-col gap-2">
              <div
                v-for="file in pending"
                :key="file.path"
                class="bg-card flex min-w-0 items-center gap-2 rounded-md border border-border px-3 py-2"
              >
                <span
                  class="text-sm min-w-0 flex-1 truncate"
                  :title="file.path"
                >
                  {{ file.name }}
                </span>
                <Badge
                  :variant="file.formatLabel ? 'secondary' : 'warning'"
                  class="text-micro shrink-0"
                >
                  {{ file.formatLabel ?? '未知格式' }}
                </Badge>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  class="shrink-0"
                  :aria-label="`移除 ${file.name}`"
                  @click="handleRemove(file.path)"
                >
                  <X aria-hidden="true" />
                </Button>
              </div>
            </div>
          </section>

          <ConvertSettingsCard
            v-if="state"
            :settings="state.settings"
            :busy="busy"
            @update="handleUpdateSettings"
            @select-directory="handleSelectDirectory"
          />
        </div>

        <div class="flex min-w-0 flex-col gap-4">
          <ConvertJobList
            :jobs="state?.jobs ?? []"
            :format-names="formatNames"
            @clear="handleClearFinished"
            @cancel="handleCancel"
            @open="handleOpen"
            @reveal="handleReveal"
          />
        </div>
      </div>
    </div>

    <div
      class="bg-card flex shrink-0 items-center justify-between gap-3 border-t border-border px-6 py-3"
    >
      <p class="text-caption text-muted-foreground num min-w-0">
        将按所选格式转换 {{ pending.length }} 个文件
      </p>
      <Button
        class="shrink-0"
        :disabled="pending.length === 0 || busy || loading"
        @click="handleStart"
      >
        开始转换
      </Button>
    </div>

    <ConvertFormatDialog
      v-model:open="formatDialogOpen"
      :paths="pendingPaths"
      :formats="state?.formats ?? []"
      :default-quality="state?.settings.imageQuality ?? 90"
      :submitting="dialogSubmitting"
      :error="dialogError"
      @confirm="handleConfirmTarget"
    />
  </div>
</template>
