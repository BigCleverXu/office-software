import { describe, expect, it } from 'vitest'
import {
  DEFAULT_DESKMATE_QUALITY,
  DESKMATE_MAX_PAIRED_DEVICES,
  DESKMATE_MAX_VIEWERS,
  DESKMATE_PORT_END,
  DESKMATE_PORT_START,
  DESKMATE_QUALITY_LADDER,
  DESKMATE_QUALITY_OPTIONS,
  describeViewerName,
  formatBitrate,
  isPrivateAddress,
  normalizeDeskMateQuality
} from '../../src/shared/deskmate'

describe('normalizeDeskMateQuality', () => {
  it('合法档位原样返回', () => {
    expect(normalizeDeskMateQuality('auto')).toBe('auto')
    expect(normalizeDeskMateQuality('high')).toBe('high')
    expect(normalizeDeskMateQuality('balanced')).toBe('balanced')
    expect(normalizeDeskMateQuality('saver')).toBe('saver')
  })

  it('非法值与 null 回退到自动', () => {
    expect(normalizeDeskMateQuality('ultra')).toBe(DEFAULT_DESKMATE_QUALITY)
    expect(normalizeDeskMateQuality('')).toBe(DEFAULT_DESKMATE_QUALITY)
    expect(normalizeDeskMateQuality(null)).toBe(DEFAULT_DESKMATE_QUALITY)
    expect(normalizeDeskMateQuality(undefined)).toBe(DEFAULT_DESKMATE_QUALITY)
    expect(normalizeDeskMateQuality(1080)).toBe(DEFAULT_DESKMATE_QUALITY)
  })
})

describe('describeViewerName', () => {
  it('识别 iPad 上的 Safari', () => {
    const userAgent =
      'Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1'

    expect(describeViewerName(userAgent)).toBe('iPad · Safari')
  })

  it('识别 Android 平板上的 Chrome', () => {
    const userAgent =
      'Mozilla/5.0 (Linux; Android 13; SM-X700) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36'

    expect(describeViewerName(userAgent)).toBe('Android 平板 · Chrome')
  })

  it('Edge 优先于 Chrome，Windows 优先识别', () => {
    const userAgent =
      'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36 Edg/119.0.0.0'

    expect(describeViewerName(userAgent)).toBe('Windows · Edge')
  })

  it('识别 Mac 上的 Safari', () => {
    const userAgent =
      'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15'

    expect(describeViewerName(userAgent)).toBe('Mac · Safari')
  })

  it('空串返回未知设备', () => {
    expect(describeViewerName('')).toBe('未知设备')
    expect(describeViewerName('   ')).toBe('未知设备')
  })
})

describe('formatBitrate', () => {
  it('按量级选择单位并保留一位小数', () => {
    expect(formatBitrate(8_000_000)).toBe('8.0 Mbps')
    expect(formatBitrate(2_500_000)).toBe('2.5 Mbps')
    expect(formatBitrate(1_200_000)).toBe('1.2 Mbps')
    expect(formatBitrate(1200)).toBe('1.2 Kbps')
    expect(formatBitrate(999)).toBe('999 bps')
  })

  it('零、负数与非法值返回 0 bps', () => {
    expect(formatBitrate(0)).toBe('0 bps')
    expect(formatBitrate(-1)).toBe('0 bps')
    expect(formatBitrate(Number.NaN)).toBe('0 bps')
    expect(formatBitrate(Number.POSITIVE_INFINITY)).toBe('0 bps')
  })
})

describe('isPrivateAddress', () => {
  it('局域网与回环地址为 true', () => {
    expect(isPrivateAddress('192.168.1.5')).toBe(true)
    expect(isPrivateAddress('10.0.0.2')).toBe(true)
    expect(isPrivateAddress('172.16.3.4')).toBe(true)
    expect(isPrivateAddress('127.0.0.1')).toBe(true)
  })

  it('公网、越界 172 段、链路本地与非法字符串为 false', () => {
    expect(isPrivateAddress('8.8.8.8')).toBe(false)
    expect(isPrivateAddress('172.32.0.1')).toBe(false)
    expect(isPrivateAddress('169.254.1.1')).toBe(false)
    expect(isPrivateAddress('abc')).toBe(false)
    expect(isPrivateAddress('')).toBe(false)
  })
})

describe('画质阶梯与常量', () => {
  it('阶梯从高到低，首项 1080p / 码率最高，末项 540p20', () => {
    expect(DESKMATE_QUALITY_LADDER.length).toBeGreaterThan(1)
    const first = DESKMATE_QUALITY_LADDER[0]
    const last = DESKMATE_QUALITY_LADDER[DESKMATE_QUALITY_LADDER.length - 1]

    expect(first.height).toBe(1080)
    const descends = DESKMATE_QUALITY_LADDER.every(
      (step) => step.bitrate <= first.bitrate
    )

    expect(descends).toBe(true)
    expect(last.height).toBe(540)
    expect(last.fps).toBe(20)
  })

  it('端口区间与上限常量正确', () => {
    expect(DESKMATE_PORT_START).toBe(47820)
    expect(DESKMATE_PORT_END).toBe(47829)
    expect(DESKMATE_PORT_END).toBeGreaterThan(DESKMATE_PORT_START)
    expect(DESKMATE_MAX_VIEWERS).toBe(4)
    expect(DESKMATE_MAX_PAIRED_DEVICES).toBe(8)
  })

  it('画质选项覆盖四档且文案非空', () => {
    expect(DESKMATE_QUALITY_OPTIONS.map((option) => option.value)).toEqual([
      'auto',
      'saver',
      'balanced',
      'high'
    ])
    for (const option of DESKMATE_QUALITY_OPTIONS) {
      expect(option.label.trim()).not.toBe('')
      expect(option.description.trim()).not.toBe('')
    }
    expect(DESKMATE_QUALITY_OPTIONS.map((option) => option.label)).toEqual([
      '自动',
      '流畅',
      '均衡',
      '高清'
    ])
  })
})
