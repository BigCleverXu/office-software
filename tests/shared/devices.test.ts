import { describe, expect, it } from 'vitest'
import {
  batteryDevicesOf,
  batteryHintOf,
  batteryTierOf,
  BATTERY_TIER_LABELS,
  createEmptyDeviceSnapshot,
  DEVICE_CHANNELS,
  DEVICE_CONNECTION_LABELS,
  DEVICE_KIND_LABELS,
  formatDeviceUpdatedLabel,
  normalizeDeviceSnapshot
} from '../../src/shared/devices'
import type {
  BatteryTier,
  DeviceSnapshot,
  PeripheralInfo
} from '../../src/shared/devices'
import { formatClockTime } from '../../src/shared/market'

describe('batteryTierOf', () => {
  it('null 或 percent 非有限数返回 unknown', () => {
    expect(batteryTierOf(null)).toBe('unknown')
    expect(batteryTierOf({ percent: null })).toBe('unknown')
    expect(batteryTierOf({ percent: Number.NaN })).toBe('unknown')
    expect(batteryTierOf({ percent: Number.POSITIVE_INFINITY })).toBe('unknown')
  })

  it('按边界分级，0 落在 critical', () => {
    const cases: Array<[number, BatteryTier]> = [
      [0, 'critical'],
      [10, 'critical'],
      [11, 'low'],
      [20, 'low'],
      [21, 'medium'],
      [60, 'medium'],
      [61, 'high'],
      [100, 'high']
    ]
    for (const [percent, tier] of cases) {
      expect(batteryTierOf({ percent })).toBe(tier)
    }
  })

  it('负值按 0 处理为 critical', () => {
    expect(batteryTierOf({ percent: -5 })).toBe('critical')
  })
})

describe('batteryHintOf', () => {
  const tiers: BatteryTier[] = [
    'critical',
    'low',
    'medium',
    'high',
    'unknown'
  ]

  it('各分级文案非空', () => {
    for (const tier of tiers) {
      expect(batteryHintOf(tier).length).toBeGreaterThan(0)
    }
  })

  it('critical 与 low 文案不同，其余复用分级名称', () => {
    expect(batteryHintOf('critical')).not.toBe(batteryHintOf('low'))
    expect(batteryHintOf('medium')).toBe(BATTERY_TIER_LABELS.medium)
    expect(batteryHintOf('high')).toBe(BATTERY_TIER_LABELS.high)
    expect(batteryHintOf('unknown')).toBe(BATTERY_TIER_LABELS.unknown)
  })
})

describe('batteryDevicesOf', () => {
  const makePeripheral = (
    id: string,
    overrides: Partial<PeripheralInfo> = {}
  ): PeripheralInfo => ({
    id,
    name: id,
    kind: 'mouse',
    connection: { type: 'bluetooth', evidence: 'system', confidence: 'high' },
    vendor: null,
    model: null,
    serial: null,
    connected: true,
    battery: {
      percent: 50,
      charging: false,
      source: 'system',
      updatedAt: null,
      stale: false
    },
    ...overrides
  })

  it('仅保留已连接且有电量百分比的设备', () => {
    const devices = [
      makePeripheral('ok'),
      makePeripheral('disconnected', { connected: false }),
      makePeripheral('no-battery', { battery: null }),
      makePeripheral('no-percent', {
        battery: {
          percent: null,
          charging: false,
          source: 'system',
          updatedAt: null,
          stale: false
        }
      })
    ]
    expect(batteryDevicesOf(devices).map((device) => device.id)).toEqual(['ok'])
  })

  it('Razer 2.4G 读取失败时保留，其他无电量设备隐藏', () => {
    const razerDegraded = makePeripheral('razer-degraded', {
      connection: {
        type: 'wireless_24g',
        evidence: 'vendor_report',
        confidence: 'high'
      },
      vendor: 'Razer',
      battery: {
        percent: null,
        charging: false,
        source: 'razer_hid',
        updatedAt: null,
        stale: true
      }
    })
    const razerNormal = makePeripheral('razer-normal', {
      battery: {
        percent: 72,
        charging: false,
        source: 'razer_hid',
        updatedAt: null,
        stale: false
      }
    })
    const genericNoPercent = makePeripheral('generic-no-percent', {
      battery: {
        percent: null,
        charging: false,
        source: 'system',
        updatedAt: null,
        stale: false
      }
    })
    const undefinedBattery = makePeripheral('undefined-battery', {
      battery: undefined as unknown as PeripheralInfo['battery']
    })

    const devices = [
      razerDegraded,
      genericNoPercent,
      undefinedBattery,
      razerNormal
    ]
    expect(batteryDevicesOf(devices).map((device) => device.id)).toEqual([
      'razer-degraded',
      'razer-normal'
    ])
  })

  it('保留充电中设备与 0% 电量设备', () => {
    const charging = makePeripheral('charging', {
      battery: {
        percent: 40,
        charging: true,
        source: 'system',
        updatedAt: null,
        stale: false
      }
    })
    const zero = makePeripheral('zero', {
      battery: {
        percent: 0,
        charging: false,
        source: 'system',
        updatedAt: null,
        stale: false
      }
    })
    expect(batteryDevicesOf([charging, zero]).map((device) => device.id)).toEqual(
      ['charging', 'zero']
    )
  })

  it('保持入参顺序', () => {
    const devices = ['a', 'b', 'c', 'd'].map((id) => makePeripheral(id))
    expect(batteryDevicesOf(devices).map((device) => device.id)).toEqual([
      'a',
      'b',
      'c',
      'd'
    ])
  })

  it('空数组、非数组与 null 元素均安全处理', () => {
    expect(batteryDevicesOf([])).toEqual([])
    expect(batteryDevicesOf(null as unknown as PeripheralInfo[])).toEqual([])
    const devices = [
      null as unknown as PeripheralInfo,
      makePeripheral('ok')
    ]
    expect(batteryDevicesOf(devices).map((device) => device.id)).toEqual(['ok'])
  })
})

describe('连接与类别标签', () => {
  it('连接方式标签覆盖蓝牙 / 2.4G / USB / 内置 / 未知', () => {
    expect(Object.keys(DEVICE_CONNECTION_LABELS).sort()).toEqual(
      ['bluetooth', 'builtin', 'unknown', 'usb', 'wireless_24g'].sort()
    )
    expect(DEVICE_CONNECTION_LABELS.bluetooth).toBe('蓝牙')
    expect(DEVICE_CONNECTION_LABELS.wireless_24g).toBe('2.4G 无线')
    expect(DEVICE_CONNECTION_LABELS.usb).toBe('USB')
    expect(DEVICE_CONNECTION_LABELS.builtin).toBe('内置')
    expect(DEVICE_CONNECTION_LABELS.unknown).toBe('未知')
  })

  it('设备类别标签完整', () => {
    expect(DEVICE_KIND_LABELS.mouse).toBe('鼠标')
    expect(DEVICE_KIND_LABELS.keyboard).toBe('键盘')
    expect(DEVICE_KIND_LABELS.other).toBe('其他')
  })
})

describe('空快照构造', () => {
  it('createEmptyDeviceSnapshot 使用默认值', () => {
    expect(createEmptyDeviceSnapshot('win32')).toEqual({
      platform: 'win32',
      supported: true,
      status: 'loading',
      system: null,
      hardware: null,
      memory: null,
      disks: [],
      peripherals: [],
      hiddenDeviceCount: 0,
      warnings: [],
      updatedAt: null,
      updatedAtLabel: null
    })
  })

  it('可指定状态', () => {
    expect(createEmptyDeviceSnapshot('linux', 'failed').status).toBe('failed')
  })
})

describe('normalizeDeviceSnapshot', () => {
  it('非对象输入返回 failed 空快照', () => {
    for (const raw of [null, undefined, 'bad', 42]) {
      const snapshot = normalizeDeviceSnapshot(raw, 'win32')
      expect(snapshot.platform).toBe('win32')
      expect(snapshot.supported).toBe(true)
      expect(snapshot.status).toBe('failed')
      expect(snapshot.system).toBeNull()
      expect(snapshot.hardware).toBeNull()
      expect(snapshot.memory).toBeNull()
      expect(snapshot.disks).toEqual([])
      expect(snapshot.peripherals).toEqual([])
      expect(snapshot.warnings).toEqual([])
      expect(snapshot.updatedAt).toBeNull()
      expect(snapshot.updatedAtLabel).toBeNull()
    }
  })

  it('缺字段时回退默认值', () => {
    const snapshot = normalizeDeviceSnapshot({}, 'darwin')
    expect(snapshot.platform).toBe('darwin')
    expect(snapshot.supported).toBe(false)
    expect(snapshot.status).toBe('failed')
    expect(snapshot.system).toBeNull()
    expect(snapshot.hardware).toBeNull()
    expect(snapshot.memory).toBeNull()
    expect(snapshot.disks).toEqual([])
    expect(snapshot.peripherals).toEqual([])
    expect(snapshot.hiddenDeviceCount).toBe(0)
    expect(snapshot.warnings).toEqual([])
  })

  it('完整新结构原样保留', () => {
    const updatedAt = new Date(2026, 0, 5, 9, 57, 40).getTime()
    const snappedAt = new Date(2026, 0, 5, 9, 57, 0).getTime()
    const raw = {
      platform: 'darwin',
      supported: true,
      status: 'ready',
      system: {
        osName: 'macOS',
        osVersion: '15.1',
        kernelVersion: '24.1.0',
        hostName: 'macbook',
        arch: 'arm64',
        uptimeSeconds: 1234
      },
      hardware: {
        computer: {
          manufacturer: 'Apple',
          model: 'MacBookPro18,3',
          serial: 'C02ABCDEF'
        },
        baseboard: {
          manufacturer: 'Apple',
          product: 'Mac-ABC',
          version: '1.0',
          serial: null
        },
        bios: {
          vendor: 'Apple',
          version: '10151.1.1',
          releaseDate: null
        },
        cpu: {
          name: 'Apple M1 Pro',
          vendor: 'Apple',
          physicalCores: 10,
          logicalCores: 10,
          baseFrequencyMhz: null,
          maxFrequencyMhz: 3228,
          l2CacheKb: null,
          l3CacheKb: null,
          socket: null
        }
      },
      memory: {
        totalBytes: 34359738368,
        usedBytes: 17179869184,
        availableBytes: 17179869184,
        usagePercent: 50,
        swapTotalBytes: 2147483648,
        swapUsedBytes: 0
      },
      disks: [
        {
          mountPoint: '/',
          name: 'Macintosh HD',
          fileSystem: 'APFS',
          totalBytes: 1000,
          availableBytes: 300,
          usedBytes: 700,
          usagePercent: 70,
          removable: false
        }
      ],
      peripherals: [
        {
          id: 'p1',
          name: 'MX Master 3',
          kind: 'mouse',
          connection: {
            type: 'wireless_24g',
            evidence: 'hidpp',
            confidence: 'high'
          },
          vendor: 'Logitech',
          model: 'MX Master 3',
          serial: null,
          connected: true,
          battery: {
            percent: 80,
            charging: false,
            source: 'hidpp',
            updatedAt: snappedAt,
            stale: false
          }
        }
      ],
      hiddenDeviceCount: 2,
      warnings: ['system_profiler 部分字段不可用'],
      updatedAt
    }

    const expected: DeviceSnapshot = {
      platform: 'darwin',
      supported: true,
      status: 'ready',
      system: {
        osName: 'macOS',
        osVersion: '15.1',
        kernelVersion: '24.1.0',
        hostName: 'macbook',
        arch: 'arm64',
        uptimeSeconds: 1234
      },
      hardware: {
        computer: {
          manufacturer: 'Apple',
          model: 'MacBookPro18,3',
          serial: 'C02ABCDEF'
        },
        baseboard: {
          manufacturer: 'Apple',
          product: 'Mac-ABC',
          version: '1.0',
          serial: null
        },
        bios: {
          vendor: 'Apple',
          version: '10151.1.1',
          releaseDate: null
        },
        cpu: {
          name: 'Apple M1 Pro',
          vendor: 'Apple',
          physicalCores: 10,
          logicalCores: 10,
          baseFrequencyMhz: null,
          maxFrequencyMhz: 3228,
          l2CacheKb: null,
          l3CacheKb: null,
          socket: null
        }
      },
      memory: {
        totalBytes: 34359738368,
        usedBytes: 17179869184,
        availableBytes: 17179869184,
        usagePercent: 50,
        swapTotalBytes: 2147483648,
        swapUsedBytes: 0
      },
      disks: [
        {
          mountPoint: '/',
          name: 'Macintosh HD',
          fileSystem: 'APFS',
          totalBytes: 1000,
          availableBytes: 300,
          usedBytes: 700,
          usagePercent: 70,
          removable: false
        }
      ],
      peripherals: [
        {
          id: 'p1',
          name: 'MX Master 3',
          kind: 'mouse',
          connection: {
            type: 'wireless_24g',
            evidence: 'hidpp',
            confidence: 'high'
          },
          vendor: 'Logitech',
          model: 'MX Master 3',
          serial: null,
          connected: true,
          battery: {
            percent: 80,
            charging: false,
            source: 'hidpp',
            updatedAt: snappedAt,
            stale: false
          }
        }
      ],
      hiddenDeviceCount: 2,
      warnings: ['system_profiler 部分字段不可用'],
      updatedAt,
      updatedAtLabel: formatClockTime(updatedAt)
    }

    expect(normalizeDeviceSnapshot(raw, 'win32')).toEqual(expected)
  })

  it('非法分段与非法字段回退为空 / 0', () => {
    const snapshot = normalizeDeviceSnapshot(
      {
        status: 'partial',
        system: 'bad',
        hardware: {
          computer: 'bad',
          cpu: {
            physicalCores: -2,
            logicalCores: 8.9,
            baseFrequencyMhz: Number.NaN,
            socket: 5
          }
        },
        memory: {
          totalBytes: 'x',
          usedBytes: -1,
          availableBytes: 10,
          usagePercent: 150,
          swapTotalBytes: Number.POSITIVE_INFINITY
        },
        disks: [
          'bad',
          {
            mountPoint: 1,
            name: null,
            fileSystem: 'APFS',
            totalBytes: -5,
            availableBytes: 10.7,
            usedBytes: 'x',
            usagePercent: -1,
            removable: 'yes'
          }
        ],
        peripherals: [
          'bad',
          {
            id: 1,
            name: 'Keyboard',
            kind: 'nope',
            connection: 'nope',
            connected: 'yes',
            battery: {
              percent: 120,
              charging: 'yes',
              source: 9,
              updatedAt: -1,
              stale: 'yes'
            }
          }
        ],
        warnings: ['w', 2, null]
      },
      'win32'
    )

    expect(snapshot.system).toBeNull()
    expect(snapshot.hardware).toEqual({
      computer: null,
      baseboard: null,
      bios: null,
      cpu: {
        name: null,
        vendor: null,
        physicalCores: null,
        logicalCores: 8,
        baseFrequencyMhz: null,
        maxFrequencyMhz: null,
        l2CacheKb: null,
        l3CacheKb: null,
        socket: null
      }
    })
    expect(snapshot.memory).toEqual({
      totalBytes: 0,
      usedBytes: 0,
      availableBytes: 10,
      usagePercent: 100,
      swapTotalBytes: 0,
      swapUsedBytes: 0
    })
    expect(snapshot.disks).toEqual([
      {
        mountPoint: '',
        name: '',
        fileSystem: 'APFS',
        totalBytes: 0,
        availableBytes: 10.7,
        usedBytes: 0,
        usagePercent: 0,
        removable: false
      }
    ])
    expect(snapshot.peripherals).toEqual([
      {
        id: '',
        name: 'Keyboard',
        kind: 'other',
        connection: {
          type: 'unknown',
          evidence: 'unknown',
          confidence: 'low'
        },
        vendor: null,
        model: null,
        serial: null,
        connected: false,
        battery: {
          percent: null,
          charging: false,
          source: '',
          updatedAt: null,
          stale: false
        }
      }
    ])
    expect(snapshot.warnings).toEqual(['w'])
  })

  it('system 字段缺失时回退 null / 空串 / 0', () => {
    const snapshot = normalizeDeviceSnapshot(
      { system: { uptimeSeconds: -10 } },
      'darwin'
    )
    expect(snapshot.system).toEqual({
      osName: null,
      osVersion: null,
      kernelVersion: null,
      hostName: null,
      arch: '',
      uptimeSeconds: 0
    })
  })

  it('peripheral 电量缺失时为 null，旧 wireless 连接视为 unknown', () => {
    const snapshot = normalizeDeviceSnapshot(
      {
        peripherals: [
          {
            id: 'p1',
            name: '旧快照设备',
            kind: 'mouse',
            connection: {
              type: 'wireless',
              evidence: 'system',
              confidence: 'medium'
            },
            battery: null
          }
        ]
      },
      'win32'
    )
    expect(snapshot.peripherals).toHaveLength(1)
    expect(snapshot.peripherals[0].connection).toEqual({
      type: 'unknown',
      evidence: 'system',
      confidence: 'medium'
    })
    expect(snapshot.peripherals[0].battery).toBeNull()
  })

  it('非法 status 回退为 failed，合法值保留', () => {
    expect(normalizeDeviceSnapshot({ status: 'weird' }, 'win32').status).toBe(
      'failed'
    )
    expect(normalizeDeviceSnapshot({ status: 1 }, 'win32').status).toBe(
      'failed'
    )
    expect(normalizeDeviceSnapshot({ status: 'partial' }, 'win32').status).toBe(
      'partial'
    )
    expect(normalizeDeviceSnapshot({ status: 'ready' }, 'win32').status).toBe(
      'ready'
    )
    expect(normalizeDeviceSnapshot({ status: 'loading' }, 'win32').status).toBe(
      'loading'
    )
  })

  it('updatedAt 正常时生成时间标签，非正数回退为 null', () => {
    const ms = new Date(2026, 0, 5, 9, 57, 40).getTime()
    const snapshot = normalizeDeviceSnapshot(
      { status: 'ready', updatedAt: ms },
      'win32'
    )
    expect(snapshot.updatedAt).toBe(ms)
    expect(snapshot.updatedAtLabel).toBe('09:57:40')
    expect(snapshot.updatedAtLabel).toBe(formatClockTime(ms))
    expect(
      normalizeDeviceSnapshot({ updatedAt: 0 }, 'win32').updatedAt
    ).toBeNull()
    expect(
      normalizeDeviceSnapshot({ updatedAt: -1 }, 'win32').updatedAtLabel
    ).toBeNull()
    expect(
      normalizeDeviceSnapshot({ updatedAt: 'now' }, 'win32').updatedAt
    ).toBeNull()
  })

  it('hiddenDeviceCount 仅接受非负有限数并取整', () => {
    expect(
      normalizeDeviceSnapshot({ hiddenDeviceCount: 12 }, 'win32')
        .hiddenDeviceCount
    ).toBe(12)
    expect(
      normalizeDeviceSnapshot({ hiddenDeviceCount: 12.7 }, 'win32')
        .hiddenDeviceCount
    ).toBe(12)
    expect(
      normalizeDeviceSnapshot({ hiddenDeviceCount: -1 }, 'win32')
        .hiddenDeviceCount
    ).toBe(0)
    expect(
      normalizeDeviceSnapshot({ hiddenDeviceCount: Number.NaN }, 'win32')
        .hiddenDeviceCount
    ).toBe(0)
    expect(
      normalizeDeviceSnapshot({ hiddenDeviceCount: '12' }, 'win32')
        .hiddenDeviceCount
    ).toBe(0)
  })

  it('platform 优先取原始数据中的非空字符串', () => {
    expect(
      normalizeDeviceSnapshot({ platform: 'linux' }, 'win32').platform
    ).toBe('linux')
    expect(normalizeDeviceSnapshot({ platform: '' }, 'win32').platform).toBe(
      'win32'
    )
  })

  it('任何输入都不抛异常', () => {
    const inputs: unknown[] = [
      null,
      undefined,
      'bad',
      42,
      [],
      { system: Symbol('x') },
      { hardware: { cpu: [] } },
      { disks: [null, 1, 'x'] },
      { peripherals: [null, 1, 'x'] }
    ]
    for (const raw of inputs) {
      expect(() => normalizeDeviceSnapshot(raw, 'win32')).not.toThrow()
    }
  })
})

describe('DEVICE_CHANNELS', () => {
  it('仅保留读取与事件通道且以 devices: 开头', () => {
    const values = Object.values(DEVICE_CHANNELS)
    expect(values.length).toBe(3)
    for (const value of values) {
      expect(value.startsWith('devices:')).toBe(true)
    }
    expect(new Set(values).size).toBe(values.length)
  })
})

describe('formatDeviceUpdatedLabel', () => {
  it('空或非有限数返回 null，否则为 HH:mm:ss', () => {
    expect(formatDeviceUpdatedLabel(null)).toBeNull()
    expect(formatDeviceUpdatedLabel(Number.NaN)).toBeNull()
    expect(
      formatDeviceUpdatedLabel(new Date(2026, 0, 5, 9, 57, 40).getTime())
    ).toBe('09:57:40')
  })
})
