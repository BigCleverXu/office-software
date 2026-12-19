import { describe, expect, it } from 'vitest'
import {
  ACTION_ERROR,
  messageFromError
} from '../../../src/renderer/src/lib/errors'

describe('messageFromError', () => {
  it('兜底文案固定', () => {
    expect(ACTION_ERROR).toBe('操作失败，请重试')
  })

  it('非空字符串原样返回', () => {
    expect(messageFromError('后端返回的错误')).toBe('后端返回的错误')
  })

  it('Error.message 原样返回', () => {
    expect(messageFromError(new Error('网络错误'))).toBe('网络错误')
  })

  it('空字符串与纯空白回退到兜底文案', () => {
    expect(messageFromError('')).toBe(ACTION_ERROR)
    expect(messageFromError('   ')).toBe(ACTION_ERROR)
    expect(messageFromError(new Error('   '))).toBe(ACTION_ERROR)
  })

  it('非 Error 对象回退到兜底文案', () => {
    expect(messageFromError(null)).toBe(ACTION_ERROR)
    expect(messageFromError(undefined)).toBe(ACTION_ERROR)
    expect(messageFromError(123)).toBe(ACTION_ERROR)
    expect(messageFromError({ message: 'x' })).toBe(ACTION_ERROR)
  })
})
