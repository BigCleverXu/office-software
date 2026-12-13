<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { Check, Copy, RefreshCw, WifiOff } from 'lucide-vue-next'
import { Button } from '@/components/ui/button'
import { useDeskMate } from '@/composables/useDeskMate'

const { state, busy, refreshPairing } = useDeskMate()

/** 复制成功提示保留时长（毫秒） */
const COPIED_DURATION = 1500

/** 复制成功的短暂提示 */
const copied = ref(false)
let copiedTimer: number | undefined

/** 倒计时每秒刷新 */
const now = ref(Date.now())
let clockTimer: number | undefined

onMounted(() => {
  clockTimer = window.setInterval(() => {
    now.value = Date.now()
  }, 1000)
})

onUnmounted(() => {
  if (clockTimer !== undefined) window.clearInterval(clockTimer)
  if (copiedTimer !== undefined) window.clearTimeout(copiedTimer)
})

/** 监听中才展示配对信息 */
const visible = computed(() => state.value?.server === 'listening')

/** 主机展示文本：地址 + 端口 */
const hostText = computed(() => {
  const address = state.value?.primaryAddress
  if (!address) return ''
  const port = state.value?.port
  return port ? `${address}:${port}` : address
})

/** 二维码扫码后打开的完整地址 */
const fullUrl = computed(() =>
  hostText.value ? `http://${hostText.value}` : ''
)

const otherAddresses = computed(() =>
  (state.value?.addresses ?? []).filter(
    (address) => address !== state.value?.primaryAddress
  )
)

/** 剩余有效期（毫秒），无到期时间时为 0 */
const remainingMs = computed(() => {
  const expiresAt = state.value?.pairingCodeExpiresAt
  if (expiresAt === null || expiresAt === undefined) return 0
  return Math.max(0, expiresAt - now.value)
})

/** 配对码逐位展示，缺失时为空数组 */
const codeDigits = computed(() => (state.value?.pairingCode ?? '').split(''))

/** 二维码或配对码缺失、倒计时归零都视为过期 */
const expired = computed(
  () =>
    !state.value?.qrDataUrl ||
    !state.value?.pairingCode ||
    remainingMs.value <= 0
)

const countdownText = computed(() => {
  const seconds = Math.ceil(remainingMs.value / 1000)
  const minutes = Math.floor(seconds / 60)
  const rest = seconds % 60
  return `剩余 ${String(minutes).padStart(2, '0')}:${String(rest).padStart(2, '0')}`
})

/** 优先用剪贴板 API，被拒时回退到临时 textarea + execCommand */
async function writeClipboard(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // 权限被拒时继续走兜底方案
  }
  try {
    const textarea = document.createElement('textarea')
    textarea.value = text
    textarea.setAttribute('readonly', '')
    textarea.style.position = 'fixed'
    textarea.style.top = '0'
    textarea.style.opacity = '0'
    document.body.appendChild(textarea)
    textarea.select()
    const ok = document.execCommand('copy')
    document.body.removeChild(textarea)
    return ok
  } catch {
    return false
  }
}

async function handleCopy(): Promise<void> {
  if (!fullUrl.value) return
  const ok = await writeClipboard(fullUrl.value)
  if (!ok) return
  copied.value = true
  if (copiedTimer !== undefined) window.clearTimeout(copiedTimer)
  copiedTimer = window.setTimeout(() => {
    copied.value = false
  }, COPIED_DURATION)
}

function handleRefresh(): void {
  void refreshPairing()
}
</script>

<template>
  <section
    v-if="visible"
    class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
    aria-labelledby="deskmate-pairing-heading"
  >
    <div class="flex flex-col gap-0.5">
      <h2 id="deskmate-pairing-heading" class="text-heading">扫码连接</h2>
      <p class="text-caption text-muted-foreground">
        平板与电脑连接同一 Wi-Fi，扫码或输入配对码。
      </p>
    </div>

    <div class="flex flex-col gap-4 sm:flex-row sm:items-start">
      <div class="flex shrink-0 flex-col items-center gap-2">
        <img
          v-if="state?.qrDataUrl && !expired"
          :src="state.qrDataUrl"
          alt="平板扫码连接二维码"
          class="size-40 rounded-md border border-border"
        />
        <div
          v-else
          class="bg-muted text-muted-foreground text-caption flex size-40 flex-col items-center justify-center gap-1 rounded-md border border-border px-2 text-center"
        >
          <WifiOff class="size-5" aria-hidden="true" />
          <span>二维码已过期</span>
        </div>
        <Button
          variant="outline"
          size="sm"
          class="shrink-0"
          :disabled="busy !== null"
          :aria-busy="busy === 'refreshPairing'"
          @click="handleRefresh"
        >
          <RefreshCw
            aria-hidden="true"
            :class="{
              'animate-spin motion-reduce:animate-none': busy === 'refreshPairing'
            }"
          />
          刷新配对信息
        </Button>
      </div>

      <div class="flex min-w-0 flex-1 flex-col gap-3">
        <div class="flex flex-col gap-1">
          <span class="text-caption text-muted-foreground">访问地址</span>
          <div class="flex min-w-0 items-center gap-1.5">
            <span
              v-if="hostText"
              class="num text-caption bg-muted min-w-0 flex-1 truncate rounded-sm px-1.5 py-1 font-mono"
              :title="fullUrl"
            >
              {{ hostText }}
            </span>
            <span v-else class="text-caption text-warning min-w-0 flex-1">
              未连接局域网
            </span>
            <Button
              v-if="hostText"
              variant="ghost"
              size="icon-sm"
              class="shrink-0"
              :aria-label="copied ? '已复制访问地址' : '复制访问地址'"
              @click="handleCopy"
            >
              <Check v-if="copied" class="text-success" aria-hidden="true" />
              <Copy v-else aria-hidden="true" />
            </Button>
          </div>
          <span class="text-caption text-success" aria-live="polite">
            {{ copied ? '已复制' : '' }}
          </span>

          <details v-if="otherAddresses.length > 0" class="min-w-0">
            <summary class="text-caption text-muted-foreground cursor-pointer">
              其他地址（{{ otherAddresses.length }}）
            </summary>
            <div class="mt-1 flex flex-col gap-0.5">
              <span
                v-for="address in otherAddresses"
                :key="address"
                class="num text-caption text-muted-foreground font-mono break-all"
              >
                {{ address }}{{ state?.port ? `:${state.port}` : '' }}
              </span>
            </div>
          </details>
        </div>

        <div class="flex flex-col gap-1">
          <span class="text-caption text-muted-foreground">配对码</span>
          <div v-if="!expired" class="flex flex-wrap items-center gap-1">
            <span
              v-for="(digit, index) in codeDigits"
              :key="index"
              class="num bg-muted text-title flex size-8 items-center justify-center rounded-md font-mono"
            >
              {{ digit }}
            </span>
          </div>
          <span v-else class="text-caption text-warning">配对码已过期</span>
          <span
            v-if="!expired"
            class="num text-caption text-muted-foreground"
          >
            {{ countdownText }}
          </span>
        </div>

        <p class="text-caption text-muted-foreground">
          刷新后旧配对码立即失效，已配对设备不受影响。
        </p>
      </div>
    </div>
  </section>
</template>
