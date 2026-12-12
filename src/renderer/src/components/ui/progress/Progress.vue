<script setup lang="ts">
import type { ProgressRootProps } from 'reka-ui'
import type { HTMLAttributes } from 'vue'
import { computed } from 'vue'
import { reactiveOmit } from '@vueuse/core'
import { ProgressIndicator, ProgressRoot } from 'reka-ui'
import { cn } from '@/lib/utils'

const props = withDefaults(
  defineProps<ProgressRootProps & { class?: HTMLAttributes['class'] }>(),
  {
    modelValue: 0
  }
)

const delegatedProps = reactiveOmit(props, 'class')

/** 已完成的百分比，非数字时按 0 处理 */
const percent = computed(() => {
  const value = Number(props.modelValue)
  return Number.isFinite(value) ? value : 0
})
</script>

<template>
  <ProgressRoot
    data-slot="progress"
    v-bind="delegatedProps"
    :class="
      cn(
        'bg-muted relative h-2 w-full overflow-hidden rounded-full',
        props.class
      )
    "
  >
    <ProgressIndicator
      data-slot="progress-indicator"
      class="bg-primary h-full w-full flex-1 rounded-full transition-all"
      :style="`transform: translateX(-${100 - percent}%)`"
    />
  </ProgressRoot>
</template>
