import { describe, expect, it } from 'vitest'
import { truncatePathMiddle } from '../../../src/renderer/src/lib/file-format'

/** 示例中的超长 Windows 目录路径 */
const LONG_WINDOWS_PATH =
  'D:\\tencent\\wxmsg\\xwechat_files\\wxid_ifurslczikgj22_4b36\\msg\\attach\\25d915f6bfc1a59281d8b2139bf19039\\2022-02\\Rec\\6e41f6335feb756\\F1'

/** 示例中的超长 POSIX 目录路径 */
const LONG_POSIX_PATH =
  '/Users/demo/Library/Application Support/demo/app/cache/data/very/deep/workspace/folder/report.txt'

describe('truncatePathMiddle', () => {
  it('短路径与空串原样返回', () => {
    expect(truncatePathMiddle('')).toBe('')
    expect(truncatePathMiddle('D:\\a\\b.txt')).toBe('D:\\a\\b.txt')
    expect(truncatePathMiddle('/Users/demo/a.txt')).toBe('/Users/demo/a.txt')
  })

  it('超长 Windows 路径保留盘符与末尾目录', () => {
    const result = truncatePathMiddle(LONG_WINDOWS_PATH)

    // 只出现一次省略号
    expect(result.split('…').length).toBe(2)
    // 保留盘符
    expect(result.startsWith('D:\\')).toBe(true)
    // 末尾两段目录（含文件名）保留
    expect(result.endsWith('Rec\\6e41f6335feb756\\F1')).toBe(true)
    // 长度受限
    expect(result.length).toBeLessThanOrEqual(64)
    // 不悬空分隔符，也不出现连续分隔符
    expect(result.endsWith('\\')).toBe(false)
    expect(result.includes('\\\\')).toBe(false)
    // 省略号两侧各自只有一个分隔符
    expect(result).toContain('\\…\\')
  })

  it('超长 POSIX 路径保留根与末尾目录', () => {
    const result = truncatePathMiddle(LONG_POSIX_PATH)

    expect(result.split('…').length).toBe(2)
    expect(result.startsWith('/')).toBe(true)
    expect(result.endsWith('folder/report.txt')).toBe(true)
    expect(result.length).toBeLessThanOrEqual(64)
    expect(result.endsWith('/')).toBe(false)
    expect(result.includes('//')).toBe(false)
    expect(result).toContain('/…/')
  })

  it('无分隔符的超长文件名退化为首尾切片', () => {
    const result = truncatePathMiddle('a'.repeat(200))

    expect(result.split('…').length).toBe(2)
    expect(result.length).toBeLessThanOrEqual(64)
    // 除省略号外全部是文件名内容，且首尾都有保留
    expect(result.replace('…', '')).toMatch(/^a+$/)
    expect(result.startsWith('a')).toBe(true)
    expect(result.endsWith('a')).toBe(true)
  })

  it('自定义较小 maxLength 仍不悬空分隔符且长度受限', () => {
    const result = truncatePathMiddle(LONG_WINDOWS_PATH, 30)

    expect(result.split('…').length).toBe(2)
    expect(result.startsWith('D:\\')).toBe(true)
    expect(result.endsWith('F1')).toBe(true)
    expect(result.length).toBeLessThanOrEqual(30)
    expect(result.endsWith('\\')).toBe(false)
    expect(result.includes('\\\\')).toBe(false)
    expect(result).toContain('\\…\\')
  })
})
