// 渲染层模块注册表：外壳据此渲染侧边栏导航与内容区

import type { Component } from 'vue'
import {
  Activity,
  AlarmClock,
  CalendarDays,
  CloudSun,
  Coins,
  FileCog,
  FolderSearch,
  Gamepad2,
  GlassWater,
  Globe,
  LineChart,
  MonitorSmartphone,
  Newspaper,
  ScreenShare,
  StickyNote
} from 'lucide-vue-next'
import type { AppModuleId } from '@shared/navigation'
import { lazy } from '@/lib/lazy'

/** 模块元信息：侧边栏与顶栏均据此渲染 */
export interface ModuleMeta {
  /** 模块标识 */
  id: AppModuleId
  /** 侧边栏与顶栏标题 */
  label: string
  /** 顶栏描述，一句话说明 */
  description: string
  /** 侧边栏图标 */
  icon: Component
  /** 页面组件 */
  component: Component
}

/** 模块注册表：顺序即侧边栏展示顺序 */
export const MODULES: ModuleMeta[] = [
  {
    id: 'alarms',
    label: '提醒',
    description: '设定时间与重复规则，到点弹出系统通知',
    icon: AlarmClock,
    component: lazy(() => import('@/components/AlarmPanel.vue'))
  },
  {
    id: 'calendar',
    label: '日历',
    description: '查看月历与节假日安排，管理倒计日',
    icon: CalendarDays,
    component: lazy(() => import('@/components/CalendarPanel.vue'))
  },
  {
    id: 'water',
    label: '喝水',
    description: '长按水杯记录饮水，查看今日杯数与总量',
    icon: GlassWater,
    component: lazy(() => import('@/components/WaterPanel.vue'))
  },
  {
    id: 'market',
    label: '行情',
    description: '大盘指数与自选股行情，交易时段自动刷新',
    icon: LineChart,
    component: lazy(() => import('@/components/MarketPanel.vue'))
  },
  {
    id: 'gold',
    label: '积存金',
    description: '参考上金所 Au99.99 与伦敦金，记录持仓盈亏',
    icon: Coins,
    component: lazy(() => import('@/components/GoldPanel.vue'))
  },
  {
    id: 'weather',
    label: '天气',
    description: '实时天气与一周预报，常用城市快速切换',
    icon: CloudSun,
    component: lazy(() => import('@/components/WeatherPanel.vue'))
  },
  {
    id: 'news',
    label: '热点',
    description: '实时热点新闻，按平台聚合展示',
    icon: Newspaper,
    component: lazy(() => import('@/components/NewsPanel.vue'))
  },
  {
    id: 'notes',
    label: '便签',
    description: '随手记录、置顶与检索本地便签',
    icon: StickyNote,
    component: lazy(() => import('@/components/NotesPanel.vue'))
  },
  {
    id: 'files',
    label: '文件',
    description: '本地文件极速搜索，按类型筛选与预览',
    icon: FolderSearch,
    component: lazy(() => import('@/components/FileSearchPanel.vue'))
  },
  {
    id: 'convert',
    label: '转换',
    description: '图片、音视频与文档格式转换，本地离线完成',
    icon: FileCog,
    component: lazy(() => import('@/components/ConvertPanel.vue'))
  },
  {
    id: 'devices',
    label: '设备',
    description: '查看已连接设备的电量状态',
    icon: MonitorSmartphone,
    component: lazy(() => import('@/components/DevicesPanel.vue'))
  },
  {
    id: 'deskmate',
    label: '同桌',
    description: '同一局域网内，把平板变成电脑的第二块屏幕',
    icon: ScreenShare,
    component: lazy(() => import('@/components/DeskMatePanel.vue'))
  },
  {
    id: 'tasks',
    label: '任务',
    description: '查看进程、性能与系统资源占用',
    icon: Activity,
    component: lazy(() => import('@/components/TasksPanel.vue'))
  },
  {
    id: 'sites',
    label: '网站',
    description: '常用网站一键直达，可指定浏览器与角色',
    icon: Globe,
    component: lazy(() => import('@/components/QuickSitePanel.vue'))
  },
  {
    id: 'games',
    label: '游戏',
    description: '单机小游戏，休息时放松一下',
    icon: Gamepad2,
    component: lazy(() => import('@/components/GamesPanel.vue'))
  }
]

/** 按 id 查找模块，非法 id 回退到首个模块 */
export function moduleById(id: AppModuleId): ModuleMeta {
  return MODULES.find((module) => module.id === id) ?? MODULES[0]
}
