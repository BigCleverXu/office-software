<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  HardDrive,
  LoaderCircle,
  RefreshCw,
  ShieldAlert,
  ShieldCheck
} from 'lucide-vue-next'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from '@/components/ui/dialog'
import { Progress } from '@/components/ui/progress'
import { useFileSearch } from '@/composables/useFileSearch'

const open = defineModel<boolean>('open', { default: false })

const {
  state,
  serviceStatus,
  rescan,
  refreshServiceStatus,
  installService,
  uninstallService
} = useFileSearch()

const busy = ref(false)
const hint = ref('')
const isWindows = /Windows/i.test(navigator.userAgent)

watch(open, (isOpen) => {
  if (isOpen) {
    hint.value = ''
    void refreshServiceStatus()
  }
})

const engineLabel = computed(() =>
  state.value.engine === 'ntfs' ? 'NTFS 快速索引' : '普通遍历'
)

const engineHint = computed(() => {
  if (state.value.engine === 'ntfs') {
    return '索引服务运行中，全盘扫描与新增文件均自动更新'
  }
  if (state.value.serviceDeclined) {
    return '已跳过管理员授权，当前使用普通遍历，速度较慢但功能完整'
  }
  return '未启用 NTFS 服务，当前使用普通遍历'
})

const scannedLabel = computed(() =>
  state.value.scanning ? state.value.scanScanned.toLocaleString('zh-CN') : '0'
)

const scanPercent = computed(() => {
  const total = state.value.scanTotal
  if (total <= 0) return 0
  return Math.min(
    100,
    Math.max(0, Math.round((state.value.scanScanned / total) * 100))
  )
})

const scanSummary = computed(() => {
  const total = state.value.scanTotal
  if (total <= 0) return `已统计 ${scannedLabel.value} 个文件与文件夹`
  return `已处理 ${scannedLabel.value} / 共 ${total.toLocaleString('zh-CN')}（${scanPercent.value}%）`
})

const scanPhaseLabel = computed(() =>
  state.value.scanPhase === 'counting' ? '正在统计文件总数' : '正在建立全盘索引'
)

const runAction = async (action: () => Promise<boolean>, failure: string) => {
  if (busy.value) return
  busy.value = true
  hint.value = ''
  try {
    const ok = await action()
    if (!ok) hint.value = failure
  } finally {
    busy.value = false
  }
}

const handleRescan = () =>
  runAction(async () => {
    await rescan()
    return true
  }, '重新扫描失败')

/** 手动重试安装会清除拒绝标记并重新提权。 */
const handleInstall = () =>
  runAction(installService, '安装未完成，请确认在系统弹窗中允许管理员权限')

const handleUninstall = () =>
  runAction(uninstallService, '卸载未完成，请确认在系统弹窗中允许管理员权限')
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>索引状态</DialogTitle>
        <DialogDescription>
          启动时自动扫描本机全部本地磁盘，无需手动添加目录。
        </DialogDescription>
      </DialogHeader>

      <div class="flex flex-col gap-3 py-1">
        <section
          class="bg-muted/40 border-border/70 rounded-lg border px-3 py-2"
        >
          <div class="mb-1 flex items-center justify-between">
            <span class="text-micro text-muted-foreground">索引范围</span>
            <span class="text-muted-foreground text-caption num">
              {{ state.roots.length }} 个本地磁盘
            </span>
          </div>
          <div
            v-if="state.roots.length === 0"
            class="text-muted-foreground text-caption"
          >
            未检测到可索引的本地磁盘
          </div>
          <ul v-else class="flex flex-col gap-1">
            <li
              v-for="root in state.roots"
              :key="root"
              class="text-muted-foreground border-border/70 text-caption flex items-center gap-1.5 border-b py-1 last:border-b-0"
            >
              <HardDrive class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="truncate" :title="root">{{ root }}</span>
            </li>
          </ul>
        </section>

        <section
          class="bg-muted/40 border-border/70 rounded-lg border px-3 py-2"
        >
          <div class="flex items-center justify-between gap-2">
            <div class="flex min-w-0 items-center gap-1.5">
              <ShieldCheck
                v-if="state.engine === 'ntfs'"
                class="text-success size-4 shrink-0"
                aria-hidden="true"
              />
              <ShieldAlert
                v-else
                class="text-muted-foreground size-4 shrink-0"
                aria-hidden="true"
              />
              <span class="text-micro text-muted-foreground">{{
                engineLabel
              }}</span>
            </div>
            <span class="text-muted-foreground text-caption shrink-0">
              {{ state.scanning ? '扫描中' : '已就绪' }}
            </span>
          </div>
          <p class="text-muted-foreground text-caption mt-1">
            {{ engineHint }}
          </p>

          <div v-if="state.scanning" class="mt-2 flex flex-col gap-1">
            <Progress
              :model-value="scanPercent"
              class="h-1.5"
              :class="{ 'animate-pulse': scanPercent === 0 }"
            />
            <div
              class="text-muted-foreground text-caption flex items-center gap-1.5"
            >
              <LoaderCircle
                class="size-3 shrink-0 animate-spin motion-reduce:animate-none"
              />
              <span class="num shrink-0"
                >{{ scanPhaseLabel }} · {{ scanSummary }}</span
              >
              <span
                class="min-w-0 flex-1 truncate"
                :title="state.scanCurrentDir"
              >
                {{ state.scanCurrentDir }}
              </span>
            </div>
          </div>

          <p v-if="state.scanError" class="text-destructive text-caption mt-2">
            {{ state.scanError }}
          </p>
          <p
            v-if="state.serviceError"
            class="text-muted-foreground text-caption mt-1"
          >
            {{ state.serviceError }}
          </p>

          <div v-if="isWindows" class="mt-2 flex flex-wrap items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              :disabled="busy"
              @click="handleInstall"
            >
              {{ serviceStatus.available ? '修复索引服务' : '重试安装服务' }}
            </Button>
            <Button
              v-if="serviceStatus.available"
              variant="ghost"
              size="sm"
              :disabled="busy"
              @click="handleUninstall"
            >
              卸载服务
            </Button>
          </div>
        </section>

        <p v-if="hint" class="text-destructive text-caption">{{ hint }}</p>
      </div>

      <DialogFooter>
        <Button variant="outline" @click="open = false">关闭</Button>
        <Button :disabled="busy || state.scanning" @click="handleRescan">
          <RefreshCw
            data-icon="inline-start"
            class="motion-reduce:animate-none"
            :class="{ 'animate-spin': state.scanning }"
          />
          重新扫描
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
