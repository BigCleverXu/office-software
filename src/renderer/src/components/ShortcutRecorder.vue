<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import {
  DOUBLE_TAP_INTERVAL_MS,
  createDoubleTapTracker,
  formatAcceleratorLabel,
  formatAcceleratorParts,
  formatModifierLabels,
  isDoubleTapAccelerator,
  keyboardEventToAccelerator,
  trackDoubleTap,
  validateAccelerator
} from '@shared/shortcuts'
import type {
  DoubleTapTrackerState,
  ShortcutModifier
} from '@shared/shortcuts'

const props = defineProps<{
  modelValue: string
  platform: string
  recording: boolean
  disabled?: boolean
}>()

const emit = defineEmits<{
  start: []
  cancel: []
  capture: [accelerator: string]
}>()

const rootRef = ref<HTMLElement | null>(null)
/** 录制期间的本地提示：按键不支持 / 命中系统保留组合 / 连按不支持 */
const message = ref('')
/** 录制期间已按下的修饰键，用于实时预览 */
const pressedModifiers = ref<ShortcutModifier[]>([])
/** 连按两次修饰键的跟踪状态 */
let doubleTapTracker: DoubleTapTrackerState = createDoubleTapTracker()
/** 普通键连按检测：记录上一次按下的普通键与时间 */
let plainKeyTracker: { code: string; at: number } | null = null

/** 空闲态展示的键帽片段 */
const idleParts = computed(() =>
  formatAcceleratorParts(props.modelValue, props.platform)
)

/** 空闲态是否为连按两次绑定：首段是说明文字，末段才是键帽 */
const idleDoubleTap = computed(() => isDoubleTapAccelerator(props.modelValue))

/** 连按绑定的修饰键键帽（idleParts 末段） */
const idleDoubleTapKey = computed(
  () => idleParts.value[idleParts.value.length - 1] ?? ''
)

const idleLabel = computed(() =>
  formatAcceleratorLabel(props.modelValue, props.platform)
)

/** 录制期间已按修饰键的展示标签 */
const previewLabels = computed(() =>
  formatModifierLabels(pressedModifiers.value, props.platform)
)

const buttonLabel = computed(() =>
  props.recording
    ? '正在录制快捷键，按 Esc 取消'
    : `录制唤起快捷键，当前 ${idleLabel.value}`
)

/** 从键盘事件里取出当前按下的修饰键 */
function modifiersOf(event: KeyboardEvent): ShortcutModifier[] {
  const pressed: ShortcutModifier[] = []
  if (event.ctrlKey) pressed.push('Control')
  if (event.altKey) pressed.push('Alt')
  if (event.shiftKey) pressed.push('Shift')
  if (event.metaKey) pressed.push('Super')
  return pressed
}

/** 从 keyboardEvent.key 取出修饰键，普通键返回 null */
function modifierOfKey(key: string): ShortcutModifier | null {
  switch (key) {
    case 'Control':
      return 'Control'
    case 'Alt':
      return 'Alt'
    case 'Shift':
      return 'Shift'
    case 'Meta':
      return 'Super'
    default:
      return null
  }
}

/** 清空连按跟踪状态：录制开始 / 结束时调用 */
function resetDoubleTap(): void {
  doubleTapTracker = createDoubleTapTracker()
  plainKeyTracker = null
}

function handleKeydown(event: KeyboardEvent): void {
  event.preventDefault()
  event.stopPropagation()
  if (event.key === 'Escape') {
    emit('cancel')
    return
  }
  const modifierKey = modifierOfKey(event.key)
  if (modifierKey !== null) {
    plainKeyTracker = null
    const tracked = trackDoubleTap(doubleTapTracker, {
      modifier: modifierKey,
      pressed: true,
      at: Date.now()
    })
    doubleTapTracker = tracked.state
    if (tracked.captured !== null) {
      message.value = ''
      pressedModifiers.value = []
      emit('capture', tracked.captured)
      return
    }
  } else if (!event.ctrlKey && !event.altKey && !event.metaKey) {
    // 普通键连按：连按两次只支持修饰键，命中后给出提示
    const at = Date.now()
    const previous = plainKeyTracker
    plainKeyTracker = { code: event.code, at }
    doubleTapTracker = trackDoubleTap(doubleTapTracker, {
      modifier: null,
      pressed: true,
      at
    }).state
    const isRepeat =
      previous !== null &&
      previous.code === event.code &&
      at - previous.at <= DOUBLE_TAP_INTERVAL_MS
    if (isRepeat) {
      message.value = '连按两次仅支持 Ctrl / Alt / Shift / ⌘（Win）'
      pressedModifiers.value = modifiersOf(event)
      return
    }
  } else {
    plainKeyTracker = null
  }
  pressedModifiers.value = modifiersOf(event)
  const result = keyboardEventToAccelerator({
    code: event.code,
    ctrlKey: event.ctrlKey,
    altKey: event.altKey,
    shiftKey: event.shiftKey,
    metaKey: event.metaKey
  })
  if (!result.ok) {
    // 只按修饰键时继续等待主键，其余失败原因给出提示
    message.value = result.reason === 'modifier-only' ? '' : result.message
    return
  }
  const validation = validateAccelerator(result.accelerator, props.platform)
  if (!validation.ok) {
    message.value = validation.message ?? '快捷键不可用，请更换'
    return
  }
  message.value = ''
  pressedModifiers.value = []
  emit('capture', result.accelerator)
}

function handleKeyup(event: KeyboardEvent): void {
  event.preventDefault()
  event.stopPropagation()
  const modifierKey = modifierOfKey(event.key)
  if (modifierKey !== null) {
    doubleTapTracker = trackDoubleTap(doubleTapTracker, {
      modifier: modifierKey,
      pressed: false,
      at: Date.now()
    }).state
  }
  pressedModifiers.value = modifiersOf(event)
}

/** 录制态点击组件外部即取消 */
function handlePointerDown(event: PointerEvent): void {
  const target = event.target
  const inside =
    rootRef.value !== null &&
    target instanceof Node &&
    rootRef.value.contains(target)
  if (inside) return
  emit('cancel')
}

function addListeners(): void {
  window.addEventListener('keydown', handleKeydown, true)
  window.addEventListener('keyup', handleKeyup, true)
  document.addEventListener('pointerdown', handlePointerDown, true)
}

function removeListeners(): void {
  window.removeEventListener('keydown', handleKeydown, true)
  window.removeEventListener('keyup', handleKeyup, true)
  document.removeEventListener('pointerdown', handlePointerDown, true)
}

watch(
  () => props.recording,
  (recording) => {
    removeListeners()
    message.value = ''
    pressedModifiers.value = []
    resetDoubleTap()
    if (recording) addListeners()
  },
  { immediate: true }
)

onBeforeUnmount(removeListeners)

function handleClick(): void {
  if (props.recording || props.disabled) return
  emit('start')
}
</script>

<template>
  <div ref="rootRef" class="flex min-w-0 flex-col items-end gap-1">
    <button
      type="button"
      :disabled="disabled"
      :aria-label="buttonLabel"
      class="inline-flex min-h-9 max-w-full flex-wrap items-center justify-end gap-1.5 rounded-md border px-2.5 py-1.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card disabled:cursor-not-allowed disabled:opacity-60"
      :class="
        recording
          ? 'border-primary/60 bg-primary/5 ring-2 ring-ring/20'
          : 'border-border bg-muted/40 hover:border-foreground/20 hover:bg-muted'
      "
      @click="handleClick"
    >
      <span
        v-if="recording"
        class="bg-primary size-1.5 shrink-0 animate-pulse rounded-full motion-reduce:animate-none"
        aria-hidden="true"
      />
      <template v-if="recording">
        <template v-if="previewLabels.length">
          <kbd
            v-for="(part, index) in previewLabels"
            :key="index"
            class="border-border bg-card text-caption text-foreground inline-flex h-6 min-w-6 items-center justify-center rounded-[5px] border px-1.5 leading-none"
          >
            {{ part }}
          </kbd>
          <span class="text-muted-foreground text-caption">…</span>
        </template>
        <span v-else class="text-muted-foreground text-caption">
          按下组合键，或快速连按两次修饰键…
        </span>
      </template>
      <template v-else>
        <template v-if="idleDoubleTap">
          <span class="text-muted-foreground text-caption">连按两次</span>
          <kbd
            class="border-border bg-card text-caption text-foreground inline-flex h-6 min-w-6 items-center justify-center rounded-[5px] border px-1.5 leading-none"
          >
            {{ idleDoubleTapKey }}
          </kbd>
        </template>
        <template v-else>
          <kbd
            v-for="(part, index) in idleParts"
            :key="index"
            class="border-border bg-card text-caption text-foreground inline-flex h-6 min-w-6 items-center justify-center rounded-[5px] border px-1.5 leading-none"
          >
            {{ part }}
          </kbd>
        </template>
      </template>
    </button>

    <p
      v-if="message"
      class="text-warning text-caption text-right"
      role="status"
      aria-live="polite"
    >
      {{ message }}
    </p>
  </div>
</template>
