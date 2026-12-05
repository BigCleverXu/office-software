<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import type { Component } from 'vue'
import { Bell, PanelLeftClose, PanelLeftOpen, Settings } from 'lucide-vue-next'
import type { AppModuleId } from '@shared/navigation'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger
} from '@/components/ui/tooltip'
import type { ModuleMeta } from '@/lib/modules'

const props = defineProps<{
  active: AppModuleId
  collapsed: boolean
  settingsActive: boolean
  modules: ModuleMeta[]
}>()

const emit = defineEmits<{
  select: [id: AppModuleId]
  settings: []
  toggle: []
}>()

interface NavItem {
  id: AppModuleId
  label: string
  icon: Component
  /** 是否为当前选中项 */
  active: boolean
  /** 选中 / 未选中态对应的类名 */
  itemClass: string
}

/** 侧边栏导航项：预计算选中态类名，避免在模板中调用方法 */
const navItems = computed<NavItem[]>(() =>
  props.modules.map((module) => ({
    id: module.id,
    label: module.label,
    icon: module.icon,
    active: module.id === props.active,
    itemClass:
      module.id === props.active
        ? 'bg-sidebar-accent text-sidebar-accent-foreground font-medium shadow-soft'
        : [
            'text-sidebar-foreground/70',
            'hover:bg-sidebar-accent/60',
            'hover:text-sidebar-accent-foreground'
          ].join(' ')
  }))
)

/** 设置入口的选中 / 未选中态类名 */
const settingsItemClass = computed(() =>
  props.settingsActive
    ? 'bg-sidebar-accent text-sidebar-accent-foreground font-medium shadow-soft'
    : [
        'text-sidebar-foreground/70',
        'hover:bg-sidebar-accent/60',
        'hover:text-sidebar-accent-foreground'
      ].join(' ')
)

/** 导航滚动容器与自定义滑块 */
const navRef = ref<HTMLElement | null>(null)
const thumbVisible = ref(false)
const thumbHeight = ref(0)
const thumbTop = ref(0)

const thumbStyle = computed(() => ({
  height: `${thumbHeight.value}px`,
  top: `${thumbTop.value}px`
}))

/** 按 scrollHeight/clientHeight 比例计算滑块高度与位置，内容不足时隐藏 */
const measureThumb = (): void => {
  const el = navRef.value
  if (!el) {
    thumbVisible.value = false
    return
  }
  const { clientHeight, scrollHeight, scrollTop } = el
  if (clientHeight === 0 || scrollHeight <= clientHeight + 1) {
    thumbVisible.value = false
    return
  }
  const height = Math.max(
    24,
    Math.min(clientHeight, (clientHeight * clientHeight) / scrollHeight)
  )
  const maxTop = clientHeight - height
  const top = Math.min(
    maxTop,
    Math.max(0, (scrollTop / scrollHeight) * clientHeight)
  )
  thumbHeight.value = height
  thumbTop.value = top
  thumbVisible.value = true
}

let measureFrame = 0
let navObserver: ResizeObserver | null = null

/** 用 requestAnimationFrame 合并滚动 / 尺寸变化带来的重复更新 */
const scheduleMeasure = (): void => {
  if (measureFrame) return
  measureFrame = requestAnimationFrame(() => {
    measureFrame = 0
    measureThumb()
  })
}

const onNavScroll = (): void => {
  scheduleMeasure()
}

onMounted(() => {
  navRef.value?.addEventListener('scroll', onNavScroll, { passive: true })
  navObserver = new ResizeObserver(scheduleMeasure)
  if (navRef.value) navObserver.observe(navRef.value)
  scheduleMeasure()
})

onUnmounted(() => {
  navRef.value?.removeEventListener('scroll', onNavScroll)
  navObserver?.disconnect()
  navObserver = null
  if (measureFrame) {
    cancelAnimationFrame(measureFrame)
    measureFrame = 0
  }
})

// 模块列表变化或折叠状态切换后重新计算滑块
watch(
  [() => props.modules, () => props.collapsed],
  () => {
    void nextTick(scheduleMeasure)
  }
)
</script>

<template>
  <aside
    class="bg-sidebar text-sidebar-foreground border-sidebar-border flex h-full flex-col border-r transition-[width] duration-200"
    :class="collapsed ? 'w-16' : 'w-56'"
  >
    <div
      data-tauri-drag-region
      class="flex h-14 shrink-0 items-center gap-3 border-b border-sidebar-border px-3"
    >
      <div
        class="from-foreground to-foreground/75 text-background ring-foreground/10 shadow-soft flex size-8 shrink-0 items-center justify-center rounded-lg bg-gradient-to-br ring-1"
      >
        <Bell class="size-4" />
      </div>
      <span
        v-if="!collapsed"
        class="animate-fade-in truncate text-sm font-semibold"
      >
        定时提醒
      </span>
    </div>

    <div class="group/nav relative flex min-h-0 flex-1 flex-col">
      <nav
        ref="navRef"
        class="sidebar-nav flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overscroll-contain p-2"
      >
        <template v-for="item in navItems" :key="item.id">
          <Tooltip v-if="collapsed">
            <TooltipTrigger as-child>
              <button
                type="button"
                :aria-label="item.label"
                :title="item.label"
                class="relative flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200"
                :class="item.itemClass"
                @click="emit('select', item.id)"
              >
                <span
                  v-if="item.active"
                  class="bg-sidebar-primary absolute top-1/2 left-0 h-4 w-0.5 -translate-y-1/2 rounded-full"
                />
                <component :is="item.icon" class="size-4 shrink-0" />
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">{{ item.label }}</TooltipContent>
          </Tooltip>

          <button
            v-else
            type="button"
            class="relative flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200"
            :class="item.itemClass"
            @click="emit('select', item.id)"
          >
            <span
              v-if="item.active"
              class="bg-sidebar-primary absolute top-1/2 left-0 h-4 w-0.5 -translate-y-1/2 rounded-full"
            />
            <component :is="item.icon" class="size-4 shrink-0" />
            <span class="truncate">{{ item.label }}</span>
          </button>
        </template>
      </nav>

      <!-- 悬浮自定义滚动条：绝对定位，不占用布局空间 -->
      <div
        v-show="thumbVisible"
        aria-hidden="true"
        class="bg-sidebar-foreground/25 pointer-events-none absolute right-1 w-1 rounded-full opacity-0 transition-opacity duration-200 group-hover/nav:opacity-100 group-focus-within/nav:opacity-100"
        :style="thumbStyle"
      />
    </div>

    <div class="border-sidebar-border flex shrink-0 flex-col gap-1 border-t p-2">
      <Tooltip v-if="collapsed">
        <TooltipTrigger as-child>
          <button
            type="button"
            aria-label="设置"
            title="设置"
            class="relative flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200"
            :class="settingsItemClass"
            @click="emit('settings')"
          >
            <span
              v-if="settingsActive"
              class="bg-sidebar-primary absolute top-1/2 left-0 h-4 w-0.5 -translate-y-1/2 rounded-full"
            />
            <Settings class="size-4 shrink-0" />
          </button>
        </TooltipTrigger>
        <TooltipContent side="right">设置</TooltipContent>
      </Tooltip>

      <button
        v-else
        type="button"
        class="relative flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200"
        :class="settingsItemClass"
        @click="emit('settings')"
      >
        <span
          v-if="settingsActive"
          class="bg-sidebar-primary absolute top-1/2 left-0 h-4 w-0.5 -translate-y-1/2 rounded-full"
        />
        <Settings class="size-4 shrink-0" />
        <span class="truncate">设置</span>
      </button>

      <button
        type="button"
        :aria-label="collapsed ? '展开侧边栏' : '收起侧边栏'"
        :aria-expanded="!collapsed"
        class="text-muted-foreground hover:bg-sidebar-accent flex w-full items-center gap-3 rounded-lg px-3 py-2 text-sm transition-all duration-200 hover:text-sidebar-accent-foreground"
        @click="emit('toggle')"
      >
        <PanelLeftClose v-if="!collapsed" class="size-4 shrink-0" />
        <PanelLeftOpen v-else class="size-4 shrink-0" />
        <span v-if="!collapsed" class="truncate">收起侧边栏</span>
      </button>
    </div>
  </aside>
</template>

<style scoped>
.sidebar-nav {
  scrollbar-width: none;
  -ms-overflow-style: none;
}

.sidebar-nav::-webkit-scrollbar {
  display: none;
}
</style>
