<script setup lang="ts">
import { computed } from 'vue'
import { Layers } from 'lucide-vue-next'
import type { QuickSiteGroup } from '@shared/quick-sites'
import QuickSiteCardShell from '@/components/QuickSiteCardShell.vue'

const props = withDefaults(
  defineProps<{
    group: QuickSiteGroup
    siteCount: number
    opening?: boolean
  }>(),
  { opening: false }
)

const emit = defineEmits<{
  open: []
  edit: []
  remove: []
}>()

const ariaLabel = computed(
  () => `打开编组 ${props.group.name}（${props.siteCount} 个网站）`
)

const handleOpen = (): void => {
  if (props.opening) {
    return
  }
  emit('open')
}
</script>

<template>
  <QuickSiteCardShell
    :aria-label="ariaLabel"
    :opening="opening"
    edit-label="编辑编组"
    remove-label="删除编组"
    @open="handleOpen"
    @edit="emit('edit')"
    @remove="emit('remove')"
  >
    <div class="flex items-start gap-3 pr-14">
      <span
        class="bg-primary/10 text-primary flex size-9 shrink-0 items-center justify-center rounded-md"
        aria-hidden="true"
      >
        <Layers class="size-4" />
      </span>
      <div class="flex min-w-0 flex-1 flex-col gap-0.5">
        <h3 class="text-heading truncate">{{ group.name }}</h3>
        <p class="text-muted-foreground text-caption num truncate">
          {{ siteCount }} 个网站
        </p>
      </div>
    </div>

    <template #footer>
      <span
        class="bg-secondary text-secondary-foreground text-micro inline-flex max-w-full min-w-0 items-center gap-1 rounded-md px-2 py-0.5 leading-none"
      >
        <Layers class="size-3 shrink-0 opacity-70" aria-hidden="true" />
        <span class="truncate">一键打开</span>
      </span>
    </template>
  </QuickSiteCardShell>
</template>
