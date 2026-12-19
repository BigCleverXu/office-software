import { describe, expect, it } from 'vitest'
import {
  asBoolean,
  asNonNegativeInteger,
  asNonNegativeNumber,
  asNullableString,
  asPercent,
  asString
} from '../../src/shared/coerce'

describe('coerce', () => {
  describe('asString', () => {
    it('字符串原样返回', () => {
      expect(asString('abc')).toBe('abc')
      expect(asString('')).toBe('')
    })

    it('非字符串回退为默认值', () => {
      expect(asString(123)).toBe('')
      expect(asString(null)).toBe('')
      expect(asString(undefined, 'fallback')).toBe('fallback')
    })
  })

  describe('asNullableString', () => {
    it('字符串原样返回', () => {
      expect(asNullableString('abc')).toBe('abc')
      expect(asNullableString('')).toBe('')
    })

    it('非字符串返回 null', () => {
      expect(asNullableString(123)).toBeNull()
      expect(asNullableString(null)).toBeNull()
      expect(asNullableString(undefined)).toBeNull()
    })
  })

  describe('asBoolean', () => {
    it('布尔原样返回', () => {
      expect(asBoolean(true)).toBe(true)
      expect(asBoolean(false)).toBe(false)
    })

    it('非布尔返回 false', () => {
      expect(asBoolean('true')).toBe(false)
      expect(asBoolean(1)).toBe(false)
      expect(asBoolean(null)).toBe(false)
    })
  })

  describe('asNonNegativeNumber', () => {
    it('非负有限数原样返回', () => {
      expect(asNonNegativeNumber(0)).toBe(0)
      expect(asNonNegativeNumber(12.5)).toBe(12.5)
    })

    it('负数与非有限数返回 null', () => {
      expect(asNonNegativeNumber(-1)).toBeNull()
      expect(asNonNegativeNumber(Number.NaN)).toBeNull()
      expect(asNonNegativeNumber(Number.POSITIVE_INFINITY)).toBeNull()
      expect(asNonNegativeNumber('1')).toBeNull()
    })
  })

  describe('asNonNegativeInteger', () => {
    it('向下取整', () => {
      expect(asNonNegativeInteger(12.9)).toBe(12)
      expect(asNonNegativeInteger(0)).toBe(0)
    })

    it('负数与非有限数返回 null', () => {
      expect(asNonNegativeInteger(-1)).toBeNull()
      expect(asNonNegativeInteger(Number.NaN)).toBeNull()
    })
  })

  describe('asPercent', () => {
    it('0–100 原样返回', () => {
      expect(asPercent(0)).toBe(0)
      expect(asPercent(50)).toBe(50)
      expect(asPercent(100)).toBe(100)
    })

    it('超过 100 截断，非法值回退 0', () => {
      expect(asPercent(150)).toBe(100)
      expect(asPercent(-1)).toBe(0)
      expect(asPercent(Number.NaN)).toBe(0)
      expect(asPercent('50')).toBe(0)
    })
  })
})
