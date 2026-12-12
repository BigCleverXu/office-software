<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { CalendarDays, Clock, Plus } from 'lucide-vue-next'
import type {
  CalendarEvent,
  Countdown,
  CountdownDraft,
  HolidayEntry,
  MonthCell
} from '@shared/calendar'
import { buildMonthGrid, groupEventsByDate } from '@shared/calendar'
import CountdownCard from '@/components/CountdownCard.vue'
import CountdownDetailDialog from '@/components/CountdownDetailDialog.vue'
import CountdownFormDialog from '@/components/CountdownFormDialog.vue'
import DayContextMenu from '@/components/DayContextMenu.vue'
import DayDetailDialog from '@/components/DayDetailDialog.vue'
import HolidayOverview from '@/components/HolidayOverview.vue'
import MonthCalendar from '@/components/MonthCalendar.vue'
import { Button } from '@/components/ui/button'
import { confirm } from '@/composables/useConfirm'
import { useCalendar } from '@/composables/useCalendar'
import { useToday } from '@/composables/useToday'
import { describeDayDistance } from '@/lib/day-distance'

/** Tab 视图标识 */
type CalendarTab = 'calendar' | 'countdowns' | 'holidays'

const now = new Date()
const year = ref(now.getFullYear())
const month = ref(now.getMonth() + 1)

/** 月历选中的日期，作为新建倒计日的默认日期 */
const selectedDate = ref<string | null>(null)

/** 本地今天（跨零点、窗口重新聚焦时自动刷新），作为距今天数的基准 */
const todayKey = useToday()

/** 选中日期相对今天的整日差，未选中或日期非法时为 null */
const selectedDayDistance = computed(() =>
  selectedDate.value
    ? describeDayDistance(selectedDate.value, todayKey.value)
    : null
)

/** 当前 Tab，默认展示日历 */
const activeTab = ref<CalendarTab>('calendar')

const {
  countdowns,
  sortedCountdowns,
  holidays,
  holidaySource,
  holidayLoading,
  events,
  loadHolidays,
  loadEvents,
  create,
  update,
  remove
} = useCalendar()

/** 跨年补位日期使用的相邻年份节假日 */
const adjacentHolidays = ref<HolidayEntry[]>([])

/** 当月网格可能跨年，合并当前年与相邻年节假日 */
const calendarHolidays = computed<HolidayEntry[]>(() =>
  adjacentHolidays.value.length > 0
    ? [...holidays.value, ...adjacentHolidays.value]
    : holidays.value
)

/**
 * 按月加载相邻年份节假日：
 * 1 月需要上一年 12 月，12 月需要下一年 1 月，其余月份清空。
 * 用年月快照避免快速切换时的竞态；失败时静默置空。
 */
async function loadAdjacentHolidays(): Promise<void> {
  const targetYear =
    month.value === 1
      ? year.value - 1
      : month.value === 12
        ? year.value + 1
        : null
  if (targetYear === null) {
    adjacentHolidays.value = []
    return
  }
  const snapshotYear = year.value
  const snapshotMonth = month.value
  try {
    const data = await window.api.calendar.getHolidays(targetYear)
    if (year.value !== snapshotYear || month.value !== snapshotMonth) return
    adjacentHolidays.value = data.entries
  } catch {
    if (year.value === snapshotYear && month.value === snapshotMonth) {
      adjacentHolidays.value = []
    }
  }
}

// 切月或切年都重新按年份加载节假日（同一年命中缓存）
watch(
  [year, month],
  () => {
    void loadHolidays(year.value)
    void loadAdjacentHolidays()
  },
  { immediate: true }
)

const showHolidayFallback = computed(
  () =>
    !holidayLoading.value &&
    (holidaySource.value === 'none' || holidays.value.length === 0)
)

/** 当前月网格覆盖的日期区间（含跨月补位日期） */
const monthRange = computed(() => {
  const grid = buildMonthGrid(year.value, month.value)
  return { from: grid[0].date, to: grid[grid.length - 1].date }
})

// 切月或切年都按当前可见区间重新加载日程事件
watch(
  [year, month],
  () => {
    void loadEvents(monthRange.value.from, monthRange.value.to)
  },
  { immediate: true }
)

/** 日程事件按日期分组，供月历格子与日期详情使用 */
const eventsByDate = computed<Record<string, CalendarEvent[]>>(() =>
  groupEventsByDate(events.value)
)

/** 倒计日按目标日期分组，沿用列表已有的排序 */
const countdownsByDate = computed<Record<string, Countdown[]>>(() => {
  const map: Record<string, Countdown[]> = {}
  for (const item of sortedCountdowns.value) {
    const group = map[item.date]
    if (group) {
      group.push(item)
    } else {
      map[item.date] = [item]
    }
  }
  return map
})

/** 右键菜单状态：坐标与目标日期 */
const menuOpen = ref(false)
const menuX = ref(0)
const menuY = ref(0)
const menuDate = ref<string | null>(null)

/** 日期详情弹窗状态 */
const dayDetailOpen = ref(false)
const dayDetailDate = ref<string | null>(null)

/** 日期详情弹窗展示的该日倒计日 */
const dayCountdowns = computed(
  () =>
    (dayDetailDate.value
      ? countdownsByDate.value[dayDetailDate.value]
      : undefined) ?? []
)

/** 日期详情弹窗展示的该日日程事件 */
const dayEvents = computed(() =>
  dayDetailDate.value ? (eventsByDate.value[dayDetailDate.value] ?? []) : []
)

const dialogOpen = ref(false)
const editing = ref<Countdown | null>(null)
/** 提交中状态与提交失败提示，由弹窗内展示 */
const saving = ref(false)
const formError = ref('')

/** 新建表单的默认日期：右键新建时使用被点击的日期，不改变选中态 */
const formDefaultDate = ref<string | undefined>(undefined)

const detailOpen = ref(false)
const detailTarget = ref<Countdown | null>(null)

/** 切换 Tab */
const selectTab = (tab: CalendarTab): void => {
  activeTab.value = tab
}

const handleSelect = (cell: MonthCell): void => {
  selectedDate.value = cell.date
}

const openCreate = (): void => {
  editing.value = null
  formDefaultDate.value = selectedDate.value ?? undefined
  formError.value = ''
  dialogOpen.value = true
}

/** 右键单元格新建：使用该单元格日期，不改变日历选中态 */
const handleCreateAt = (cell: MonthCell): void => {
  editing.value = null
  formDefaultDate.value = cell.date
  formError.value = ''
  dialogOpen.value = true
}

/** 右键单元格：记录菜单坐标与目标日期 */
const handleContextMenu = (payload: {
  cell: MonthCell
  x: number
  y: number
}): void => {
  menuX.value = payload.x
  menuY.value = payload.y
  menuDate.value = payload.cell.date
  menuOpen.value = true
}

/** 右键菜单新建：关闭菜单后复用该日期新建 */
const handleMenuCreate = (): void => {
  const date = menuDate.value
  menuOpen.value = false
  if (!date) return
  handleCreateAt({ date, day: Number(date.slice(8, 10)), inMonth: true })
}

/** 打开指定日期的详情弹窗 */
const handleOpenDay = (date: string): void => {
  dayDetailDate.value = date
  dayDetailOpen.value = true
}

/** 右键菜单查看详情 */
const handleMenuDetail = (): void => {
  menuOpen.value = false
  dayDetailDate.value = menuDate.value
  dayDetailOpen.value = true
}

/** 详情弹窗新建：关闭详情后复用该日期新建 */
const handleDayCreate = (): void => {
  const date = dayDetailDate.value
  dayDetailOpen.value = false
  if (!date) return
  handleCreateAt({ date, day: Number(date.slice(8, 10)), inMonth: true })
}

const openEdit = (countdown: Countdown): void => {
  editing.value = countdown
  dialogOpen.value = true
}

const handleSubmit = async (draft: CountdownDraft): Promise<void> => {
  saving.value = true
  formError.value = ''
  try {
    const result = editing.value
      ? await update(editing.value.id, draft)
      : await create(draft)
    if (result === null) {
      formError.value = '保存失败，请稍后重试'
      return
    }
    dialogOpen.value = false
    editing.value = null
  } catch {
    formError.value = '保存失败，请稍后重试'
  } finally {
    saving.value = false
  }
}

const handleRemove = async (countdown: Countdown): Promise<void> => {
  const confirmed = await confirm({
    title: '删除倒计日',
    description: `确定删除倒计日「${countdown.title}」吗？`
  })
  if (confirmed) {
    void remove(countdown.id)
  }
}

/** 打开倒计日详情弹窗 */
const openDetail = (countdown: Countdown): void => {
  detailTarget.value = countdown
  detailOpen.value = true
}

/** 详情弹窗打开倒计日：先关闭详情，避免两个弹窗叠加 */
const handleDayOpenCountdown = (countdown: Countdown): void => {
  dayDetailOpen.value = false
  openDetail(countdown)
}

/** 详情中编辑：关闭详情并复用表单的编辑模式 */
const handleDetailEdit = (): void => {
  const target = detailTarget.value
  detailOpen.value = false
  if (!target) return
  editing.value = target
  formDefaultDate.value = target.date
  formError.value = ''
  dialogOpen.value = true
}

/** 详情中删除：确认后删除并关闭详情，取消则保留详情弹窗 */
const handleDetailRemove = async (): Promise<void> => {
  const target = detailTarget.value
  if (!target) return
  const confirmed = await confirm({
    title: '删除倒计日',
    description: `确定删除倒计日「${target.title}」吗？`
  })
  if (!confirmed) return
  void remove(target.id)
  detailOpen.value = false
}
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex shrink-0 items-center justify-between gap-3 px-6 py-4">
      <div
        role="tablist"
        aria-label="日历视图切换"
        class="bg-muted inline-flex items-center gap-1 rounded-lg p-1"
      >
        <Button
          id="calendar-tab-calendar"
          role="tab"
          size="sm"
          variant="ghost"
          class="rounded-md transition-all duration-200"
          :aria-selected="activeTab === 'calendar'"
          :tabindex="activeTab === 'calendar' ? 0 : -1"
          aria-controls="calendar-panel-calendar"
          :class="
            activeTab === 'calendar'
              ? 'bg-card text-foreground shadow-soft'
              : 'text-muted-foreground hover:text-foreground'
          "
          @click="selectTab('calendar')"
        >
          日历
        </Button>
        <Button
          id="calendar-tab-countdowns"
          role="tab"
          size="sm"
          variant="ghost"
          class="rounded-md transition-all duration-200"
          :aria-selected="activeTab === 'countdowns'"
          :tabindex="activeTab === 'countdowns' ? 0 : -1"
          aria-controls="calendar-panel-countdowns"
          :class="
            activeTab === 'countdowns'
              ? 'bg-card text-foreground shadow-soft'
              : 'text-muted-foreground hover:text-foreground'
          "
          @click="selectTab('countdowns')"
        >
          倒计日
        </Button>
        <Button
          id="calendar-tab-holidays"
          role="tab"
          size="sm"
          variant="ghost"
          class="rounded-md transition-all duration-200"
          :aria-selected="activeTab === 'holidays'"
          :tabindex="activeTab === 'holidays' ? 0 : -1"
          aria-controls="calendar-panel-holidays"
          :class="
            activeTab === 'holidays'
              ? 'bg-card text-foreground shadow-soft'
              : 'text-muted-foreground hover:text-foreground'
          "
          @click="selectTab('holidays')"
        >
          节假日大全
        </Button>
      </div>

      <Button size="sm" @click="openCreate">
        <Plus data-icon="inline-start" />
        新建倒计日
      </Button>
    </div>

    <div
      class="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-py-2 px-6 pt-2 pb-6"
    >
      <section
        v-show="activeTab === 'calendar'"
        id="calendar-panel-calendar"
        role="tabpanel"
        aria-labelledby="calendar-tab-calendar"
        class="shrink-0"
      >
        <div
          class="bg-card shadow-soft border-border w-full rounded-lg border p-4"
        >
          <MonthCalendar
            v-model:year="year"
            v-model:month="month"
            :holidays="calendarHolidays"
            :selected-date="selectedDate"
            :countdowns-by-date="countdownsByDate"
            :events-by-date="eventsByDate"
            @select="handleSelect"
            @context-menu="handleContextMenu"
            @open-countdown="openDetail"
            @open-day="handleOpenDay"
          />
        </div>

        <p
          v-if="showHolidayFallback"
          class="text-muted-foreground text-caption mt-3"
        >
          {{ year }} 年节假日数据暂不可用，仅显示周末
        </p>

        <div
          role="status"
          aria-live="polite"
          class="bg-card border-border shadow-lift sticky bottom-0 z-10 mt-3 flex items-center gap-2 rounded-md border px-3 py-2"
        >
          <Clock
            class="text-muted-foreground size-4 shrink-0"
            aria-hidden="true"
          />
          <p
            v-if="selectedDayDistance"
            class="text-body num flex min-w-0 items-center gap-1 whitespace-nowrap"
            :class="
              selectedDayDistance.status === 'past'
                ? 'text-muted-foreground'
                : ''
            "
          >
            <template v-if="selectedDayDistance.status === 'future'">
              距离
              <span class="font-medium">{{
                selectedDayDistance.dateLabel
              }}</span>
              还有
              <span class="text-primary font-semibold">{{
                selectedDayDistance.days
              }}</span>
              天
            </template>
            <template v-else-if="selectedDayDistance.status === 'today'">
              <span class="font-medium">{{
                selectedDayDistance.dateLabel
              }}</span>
              就是今天
            </template>
            <template v-else>
              <span class="font-medium">{{
                selectedDayDistance.dateLabel
              }}</span>
              已过去
              <span class="font-semibold">{{ selectedDayDistance.days }}</span>
              天
            </template>
          </p>
          <p v-else class="text-caption text-muted-foreground">
            点击日期查看距离今天的天数
          </p>
        </div>
      </section>

      <section
        v-show="activeTab === 'countdowns'"
        id="calendar-panel-countdowns"
        role="tabpanel"
        aria-labelledby="calendar-tab-countdowns"
        class="flex min-h-0 flex-col"
      >
        <div class="mb-2 flex shrink-0 items-center justify-between gap-2">
          <h2 class="text-heading">倒计日</h2>
          <span class="text-muted-foreground text-caption num">
            共 {{ countdowns.length }} 个
          </span>
        </div>

        <div
          v-if="countdowns.length === 0"
          class="empty-state text-muted-foreground py-10"
        >
          <span class="empty-state-icon"
            ><CalendarDays class="size-6" aria-hidden="true"
          /></span>
          <p class="text-body">还没有倒计日，点击新建添加一个吧</p>
        </div>

        <div
          v-else
          class="stagger-list grid gap-2 sm:grid-cols-2 xl:grid-cols-3"
        >
          <CountdownCard
            v-for="countdown in sortedCountdowns"
            :key="countdown.id"
            :countdown="countdown"
            @edit="openEdit(countdown)"
            @remove="handleRemove(countdown)"
          />
        </div>
      </section>

      <section
        v-show="activeTab === 'holidays'"
        id="calendar-panel-holidays"
        role="tabpanel"
        aria-labelledby="calendar-tab-holidays"
        class="min-h-0"
      >
        <HolidayOverview :year="year" />
      </section>
    </div>

    <CountdownFormDialog
      v-model:open="dialogOpen"
      :countdown="editing"
      :default-date="formDefaultDate"
      :saving="saving"
      :error="formError"
      @submit="handleSubmit"
    />

    <CountdownDetailDialog
      v-model:open="detailOpen"
      :countdown="detailTarget"
      @edit="handleDetailEdit"
      @remove="handleDetailRemove"
    />

    <DayContextMenu
      v-model:open="menuOpen"
      :x="menuX"
      :y="menuY"
      :date="menuDate ?? ''"
      @create="handleMenuCreate"
      @detail="handleMenuDetail"
    />

    <DayDetailDialog
      v-model:open="dayDetailOpen"
      :date="dayDetailDate"
      :countdowns="dayCountdowns"
      :events="dayEvents"
      @create="handleDayCreate"
      @open-countdown="handleDayOpenCountdown"
    />
  </div>
</template>
