import { describe, expect, it } from 'vitest'
import {
  CONVERT_CATEGORY_ORDER,
  DEFAULT_CONVERT_SETTINGS,
  EMPTY_CONVERT_STATE,
  defaultTargetId,
  downloadSourceHint,
  downloadSourceLabel,
  engineInstallPhaseLabel,
  engineSourceLabel,
  fileBaseName,
  formatCategoryLabel,
  formatEta,
  formatFileSize,
  formatSpeed,
  groupTargetChecks,
  installPercent,
  isEngineAvailable,
  pickTargetFormats,
  progressPercent,
  progressSourceLabel,
  statusLabel,
  summarizeJob
} from '../../../src/shared/convert'
import type {
  ConvertCategory,
  ConvertEngine,
  ConvertFormat,
  ConvertItem,
  ConvertJob,
  ConvertState,
  ConvertStatus,
  ConvertTargetCheck,
  EngineInstallProgress
} from '../../../src/shared/convert'

/** 构造测试用格式 */
function makeFormat(
  id: string,
  category: ConvertCategory,
  engineIds: string[],
  writable = true
): ConvertFormat {
  return {
    id,
    displayName: id.toUpperCase(),
    category,
    extensions: [id],
    writable,
    engineIds
  }
}

/** 构造测试用任务条目 */
function makeItem(id: string, status: ConvertStatus): ConvertItem {
  return {
    id,
    sourcePath: `/tmp/${id}.png`,
    sourceName: `${id}.png`,
    fromFormat: 'png',
    status,
    progress: 0,
    outputPath: null,
    error: null
  }
}

/** 内置引擎可用、FFmpeg 可用、LibreOffice 不可用 */
const ENGINES: ConvertEngine[] = [
  {
    id: 'native',
    displayName: '内置图片引擎',
    available: true,
    version: null,
    reason: null
  },
  {
    id: 'ffmpeg',
    displayName: 'FFmpeg',
    available: true,
    version: '6.0',
    reason: null
  },
  {
    id: 'soffice',
    displayName: 'LibreOffice',
    available: false,
    version: null,
    reason: '需安装 LibreOffice'
  }
]

/** 覆盖可写 / 不可写、引擎可用 / 不可用、类别乱序的格式目录 */
const STATE: ConvertState = {
  engines: ENGINES,
  formats: [
    makeFormat('7z', 'other', ['native']),
    makeFormat('pdf', 'pdf', ['magick']),
    makeFormat('docx', 'document', ['soffice']),
    makeFormat('png', 'image', ['native'], false),
    makeFormat('mp3', 'audio', ['ffmpeg']),
    makeFormat('jpg', 'image', ['native']),
    makeFormat('mp4', 'video', ['ffmpeg'])
  ],
  settings: { ...DEFAULT_CONVERT_SETTINGS },
  jobs: []
}

describe('convert 文案', () => {
  it('类别文案覆盖全部类别', () => {
    expect(formatCategoryLabel('image')).toBe('图片')
    expect(formatCategoryLabel('audio')).toBe('音频')
    expect(formatCategoryLabel('video')).toBe('视频')
    expect(formatCategoryLabel('document')).toBe('文档')
    expect(formatCategoryLabel('pdf')).toBe('PDF')
    expect(formatCategoryLabel('other')).toBe('其他')
  })

  it('状态文案覆盖全部状态', () => {
    expect(statusLabel('queued')).toBe('排队中')
    expect(statusLabel('running')).toBe('转换中')
    expect(statusLabel('done')).toBe('已完成')
    expect(statusLabel('failed')).toBe('失败')
    expect(statusLabel('cancelled')).toBe('已取消')
  })
})

describe('progressPercent', () => {
  it('小于 0 截断为 0', () => {
    expect(progressPercent(-1)).toBe(0)
  })

  it('中间值四舍五入', () => {
    expect(progressPercent(0.456)).toBe(46)
  })

  it('大于 1 截断为 100', () => {
    expect(progressPercent(2)).toBe(100)
  })

  it('边界与非法值', () => {
    expect(progressPercent(0)).toBe(0)
    expect(progressPercent(1)).toBe(100)
    expect(progressPercent(Number.NaN)).toBe(0)
  })
})

describe('fileBaseName', () => {
  it('POSIX 路径取最后一段', () => {
    expect(fileBaseName('/a/b/c.png')).toBe('c.png')
  })

  it('Windows 路径取最后一段', () => {
    expect(fileBaseName('C:\\x\\y.jpg')).toBe('y.jpg')
  })

  it('纯文件名原样返回', () => {
    expect(fileBaseName('plain.txt')).toBe('plain.txt')
  })
})

describe('summarizeJob', () => {
  it('统计完成 / 失败 / 运行中数量', () => {
    const job: ConvertJob = {
      id: 'job-1',
      targetFormat: 'jpg',
      createdAt: 1,
      items: [
        makeItem('a', 'done'),
        makeItem('b', 'failed'),
        makeItem('c', 'running'),
        makeItem('d', 'queued'),
        makeItem('e', 'cancelled'),
        makeItem('f', 'done')
      ]
    }

    expect(summarizeJob(job)).toEqual({
      total: 6,
      done: 2,
      failed: 1,
      running: 1
    })
  })

  it('空任务全为 0', () => {
    const job: ConvertJob = {
      id: 'job-2',
      targetFormat: 'jpg',
      createdAt: 2,
      items: []
    }

    expect(summarizeJob(job)).toEqual({
      total: 0,
      done: 0,
      failed: 0,
      running: 0
    })
  })
})

describe('pickTargetFormats', () => {
  it('过滤不可写格式与无可用引擎的格式，并按类别排序', () => {
    const ids = pickTargetFormats(STATE, ['png']).map((format) => format.id)

    expect(ids).toEqual(['jpg', 'mp4', 'mp3', '7z'])
    expect(ids).not.toContain('png')
    expect(ids).not.toContain('docx')
    expect(ids).not.toContain('pdf')
  })

  it('类别顺序固定为图片 → 视频 → 音频 → 文档 → PDF → 其他', () => {
    expect(CONVERT_CATEGORY_ORDER).toEqual([
      'image',
      'video',
      'audio',
      'document',
      'pdf',
      'other'
    ])
  })

  it('无文件时同样返回全部可用目标', () => {
    expect(pickTargetFormats(STATE, []).map((format) => format.id)).toEqual([
      'jpg',
      'mp4',
      'mp3',
      '7z'
    ])
  })

  it('没有可用引擎时返回空列表', () => {
    const state: ConvertState = {
      ...STATE,
      engines: ENGINES.map((engine) => ({ ...engine, available: false }))
    }

    expect(pickTargetFormats(state, ['png'])).toEqual([])
  })
})

describe('isEngineAvailable', () => {
  it('可用引擎返回 true', () => {
    expect(isEngineAvailable(STATE, 'ffmpeg')).toBe(true)
  })

  it('不可用或未知引擎返回 false', () => {
    expect(isEngineAvailable(STATE, 'soffice')).toBe(false)
    expect(isEngineAvailable(STATE, 'magick')).toBe(false)
  })
})

describe('默认状态', () => {
  it('默认设置为源目录、无自定义目录、质量 90、自动下载源', () => {
    expect(DEFAULT_CONVERT_SETTINGS).toEqual({
      outputMode: 'source',
      outputDir: null,
      imageQuality: 90,
      downloadSource: 'auto'
    })
  })

  it('空状态不含引擎、格式与任务', () => {
    expect(EMPTY_CONVERT_STATE).toEqual({
      engines: [],
      formats: [],
      settings: {
        outputMode: 'source',
        outputDir: null,
        imageQuality: 90,
        downloadSource: 'auto'
      },
      jobs: []
    })
  })
})

/** 构造安装进度载荷，未指定字段取默认值 */
function makeProgress(
  patch: Partial<EngineInstallProgress> = {}
): EngineInstallProgress {
  return {
    engineId: 'ffmpeg',
    phase: 'downloading',
    receivedBytes: 0,
    totalBytes: 0,
    percent: null,
    bytesPerSecond: null,
    etaSeconds: null,
    error: null,
    source: null,
    sourceLabel: null,
    attempt: 0,
    ...patch
  }
}

describe('引擎来源与安装阶段文案', () => {
  it('来源文案覆盖全部来源', () => {
    expect(engineSourceLabel('builtin')).toBe('内置')
    expect(engineSourceLabel('managed')).toBe('应用内安装')
    expect(engineSourceLabel('system')).toBe('系统安装')
    expect(engineSourceLabel('missing')).toBe('未安装')
  })

  it('阶段文案覆盖全部阶段', () => {
    expect(engineInstallPhaseLabel('downloading')).toBe('下载中')
    expect(engineInstallPhaseLabel('verifying')).toBe('校验中')
    expect(engineInstallPhaseLabel('extracting')).toBe('解压中')
    expect(engineInstallPhaseLabel('installing')).toBe('安装中')
    expect(engineInstallPhaseLabel('done')).toBe('已完成')
    expect(engineInstallPhaseLabel('failed')).toBe('失败')
    expect(engineInstallPhaseLabel('cancelled')).toBe('已取消')
  })
})

describe('下载源文案', () => {
  it('下载源名称覆盖三种取值', () => {
    expect(downloadSourceLabel('auto')).toBe('自动')
    expect(downloadSourceLabel('official')).toBe('官方源')
    expect(downloadSourceLabel('mirror')).toBe('国内镜像')
  })

  it('下载源说明覆盖三种取值', () => {
    expect(downloadSourceHint('auto')).toBe('优先国内镜像，失败回退官方')
    expect(downloadSourceHint('official')).toBe('仅使用官方地址')
    expect(downloadSourceHint('mirror')).toBe('优先国内镜像')
  })
})

describe('progressSourceLabel', () => {
  it('优先使用后端给出的 sourceLabel', () => {
    expect(
      progressSourceLabel(
        makeProgress({ source: 'mirror', sourceLabel: '清华镜像' })
      )
    ).toBe('清华镜像')
  })

  it('缺少 sourceLabel 时按 source 回退', () => {
    expect(progressSourceLabel(makeProgress({ source: 'official' }))).toBe(
      '官方源'
    )
    expect(progressSourceLabel(makeProgress({ source: 'mirror' }))).toBe(
      '国内加速'
    )
  })

  it('来源未知时返回 null', () => {
    expect(progressSourceLabel(makeProgress())).toBeNull()
    expect(
      progressSourceLabel(makeProgress({ source: null, sourceLabel: '  ' }))
    ).toBeNull()
  })
})

describe('formatFileSize', () => {
  it('null 与非法值显示 --', () => {
    expect(formatFileSize(null)).toBe('--')
    expect(formatFileSize(Number.NaN)).toBe('--')
    expect(formatFileSize(-1)).toBe('--')
  })

  it('小于 1KB 显示整数字节', () => {
    expect(formatFileSize(0)).toBe('0 B')
    expect(formatFileSize(512)).toBe('512 B')
    expect(formatFileSize(1023)).toBe('1023 B')
  })

  it('KB / MB / GB 保留 1 位小数', () => {
    expect(formatFileSize(1536)).toBe('1.5 KB')
    expect(formatFileSize(45.5 * 1024 * 1024)).toBe('45.5 MB')
    expect(formatFileSize(3 * 1024 ** 3)).toBe('3.0 GB')
  })

  it('超过 GB 仍以 GB 显示', () => {
    expect(formatFileSize(1024 ** 4)).toBe('1024.0 GB')
  })
})

describe('formatSpeed', () => {
  it('null 与非法值显示 --', () => {
    expect(formatSpeed(null)).toBe('--')
    expect(formatSpeed(Number.NaN)).toBe('--')
    expect(formatSpeed(-1)).toBe('--')
  })

  it('带 /s 后缀并复用体积格式', () => {
    expect(formatSpeed(0)).toBe('0 B/s')
    expect(formatSpeed(512)).toBe('512 B/s')
    expect(formatSpeed(3.4 * 1024 * 1024)).toBe('3.4 MB/s')
  })
})

describe('formatEta', () => {
  it('未知剩余时间显示计算中', () => {
    expect(formatEta(null)).toBe('剩余时间计算中')
    expect(formatEta(Number.NaN)).toBe('剩余时间计算中')
    expect(formatEta(-1)).toBe('剩余时间计算中')
  })

  it('不足 1 分钟按秒显示', () => {
    expect(formatEta(0)).toBe('剩余 0 秒')
    expect(formatEta(10)).toBe('剩余 10 秒')
    expect(formatEta(59)).toBe('剩余 59 秒')
  })

  it('分钟级省略为 0 的秒', () => {
    expect(formatEta(60)).toBe('剩余 1 分')
    expect(formatEta(80)).toBe('剩余 1 分 20 秒')
    expect(formatEta(3599)).toBe('剩余 59 分 59 秒')
  })

  it('小时级省略秒且按需省略分钟', () => {
    expect(formatEta(3600)).toBe('剩余 1 小时')
    expect(formatEta(3720)).toBe('剩余 1 小时 2 分')
    expect(formatEta(7325)).toBe('剩余 2 小时 2 分')
  })
})

describe('installPercent', () => {
  it('优先使用 percent 并取整', () => {
    expect(
      installPercent(
        makeProgress({ percent: 42.6, receivedBytes: 1, totalBytes: 10 })
      )
    ).toBe(43)
  })

  it('缺少 percent 时按字节回退', () => {
    expect(
      installPercent(
        makeProgress({ percent: null, receivedBytes: 512, totalBytes: 2048 })
      )
    ).toBe(25)
  })

  it('总大小未知返回 null', () => {
    expect(
      installPercent(makeProgress({ percent: null, receivedBytes: 512 }))
    ).toBeNull()
    expect(
      installPercent(
        makeProgress({ percent: null, receivedBytes: 512, totalBytes: 0 })
      )
    ).toBeNull()
  })

  it('超出范围 clamp 到 0..100', () => {
    expect(installPercent(makeProgress({ percent: 130 }))).toBe(100)
    expect(installPercent(makeProgress({ percent: -5 }))).toBe(0)
    expect(
      installPercent(
        makeProgress({ percent: null, receivedBytes: 5000, totalBytes: 2048 })
      )
    ).toBe(100)
  })
})

/** 目标检查用的格式目录：含不可写格式与乱序类别 */
const TARGET_FORMATS: ConvertFormat[] = [
  makeFormat('docx', 'document', ['soffice']),
  makeFormat('pdf', 'pdf', ['soffice']),
  makeFormat('jpg', 'image', ['native']),
  makeFormat('png', 'image', ['native'], false),
  makeFormat('mp4', 'video', ['ffmpeg'])
]

/** 后端返回的检查结果：pdf 缺失，docx 不可用 */
const TARGET_CHECKS: ConvertTargetCheck[] = [
  { formatId: 'jpg', supported: true, reason: null },
  { formatId: 'mp4', supported: true, reason: null },
  { formatId: 'docx', supported: false, reason: '需安装 LibreOffice' }
]

describe('groupTargetChecks', () => {
  it('按类别顺序分组并跳过无格式的类别', () => {
    const groups = groupTargetChecks(TARGET_CHECKS, TARGET_FORMATS)

    expect(groups.map((group) => group.category)).toEqual([
      'image',
      'video',
      'document',
      'pdf'
    ])
    expect(groups.map((group) => group.label)).toEqual([
      '图片',
      '视频',
      '文档',
      'PDF'
    ])
  })

  it('只保留可写格式，不可写格式不出现', () => {
    const groups = groupTargetChecks(TARGET_CHECKS, TARGET_FORMATS)
    const imageGroup = groups[0]

    expect(imageGroup.items.map((item) => item.format.id)).toEqual(['jpg'])
  })

  it('不可用格式保留后端原因', () => {
    const groups = groupTargetChecks(TARGET_CHECKS, TARGET_FORMATS)
    const documentGroup = groups[2]

    expect(documentGroup.items[0]).toMatchObject({
      supported: false,
      reason: '需安装 LibreOffice'
    })
  })

  it('缺失检查结果的格式视为不可用', () => {
    const groups = groupTargetChecks(TARGET_CHECKS, TARGET_FORMATS)
    const pdfGroup = groups[3]

    expect(pdfGroup.items[0]).toMatchObject({
      supported: false,
      reason: '暂不可用'
    })
  })

  it('无格式时返回空数组', () => {
    expect(groupTargetChecks(TARGET_CHECKS, [])).toEqual([])
  })
})

describe('defaultTargetId', () => {
  it('返回第一个可用格式', () => {
    expect(defaultTargetId(TARGET_CHECKS, TARGET_FORMATS)).toBe('jpg')
  })

  it('全部不可用或缺失检查时返回 null', () => {
    expect(defaultTargetId([], TARGET_FORMATS)).toBeNull()
    expect(
      defaultTargetId(
        TARGET_CHECKS.map((check) => ({ ...check, supported: false })),
        TARGET_FORMATS
      )
    ).toBeNull()
  })
})
