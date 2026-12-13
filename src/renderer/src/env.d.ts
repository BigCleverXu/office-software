/// <reference types="vite/client" />

import type { AlarmApi } from '@shared/types'
import type { MarketApi } from '@shared/market'
import type { GoldApi } from '@shared/gold'
import type { WaterApi } from '@shared/water'
import type { NoteApi } from '@shared/notes'
import type { UpdateApi } from '@shared/update'
import type { SettingsApi } from '@shared/settings'
import type { CalendarApi } from '@shared/calendar'
import type { NewsApi } from '@shared/news'
import type { WeatherApi } from '@shared/weather'
import type { FileSearchApi } from '@shared/files'
import type { QuickSiteApi } from '@shared/quick-sites'
import type { DeviceApi } from '@shared/devices'
import type { TaskApi } from '@shared/tasks'
import type { ConvertApi } from '@shared/convert'
import type { ShortcutApi } from '@shared/shortcuts'
import type { DeskMateApi } from '@shared/deskmate'
import type { AppTheme } from '@shared/settings'

declare global {
  interface WindowApi {
    alarms: AlarmApi
    market: MarketApi
    gold: GoldApi
    water: WaterApi
    update: UpdateApi
    notes: NoteApi
    calendar: CalendarApi
    settings: SettingsApi
    news: NewsApi
    weather: WeatherApi
    files: FileSearchApi
    convert: ConvertApi
    quickSites: QuickSiteApi
    devices: DeviceApi
    tasks: TaskApi
    shortcuts: ShortcutApi
    deskmate: DeskMateApi
  }

  interface AppBootstrap {
    platform: string
    arch: string
    initialTheme: AppTheme
    appVersion: string
  }

  interface Window {
    api: WindowApi
    __APP_BOOTSTRAP__?: AppBootstrap
  }
}

export {}
