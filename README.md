# reminder-app（Rust + Tauri 2）

> 当前版本：3.1.4

桌面端效率工具：把「定时提醒、日历、喝水、行情、积存金、天气、热点新闻、便签、文件搜索、格式转换、设备调节、网站快捷打开、单机小游戏」收进一个常驻托盘的小窗口。

- **后端全部由 Rust 实现**（Tauri 2），负责 SQLite、调度器、HTTP 取数、文件扫描、系统通知、托盘、更新与设备控制。
- **前端复用原 Vue 3 渲染层**（组件、composables、Tailwind/shadcn 样式、小游戏），通过 `src/renderer/src/bridge` 将原 `window.api` 映射到 Tauri 命令与事件，视觉与交互保持一致。
- **直接复用原 SQLite 数据库**（schema v14），首次启动优先读取 Electron 旧 userData 下的 `office-software.db`，原有提醒、便签、自选股、喝水记录等数据无需迁移。

## 功能模块

| 模块   | 说明                                                                                                                                                                                        |
| ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 提醒   | 设定时间与重复规则，到点弹出系统通知                                                                                                                                                        |
| 日历   | 月历含农历、节气与休班标记，支持倒计日、节假日大全与距今天数
| 喝水   | 长按水杯记录饮水，自定义单杯容量，统计今日杯数与总量                                                                                                                                        |
| 行情   | A 股与美股指数、自选股行情与持仓盈亏，可设价格提醒，交易时段自动刷新，休市自动暂停                                                                                                          |
| 积存金 | 参考上金所 Au99.99 与伦敦金金价，记录持有克数与成本，实时查看今日 / 累计盈亏                                                                                                                |
| 天气   | 实时天气、24 小时温度与降水曲线、7 天预报，常用城市快速切换                                                                                                                                 |
| 热点   | 聚合 22 个平台的热点新闻，可自选订阅哪些平台                                                                                                                                                |
| 便签   | 本地记录、分类管理、批量整理、置顶与检索                                                                                                                                                    |
| 搜索   | 启动后自动扫描本机全部本地磁盘并常驻内存索引，百万级文件毫秒级出结果；不设固定索引条数上限，超软阈值仅提示；空格 / Enter 即时预览，Windows 首次启动自动安装 NTFS 索引服务（一次管理员授权） |
| 转换   | 图片、音频、视频、文档与 PDF 的本地离线格式转换，多引擎自动路由，可在应用内安装 FFmpeg / ImageMagick / LibreOffice |
| 设备   | 查看系统 / 主板 / CPU / 内存 / 磁盘信息与外接设备清单；按蓝牙 / USB / 2.4G 分组展示连接方式与电量；Windows 支持 Razer 2.4G 鼠标电量，USB 设备展示名称、厂商、设备 ID 与连接状态                                                                 |
| 任务   | 进程与性能监控：CPU / 内存 / 磁盘 / 网络实时指标与曲线，支持进程搜索、分组、排序、结束进程树与定位可执行文件                                                                                 |
| 网站   | 常用网站快捷打开，一个站点可同时指定多个浏览器 / 角色并一次全部打开；支持编组批量启动                                                                                                       |
| 游戏   | 纯单机小游戏：像素风「恐龙快跑」与「管道鸟」                                                                                                                                                |
| 设置   | 分类管理开机自启、主题、模块显示、数据目录与备份、检查更新                                                                                                                                  |

设备模块数据源：macOS 使用 `system_profiler` / `ioreg` 采集硬件与蓝牙电量；macOS 暂时禁用 Logitech HID++ 2.4G 扫描（hidapi/IOHIDManager 在后台线程会触发 SIGTRAP 闪退，改由独立方案验证后再恢复），Windows 使用 `sysinfo` / WMI / SetupAPI（PowerShell 兜底）与 BLE GATT / HID++。蓝牙外设按系统接口枚举：macOS 合并 `system_profiler` 的已连接设备、IOKit `AppleDeviceManagementHIDEventService` 电量与 `pmset -g accps` 配件电量（IOBluetooth 作为音频设备兜底，覆盖 HUAWEI FreeBuds 等第三方蓝牙耳机），Windows 读取 PnP 蓝牙电量属性（GATT 作为增强）；已连接的蓝牙鼠标、键盘、耳机/音箱与手柄即使暂时读不到电量也会展示，并标注「电量暂不可用」，未连接的已配对设备不会出现。USB 设备在独立区域展示名称、厂商、设备 ID、型号与连接状态；macOS 的 USB 设备同时从 `system_profiler` 的 `SPUSBDataType` 与 IORegistry 的 `IOHIDDevice` 合并采集，覆盖经拓展坞接入的 USB 键鼠——这类 HID 设备在系统「系统报告 → USB」中可能不显示，但应用仍会展示。Windows 额外支持 Razer 2.4G 鼠标（VID `0x1532`）：通过 HID 厂商报告读取电量（命令 `0x07/0x80`）与充电状态（`0x07/0x84`），已针对 Razer Viper Ultimate（0x007A 有线 / 0x007B 接收器，事务 ID 0xFF、接口 0，等待约 59.9ms）做型号适配；若设备已识别但电量命令超时、忙或不支持，仍会显示设备并标注「电量暂不可用」，不展示虚假百分比，其他无电量设备照常隐藏。2.4G 连接属于启发式识别，界面会以「推断」标注；macOS 下 2.4G 设备电量暂不可用，HID++ 保持禁用。

### 系统托盘电量

- 应用常驻托盘时默认每 30 秒刷新一次外设电量，可在「设置 → 通用 → 系统托盘」改为 15 / 30 / 60 / 120 秒；只刷新外设，不触发系统 / 硬件 / 磁盘采集。
- macOS 将「铃铛 + 设备轮廓 + 电量百分比」绘制成一张单色模板图标显示在菜单栏（最多电量最低的 2 台，如铃铛 + 键盘轮廓 + 97%），随系统深浅色自动反色；Windows 托盘不支持图标旁文字，改为自绘设备轮廓 + 底部电量进度条（绿 / 橙 / 红 / 蓝状态色）表达最低电量设备，具体百分比在 tooltip 与菜单中展示。
- 托盘菜单列出全部可读设备电量，并提供「设置」；左键点击图标仍恢复主窗口，右键弹出菜单，点击设备条目可进入设备页。
- 低电量通知默认阈值 20%（可选 10 / 20 / 30%），同一设备一次放电只提醒一次；电量回升超过阈值 5 个百分点或开始充电后重新启用。缓存读数（标注「上次读数」）不会触发通知。
- tooltip 第一行保持上证指数，第二行追加外设电量摘要；关闭「显示外设电量」会停止后台扫描、清除电量图标并恢复铃铛图标。
- 托盘电量复用「开机自启」设置：开启后登录系统即自动驻留托盘。资源占用上，模块空闲时无持续 CPU 占用，新增常驻内存小于 1MB，可在 macOS「活动监视器」或 Windows「任务管理器」查看本应用进程的增量。
- Windows 的动态电池图标外观建议在 Windows 10/11 真机复核（CI 已覆盖编译与打包，图标绘制逻辑由 Rust 单元测试覆盖）。

## 技术栈

| 类别     | 选型                                                                                                                                                                                         |
| -------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 应用框架 | Tauri 2（Rust 后端 + 系统 WebView）                                                                                                                                                          |
| 后端     | Rust stable ≥ 1.95、tokio、reqwest、rusqlite（bundled）、serde、chrono / chrono-tz、encoding_rs、walkdir、rayon、tracing、sysinfo / os_info、wmi（Windows）、hidapi、btleplug（Windows BLE） |
| 前端     | Vue 3.5 + TypeScript + Tailwind CSS 4 + shadcn-vue（reka-ui） + lucide-vue-next + VueUse + lunar-typescript + dayjs                                                                          |
| 构建     | Vite 7 + @tauri-apps/cli 2                                                                                                                                                                   |
| 测试     | Vitest（前端纯函数/composables）+ cargo test（Rust）                                                                                                                                         |
| 存储     | SQLite，schema v14，复用 `office-software.db`                                                                                                                                                |

## 目录结构

```text
office-software/
├─ src/
│  ├─ renderer/                 # 复用的 Vue 渲染层与 Tauri 桥接
│  └─ shared/                   # 主进程 / 渲染层共享类型与纯函数（TS）
├─ src-tauri/
│  ├─ src/
│  │  ├─ db.rs                  # schema v14、迁移、旧 JSON 导入、数据库路径
│  │  ├─ models.rs              # 共享 DTO 与规范化函数
│  │  ├─ state.rs               # AppState、提醒调度器
│  │  ├─ modules/               # alarms/calendar/water/market/gold/weather/news/notes/files/devices/tasks/sites/tray/update/settings
│  │  └─ lib.rs                 # Tauri 启动、窗口、托盘、协议、命令注册
│  ├─ capabilities/             # Tauri 权限
│  ├─ icons/                    # 应用与托盘图标
│  └─ Cargo.toml
├─ tests/                       # Vitest（shared/renderer/games）
├─ package.json
├─ vite.config.ts
└─ README.md
```

## 环境要求

- Node.js ≥ 22、pnpm 10
- Rust stable ≥ 1.95（`rustup` 安装）与 Cargo
- macOS：Xcode Command Line Tools（`xcode-select --install`）
- Windows：WebView2 Runtime（Windows 10/11 通常已内置）
- Linux：WebKitGTK 等 Tauri 运行依赖

## 安装与开发

```bash
pnpm install
pnpm tauri dev
```

仅启动前端（浏览器调试，Tauri API 不可用）：

```bash
pnpm dev
```

## 检查与测试

```bash
pnpm typecheck
pnpm test
pnpm check:contrast
cd src-tauri && cargo fmt --check
cd src-tauri && cargo clippy
cd src-tauri && cargo test
```

## 打包

```bash
pnpm tauri build
```

打包前会自动清理 `dist`、旧安装包（`src-tauri/target/release/bundle`）并重编应用 crate，确保前端资源不会使用旧缓存。

产物位于 `src-tauri/target/release/bundle/`（macOS 为 `.app` / `.dmg`，Windows 为 `.msi` / `.exe`，Linux 为 `.deb` / `.AppImage`）。

### 前端构建与体积校验

```bash
pnpm build        # 类型检查 + 构建
pnpm build:app    # 仅构建（CI 中已单独跑过 typecheck 时使用）
pnpm check:bundle # 输出各 chunk 原始 / gzip 体积与首屏合计，并按预算校验
```

渲染层按模块懒加载（`src/renderer/src/lib/lazy.ts`），首屏只加载外壳与当前模块；`check:bundle` 会校验首屏体积、单 chunk 上限与产物体积总量，超限以非零码退出。优化过程与数据见 [前端打包优化报告](docs/build-optimization-report.md)。

## 数据位置

- 优先复用 Electron 旧数据库：
  - macOS：`~/Library/Application Support/reminder-app/office-software.db`
  - Windows：`%APPDATA%/reminder-app/office-software.db`
  - Linux：`~/.config/reminder-app/office-software.db`
- 若不存在旧库，则使用 Tauri 应用数据目录：`~/Library/Application Support/com.bigcleverxu.reminder/office-software.db`（macOS）。
- 文件搜索索引快照位于同目录下的 `files-index/index.bin`，删除后会重新建立（不影响其它数据）。
- 设置页可打开数据目录、导出 `.db` 备份（使用 `VACUUM INTO` 生成一致性快照）。

## 实现说明

- 窗口、侧边栏、14 个模块与全部弹窗均由 Vue 组件实现；桥接层安装完成后才动态加载页面，避免 composable 顶层访问 `window.api`。
- Rust 命令统一返回 camelCase JSON，与 `src/shared/*` 中的 TypeScript 类型逐字段对齐；事件沿用原 IPC 通道名（如 `alarms:changed`、`market:state-changed`）。
- 文件预览通过自定义 `app-file` 协议提供，仅允许访问已配置搜索目录内的文件，支持 Range 请求。
- 提醒调度每 15 秒检查一次；A 股交易时段 3 秒、美股 5 秒刷新，连续失败 3 次退避 30 秒；金价 10 秒刷新；天气 10 分钟刷新。
- 关闭窗口仅隐藏到托盘，提醒 / 行情 / 金价调度继续运行；托盘菜单可显示主窗口、进入行情或退出。托盘同时按配置间隔刷新外设电量（见「系统托盘电量」），tooltip 由行情与外设电量两行统一组合，避免两个调度器互相覆盖。
- 文件搜索使用常驻内存索引：紧凑条目 + 去重名池、路径按需还原，查询为单趟并行扫描，不会随文件数增加退化为全表 `LIKE`；索引快照保存在 `files-index/index.bin`，启动直接加载。
- 索引范围自动为本机全部本地磁盘 / 本地卷（Windows 固定盘、macOS 本地卷、Linux 本地挂载点），无需手动添加目录；扫描在后台分批写入，期间即可搜索。
- 索引更新：macOS / Linux 使用系统文件事件（FSEvents / inotify）；Windows 首次启动自动提权安装并启动 NTFS 索引服务（只读卷元数据），用 USN 日志做秒级增量。用户拒绝授权后不再重复弹窗，自动回退普通遍历，可在「索引状态」中重试安装。
- 文件索引每 24 小时在后台核对一次；不设固定条数上限，超过 1000 万条或估算内存超过约 1.5 GB 时仅给出非阻断提示，避免超大磁盘下内存失控。
- 扫描进度分为「统计文件总数」与「建立索引」两个阶段，进度条按「已处理 / 总数」实时增长；文件搜索在阻塞线程池执行，结果列表使用固定行高虚拟滚动，索引期间输入与滚动保持流畅。

## 更新记录

### 3.1.4

- 全项目代码审查与去重：抽取共享归一化、错误文案、面板状态、可见性轮询、瞬时提示与游戏画布助手等公共模块，任务、设备、行情、便签、转换引擎与两个小游戏复用同一实现，已跟踪文件净减少约 520 行重复代码。
- 修复可见性轮询控制器的自引用隐患：`onTick` 改为由控制器注入 `canPoll` 谓词，轮询条件与行为保持不变。
- 清理 37 个引用已删除 Electron 主进程代码或不存在脚本的失效测试，收紧 Vitest 排除项；新增 5 个前端测试文件与 2 个 Rust 测试模块，前端 45 文件 / 773 用例、Rust 419 用例全部通过。
- CI 新增设计令牌对比度校验（54 项）；修复体积预算把 `pdf.worker` 计入单 chunk 导致 CI 连续失败的问题，worker 脚本改为独立计账与独立预算。
- Linux 发布仅保留 deb（不再打包约 86 MB 的 AppImage），发布流程输出安装包体积；移除 tokio 未使用的 `net` 特性并关闭 `sevenz-rust` 默认特性，进一步精简安装包。
- 精简应用图标资源；版本号同步至 `package.json`、`tauri.conf.json`、`Cargo.toml` 与 `Cargo.lock`。

### 3.1.3

- 修复 Windows 索引服务「管道忙」错误：服务端改为「创建监听实例 → 交子线程服务 → 主循环立即创建下一实例」，监听实例始终可用，并发请求不再遇到 `ERROR_PIPE_BUSY (231)`。
- 修复管道忙导致整轮 NTFS 索引回退为用户态慢速遍历的问题；并发实例上限 4，活跃实例按守卫计数，线程不会无限增长且异常退出会归还名额。
- 客户端连接增加重试（间隔 100ms、最多 15 次），单次请求整体超时由 3 秒放宽到 10 秒，避免大目录单页枚举被误判超时。
- 索引服务错误提示统一为「索引服务繁忙，请稍后重试」「索引服务通信失败」「索引服务响应超时」，不再透传 `os error 231` 等原始系统文本。
- 索引服务内部错误文案（`bad request`、`unknown command`、`invalid drive`、`query journal failed`）统一中文化，打开卷失败时返回具体盘符。
- 收窄仅 macOS 使用的代码编译条件（CPU 采集、`sips` 探测、外设结果合并去重），Windows / Linux 构建不再产生未使用告警；移除未引用的 `win_svc::volumes` 与 `ntfs::status`。
- 旧数据目录回退逻辑按平台拆分为独立条件块，识别顺序与行为不变。
- 新增管道连接错误分类与错误文案中文化的单元测试。
- 版本号同步至 `package.json`、`tauri.conf.json`、`Cargo.toml` 与 `Cargo.lock`。

### 3.1.2

- 顶部标题区改版：侧边栏品牌行与页面标题栏统一为 48px 静音横带，移除紫色渐变图标块、描边、投影与毛玻璃背景，标题与描述合并为单行展示。
- 侧边栏品牌行改为 16px 单色图标 + 13px 应用名，与导航项严格对齐；收起态仅保留居中图标；Windows 自绘窗口控件同步对齐 48px。
- 移除模块页重复标题：喝水、积存金、设备、任务面板不再重复显示模块名，首行统一为「状态 + 操作」；转换面板移除顶部状态条，加载文案并入底部操作栏。
- 精简安装包与二进制体积：移除 `regex`、`base64`、`thiserror`、`tracing` 四个无引用依赖，`reqwest` 关闭 `cookies` / `brotli` / `deflate` 特性，`chrono-tz` 仅编入 `America/New_York` 时区数据，release 改用 `opt-level = "z"` 与 `panic = "abort"`。
- macOS 可执行文件由 11 MB 降至 6.93 MiB（-37%），dmg 由 6.50 MiB 降至 5.16 MiB（-20.6%）。
- 版本号同步至 `package.json`、`tauri.conf.json`、`Cargo.toml` 与 `Cargo.lock`。

### 3.1.1

- 新增系统托盘外设电量：常驻显示已连接键鼠、耳机等设备的剩余电量，关闭主窗口后仍持续刷新。
- macOS 将「铃铛 + 设备轮廓 + 电量百分比」绘制为单色模板图标（最多电量最低的 2 台，如铃铛 + 键盘轮廓 + 97%），随系统深浅色自动反色；Windows 绘制「设备轮廓 + 底部电量进度条」，按电量显示绿 / 橙 / 红 / 蓝状态色。
- 新增「设置 → 通用 → 系统托盘」：显示开关、刷新间隔（15 / 30 / 60 / 120 秒，默认 30 秒）、低电量阈值（10 / 20 / 30%，默认 20%）与低电量通知开关，修改后立即生效。
- 托盘右键菜单精简：移除「立即刷新电量」与「打开设备页」，保留电量概览、设备条目、设置、显示主窗口、打开行情与退出；点击设备条目仍可进入设备页。
- 低电量系统通知按设备去重，电量回升超过阈值 5 个百分点或开始充电后重新启用；缓存读数不触发通知。
- 托盘 tooltip 统一组合上证指数与外设电量，行情与电量调度器不再互相覆盖。
- 版本号同步至 `package.json`、`tauri.conf.json`、`Cargo.toml` 与 `Cargo.lock`。

### 3.1.0

- 新增「转换」模块：支持 34 种格式、5 大类别的本地离线转换，可在应用内安装 FFmpeg / ImageMagick / LibreOffice 引擎，多引擎自动路由（最多 3 步），支持取消、打开与定位输出。
- 引擎安装带 SHA-256 校验、原子替换与失败回滚；下载优先国内镜像（gh.ddlc.top、清华 TUNA），失败回退官方源，可手动切换下载源。
- 全站切换到 Linear 风格设计系统：靛蓝紫品牌色、三级投影、紧凑字号层级与涨跌 / 成功 / 警告 / 信息 / 假期语义色；新增 `pnpm check:contrast` 对比度校验脚本。
- 日历周末与假期统一使用专用红色，选中状态与「今天」重叠时仍保持红色；选中日期底部新增距今天数状态条。
- 喝水模块移除「同步到应用日历」入口与对应后端命令；侧边栏移除选中态左侧高亮竖条。
- 数据库 schema 维持 v14，升级无需迁移数据。

### 3.0.3

- 新增「任务」模块：进程列表支持搜索、应用分组、多列排序与结束进程 / 进程树，可定位可执行文件并展示应用图标；性能页展示 CPU、内存、交换分区、磁盘读写与网络收发的实时指标和曲线，仅面板可见时轮询，可随时暂停。
- 设备模块重构为「硬件信息 + 外设」双采集：硬件页展示系统、主板、CPU、内存与磁盘；外设按蓝牙 / USB / 2.4G 分组，USB 设备独立展示名称、厂商、设备 ID、型号与连接状态。
- 蓝牙外设统一枚举与多源合并：macOS 合并 `system_profiler`、IOKit、`pmset` 与 IOBluetooth 数据；Windows 读取 PnP 蓝牙电量属性并以 BLE GATT 增强。已连接的蓝牙键鼠、耳机 / 音箱与手柄即使读不到电量也会展示并标注「电量暂不可用」。
- macOS 通过 IORegistry `IOHIDDevice` 补充经拓展坞接入的 USB 键鼠；设备卡片新增蓝牙 / 2.4G / USB 连接徽标与电量缓存「上次读取」提示。
- Windows 新增 Razer 2.4G 鼠标电量支持（VID `0x1532`，命令 `0x07/0x80`、`0x07/0x84`），适配 Viper Ultimate（0x007A / 0x007B），增加响应校验与忙 / 超时重试；读取失败时展示降级卡片而非隐藏设备。
- 取消文件索引 500 万条硬上限，改为超过 1000 万条或估算内存约 1.5 GB 时给出非阻断提示；macOS 跳过 `/System/Volumes` 固件链接重复路径。
- 文件搜索结果支持空格键预览；预览头使用结果元数据即时渲染，内容异步加载并带 20 条 / 60 秒短时缓存；修复结果列表描边裁切并保持滚动条位置稳定。
- 快照保存改为脏标记 + 代际 + 后台单飞写盘，zstd 压缩级别由 3 降至 1，长期使用后保存不再卡顿；加载与保存日志附带耗时便于排查。
- 「检查更新」支持在应用内打开发行版页面（限制为官方仓库 Releases 地址），浏览器打开失败时弹窗内提示；下载状态统一为等待 / 下载中 / 完成 / 失败文案。
- 清理未使用依赖与死代码，修复全部 Clippy 告警并统一 `cargo fmt`；调整 Vite 分包告警阈值，修复 Vue 生命周期调用告警。
- 应用图标按 macOS Big Sur 网格重新生成；macOS 托盘改用模板图，左键点击可显示并聚焦主窗口。
- 版本号同步至 `package.json`、`tauri.conf.json` 与 `Cargo.toml`。

### 3.0.2

- 文件搜索重构为常驻内存索引：紧凑条目 + 去重名池，路径按需还原，查询为单趟并行扫描；索引快照使用 zstd 压缩，启动直接加载。
- 启动后自动索引本机全部本地磁盘，移除手动添加搜索目录；扫描在后台分批写入，索引期间即可搜索。
- Windows 接入 NTFS 索引服务：通过 USN 日志做秒级增量更新，首次启动自动提权安装一次；服务不可用时自动降级为用户态遍历。
- 修复 NTFS 文件引用号未剥离序列号导致索引结果为空的问题；空索引不再覆盖旧快照，空结果自动回退普通遍历。
- 进度条改为「统计文件总数 / 建立索引」两阶段真实进度，修复此前进度写死 100% 的问题。
- 搜索结果列表改为固定行高虚拟滚动，搜索命令异步执行、快照压缩在锁外完成，索引期间输入与滚动保持流畅。
- 修复首次打开应用白屏并提示「未响应」：快照加载、磁盘枚举与服务检查全部移到后台线程，窗口先完成首帧再开始索引；服务状态查询不再阻塞主线程。
- 快照子节点表改为延迟构建，进一步缩短启动加载耗时。
- 数据库 schema 升至 v14，移除已废弃的 SQLite 文件索引表；提醒、便签、自选股、持仓、喝水记录与设置全部保留。

### 3.0.1

- 修复 Windows 安装包启动时额外弹出黑色命令行窗口的问题：release 构建改用 Windows GUI 子系统，`tauri dev` 仍保留控制台日志。
- 修复天气城市搜索异常：城市联想从第三方个人接口切换为 Open-Meteo Geocoding，支持中文关键词并返回省 / 市 / 区县信息，单次最多 10 条；已固定的城市不受影响。
- 版本号同步至 `package.json`、`tauri.conf.json` 与 `Cargo.toml`。

## 第三方接口与限流

与 Electron 版一致：

- 行情：`https://qt.gtimg.cn/q=...`（腾讯公开接口，批量请求）
- 金价：`https://hq.sinajs.cn/list=gds_AU9999,hf_XAU,fx_susdcnh`（新浪财经公开行情）
- 天气：Open-Meteo；城市联想：Open-Meteo Geocoding（`https://geocoding-api.open-meteo.com/v1/search`，输入已做防抖，单次最多返回 10 条）
- 热点：`news.orz.ai`（orz-ai/hot_news）
- 节假日：`timor.tech`
- 更新：GitHub Releases API

## 已知差异与限制

实现与验证过程中确认的差异：

- 设备模块 macOS / Windows 已支持硬件信息与蓝牙 / USB / 2.4G 外设采集；Linux 提示不支持（与原版一致）。Windows 蓝牙电量依赖系统 PnP 属性与 BLE GATT，个别设备可能读不到电量，卡片会标注「电量暂不可用」。
- Windows Razer 2.4G 鼠标电量依赖厂商 HID 报告（VID `0x1532`，命令 `0x07/0x80`、`0x07/0x84`），部分型号或 Synapse 独占访问下可能读取失败；失败时卡片显示「电量暂不可用」。macOS 不启用 Razer HID，HID++ 仍保持禁用。
- 系统通知点击后唤起窗口依赖系统行为；价格提醒通知点击直达行情页的定向跳转在部分平台可能仅激活应用。
- Windows 使用无边框窗口 + 自绘最小化 / 最大化 / 关闭控件，macOS / Linux 保留原生标题栏；Windows 实机回归尚未执行。
- 天气城市联想已切换至 Open-Meteo Geocoding 接口；热点接口在测试时返回 502，为第三方服务状态。
- Windows NTFS 索引服务在首次启动时自动安装，会弹出一次管理员授权；若选择取消，应用不再重复弹窗，自动使用普通遍历，可在「文件 → 索引状态」中点击「重试安装服务」。
- 索引服务独立于应用卸载：如需彻底清理，请先在应用内点击「卸载服务」，或在管理员终端执行 `sc delete ReminderIndexSvc`。
- 全盘索引会遍历系统目录与隐藏目录（跳过回收站、System Volume Information 与符号链接），首次扫描耗时取决于磁盘文件数量，扫描期间搜索仍可用。

## 免责声明

- 本软件按「现状」提供，不附带任何明示或默示的担保。
- 行情、金价、天气、热点与节假日数据来自第三方公开接口，仅作信息展示，可能存在延迟、缺失或错误，不构成任何投资建议。
- 提醒依赖系统通知权限与应用运行状态，请勿用于医疗、安全等高风险场景。
- 所有数据存储于本地；因卸载、清理、磁盘故障或误操作导致的数据丢失，作者不承担赔偿责任。
