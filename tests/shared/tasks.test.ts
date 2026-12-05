import { describe, expect, it } from 'vitest'
import {
  PROCESS_ROW_HEIGHT,
  PROCESS_VIEW_MODES,
  TASK_REFRESH_INTERVAL_MS,
  TASK_STATUS_COLORS,
  TASK_STATUS_LABELS,
  buildProcessTree,
  filterProcesses,
  flattenProcessTree,
  formatBytes,
  formatRate,
  formatUptime,
  groupProcessesByApp,
  normalizeSystemMetrics,
  normalizeTaskSnapshot,
  processStatusLabel,
  sortProcesses,
  statusLabel
} from '../../src/shared/tasks'
import type { ProcessInfo } from '../../src/shared/tasks'
import {
  appIconKey,
  missingIconRequests
} from '../../src/renderer/src/composables/useAppIcons'

function makeProcess(overrides: Partial<ProcessInfo> = {}): ProcessInfo {
  return {
    pid: 100,
    parentPid: null,
    name: 'proc',
    exe: null,
    command: null,
    user: 'tester',
    status: 'run',
    cpuPercent: 0,
    memoryBytes: 0,
    virtualMemoryBytes: 0,
    diskReadBytesPerSec: 0,
    diskWriteBytesPerSec: 0,
    startTime: 1_000,
    runTimeSecs: 60,
    ...overrides
  }
}

describe('常量', () => {
  it('刷新间隔与行高固定', () => {
    expect(TASK_REFRESH_INTERVAL_MS).toBe(2000)
    expect(PROCESS_ROW_HEIGHT).toBe(36)
  })

  it('视图模式为列表 / 按应用 / 进程树', () => {
    expect(PROCESS_VIEW_MODES.map((mode) => mode.value)).toEqual([
      'list',
      'app',
      'tree'
    ])
  })

  it('四种任务状态均有中文标签与颜色', () => {
    const statuses = ['loading', 'ready', 'partial', 'failed'] as const
    for (const status of statuses) {
      expect(TASK_STATUS_LABELS[status].length).toBeGreaterThan(0)
      expect(TASK_STATUS_COLORS[status].length).toBeGreaterThan(0)
    }
  })
})

describe('statusLabel / processStatusLabel', () => {
  it('任务状态映射为中文，非法值回退未知', () => {
    expect(statusLabel('loading')).toBe('加载中')
    expect(statusLabel('ready')).toBe('已就绪')
    expect(statusLabel('partial')).toBe('部分可用')
    expect(statusLabel('failed')).toBe('读取失败')
    expect(statusLabel('bogus')).toBe('未知')
  })

  it('进程状态兼容小写与 sysinfo 常见值', () => {
    expect(processStatusLabel('Run')).toBe('运行中')
    expect(processStatusLabel('sleep')).toBe('休眠')
    expect(processStatusLabel('Zombie')).toBe('僵尸')
    expect(processStatusLabel('')).toBe('未知')
    expect(processStatusLabel('Custom')).toBe('Custom')
  })
})

describe('normalizeTaskSnapshot', () => {
  it('非对象输入回退为空快照并标记失败', () => {
    const snapshot = normalizeTaskSnapshot(undefined, 'darwin')
    expect(snapshot.platform).toBe('darwin')
    expect(snapshot.status).toBe('failed')
    expect(snapshot.metrics).toBeNull()
    expect(snapshot.processes).toEqual([])
    expect(snapshot.processCount).toBe(0)
    expect(snapshot.warnings).toEqual([])
    expect(snapshot.updatedAt).toBeNull()
    expect(snapshot.updatedAtLabel).toBeNull()

    expect(normalizeTaskSnapshot([], 'darwin').status).toBe('failed')
  })

  it('逐字段校验并过滤非法数组元素', () => {
    const snapshot = normalizeTaskSnapshot(
      {
        platform: 'win32',
        supported: 'yes',
        status: 'bogus',
        updatedAt: -5,
        metrics: 'bad',
        processes: [null, { pid: 'x' }, { pid: 2 }],
        processCount: -3,
        warnings: ['权限不足', 42, null]
      },
      'darwin'
    )
    expect(snapshot.platform).toBe('win32')
    expect(snapshot.supported).toBe(false)
    expect(snapshot.status).toBe('failed')
    expect(snapshot.updatedAt).toBeNull()
    expect(snapshot.updatedAtLabel).toBeNull()
    expect(snapshot.metrics).toBeNull()
    expect(snapshot.processes).toHaveLength(1)
    expect(snapshot.processes[0].pid).toBe(2)
    expect(snapshot.processes[0].name).toBe('未知进程')
    expect(snapshot.processCount).toBe(1)
    expect(snapshot.warnings).toEqual(['权限不足'])
  })

  it('合法快照保留更新时间并补全标签，进程字段归一化', () => {
    const updatedAt = new Date(2024, 0, 1, 9, 5, 7).getTime()
    const snapshot = normalizeTaskSnapshot({
      platform: 'darwin',
      supported: true,
      status: 'ready',
      updatedAt,
      processCount: 1,
      warnings: [],
      processes: [
        {
          pid: 12,
          parentPid: 1,
          name: 'demo',
          cpuPercent: 150,
          memoryBytes: -1,
          status: 5,
          startTime: 10.9,
          runTimeSecs: 20.7
        }
      ]
    })
    expect(snapshot.status).toBe('ready')
    expect(snapshot.updatedAt).toBe(updatedAt)
    expect(snapshot.updatedAtLabel).toBe('09:05:07')
    expect(snapshot.processCount).toBe(1)
    const process = snapshot.processes[0]
    expect(process.cpuPercent).toBe(150)
    expect(process.memoryBytes).toBe(0)
    expect(process.status).toBe('unknown')
    expect(process.startTime).toBe(10)
    expect(process.runTimeSecs).toBe(20)
  })
})

describe('normalizeSystemMetrics', () => {
  it('非对象输入返回 null', () => {
    expect(normalizeSystemMetrics(undefined)).toBeNull()
    expect(normalizeSystemMetrics('x')).toBeNull()
    expect(normalizeSystemMetrics([])).toBeNull()
  })

  it('CPU 百分比限制在 0–100，非法负载回退 null', () => {
    const metrics = normalizeSystemMetrics({
      cpu: {
        usagePercent: 150,
        perCore: [
          { index: 0, usagePercent: 42.5, frequencyMhz: 3200 },
          null,
          { index: -1, usagePercent: -3 }
        ],
        frequencyMhz: -1,
        loadAverage: [1, 2]
      }
    })
    expect(metrics).not.toBeNull()
    expect(metrics?.cpu.usagePercent).toBe(100)
    expect(metrics?.cpu.frequencyMhz).toBeNull()
    expect(metrics?.cpu.loadAverage).toBeNull()
    expect(metrics?.cpu.perCore).toHaveLength(2)
    expect(metrics?.cpu.perCore[0].usagePercent).toBe(42.5)
    expect(metrics?.cpu.perCore[1].index).toBe(2)
    expect(metrics?.cpu.perCore[1].usagePercent).toBe(0)
  })

  it('合法负载均值原样保留', () => {
    const metrics = normalizeSystemMetrics({
      cpu: { usagePercent: 10, perCore: [], frequencyMhz: null, loadAverage: [0.5, 1.25, 2] }
    })
    expect(metrics?.cpu.loadAverage).toEqual([0.5, 1.25, 2])
  })

  it('内存使用率缺失时按已用 / 总量推算，交换已用不超过总量', () => {
    const metrics = normalizeSystemMetrics({
      memory: { totalBytes: 100, usedBytes: 25, availableBytes: 75 },
      swap: { totalBytes: 100, usedBytes: 200 }
    })
    expect(metrics?.memory.usagePercent).toBe(25)
    expect(metrics?.swap).toEqual({ totalBytes: 100, usedBytes: 100 })
  })

  it('过滤非法磁盘 / 网络 / GPU 元素并限制范围', () => {
    const metrics = normalizeSystemMetrics({
      disks: [
        { name: 'SSD', mountPoint: '/', totalBytes: 1000 },
        null
      ],
      networks: [null, { interface: 'en0', receivedBytesPerSec: -1 }],
      gpus: [{ name: 'GPU', usagePercent: 130, memoryTotalBytes: -1 }]
    })
    expect(metrics?.disks).toHaveLength(1)
    expect(metrics?.disks[0].mountPoint).toBe('/')
    expect(metrics?.disks[0].fileSystem).toBe('')
    expect(metrics?.networks).toHaveLength(1)
    expect(metrics?.networks[0].receivedBytesPerSec).toBe(0)
    expect(metrics?.gpus).toHaveLength(1)
    expect(metrics?.gpus[0].usagePercent).toBe(100)
    expect(metrics?.gpus[0].memoryTotalBytes).toBeNull()
  })
})

describe('filterProcesses', () => {
  const processes: ProcessInfo[] = [
    makeProcess({
      pid: 100,
      name: 'Google Chrome',
      exe: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    }),
    makeProcess({
      pid: 200,
      name: 'Chrome Helper',
      exe: '/Applications/Google Chrome.app/Frameworks/Helper',
      command: '/Helper --type=renderer'
    }),
    makeProcess({
      pid: 300,
      name: 'Safari',
      exe: '/Applications/Safari.app/Contents/MacOS/Safari'
    })
  ]

  it('匹配名称、PID、路径与命令行且忽略大小写', () => {
    expect(filterProcesses(processes, 'chrome').map((p) => p.pid)).toEqual([
      100, 200
    ])
    expect(filterProcesses(processes, '200').map((p) => p.pid)).toEqual([200])
    expect(filterProcesses(processes, 'RENDERER').map((p) => p.pid)).toEqual([
      200
    ])
    expect(filterProcesses(processes, 'Applications/Safari').map((p) => p.pid)).toEqual([300])
  })

  it('关键词为空返回浅拷贝，无匹配返回空数组', () => {
    const all = filterProcesses(processes, '   ')
    expect(all).toHaveLength(3)
    expect(all).not.toBe(processes)
    expect(filterProcesses(processes, 'zzz')).toEqual([])
  })
})

describe('sortProcesses', () => {
  const processes: ProcessInfo[] = [
    makeProcess({ pid: 1, name: 'beta', cpuPercent: 5, diskReadBytesPerSec: 10 }),
    makeProcess({ pid: 2, name: 'Alpha', cpuPercent: 20, diskWriteBytesPerSec: 5 }),
    makeProcess({ pid: 3, name: 'gamma', cpuPercent: 1, diskReadBytesPerSec: 2 })
  ]

  it('按 CPU 升降序排序且不修改入参', () => {
    const before = processes.map((p) => p.pid)
    expect(sortProcesses(processes, 'cpu', 'desc').map((p) => p.pid)).toEqual([
      2, 1, 3
    ])
    expect(sortProcesses(processes, 'cpu', 'asc').map((p) => p.pid)).toEqual([
      3, 1, 2
    ])
    expect(processes.map((p) => p.pid)).toEqual(before)
  })

  it('名称忽略大小写排序', () => {
    expect(sortProcesses(processes, 'name', 'asc').map((p) => p.name)).toEqual([
      'Alpha',
      'beta',
      'gamma'
    ])
  })

  it('磁盘按读 + 写速率合计排序', () => {
    expect(sortProcesses(processes, 'disk', 'desc').map((p) => p.pid)).toEqual([
      1, 2, 3
    ])
  })

  it('数值相等时按 PID 升序保持稳定', () => {
    const same = [
      makeProcess({ pid: 9, cpuPercent: 0 }),
      makeProcess({ pid: 4, cpuPercent: 0 })
    ]
    expect(sortProcesses(same, 'cpu', 'desc').map((p) => p.pid)).toEqual([4, 9])
  })
})

describe('buildProcessTree / flattenProcessTree', () => {
  const processes: ProcessInfo[] = [
    makeProcess({ pid: 1, name: 'root' }),
    makeProcess({ pid: 2, parentPid: 1 }),
    makeProcess({ pid: 3, parentPid: 2 }),
    makeProcess({ pid: 4, parentPid: 99 })
  ]

  it('挂载子进程并把孤儿进程作为根', () => {
    const roots = buildProcessTree(processes)
    expect(roots.map((node) => node.process.pid)).toEqual([1, 4])
    expect(roots[0].children[0].process.pid).toBe(2)
    expect(roots[0].children[0].children[0].process.pid).toBe(3)
  })

  it('扁平化保留深度，折叠节点隐藏子节点', () => {
    const roots = buildProcessTree(processes)
    const all = flattenProcessTree(roots)
    expect(all.map((row) => [row.process.pid, row.depth])).toEqual([
      [1, 0],
      [2, 1],
      [3, 2],
      [4, 0]
    ])
    const collapsed = flattenProcessTree(roots, new Set([1]))
    expect(collapsed.map((row) => row.process.pid)).toEqual([1, 4])
    expect(collapsed[0].hasChildren).toBe(true)
    expect(collapsed[0].collapsed).toBe(true)
  })

  it('重复 PID 只保留首个', () => {
    const roots = buildProcessTree([
      makeProcess({ pid: 5, name: 'first' }),
      makeProcess({ pid: 5, name: 'second' })
    ])
    expect(roots).toHaveLength(1)
    expect(roots[0].process.name).toBe('first')
  })

  it('父子成环时断开环且不丢失节点', () => {
    const roots = buildProcessTree([
      makeProcess({ pid: 10, parentPid: 11 }),
      makeProcess({ pid: 11, parentPid: 10 })
    ])
    expect(roots).toHaveLength(1)
    expect(flattenProcessTree(roots)).toHaveLength(2)
  })

  it('父进程指向自身时作为根节点', () => {
    const roots = buildProcessTree([makeProcess({ pid: 7, parentPid: 7 })])
    expect(roots).toHaveLength(1)
    expect(roots[0].process.pid).toBe(7)
  })
})

describe('groupProcessesByApp', () => {
  it('按可执行文件名分组并聚合指标，按总内存降序', () => {
    const groups = groupProcessesByApp([
      makeProcess({
        pid: 1,
        name: 'Google Chrome',
        exe: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
        cpuPercent: 10,
        memoryBytes: 100,
        diskReadBytesPerSec: 1
      }),
      makeProcess({
        pid: 2,
        name: 'Google Chrome Helper',
        exe: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
        cpuPercent: 5,
        memoryBytes: 50,
        diskWriteBytesPerSec: 2
      }),
      makeProcess({
        pid: 3,
        name: 'app',
        exe: 'C:\\Program Files\\App\\app.exe',
        cpuPercent: 1,
        memoryBytes: 300
      })
    ])

    expect(groups.map((group) => group.label)).toEqual(['app', 'Google Chrome'])
    const chrome = groups[1]
    expect(chrome.processes).toHaveLength(2)
    expect(chrome.totalCpuPercent).toBe(15)
    expect(chrome.totalMemoryBytes).toBe(150)
    expect(chrome.totalDiskBytesPerSec).toBe(3)
  })

  it('无 exe 时回退进程名，且大小写不敏感合并', () => {
    const groups = groupProcessesByApp([
      makeProcess({ pid: 1, name: 'Node' }),
      makeProcess({ pid: 2, name: 'node' }),
      makeProcess({ pid: 3, name: 'other' })
    ])
    const nodeGroup = groups.find((group) => group.key === 'node')
    expect(nodeGroup?.processes).toHaveLength(2)
    expect(groups).toHaveLength(2)
  })
})

describe('格式化', () => {
  it('formatBytes 按 1024 进制换算，非法值显示占位符', () => {
    expect(formatBytes(0)).toBe('0 B')
    expect(formatBytes(1023)).toBe('1023 B')
    expect(formatBytes(1024)).toBe('1.0 KB')
    expect(formatBytes(1536)).toBe('1.5 KB')
    expect(formatBytes(1024 * 1024 * 1024)).toBe('1.0 GB')
    expect(formatBytes(null)).toBe('—')
    expect(formatBytes(Number.NaN)).toBe('—')
    expect(formatBytes(-1)).toBe('—')
  })

  it('formatRate 追加每秒单位', () => {
    expect(formatRate(0)).toBe('0 B/s')
    expect(formatRate(1536)).toBe('1.5 KB/s')
    expect(formatRate(undefined)).toBe('—')
  })

  it('formatUptime 按天 / 小时 / 分 / 秒组合', () => {
    expect(formatUptime(30)).toBe('30 秒')
    expect(formatUptime(60)).toBe('1 分')
    expect(formatUptime(90)).toBe('1 分 30 秒')
    expect(formatUptime(3600)).toBe('1 小时')
    expect(formatUptime(3660)).toBe('1 小时 1 分')
    expect(formatUptime(86400)).toBe('1 天')
    expect(formatUptime(90000)).toBe('1 天 1 小时')
    expect(formatUptime(null)).toBe('—')
    expect(formatUptime(-5)).toBe('—')
  })
})

describe('应用图标', () => {
  it('Windows 路径转小写，macOS 保留原始大小写', () => {
    expect(
      appIconKey(
        makeProcess({ name: 'WeChat', exe: 'C:\\Apps\\WeChat.exe' }),
        'win32'
      )
    ).toBe('c:\\apps\\wechat.exe')
    expect(
      appIconKey(
        makeProcess({
          name: 'WeChat',
          exe: '/Applications/WeChat.app/Contents/MacOS/WeChat'
        }),
        'darwin'
      )
    ).toBe('/Applications/WeChat.app/Contents/MacOS/WeChat')
  })

  it('无 exe 时回退名称', () => {
    expect(
      appIconKey(makeProcess({ name: 'kernel_task', exe: null }), 'darwin')
    ).toBe('name:kernel_task')
    expect(
      appIconKey(makeProcess({ name: 'Kernel', exe: null }), 'win32')
    ).toBe('name:kernel')
  })

  it('缺失图标请求去重并跳过已知键', () => {
    const processes = [
      makeProcess({
        pid: 1,
        name: 'WeChat',
        exe: '/Applications/WeChat.app'
      }),
      makeProcess({
        pid: 2,
        name: 'WeChat Helper',
        exe: '/Applications/WeChat.app'
      }),
      makeProcess({
        pid: 3,
        name: 'Safari',
        exe: '/Applications/Safari.app'
      }),
      makeProcess({ pid: 4, name: 'kernel_task', exe: null })
    ]

    expect(
      missingIconRequests(
        processes,
        new Set(['/Applications/Safari.app']),
        'darwin'
      )
    ).toEqual([
      {
        key: '/Applications/WeChat.app',
        name: 'WeChat',
        exe: '/Applications/WeChat.app'
      },
      { key: 'name:kernel_task', name: 'kernel_task', exe: null }
    ])
  })

  it('ready 更新时间颜色与其他模块一致', () => {
    expect(TASK_STATUS_COLORS.ready).toBe('text-muted-foreground')
  })
})
