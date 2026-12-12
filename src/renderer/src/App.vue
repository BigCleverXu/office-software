<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useLocalStorage, usePreferredDark, useWindowSize } from '@vueuse/core'
import { Loader2, Settings } from 'lucide-vue-next'
import type { AppModuleId } from '@shared/navigation'
import { DEFAULT_MODULE } from '@shared/navigation'
import { DEFAULT_APP_SETTINGS } from '@shared/settings'
import type { AppTheme } from '@shared/settings'
import AppSidebar from '@/components/AppSidebar.vue'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import WindowControls from '@/components/WindowControls.vue'
import { TooltipProvider } from '@/components/ui/tooltip'
import { applyTheme, useSettings } from '@/composables/useSettings'
import { useUpdateCheck } from '@/composables/useUpdateCheck'
import { useUpdateDownload } from '@/composables/useUpdateDownload'
import { lazy } from '@/lib/lazy'
import { MODULES } from '@/lib/modules'

/** 设置页与更新弹窗按需加载，避免首屏加载全部面板与弹窗代码 */
const SettingsPanel = lazy(() => import('@/components/SettingsPanel.vue'))
const UpdateCheckDialog = lazy(
  () => import('@/components/UpdateCheckDialog.vue')
)

const active = ref<AppModuleId>(DEFAULT_MODULE)
const collapsed = useLocalStorage('reminder:sidebar-collapsed', false)
const showSettings = ref(false)

/** 窄屏阈值：低于该宽度时侧边栏强制收起，避免内容区被挤压 */
const NARROW_WIDTH = 880

const { width: viewportWidth } = useWindowSize()

/** 自动收起只影响当前展示，不写回 localStorage 中的用户偏好 */
const autoCollapsed = computed(() => viewportWidth.value < NARROW_WIDTH)

/** 实际传给侧边栏的收起状态：用户偏好或自动收起任一为真即收起 */
const sidebarCollapsed = computed(() => collapsed.value || autoCollapsed.value)

const { settings } = useSettings()

/** 可见模块 id 集合：设置尚未加载时按默认全量展示，避免侧边栏闪烁 */
const visibleIds = computed(
  () =>
    new Set(
      settings.value?.visibleModules ?? DEFAULT_APP_SETTINGS.visibleModules
    )
)

/** 侧边栏与内容区使用的模块列表 */
const visibleModules = computed(() =>
  MODULES.filter((module) => visibleIds.value.has(module.id))
)

const {
  checking: updateChecking,
  open: updateOpen,
  result: updateResult,
  showResult
} = useUpdateCheck()
const { isDownloading: updateDownloading, progress: updateDownloadProgress } =
  useUpdateDownload()
const preferredDark = usePreferredDark()

/** Windows 使用无边框窗口，顶部栏需要拖动区与右侧控件留白 */
const isWindows = window.api.update.platform === 'win32'

const currentModule = computed(
  () =>
    visibleModules.value.find((module) => module.id === active.value) ??
    visibleModules.value[0] ??
    MODULES[0]
)

/** 顶栏模块徽章图标：设置页使用齿轮，其余沿用当前模块图标 */
const headerIcon = computed(() =>
  showSettings.value ? Settings : currentModule.value.icon
)

const pageTitle = computed(() =>
  showSettings.value ? '设置' : currentModule.value.label
)

const pageDescription = computed(() =>
  showSettings.value ? '应用偏好与数据管理' : currentModule.value.description
)

/** 设置未加载时沿用 preload 注入的初始主题，避免首帧与挂载前不一致 */
const theme = computed<AppTheme>(
  () => settings.value?.theme ?? window.api.settings.initialTheme
)

// system 模式下系统外观变化也会触发重新应用
watch(
  [theme, preferredDark],
  () => {
    applyTheme(theme.value)
  },
  { immediate: true }
)

let unsubscribeNavigate: (() => void) | null = null
let unsubscribeUpdate: (() => void) | null = null
let unsubscribeOpenSettings: (() => void) | null = null

/** 选择模块即退出设置页，并记录模块记忆 */
const select = (id: AppModuleId): void => {
  showSettings.value = false
  active.value = id
  void window.api.market.setLastPage(id)
}

/** 活动模块不在可见列表中时回退到第一个可见模块，并同步记忆 */
const ensureActiveVisible = (): void => {
  const list = visibleModules.value
  if (list.length === 0) return
  if (list.some((module) => module.id === active.value)) return
  const next = list[0].id
  active.value = next
  void window.api.market.setLastPage(next)
}

// 当前模块被隐藏时切换到第一个可见模块；不关闭设置页，避免配置时被弹出
watch(visibleModules, ensureActiveVisible)

const openSettings = (): void => {
  showSettings.value = true
}

const toggleCollapsed = (): void => {
  collapsed.value = !collapsed.value
}

onMounted(async () => {
  // 先订阅自动检查提醒，避免启动首检结果在挂载前丢失
  unsubscribeUpdate = window.api.update.onAvailable((next) => {
    showResult(next)
  })
  const state = await window.api.market.getState()
  active.value = state.settings.lastPage
  // 记忆的模块可能已被隐藏，启动时同样回退到第一个可见模块
  ensureActiveVisible()
  unsubscribeNavigate = window.api.market.onNavigate((id) => {
    showSettings.value = false
    active.value = id
    // 目标模块可能已被隐藏，回退到第一个可见模块避免内容区空白
    ensureActiveVisible()
  })
  // 托盘菜单「设置」直接打开设置页
  unsubscribeOpenSettings = window.api.settings.onOpenRequest(() => {
    openSettings()
  })
})

onUnmounted(() => {
  unsubscribeNavigate?.()
  unsubscribeUpdate?.()
  unsubscribeOpenSettings?.()
})
</script>

<template>
  <TooltipProvider :delay-duration="300">
    <div class="flex h-full">
      <AppSidebar
        :active="active"
        :collapsed="sidebarCollapsed"
        :settings-active="showSettings"
        :modules="visibleModules"
        @select="select"
        @settings="openSettings"
        @toggle="toggleCollapsed"
      />

      <div class="flex min-w-0 flex-1 flex-col">
        <header
          data-tauri-drag-region
          class="border-border/70 bg-background/80 flex h-14 shrink-0 items-center gap-3 border-b backdrop-blur-xl"
          :class="isWindows ? 'pl-6 pr-36' : 'px-6'"
        >
          <div
            class="from-primary to-primary/75 text-primary-foreground ring-primary/25 shadow-soft flex size-9 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br ring-1"
          >
            <component :is="headerIcon" class="size-4" />
          </div>
          <div class="flex min-w-0 flex-col">
            <h1 class="text-title">
              {{ pageTitle }}
            </h1>
            <p
              class="text-caption text-muted-foreground hidden truncate min-[880px]:block"
            >
              {{ pageDescription }}
            </p>
          </div>
        </header>

        <div class="app-canvas min-w-0 flex-1 overflow-hidden">
          <SettingsPanel v-if="showSettings" class="animate-fade-in" />
          <!-- 模块区与设置页互斥；KeepAlive 保留各模块状态，切回时无需重建 -->
          <Transition v-else name="page" mode="out-in">
            <KeepAlive>
              <component
                :is="currentModule.component"
                :key="currentModule.id"
                class="h-full"
              />
            </KeepAlive>
          </Transition>
        </div>
      </div>
    </div>

    <!-- Windows 无边框窗口控件；其他平台为空 -->
    <WindowControls />

    <!-- 全局确认弹窗：统一替代各面板的原生确认框 -->
    <ConfirmDialog />

    <!-- 全局更新提示：任意模块页面均可弹出 -->
    <UpdateCheckDialog
      v-model:open="updateOpen"
      :checking="updateChecking"
      :result="updateResult"
    />

    <!-- 下载中关闭弹窗后仍可看到进度，点击重新打开弹窗 -->
    <button
      v-if="updateDownloading && !updateOpen"
      type="button"
      class="bg-card text-card-foreground border-border shadow-overlay animate-slide-up fixed right-4 bottom-4 z-50 flex items-center gap-2 rounded-full border px-4 py-2 text-sm"
      @click="updateOpen = true"
    >
      <Loader2 class="text-primary size-4 animate-spin" />
      正在下载更新 {{ updateDownloadProgress?.percent ?? 0 }}%
    </button>
  </TooltipProvider>
</template>
