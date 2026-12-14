<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { FileWarning, Loader2 } from 'lucide-vue-next'
import * as XLSX from 'xlsx'

const props = defineProps<{ url: string }>()

/** 表格渲染上限：行数含表头行 */
const MAX_ROWS = 200
const MAX_COLUMNS = 50

const loading = ref(true)
const error = ref(false)
const sheetNames = ref<string[]>([])
const activeSheet = ref('')
/** 已按行列上限裁剪、并按列数补齐的二维单元格文本 */
const rows = ref<string[][]>([])
const truncated = ref(false)

let workbook: XLSX.WorkBook | null = null
/** 递增代号：URL 变化或卸载后不再更新状态 */
let generation = 0
let disposed = false

/** 列号转 Excel 列名：0 → A，25 → Z，26 → AA */
const columnNameOf = (index: number): string => {
  let name = ''
  let current = index
  while (current >= 0) {
    name = String.fromCharCode(65 + (current % 26)) + name
    current = Math.floor(current / 26) - 1
  }
  return name
}

/** 把当前工作表转成二维文本，超过上限时标记截断 */
const buildRows = (name: string): void => {
  const sheet = workbook?.Sheets[name]
  if (!sheet) {
    rows.value = []
    truncated.value = false
    return
  }

  const raw = XLSX.utils.sheet_to_json<string[]>(sheet, {
    header: 1,
    blankrows: false,
    defval: '',
    raw: false
  })
  const limitedRows = raw.slice(0, MAX_ROWS)
  const columnTotal = limitedRows.reduce(
    (max, row) => Math.max(max, row.length),
    0
  )
  const columns = Math.min(Math.max(columnTotal, 1), MAX_COLUMNS)

  rows.value = limitedRows.map((row) =>
    Array.from({ length: columns }, (_, index) =>
      String(row[index] ?? '')
    )
  )
  truncated.value = raw.length > MAX_ROWS || columnTotal > MAX_COLUMNS
}

/** 表头文案：首行全空时退回 A/B/C… 列名 */
const headerLabels = computed<string[]>(() => {
  const first = rows.value[0] ?? []
  const hasContent = first.some((cell) => cell.trim() !== '')
  if (hasContent) return first
  return first.map((_, index) => columnNameOf(index))
})

/** 表头之后的数据行 */
const bodyRows = computed<string[][]>(() => rows.value.slice(1))

/** 切换工作表：默认第一个 */
const selectSheet = (name: string): void => {
  activeSheet.value = name
  buildRows(name)
}

const load = async (): Promise<void> => {
  generation += 1
  const token = generation
  loading.value = true
  error.value = false
  sheetNames.value = []
  activeSheet.value = ''
  rows.value = []
  truncated.value = false
  workbook = null

  try {
    const response = await fetch(props.url)
    if (!response.ok) throw new Error('预览请求失败')
    const buffer = await response.arrayBuffer()
    if (token !== generation || disposed) return

    const parsed = XLSX.read(new Uint8Array(buffer), { type: 'array' })
    if (token !== generation || disposed) return
    workbook = parsed
    sheetNames.value = parsed.SheetNames
    const first = parsed.SheetNames[0] ?? ''
    activeSheet.value = first
    if (first) {
      buildRows(first)
    }
    loading.value = false
  } catch {
    if (token !== generation || disposed) return
    loading.value = false
    error.value = true
  }
}

watch(
  () => props.url,
  () => {
    void load()
  },
  { immediate: true }
)

onBeforeUnmount(() => {
  disposed = true
  generation += 1
  workbook = null
})
</script>

<template>
  <div
    v-if="loading"
    class="text-muted-foreground text-caption flex items-center justify-center gap-2 py-12"
  >
    <Loader2 class="size-4 animate-spin" aria-hidden="true" />
    正在加载预览…
  </div>

  <div v-else-if="error" class="empty-state py-12">
    <span class="empty-state-icon"><FileWarning class="size-6" /></span>
    <p class="text-destructive text-caption">
      无法预览该表格，请使用默认程序打开
    </p>
  </div>

  <div v-else class="flex flex-col gap-2">
    <div
      v-if="sheetNames.length > 1"
      class="flex flex-wrap items-center gap-2"
    >
      <button
        v-for="name in sheetNames"
        :key="name"
        type="button"
        class="text-caption rounded-full border px-3 py-1 transition-colors"
        :class="
          activeSheet === name
            ? 'bg-primary/10 text-primary border-primary/30'
            : 'bg-card border-border text-muted-foreground hover:bg-muted'
        "
        :aria-pressed="activeSheet === name"
        @click="selectSheet(name)"
      >
        {{ name }}
      </button>
    </div>

    <p
      v-if="truncated"
      class="text-muted-foreground bg-muted/40 text-caption rounded-md px-3 py-1.5"
    >
      已截断显示，仅展示前 200 行 / 50 列
    </p>

    <div class="max-h-[60vh] overflow-auto rounded-lg border border-border">
      <table class="text-caption w-max min-w-full border-collapse">
        <thead>
          <tr>
            <th
              v-for="(label, index) in headerLabels"
              :key="index"
              class="bg-card border-border num sticky top-0 z-10 border-b px-2 py-1 text-left font-medium whitespace-nowrap"
            >
              {{ label }}
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="(row, rowIndex) in bodyRows" :key="rowIndex">
            <td
              v-for="(cell, cellIndex) in row"
              :key="cellIndex"
              class="border-border border-b px-2 py-1 text-left whitespace-nowrap"
            >
              {{ cell }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>
