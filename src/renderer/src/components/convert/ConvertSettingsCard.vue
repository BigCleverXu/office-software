<script setup lang="ts">
import { computed } from 'vue'
import type { ConvertSettings } from '@shared/convert'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'

const props = defineProps<{
  settings: ConvertSettings
  /** 保存设置进行中 */
  busy?: boolean
}>()

const emit = defineEmits<{
  /** 需要持久化的设置片段 */
  update: [patch: Partial<ConvertSettings>]
  /** 请求打开目录选择器 */
  'select-directory': []
}>()

/** 输出位置分段选项 */
const OUTPUT_OPTIONS: readonly {
  value: ConvertSettings['outputMode']
  label: string
}[] = [
  { value: 'source', label: '源目录（自动改名）' },
  { value: 'custom', label: '自定义目录' }
]

const customMode = computed(() => props.settings.outputMode === 'custom')

const selectMode = (mode: ConvertSettings['outputMode']): void => {
  if (mode === props.settings.outputMode) return
  emit('update', { outputMode: mode })
}
</script>

<template>
  <section
    class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
    aria-labelledby="convert-settings-heading"
  >
    <h2 id="convert-settings-heading" class="text-heading">输出设置</h2>

    <div class="flex flex-col gap-1.5">
      <span class="text-caption text-muted-foreground">输出位置</span>
      <div
        class="bg-muted inline-flex w-fit max-w-full flex-wrap rounded-lg p-0.5"
      >
        <Button
          v-for="option in OUTPUT_OPTIONS"
          :key="option.value"
          size="sm"
          variant="ghost"
          :class="
            settings.outputMode === option.value
              ? 'bg-card text-foreground shadow-soft rounded-md'
              : 'text-muted-foreground hover:bg-transparent hover:text-foreground'
          "
          :aria-pressed="settings.outputMode === option.value"
          :disabled="busy"
          @click="selectMode(option.value)"
        >
          {{ option.label }}
        </Button>
      </div>
    </div>

    <div v-if="customMode" class="flex items-center gap-2">
      <Input
        :model-value="settings.outputDir ?? ''"
        readonly
        class="text-caption"
        placeholder="尚未选择输出目录"
        aria-label="自定义输出目录"
      />
      <Button
        variant="outline"
        size="sm"
        class="shrink-0"
        :disabled="busy"
        @click="emit('select-directory')"
      >
        选择目录
      </Button>
    </div>
  </section>
</template>
