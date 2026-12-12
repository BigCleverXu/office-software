<script setup lang="ts">
import { computed } from 'vue'

const props = defineProps<{ error?: unknown }>()

/** 骨架条宽度：由整块到半栏，模拟真实内容的层次 */
const SKELETON_WIDTHS = ['w-full', 'w-4/5', 'w-2/3']

/** 错误提示文案：Error 取 message，其余展示通用兜底 */
const errorText = computed(() => {
  const error = props.error
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  return '请关闭后重新打开该模块'
})
</script>

<template>
  <div class="flex h-full flex-col gap-3 p-6">
    <div v-if="error" class="empty-state text-muted-foreground min-h-0 flex-1">
      <p class="text-caption">模块加载失败，请重新打开</p>
      <p class="text-micro max-w-md break-words">{{ errorText }}</p>
    </div>

    <template v-else>
      <span class="sr-only">正在加载模块</span>
      <div
        v-for="(width, index) in SKELETON_WIDTHS"
        :key="index"
        class="skeleton-shimmer h-10 rounded-lg"
        :class="width"
      ></div>
    </template>
  </div>
</template>
