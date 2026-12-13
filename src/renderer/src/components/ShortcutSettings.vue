<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue'
import {
  ExternalLink,
  Loader2,
  RefreshCw,
  RotateCcw,
  ShieldAlert
} from 'lucide-vue-next'
import {
  DEFAULT_GLOBAL_SHORTCUT,
  isDefaultAccelerator,
  isDoubleTapAccelerator
} from '@shared/shortcuts'
import ShortcutRecorder from '@/components/ShortcutRecorder.vue'
import { Button } from '@/components/ui/button'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle
} from '@/components/ui/card'
import { useGlobalShortcut } from '@/composables/useGlobalShortcut'
import { useSettings } from '@/composables/useSettings'

const {
  status,
  loading,
  applying,
  checkingPermission,
  error,
  apply,
  reset,
  beginRecording,
  cancelRecording,
  openAccessibilitySettings,
  recheckPermission
} = useGlobalShortcut()
const { settings } = useSettings()

const platform = window.api.update.platform

/** 当前生效（或最近一次尝试）的快捷键 */
const currentAccelerator = computed(
  () =>
    status.value?.accelerator ??
    settings.value?.globalShortcut ??
    DEFAULT_GLOBAL_SHORTCUT
)

/** 当前绑定是否为连按两次（后端状态或绑定字符串任一命中） */
const isDoubleTap = computed(
  () =>
    status.value?.mode === 'doubleTap' ||
    isDoubleTapAccelerator(currentAccelerator.value)
)

/** 因缺少辅助功能权限而未能应用的连按绑定 */
const pendingDoubleTap = ref('')

/** 连按两次但尚未获得辅助功能权限时才展示权限面板 */
const needPermission = computed(
  () =>
    (status.value?.mode === 'doubleTap' &&
      status.value.permissionRequired === true &&
      status.value.permissionGranted !== true) ||
    (pendingDoubleTap.value !== '' && status.value?.permissionGranted !== true)
)

/** 本地录制态：后端暂停注册成功后才进入 */
const recording = ref(false)

const resetDisabled = computed(
  () =>
    applying.value ||
    checkingPermission.value ||
    recording.value ||
    loading.value ||
    isDefaultAccelerator(currentAccelerator.value, platform)
)

/** 状态行文案与配色，录制中优先展示 */
const statusTone = computed<'recording' | 'loading' | 'ok' | 'warning'>(() => {
  if (recording.value) return 'recording'
  if (loading.value && !status.value) return 'loading'
  return status.value?.registered ? 'ok' : 'warning'
})

const statusText = computed(() => {
  if (recording.value) {
    return '正在录制：按下组合键或连按两次修饰键确认，Esc 取消'
  }
  if (loading.value && !status.value) return '正在读取快捷键状态…'
  const current = status.value
  if (!current) return '未生效'
  if (current.registered) return '已生效'
  return current.error ? `未生效：${current.error}` : '未生效'
})

/** 平台相关说明 */
const platformHint = computed(() => {
  if (platform === 'darwin') return 'macOS 中 ⌘ 为 Command，⌥ 为 Option。'
  if (platform === 'win32') return 'Windows 中 Win 键为系统徽标键。'
  return ''
})

const handleStart = async (): Promise<void> => {
  if (recording.value || applying.value) return
  if (await beginRecording()) recording.value = true
}

const handleCapture = async (accelerator: string): Promise<void> => {
  recording.value = false
  pendingDoubleTap.value = ''
  const ok = await apply(accelerator)
  if (!ok && isDoubleTapAccelerator(accelerator)) {
    pendingDoubleTap.value = accelerator
  }
}

const handleCancel = async (): Promise<void> => {
  recording.value = false
  await cancelRecording()
}

const handleReset = async (): Promise<void> => {
  if (recording.value) return
  const ok = await reset()
  if (ok) pendingDoubleTap.value = ''
}

/** 打开系统「辅助功能」设置页 */
const handleOpenAccessibility = async (): Promise<void> => {
  await openAccessibilitySettings()
}

/** 重新检测权限：授权后自动重试之前未应用的连按绑定 */
const handleRecheckPermission = async (): Promise<void> => {
  await recheckPermission()
  if (status.value?.permissionGranted === true && pendingDoubleTap.value !== '') {
    const target = pendingDoubleTap.value
    if (await apply(target)) pendingDoubleTap.value = ''
  }
}

/** 离开设置页时结束录制，恢复原快捷键注册 */
onBeforeUnmount(() => {
  if (recording.value) void cancelRecording()
})
</script>

<template>
  <Card>
    <CardHeader>
      <CardTitle>全局快捷键</CardTitle>
      <CardDescription>
        按下快捷键唤起窗口，再按一次隐藏
      </CardDescription>
    </CardHeader>
    <CardContent class="flex flex-col">
      <div
        class="border-border flex flex-wrap items-start justify-between gap-4 border-b py-3.5"
      >
        <div class="flex min-w-0 flex-1 basis-56 flex-col gap-1">
          <p class="text-sm font-medium">唤起应用</p>
          <p class="text-muted-foreground text-caption">
            按下组合键，或快速连按两次同一修饰键；Esc 取消
          </p>
          <p v-if="error" class="text-destructive text-caption">{{ error }}</p>
        </div>
        <div class="flex flex-wrap items-center justify-end gap-2">
          <ShortcutRecorder
            :model-value="currentAccelerator"
            :platform="platform"
            :recording="recording"
            :disabled="applying"
            @start="handleStart"
            @cancel="handleCancel"
            @capture="handleCapture"
          />
          <Button
            variant="outline"
            size="sm"
            :disabled="resetDisabled"
            @click="handleReset"
          >
            <RotateCcw />
            恢复默认
          </Button>
        </div>
      </div>

      <p
        class="text-caption flex flex-wrap items-center gap-1.5 py-3"
        role="status"
        aria-live="polite"
      >
        <span
          v-if="statusTone === 'ok'"
          class="bg-success size-1.5 rounded-full"
          aria-hidden="true"
        />
        <span
          v-else-if="statusTone === 'warning'"
          class="bg-warning size-1.5 rounded-full"
          aria-hidden="true"
        />
        <span
          :class="
            statusTone === 'warning'
              ? 'text-warning'
              : 'text-muted-foreground'
          "
        >
          {{ statusText }}
        </span>
      </p>

      <div
        v-if="needPermission"
        class="border-border flex flex-col gap-2 rounded-lg border px-3 py-2.5"
      >
        <div class="flex items-center gap-1.5">
          <ShieldAlert
            class="text-warning size-4 shrink-0"
            aria-hidden="true"
          />
          <span class="text-sm font-medium">需要辅助功能权限</span>
        </div>
        <p class="text-muted-foreground text-caption">
          macOS 需要「辅助功能」权限才能全局监听连按两次；授权后若仍未生效，请重启应用。
        </p>
        <div class="flex flex-wrap items-center gap-2">
          <Button variant="outline" size="sm" @click="handleOpenAccessibility">
            <ExternalLink aria-hidden="true" />
            打开系统设置
          </Button>
          <Button
            variant="outline"
            size="sm"
            :disabled="checkingPermission"
            @click="handleRecheckPermission"
          >
            <Loader2 v-if="checkingPermission" class="animate-spin" />
            <RefreshCw v-else aria-hidden="true" />
            重新检测
          </Button>
        </div>
      </div>

      <p class="text-muted-foreground text-caption">
        快捷键会全局生效，重复按下同一快捷键可隐藏窗口；建议避开输入法与系统功能的常用组合。
      </p>
      <template v-if="isDoubleTap">
        <p class="text-muted-foreground text-caption">
          连按监听仅在本机读取修饰键按下事件，不记录、不上传任何输入内容。
        </p>
        <p class="text-muted-foreground text-caption">
          连按两次不会拦截按键，可能与 Raycast、输入法等应用的同款手势同时触发。
        </p>
      </template>
      <p v-if="platformHint" class="text-muted-foreground text-caption">
        {{ platformHint }}
      </p>
    </CardContent>
  </Card>
</template>
