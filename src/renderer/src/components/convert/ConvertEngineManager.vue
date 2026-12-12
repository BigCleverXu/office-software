<script setup lang="ts">
import { computed, ref } from 'vue'
import type { Component } from 'vue'
import {
  Cpu,
  Download,
  ExternalLink,
  FileSpreadsheet,
  Film,
  Image,
  Loader2,
  RefreshCw,
  X
} from 'lucide-vue-next'
import type {
  ConvertDownloadSource,
  EngineCatalogEntry,
  EngineInstallPhase,
  EngineInstallProgress,
  EngineSource
} from '@shared/convert'
import {
  downloadSourceHint,
  downloadSourceLabel,
  engineSourceLabel,
  formatFileSize
} from '@shared/convert'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { confirm } from '@/composables/useConfirm'
import { useConvert } from '@/composables/useConvert'
import { useEngineManager } from '@/composables/useEngineManager'
import EngineInstallProgressPanel from './EngineInstallProgress.vue'

const {
  catalog,
  loading,
  error,
  progress,
  busy,
  reload,
  install,
  cancelInstall,
  uninstall,
  openSource
} = useEngineManager()

/** 下载源设置来自转换模块共享状态，保存走 updateSettings */
const {
  state: convertState,
  error: settingsError,
  updateSettings
} = useConvert()

/** 内置引擎 id，无需安装与卸载 */
const NATIVE_ENGINE = 'native'

/** 下载源分段选项，顺序即展示顺序 */
const DOWNLOAD_SOURCES: readonly ConvertDownloadSource[] = [
  'auto',
  'official',
  'mirror'
]

/** 下载源乐观值：保存期间立即高亮，完成后以共享状态为准 */
const pendingSource = ref<ConvertDownloadSource | null>(null)
/** 下载源保存进行中，避免连续切换 */
const savingSource = ref(false)
/** 下载源保存失败的中文提示 */
const sourceError = ref('')

/** 当前下载源：本地乐观值优先，其次设置值，兜底自动 */
const downloadSource = computed<ConvertDownloadSource>(
  () =>
    pendingSource.value ?? convertState.value?.settings.downloadSource ?? 'auto'
)

/** 引擎图标：内置图片引擎 / FFmpeg / ImageMagick / LibreOffice */
const ENGINE_ICONS: Record<string, Component> = {
  native: Cpu,
  ffmpeg: Film,
  magick: Image,
  soffice: FileSpreadsheet
}

/** 进行中的安装阶段，用于显示进度区与取消按钮 */
const ACTIVE_PHASES: ReadonlySet<EngineInstallPhase> = new Set([
  'downloading',
  'verifying',
  'extracting',
  'installing'
])

const engineIcon = (engineId: string): Component =>
  ENGINE_ICONS[engineId] ?? Cpu

/** 来源徽章：托管与系统安装用 secondary，内置与未安装用 outline */
const sourceVariant = (source: EngineSource): 'secondary' | 'outline' =>
  source === 'managed' || source === 'system' ? 'secondary' : 'outline'

/** 状态点：内置优先，其次可用 / 缺失 */
const statusDotClass = (engine: EngineCatalogEntry): string => {
  if (engine.source === 'builtin') return 'bg-primary'
  return engine.available ? 'bg-success' : 'bg-destructive'
}

/** 版本徽章文案：内置与无版本时不展示 */
const versionText = (engine: EngineCatalogEntry): string => {
  if (engine.source === 'builtin') return ''
  return engine.managedVersion ?? engine.version ?? ''
}

/** 体积徽章：优先已安装体积，其次当前平台安装包体积 */
const sizeText = (engine: EngineCatalogEntry): string => {
  const bytes = engine.installedBytes ?? engine.packageSize
  return bytes === null ? '' : formatFileSize(bytes)
}

/** 安装按钮文案：平台不支持时点明原因，已托管时改为重新安装 */
const installLabel = (engine: EngineCatalogEntry): string => {
  if (!engine.installable) return '当前平台不支持'
  return engine.source === 'managed' ? '重新安装' : '安装应用内版本'
}

/** 单个引擎是否正在安装：后端目录标记、本地忙碌标记或活跃进度 */
const isInstalling = (engine: EngineCatalogEntry): boolean => {
  if (engine.installing || busy.value[engine.id]) return true
  const current = progress.value[engine.id]
  return (
    current !== null &&
    current !== undefined &&
    ACTIVE_PHASES.has(current.phase)
  )
}

/** 卡片展示模型：把重复判断收敛到一处，避免模板里反复调用 */
interface EngineCard {
  engine: EngineCatalogEntry
  progress: EngineInstallProgress | null
  installing: boolean
  /** 是否展示进度区：安装进行中或最近一次失败 */
  progressVisible: boolean
  /** 是否有其它引擎正在安装，用于禁用安装按钮 */
  otherInstalling: boolean
  /** 安装按钮的悬停说明 */
  installTitle: string
}

const cards = computed<EngineCard[]>(() => {
  const list = catalog.value ?? []
  const anyInstalling = list.some((engine) => isInstalling(engine))
  return list.map((engine) => {
    const installing = isInstalling(engine)
    const current = progress.value[engine.id] ?? null
    const otherInstalling = anyInstalling && !installing
    let installTitle = ''
    if (!engine.installable) {
      installTitle = engine.unsupportedReason ?? ''
    } else if (busy.value[engine.id]) {
      installTitle = '正在安装…'
    } else if (otherInstalling) {
      installTitle = '正在安装其它引擎'
    }
    return {
      engine,
      progress: current,
      installing,
      progressVisible: installing || current?.phase === 'failed',
      otherInstalling,
      installTitle
    }
  })
})

/** 是否有任意引擎正在安装：安装期间不允许切换下载源 */
const installingAny = computed<boolean>(() =>
  cards.value.some((card) => card.installing)
)

const handleSelectSource = async (
  source: ConvertDownloadSource
): Promise<void> => {
  if (source === downloadSource.value || savingSource.value) return
  savingSource.value = true
  sourceError.value = ''
  // 乐观高亮：失败时回滚到设置中的值
  pendingSource.value = source
  const settings = await updateSettings({ downloadSource: source })
  savingSource.value = false
  pendingSource.value = null
  if (!settings) {
    sourceError.value = settingsError.value
  }
}

const handleInstall = async (engine: EngineCatalogEntry): Promise<void> => {
  const size = engine.packageSize
    ? formatFileSize(engine.packageSize)
    : '未知大小'
  const license = engine.license ? `，${engine.license}` : ''
  const version = engine.packageVersion ? ` ${engine.packageVersion}` : ''
  const ok = await confirm({
    title: `安装 ${engine.displayName}`,
    description: `将下载 ${engine.displayName}${version}（${size}${license}），安装到应用数据目录。确认继续？`,
    confirmText: '开始安装',
    destructive: false
  })
  if (!ok) return
  void install(engine.id)
}

const handleUninstall = async (engine: EngineCatalogEntry): Promise<void> => {
  const ok = await confirm({
    title: `卸载 ${engine.displayName}`,
    description: `确定卸载应用内安装的 ${engine.displayName}？卸载后相关格式将不可用。`,
    confirmText: '卸载',
    destructive: true
  })
  if (!ok) return
  void uninstall(engine.id)
}

const handleRetry = (engineId: string): void => {
  void install(engineId)
}

const handleCancel = (engineId: string): void => {
  void cancelInstall(engineId)
}

const handleOpenSource = (engineId: string): void => {
  void openSource(engineId)
}

const dismissError = (): void => {
  error.value = ''
}
</script>

<template>
  <div class="flex flex-col gap-3">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <p class="text-caption text-muted-foreground">
        转换引擎安装到应用数据目录，不写入系统；也可直接使用系统已安装版本。
      </p>
      <Button
        variant="outline"
        size="sm"
        class="shrink-0"
        :disabled="loading"
        @click="reload"
      >
        <RefreshCw
          data-icon="inline-start"
          aria-hidden="true"
          :class="{ 'animate-spin motion-reduce:animate-none': loading }"
        />
        重新检测
      </Button>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex min-w-0 flex-col gap-0.5">
        <span class="text-caption">下载源</span>
        <span class="text-caption text-muted-foreground">
          {{ downloadSourceHint(downloadSource) }}
        </span>
      </div>
      <div
        class="bg-muted inline-flex shrink-0 rounded-lg p-0.5"
        role="group"
        aria-label="下载源"
      >
        <Button
          v-for="option in DOWNLOAD_SOURCES"
          :key="option"
          size="sm"
          variant="ghost"
          :class="
            downloadSource === option
              ? 'bg-card text-foreground shadow-soft rounded-md'
              : 'text-muted-foreground hover:bg-transparent hover:text-foreground'
          "
          :aria-pressed="downloadSource === option"
          :disabled="installingAny || savingSource"
          :title="installingAny ? '安装进行中无法切换下载源' : ''"
          @click="handleSelectSource(option)"
        >
          {{ downloadSourceLabel(option) }}
        </Button>
      </div>
    </div>

    <p v-if="sourceError" class="text-destructive text-caption">
      {{ sourceError }}
    </p>

    <div v-if="loading && !catalog" class="flex flex-col gap-3" role="status">
      <div
        v-for="index in 3"
        :key="index"
        class="border-border bg-card flex animate-pulse items-start gap-3 rounded-lg border p-4 shadow-soft"
        aria-hidden="true"
      >
        <div class="bg-muted size-9 shrink-0 rounded-md" />
        <div class="flex min-w-0 flex-1 flex-col gap-2">
          <div class="bg-muted h-3.5 w-32 rounded" />
          <div class="bg-muted h-3 w-48 rounded" />
          <div class="bg-muted h-4 w-40 rounded-full" />
        </div>
      </div>
      <p class="text-muted-foreground text-caption">正在检测引擎…</p>
    </div>

    <div
      v-else-if="error"
      class="border-destructive/30 bg-destructive/10 text-destructive flex items-start justify-between gap-3 rounded-lg border px-3 py-2"
      role="alert"
    >
      <p class="text-caption break-all">{{ error }}</p>
      <Button
        variant="ghost"
        size="icon-xs"
        class="text-destructive hover:bg-destructive/15 hover:text-destructive shrink-0"
        aria-label="关闭错误提示"
        @click="dismissError"
      >
        <X aria-hidden="true" />
      </Button>
    </div>

    <p
      v-if="!loading && catalog && catalog.length === 0"
      class="text-muted-foreground text-caption"
    >
      暂无引擎信息
    </p>

    <div v-if="cards.length > 0" class="flex flex-col gap-3">
      <div
        v-for="card in cards"
        :key="card.engine.id"
        class="border-border bg-card flex flex-col gap-3 rounded-lg border p-4 shadow-soft"
      >
        <div class="flex flex-wrap items-start justify-between gap-3">
          <div class="flex min-w-0 flex-1 items-start gap-3">
            <div
              class="bg-muted text-muted-foreground flex size-9 shrink-0 items-center justify-center rounded-md"
            >
              <component
                :is="engineIcon(card.engine.id)"
                class="size-4"
                aria-hidden="true"
              />
            </div>

            <div class="flex min-w-0 flex-1 flex-col gap-1">
              <div class="flex min-w-0 items-center gap-2">
                <span
                  class="size-2 shrink-0 rounded-full"
                  :class="statusDotClass(card.engine)"
                  aria-hidden="true"
                />
                <p class="text-heading truncate">
                  {{ card.engine.displayName }}
                </p>
              </div>
              <p class="text-caption text-muted-foreground">
                {{ card.engine.description }}
              </p>
              <div class="flex flex-wrap items-center gap-1.5">
                <Badge :variant="sourceVariant(card.engine.source)">
                  {{ engineSourceLabel(card.engine.source) }}
                </Badge>
                <Badge v-if="versionText(card.engine)" variant="outline">
                  {{ versionText(card.engine) }}
                </Badge>
                <Badge v-if="sizeText(card.engine)" variant="outline">
                  {{ sizeText(card.engine) }}
                </Badge>
                <Badge v-if="card.engine.license" variant="outline">
                  {{ card.engine.license }}
                </Badge>
              </div>
            </div>
          </div>

          <div class="flex min-w-0 flex-wrap items-center gap-1.5">
            <p
              v-if="card.engine.id === NATIVE_ENGINE"
              class="text-muted-foreground text-caption"
            >
              内置，无需安装
            </p>

            <Button
              v-else-if="card.installing"
              variant="outline"
              size="sm"
              :disabled="busy[card.engine.id]"
              @click="handleCancel(card.engine.id)"
            >
              <Loader2
                v-if="busy[card.engine.id]"
                class="animate-spin motion-reduce:animate-none"
                aria-hidden="true"
              />
              取消
            </Button>

            <template v-else>
              <Button
                :variant="
                  card.engine.source === 'missing' ? 'default' : 'outline'
                "
                size="sm"
                :disabled="
                  !card.engine.installable ||
                  busy[card.engine.id] ||
                  card.otherInstalling
                "
                :title="card.installTitle"
                @click="handleInstall(card.engine)"
              >
                <Download aria-hidden="true" />
                {{ installLabel(card.engine) }}
              </Button>

              <Button
                v-if="!card.engine.installable"
                variant="ghost"
                size="sm"
                @click="handleOpenSource(card.engine.id)"
              >
                <ExternalLink aria-hidden="true" />
                查看安装方式
              </Button>

              <Button
                v-if="card.engine.source === 'managed'"
                variant="ghost"
                size="sm"
                class="text-destructive hover:bg-destructive/10 hover:text-destructive"
                @click="handleUninstall(card.engine)"
              >
                卸载
              </Button>
              <Button
                v-else-if="card.engine.source === 'system'"
                variant="ghost"
                size="sm"
                disabled
                title="系统安装，请在系统中卸载"
              >
                卸载
              </Button>
            </template>
          </div>
        </div>

        <p
          v-if="
            !card.engine.installable &&
            card.engine.unsupportedReason &&
            card.engine.id !== NATIVE_ENGINE
          "
          class="text-muted-foreground text-caption"
        >
          {{ card.engine.unsupportedReason }}
        </p>

        <EngineInstallProgressPanel
          v-if="card.progressVisible && card.progress"
          :progress="card.progress"
          @retry="handleRetry(card.engine.id)"
        />
      </div>
    </div>

    <div
      class="bg-muted/60 text-muted-foreground flex flex-col gap-1 rounded-lg px-3 py-2.5"
    >
      <p class="text-caption">
        应用内安装的引擎优先于系统已有版本使用，版本固定便于复现问题。
      </p>
      <p class="text-caption">
        卸载只删除应用数据目录内的副本，系统安装的引擎不受影响。
      </p>
    </div>
  </div>
</template>
