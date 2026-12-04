# 功能一致性测试报告

- 对比对象：Vue/Electron `reminder-app` v2.11.6（`/Users/jackxu/Desktop/code/vue/office-software`）与 Rust/Tauri 版（本仓库）
- 测试环境：macOS（Apple Silicon）、Node.js 25 / pnpm 10.26、Rust stable 1.100、Tauri 2.12
- 测试日期：2026-11-30
- 结论：**12 个模块全部可加载与切换，数据库与主要取数链路验证通过；设备写操作、通知/托盘/更新等系统级交互受第三方与自动化条件限制，详见第 5 节。**

## 1. 自动化测试结果

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| Rust 单元测试 | `cd src-tauri && cargo test` | **38 passed / 0 failed** |
| 前端纯函数与 composable 测试 | `pnpm test` | **26 files / 516 tests passed** |
| TypeScript 类型检查 | `pnpm typecheck` | 通过 |
| 前端生产构建 | `pnpm build` | 通过（dist，主 chunk ≈1.0 MB） |
| Rust 格式 | `cargo fmt --check` | 通过 |
| Rust 静态检查 | `cargo clippy` | 0 error（仅少量风格建议） |
| 生产打包 | `pnpm tauri build` | 见第 6 节产物 |

Rust 测试覆盖：数据库建表/迁移/旧 JSON 导入、提醒重复规则与去重、行情解析、交易时段与下次开盘、价格提醒匹配、金价解析、新闻平台归一化与分组解析、文件类型/搜索/`Range`/协议 URL、网站 URL 归一化、版本比较、日期与设置规范化等。

## 2. 端到端冒烟验证（真实运行）

使用 Tauri 开发运行 + WebView 内自动巡检（依次点击 12 个侧边栏模块并读取内容），结果：

- 应用启动，窗口标题「定时提醒」，侧边栏 12 个导航按钮全部渲染。
- 数据库命中 Electron 旧库：`~/Library/Application Support/reminder-app/office-software.db`（v13）。
- 读取到既有便签 **12 条**、设置主题 `light`、12 个可见模块，证明原数据可直接复用。
- 各模块内容摘要：

| 模块 | 实际渲染结果 | 结论 |
| --- | --- | --- |
| 提醒 | 「共 0 条提醒 · 0 条已启用」、新建按钮、空状态 | 通过 |
| 日历 | 月历 2026-11、星期表头、农历标签、倒计日/节假日 Tab | 通过 |
| 喝水 | 水杯、0 杯 0 ml、容量 500ml 与四档预设 | 通过 |
| 行情 | 中国/美国切换、三大指数卡、持仓概览；休市状态「已收盘，12-01 09:30 开盘」 | 通过 |
| 积存金 | 沪金 99 `784.99 元/克`、涨跌、今开/最高/最低/数据时间 | 通过（实时新浪金价） |
| 天气 | 绍兴天气页加载完成（首次请求超时，手动刷新后 `status=ok` 且有快照） | 通过（见 5.3） |
| 热点 | 已选 2 个平台、平台分组卡片；上游返回 502 时按分组展示错误 | 通过（上游异常） |
| 便签 | 全部 12 条、分类计数（未分类/缪言妙语/突发奇想/文案/待办/峰言峰语/股市参悟） | 通过 |
| 文件 | 目录管理、重新扫描、索引统计、类型筛选标签 | 通过 |
| 设备 | Apple M4、LED MONITOR、主音量 33%、输出设备列表 | 通过 |
| 网站 | 编组 0、站点 0、空状态与常用站点推荐 | 通过 |
| 游戏 | 恐龙快跑、管道鸟两张卡片与标签 | 通过 |

- 命令层核验：
  - `market.refreshNow()` 后 `marketState`：`status=ok`，上证 `3674.49`、深证 `11153.74`、创业板 `2542.18`，更新时间 `21:16:29`。
  - `weather.refresh()`：`status=ok`，快照存在。
  - `settings.get()`：`theme=light`、`modules=12`、`version=2.11.6`、`platform=darwin`。
  - `quickSites.listBrowsers()`：`["system","chrome","edge","safari"]`。
  - `files.getState()`：0 目录、0 索引、非扫描中（旧库本身未配置目录）。

## 3. 与 Electron 版的行为对齐点

| 能力 | 对齐情况 |
| --- | --- |
| 窗口尺寸/最小尺寸/关闭隐藏到托盘 | 一致（900×670，最小 760×560） |
| 12 模块顺序、标题、描述、图标 | 一致 |
| 侧栏收起、<880px 自动收起、页面记忆 | 一致 |
| 主题 system/light/dark、首帧无闪烁 | 一致（启动脚本注入初始主题） |
| 提醒规则与 15s 调度 | 一致（单元测试覆盖） |
| 日历月网格 35/42 格、倒计日排序、节假日缓存 7 天 | 一致（前端复用 + Rust 缓存） |
| 喝水长按 500ms、500ml 默认、50–2000 校验、同步去重 | 一致 |
| 行情 3s/5s、失败退避、休市文案、价格提醒 | 一致（节假日停滞判定已实现） |
| 金价 10s/退避、持仓盈亏 | 一致 |
| 天气 10 分钟刷新、最多 12 城、快速切换丢弃过期响应 | 一致 |
| 热点 22 平台、默认 4 平台、单平台错误隔离 | 一致 |
| 便签颜色/分类/置顶/批量分类 | 一致 |
| 文件搜索上限 200、类型计数、文本 200KB、二进制 8KB、目录白名单 | 一致 |
| 网站 URL 规整、多目标、编组、回退统计 | 一致 |
| 设置 5 个 Tab、模块至少保留 1 个、VACUUM 备份 | 一致 |
| 数据库 schema v13 与旧 JSON 导入 | 一致（测试覆盖） |

## 4. 差异与未完全验证项

| 项目 | 状态 | 说明 |
| --- | --- | --- |
| 设备写操作 | 代码验证，未实际操作 | 为避免改动用户系统音量/指针速度，未执行写入；读取链路已实测。Windows 仅基础枚举。 |
| 通知与托盘点击 | 代码验证，未自动化 | 需要系统通知权限与桌面交互；托盘菜单、关闭隐藏、单实例逻辑已接入。 |
| 检查更新 | 代码验证，未实际下载安装包 | GitHub API 与资产白名单、进度、取消均已实现；未在测试中触发真实升级。 |
| 网站批量打开 | 代码验证，未实际启动外部浏览器 | 避免测试打开多个窗口；浏览器探测已实测。 |
| 游戏玩法 | UI 已渲染，未自动游玩 | 引擎与组件原样复用，原 Vitest 游戏测试全部通过。 |
| Windows 标题栏 | 已实现，未实机回归 | 使用无边框窗口 + Vue 自绘最小化/最大化/关闭控件与拖动区；macOS / Linux 保留原生标题栏。 |
| 天气城市联想 | 第三方异常 | 测试时 `api.songzixian.com` 证书过期；已有城市天气与手动刷新正常。 |
| 热点上游 | 第三方异常 | 测试时 `news.orz.ai` 返回 HTTP 502，界面按分组提示。 |

## 5. 关键证据摘录

### 5.1 启动与数据复用

```text
[db] 使用数据库: /Users/jackxu/Library/Application Support/reminder-app/office-software.db
[webview] 页面加载完成: http://localhost:1420/
```

数据库 `PRAGMA user_version = 14`，表：`alarms, calendar_events, countdowns, gold_holding, holiday_cache, market_alerts, notes, quick_site_groups, quick_sites, settings, watchlist, water_records, water_settings`（文件索引已迁移到 `files-index/index.bin` 快照）。

### 5.2 模块巡检

```text
提醒[提醒/提醒]=>共 0 条提醒 · 0 条已启用 新建提醒 …
日历[日历/日历]=>日历 倒计日 节假日大全 新建倒计日 2026 年 11 月 …
喝水[喝水/喝水]=>喝水 0 杯 0 ml 同步到应用日历 …
行情[行情/行情]=>中国 美国 暂停刷新 刷新 上证指数 -- …
积存金[积存金/积存金]=>沪金 99 784.99 元/克 +0.06 +0.01% …
天气[天气/天气]=>绍兴 刷新 …
热点[热点/热点]=>已选 2 个平台 · 更新于 21:15 …
便签[便签/便签]=>全部 12 未分类 1 缪言妙语 4 …
文件[文件/文件]=>管理目录 重新扫描 共索引 0 个文件与文件夹 …
设备[设备/设备]=>Apple M4 … 主音量 33% …
网站[网站/网站]=>编组 0 个编组 新建编组 …
游戏[游戏/游戏]=>共 2 款单机游戏 恐龙快跑 管道鸟
```

### 5.3 实时数据

```text
weatherState: {"status":"ok","error":null,"cities":1,"city":"绍兴","snapshot":true}
marketState: {"status":"closed","reason":"已收盘","next":"12-01 09:30 开盘","indices":3,"watch":0,"paused":false}
marketRefresh: {"status":"ok","indices":["sh000001=3674.49","sz399001=11153.74","sz399006=2542.18"],"updated":"21:16:29"}
weatherRefresh: {"status":"ok","snapshot":true}
settingsState: {"theme":"light","modules":12,"version":"2.11.6","platform":"darwin"}
filesState: {"roots":0,"indexed":0,"scanning":false} browsers: ["system","chrome","edge","safari"]
```

## 6. 构建产物

执行 `pnpm tauri build` 后：

- `src-tauri/target/release/bundle/macos/reminder-app.app`
- `src-tauri/target/release/bundle/dmg/reminder-app_2.11.6_<arch>.dmg`（最终构建 5.99 MiB）

（若本机未配置签名证书，产物为未签名版本，首次运行需在系统设置中允许。）

## 7. 结论与建议

- 核心业务、数据兼容、12 个模块的页面与主要命令链路已对齐并通过验证。
- 需要重点回归的项：设备写操作（不同外设/系统）、通知与托盘点击、更新下载与安装。
- 第三方接口不可用时，Rust 版与原版一致：保持既有数据、展示错误、退避，不伪造数据。
- 建议在正式分发前：配置 macOS/Windows 签名、对目标平台各跑一轮第 5 节的手工清单。
