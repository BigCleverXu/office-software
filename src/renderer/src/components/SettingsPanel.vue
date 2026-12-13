<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  Download,
  DownloadCloud,
  FolderOpen,
  Loader2,
  RotateCcw,
  Upload
} from 'lucide-vue-next'
import type { AppModuleId } from '@shared/navigation'
import type {
  AppSettings,
  AppTheme,
  DatabaseTransferProgress,
  ImportBackupResult,
  ImportConflictStrategy,
  ImportTableReport,
  TrayLowBatteryThreshold,
  TrayRefreshIntervalSec
} from '@shared/settings'
import {
  DEFAULT_APP_SETTINGS,
  DEFAULT_IMPORT_STRATEGY,
  TRAY_LOW_BATTERY_OPTIONS,
  TRAY_REFRESH_INTERVAL_OPTIONS
} from '@shared/settings'
import SettingsRow from '@/components/SettingsRow.vue'
import ShortcutSettings from '@/components/ShortcutSettings.vue'
import ConvertEngineManager from '@/components/convert/ConvertEngineManager.vue'
import { MODULES } from '@/lib/modules'
import { Button } from '@/components/ui/button'
import { Progress } from '@/components/ui/progress'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle
} from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { confirm } from '@/composables/useConfirm'
import { useEngineManager } from '@/composables/useEngineManager'
import { useSettings } from '@/composables/useSettings'
import { useUpdateCheck } from '@/composables/useUpdateCheck'

const {
  settings,
  appVersion,
  dataDir,
  autoLaunchSupported,
  loading,
  saving,
  error,
  update,
  openDataDir,
  exportBackup,
  importBackup,
  onTransferProgress,
  restartApp
} = useSettings()

const { checking, check } = useUpdateCheck()

/** 设置分类标识 */
type SettingsTab =
  | 'general'
  | 'shortcuts'
  | 'modules'
  | 'engines'
  | 'data'
  | 'about'

interface SettingsTabItem {
  id: SettingsTab
  label: string
}

const SETTINGS_TABS: SettingsTabItem[] = [
  { id: 'general', label: '通用' },
  { id: 'shortcuts', label: '快捷键' },
  { id: 'modules', label: '模块' },
  { id: 'engines', label: '转换引擎' },
  { id: 'data', label: '数据' },
  { id: 'about', label: '关于' }
]

/** 当前分类，默认通用 */
const activeTab = ref<SettingsTab>('general')
const tablistRef = ref<HTMLElement | null>(null)
const contentRef = ref<HTMLElement | null>(null)

/** 切换分类后内容回到顶部；进入「转换引擎」时重新拉取目录 */
watch(activeTab, (tab) => {
  contentRef.value?.scrollTo({ top: 0, behavior: 'auto' })
  if (tab === 'engines') {
    void useEngineManager().reload()
  }
})

const selectTab = (id: SettingsTab): void => {
  activeTab.value = id
}

/** 左右方向键循环、Home / End 跳首尾，并移动焦点 */
const handleTabKeydown = (event: KeyboardEvent): void => {
  const current = SETTINGS_TABS.findIndex((tab) => tab.id === activeTab.value)
  if (current < 0) return
  let next = current
  if (event.key === 'ArrowRight') {
    next = (current + 1) % SETTINGS_TABS.length
  } else if (event.key === 'ArrowLeft') {
    next = (current - 1 + SETTINGS_TABS.length) % SETTINGS_TABS.length
  } else if (event.key === 'Home') {
    next = 0
  } else if (event.key === 'End') {
    next = SETTINGS_TABS.length - 1
  } else {
    return
  }
  event.preventDefault()
  activeTab.value = SETTINGS_TABS[next].id
  const buttons =
    tablistRef.value?.querySelectorAll<HTMLButtonElement>('[role="tab"]')
  buttons?.[next]?.focus()
}

/** 设置尚未加载时使用默认值渲染，读取控件值时不会取到 undefined */
const current = computed<AppSettings>(
  () => settings.value ?? DEFAULT_APP_SETTINGS
)

const THEME_OPTIONS: { value: AppTheme; label: string }[] = [
  { value: 'system', label: '跟随系统' },
  { value: 'light', label: '浅色' },
  { value: 'dark', label: '深色' }
]

/** 保存失败的字段，用于在对应行展示错误 */
const failedField = ref<keyof AppSettings | null>(null)

const launchError = computed(() =>
  failedField.value === 'launchAtLogin' ? '保存失败，请重试' : ''
)

const themeError = computed(() =>
  failedField.value === 'theme' ? '保存失败，请重试' : ''
)

/** 当前可见模块集合 */
const visibleSet = computed(() => new Set(current.value.visibleModules))
const visibleCount = computed(() => current.value.visibleModules.length)
const isModuleVisible = (id: AppModuleId): boolean => visibleSet.value.has(id)

/** 模块开关保存失败提示 */
const moduleError = computed(() =>
  failedField.value === 'visibleModules' ? '保存失败，请重试' : ''
)

/** 切换某模块显示；仅剩一个可见模块时不允许关闭 */
const toggleModule = (id: AppModuleId, value: boolean): void => {
  if (!value && visibleCount.value <= 1) return
  const next = MODULES.filter((module) =>
    module.id === id ? value : visibleSet.value.has(module.id)
  ).map((module) => module.id)
  void save({ visibleModules: next })
}

/** 一键恢复全部模块 */
const showAllModules = (): void => {
  if (visibleCount.value === MODULES.length) return
  void save({ visibleModules: MODULES.map((module) => module.id) })
}

const launchDescription = computed(() =>
  autoLaunchSupported.value
    ? '登录系统后自动启动应用'
    : '登录系统后自动启动应用，当前系统暂不支持'
)

const loadingText = computed(() => {
  if (error.value) return error.value
  return loading.value ? '正在加载设置…' : '暂无设置数据'
})

/** 保存设置并按 patch 的首个字段标记失败行 */
const save = async (patch: Partial<AppSettings>): Promise<void> => {
  failedField.value = null
  const ok = await update(patch)
  if (!ok) {
    const field = Object.keys(patch)[0]
    failedField.value = field ? (field as keyof AppSettings) : null
  }
}

const handleLaunchAtLogin = (value: boolean): void => {
  void save({ launchAtLogin: value })
}

const handleTheme = (value: unknown): void => {
  if (value !== 'system' && value !== 'light' && value !== 'dark') return
  void save({ theme: value })
}

/** 系统托盘设置保存失败提示 */
const trayEnabledError = computed(() =>
  failedField.value === 'trayBatteryEnabled' ? '保存失败，请重试' : ''
)
const trayIntervalError = computed(() =>
  failedField.value === 'trayBatteryRefreshSec' ? '保存失败，请重试' : ''
)
const trayThresholdError = computed(() =>
  failedField.value === 'trayLowBatteryThreshold' ? '保存失败，请重试' : ''
)
const trayNotifyError = computed(() =>
  failedField.value === 'trayLowBatteryNotify' ? '保存失败，请重试' : ''
)

const handleTrayBatteryEnabled = (value: boolean): void => {
  void save({ trayBatteryEnabled: value })
}

const handleTrayRefreshInterval = (value: unknown): void => {
  const interval = Number(value)
  if (
    !(TRAY_REFRESH_INTERVAL_OPTIONS as readonly number[]).includes(interval)
  ) {
    return
  }
  void save({ trayBatteryRefreshSec: interval as TrayRefreshIntervalSec })
}

const handleTrayLowBatteryThreshold = (value: unknown): void => {
  const threshold = Number(value)
  if (!(TRAY_LOW_BATTERY_OPTIONS as readonly number[]).includes(threshold)) {
    return
  }
  void save({ trayLowBatteryThreshold: threshold as TrayLowBatteryThreshold })
}

const handleTrayLowBatteryNotify = (value: boolean): void => {
  void save({ trayLowBatteryNotify: value })
}

const openingDir = ref(false)
const dirError = ref('')
const exporting = ref(false)
const exportError = ref('')
const exportPath = ref('')

/** 当前正在进行的数据库传输操作，null 表示空闲 */
const transferOperation = ref<'export' | 'import' | null>(null)
const transferProgress = ref<DatabaseTransferProgress | null>(null)
const importStrategy = ref<ImportConflictStrategy>(DEFAULT_IMPORT_STRATEGY)
const importing = ref(false)
const importError = ref('')
const importResult = ref<ImportBackupResult | null>(null)
let unsubscribeTransfer: (() => void) | null = null

/** 是否有导出/导入进行中，用于互斥禁用按钮 */
const transferActive = computed(() => transferOperation.value !== null)

/** 需要展示的表级导入明细 */
const importTableRows = computed<ImportTableReport[]>(() =>
  (importResult.value?.tables ?? []).filter(
    (row) => row.imported > 0 || row.skipped > 0
  )
)

onMounted(() => {
  unsubscribeTransfer = onTransferProgress((progress) => {
    if (
      transferOperation.value &&
      progress.operation === transferOperation.value
    ) {
      transferProgress.value = progress
    }
  })
})

onUnmounted(() => {
  unsubscribeTransfer?.()
  unsubscribeTransfer = null
})

const handleOpenDataDir = async (): Promise<void> => {
  dirError.value = ''
  openingDir.value = true
  try {
    const result = await openDataDir()
    if (!result.ok) {
      dirError.value = result.error ?? '打开目录失败'
    }
  } catch {
    dirError.value = '打开目录失败'
  } finally {
    openingDir.value = false
  }
}

/** 导出备份：取消不提示，失败展示错误，成功展示保存路径 */
const handleExportBackup = async (): Promise<void> => {
  exportError.value = ''
  exportPath.value = ''
  transferProgress.value = null
  transferOperation.value = 'export'
  exporting.value = true
  try {
    const result = await exportBackup()
    if (result.canceled) return
    if (result.error) {
      exportError.value = result.error
      return
    }
    exportPath.value = result.filePath ?? ''
  } catch {
    exportError.value = '导出备份失败，请重试'
  } finally {
    exporting.value = false
    transferOperation.value = null
  }
}

/** 切换导入策略 */
const handleImportStrategy = (value: unknown): void => {
  if (value !== 'merge' && value !== 'replace') return
  importStrategy.value = value
}

/** 导入备份：覆盖模式需二次确认，取消不提示 */
const handleImportBackup = async (): Promise<void> => {
  if (importStrategy.value === 'replace') {
    const ok = await confirm({
      title: '覆盖导入数据库',
      description:
        '将清空当前业务数据并导入所选备份。导入前会自动备份当前数据库，完成后需要重启应用。',
      confirmText: '覆盖导入',
      destructive: true
    })
    if (!ok) return
  }

  importError.value = ''
  importResult.value = null
  importing.value = true
  transferOperation.value = 'import'
  transferProgress.value = null
  try {
    const result = await importBackup({ strategy: importStrategy.value })
    if (result.canceled) return
    if (result.error) {
      importError.value = result.error
      return
    }
    importResult.value = result
  } catch {
    importError.value = '导入失败，请重试'
  } finally {
    importing.value = false
    transferOperation.value = null
  }
}

const handleRestartApp = async (): Promise<void> => {
  try {
    await restartApp()
  } catch {
    importError.value = '重启失败，请手动重启应用'
  }
}

const handleCheckUpdate = (): void => {
  void check()
}
</script>

<template>
  <div class="flex h-full flex-col">
    <template v-if="settings">
      <!-- 顶部固定 Tab 栏 -->
      <div class="shrink-0 px-6 pt-4">
        <div
          ref="tablistRef"
          role="tablist"
          aria-label="设置分类"
          class="bg-muted mx-auto flex w-fit max-w-full flex-wrap items-center gap-1 rounded-lg p-1"
        >
          <Button
            v-for="tab in SETTINGS_TABS"
            :id="`settings-tab-${tab.id}`"
            :key="tab.id"
            role="tab"
            size="sm"
            variant="ghost"
            class="rounded-md transition-all duration-200"
            :aria-selected="activeTab === tab.id"
            :aria-controls="`settings-panel-${tab.id}`"
            :tabindex="activeTab === tab.id ? 0 : -1"
            :class="
              activeTab === tab.id
                ? 'bg-card text-foreground shadow-soft'
                : 'text-muted-foreground hover:text-foreground'
            "
            @click="selectTab(tab.id)"
            @keydown="handleTabKeydown"
          >
            {{ tab.label }}
          </Button>
        </div>
      </div>

      <!-- 独立滚动内容区 -->
      <div ref="contentRef" class="min-h-0 flex-1 overflow-y-auto scroll-py-4">
        <div class="mx-auto flex w-full max-w-3xl flex-col gap-5 px-6 py-6">
          <section
            v-show="activeTab === 'general'"
            id="settings-panel-general"
            role="tabpanel"
            aria-labelledby="settings-tab-general"
            class="stagger-list flex flex-col gap-5"
          >
            <Card>
              <CardHeader>
                <CardTitle>通用</CardTitle>
                <CardDescription>应用启动与系统行为</CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col">
                <SettingsRow
                  title="开机自启"
                  :description="launchDescription"
                  :error="launchError"
                >
                  <Switch
                    :model-value="current.launchAtLogin"
                    :disabled="!autoLaunchSupported || saving"
                    aria-label="开机自启"
                    @update:model-value="handleLaunchAtLogin"
                  />
                </SettingsRow>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>外观</CardTitle>
                <CardDescription>界面配色，切换后立即生效</CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col">
                <SettingsRow
                  title="主题"
                  description="跟随系统时随系统浅色 / 深色外观自动切换"
                  :error="themeError"
                >
                  <Select
                    :model-value="current.theme"
                    :disabled="saving"
                    @update:model-value="handleTheme"
                  >
                    <SelectTrigger class="w-32" aria-label="主题">
                      <SelectValue placeholder="选择主题" />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem
                        v-for="option in THEME_OPTIONS"
                        :key="option.value"
                        :value="option.value"
                      >
                        {{ option.label }}
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </SettingsRow>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>系统托盘</CardTitle>
                <CardDescription>
                  常驻托盘显示外设电量，关闭主窗口后仍然生效
                </CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col">
                <SettingsRow
                  title="显示外设电量"
                  description="macOS 在托盘图标旁显示百分比；Windows 以图标颜色与菜单展示"
                  :error="trayEnabledError"
                >
                  <Switch
                    :model-value="current.trayBatteryEnabled"
                    :disabled="saving"
                    aria-label="显示外设电量"
                    @update:model-value="handleTrayBatteryEnabled"
                  />
                </SettingsRow>

                <SettingsRow
                  title="刷新间隔"
                  description="自动读取外设电量的频率"
                  :error="trayIntervalError"
                >
                  <Select
                    :model-value="String(current.trayBatteryRefreshSec)"
                    :disabled="saving || !current.trayBatteryEnabled"
                    @update:model-value="handleTrayRefreshInterval"
                  >
                    <SelectTrigger class="w-32" aria-label="刷新间隔">
                      <SelectValue placeholder="选择间隔" />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem
                        v-for="option in TRAY_REFRESH_INTERVAL_OPTIONS"
                        :key="option"
                        :value="String(option)"
                      >
                        {{ option }} 秒
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </SettingsRow>

                <SettingsRow
                  title="低电量阈值"
                  description="设备电量低于该值时触发提醒"
                  :error="trayThresholdError"
                >
                  <Select
                    :model-value="String(current.trayLowBatteryThreshold)"
                    :disabled="saving || !current.trayBatteryEnabled"
                    @update:model-value="handleTrayLowBatteryThreshold"
                  >
                    <SelectTrigger class="w-32" aria-label="低电量阈值">
                      <SelectValue placeholder="选择阈值" />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem
                        v-for="option in TRAY_LOW_BATTERY_OPTIONS"
                        :key="option"
                        :value="String(option)"
                      >
                        {{ option }}%
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </SettingsRow>

                <SettingsRow
                  title="低电量通知"
                  description="电量跌破阈值时发送系统通知，同一次放电只提醒一次"
                  :error="trayNotifyError"
                >
                  <Switch
                    :model-value="current.trayLowBatteryNotify"
                    :disabled="saving || !current.trayBatteryEnabled"
                    aria-label="低电量通知"
                    @update:model-value="handleTrayLowBatteryNotify"
                  />
                </SettingsRow>
              </CardContent>
            </Card>
          </section>

          <section
            v-show="activeTab === 'shortcuts'"
            id="settings-panel-shortcuts"
            role="tabpanel"
            aria-labelledby="settings-tab-shortcuts"
            class="stagger-list flex flex-col gap-5"
          >
            <ShortcutSettings />
          </section>

          <section
            v-show="activeTab === 'modules'"
            id="settings-panel-modules"
            role="tabpanel"
            aria-labelledby="settings-tab-modules"
            class="stagger-list flex flex-col gap-5"
          >
            <Card>
              <CardHeader>
                <CardTitle>模块</CardTitle>
                <CardDescription>
                  选择侧边栏显示的模块，隐藏后数据仍会保留
                </CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col gap-3">
                <div class="flex items-center justify-between gap-3">
                  <p class="text-muted-foreground text-caption num">
                    已显示 {{ visibleCount }} / {{ MODULES.length }} 个模块
                  </p>
                  <Button
                    v-if="visibleCount < MODULES.length"
                    variant="outline"
                    size="sm"
                    :disabled="saving"
                    @click="showAllModules"
                  >
                    全部显示
                  </Button>
                </div>

                <div class="grid gap-2 sm:grid-cols-2">
                  <div
                    v-for="module in MODULES"
                    :key="module.id"
                    class="border-border flex items-center gap-3 rounded-lg border px-3 py-2"
                  >
                    <div
                      class="bg-muted text-muted-foreground flex size-8 shrink-0 items-center justify-center rounded-lg"
                    >
                      <component
                        :is="module.icon"
                        class="size-4"
                        aria-hidden="true"
                      />
                    </div>
                    <div class="flex min-w-0 flex-1 flex-col gap-0.5">
                      <p class="truncate text-sm font-medium">
                        {{ module.label }}
                      </p>
                      <p class="text-muted-foreground text-caption truncate">
                        {{ module.description }}
                      </p>
                    </div>
                    <Switch
                      :model-value="isModuleVisible(module.id)"
                      :disabled="saving"
                      :aria-label="`显示${module.label}模块`"
                      @update:model-value="
                        (value) => toggleModule(module.id, value)
                      "
                    />
                  </div>
                </div>

                <p
                  v-if="visibleCount === 1"
                  class="text-muted-foreground text-caption"
                  role="status"
                >
                  至少保留一个模块
                </p>
                <p v-if="moduleError" class="text-destructive text-caption">
                  {{ moduleError }}
                </p>
              </CardContent>
            </Card>
          </section>

          <section
            v-show="activeTab === 'engines'"
            id="settings-panel-engines"
            role="tabpanel"
            aria-labelledby="settings-tab-engines"
            class="stagger-list flex flex-col gap-5"
          >
            <ConvertEngineManager />
          </section>

          <section
            v-show="activeTab === 'data'"
            id="settings-panel-data"
            role="tabpanel"
            aria-labelledby="settings-tab-data"
            class="stagger-list flex flex-col gap-5"
          >
            <Card>
              <CardHeader>
                <CardTitle>数据</CardTitle>
                <CardDescription>本地数据位置与备份</CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col">
                <div class="flex flex-col gap-1 py-3">
                  <p class="text-sm font-medium">数据目录</p>
                  <p
                    class="text-muted-foreground select-text font-mono text-caption break-all"
                  >
                    {{ dataDir }}
                  </p>
                </div>

                <SettingsRow
                  title="打开目录"
                  description="在系统文件管理器中定位数据目录"
                  :error="dirError"
                >
                  <Button
                    variant="outline"
                    size="sm"
                    :disabled="openingDir"
                    @click="handleOpenDataDir"
                  >
                    <Loader2 v-if="openingDir" class="animate-spin" />
                    <FolderOpen v-else />
                    打开目录
                  </Button>
                </SettingsRow>

                <SettingsRow
                  title="导出备份"
                  description="将当前数据库导出为 .db 文件，便于迁移或留存"
                  :error="exportError"
                >
                  <Button
                    variant="outline"
                    size="sm"
                    :disabled="transferActive"
                    @click="handleExportBackup"
                  >
                    <Loader2 v-if="exporting" class="animate-spin" />
                    <Download v-else />
                    {{ exporting ? '导出中…' : '导出备份' }}
                  </Button>
                </SettingsRow>

                <div
                  v-if="transferProgress && transferOperation"
                  class="flex flex-col gap-1.5 pt-3"
                  role="status"
                >
                  <Progress :model-value="transferProgress.percent" />
                  <p class="text-muted-foreground text-caption num">
                    {{ transferProgress.message }}（{{
                      transferProgress.percent
                    }}%）
                  </p>
                </div>

                <p
                  v-if="exportPath"
                  class="text-muted-foreground select-text pt-3 font-mono text-caption break-all"
                >
                  已保存到 {{ exportPath }}
                </p>

                <SettingsRow
                  title="导入备份"
                  description="从 .db 备份恢复数据，导入前会自动备份当前数据库"
                  :error="importError"
                >
                  <div
                    class="flex flex-col items-end gap-2 sm:flex-row sm:items-center"
                  >
                    <Select
                      :model-value="importStrategy"
                      :disabled="transferActive || importing"
                      @update:model-value="handleImportStrategy"
                    >
                      <SelectTrigger class="w-40" aria-label="导入方式">
                        <SelectValue placeholder="选择导入方式" />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="merge">
                          合并导入（保留现有）
                        </SelectItem>
                        <SelectItem value="replace">
                          覆盖导入（清空现有）
                        </SelectItem>
                      </SelectContent>
                    </Select>
                    <Button
                      variant="outline"
                      size="sm"
                      :disabled="transferActive || importing"
                      @click="handleImportBackup"
                    >
                      <Loader2 v-if="importing" class="animate-spin" />
                      <Upload v-else />
                      {{ importing ? '导入中…' : '导入备份' }}
                    </Button>
                  </div>
                </SettingsRow>

                <div
                  v-if="
                    importResult &&
                    !importResult.canceled &&
                    !importResult.error
                  "
                  class="border-border mt-3 flex flex-col gap-2 rounded-lg border px-3 py-3"
                >
                  <p class="text-heading">导入完成</p>
                  <p class="text-muted-foreground text-caption num">
                    共导入 {{ importResult.imported }} 条，跳过
                    {{ importResult.skipped }} 条冲突
                  </p>
                  <p
                    v-if="importResult.backupPath"
                    class="text-muted-foreground select-text font-mono text-caption break-all"
                  >
                    导入前已自动备份到 {{ importResult.backupPath }}
                  </p>
                  <p
                    v-if="importResult.ignoredTables.length"
                    class="text-muted-foreground text-caption break-all"
                  >
                    已跳过可重建索引表：{{
                      importResult.ignoredTables.join('、')
                    }}
                  </p>
                  <details v-if="importTableRows.length">
                    <summary
                      class="text-muted-foreground cursor-pointer text-caption"
                    >
                      表级明细
                    </summary>
                    <div class="mt-1.5 flex flex-col gap-0.5">
                      <p
                        v-for="row in importTableRows"
                        :key="row.table"
                        class="text-muted-foreground text-caption num break-all"
                      >
                        {{ row.table }}：导入 {{ row.imported }}，跳过
                        {{ row.skipped }}
                      </p>
                    </div>
                  </details>
                  <div
                    v-if="importResult.needsRestart"
                    class="flex flex-wrap items-center justify-between gap-2 pt-1"
                  >
                    <p class="text-muted-foreground text-caption">
                      重启应用后生效
                    </p>
                    <Button
                      variant="outline"
                      size="sm"
                      @click="handleRestartApp"
                    >
                      <RotateCcw />
                      重启应用
                    </Button>
                  </div>
                </div>
              </CardContent>
            </Card>
          </section>

          <section
            v-show="activeTab === 'about'"
            id="settings-panel-about"
            role="tabpanel"
            aria-labelledby="settings-tab-about"
            class="stagger-list flex flex-col gap-5"
          >
            <Card>
              <CardHeader>
                <CardTitle>关于</CardTitle>
                <CardDescription>版本信息与更新检查</CardDescription>
              </CardHeader>
              <CardContent class="flex flex-col">
                <SettingsRow
                  title="应用版本"
                  description="当前安装的应用版本号"
                >
                  <span class="num font-mono text-sm">v{{ appVersion }}</span>
                </SettingsRow>

                <SettingsRow
                  title="检查更新"
                  description="从发布仓库获取最新版本信息"
                >
                  <Button
                    variant="outline"
                    size="sm"
                    :disabled="checking"
                    @click="handleCheckUpdate"
                  >
                    <Loader2 v-if="checking" class="animate-spin" />
                    <DownloadCloud v-else />
                    {{ checking ? '检查中…' : '检查更新' }}
                  </Button>
                </SettingsRow>
              </CardContent>
            </Card>
          </section>
        </div>
      </div>
    </template>

    <div
      v-else
      class="animate-fade-in flex h-full flex-1 flex-col items-center justify-center gap-3"
    >
      <Loader2
        v-if="loading"
        class="text-muted-foreground size-6 animate-spin"
      />
      <p class="text-muted-foreground text-body">{{ loadingText }}</p>
    </div>
  </div>
</template>
