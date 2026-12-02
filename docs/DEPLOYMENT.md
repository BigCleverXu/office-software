# 部署与构建指南

## 1. 环境准备

| 平台 | 依赖 |
| --- | --- |
| 通用 | Node.js ≥ 22、pnpm 10、Rust stable（rustup） |
| macOS | Xcode Command Line Tools（`xcode-select --install`） |
| Windows | Microsoft Edge WebView2 Runtime、Visual Studio C++ Build Tools |
| Linux | `libwebkit2gtk-4.1-dev`、`libappindicator3-dev`、`librsvg2-dev`、`patchelf` 等 Tauri 依赖 |

安装 Rust（国内网络可使用 rsproxy 镜像）：

```bash
curl -L https://rsproxy.cn/rustup/dist/aarch64-apple-darwin/rustup-init -o /tmp/rustup-init
chmod +x /tmp/rustup-init
RUSTUP_DIST_SERVER=https://rsproxy.cn RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup \
  /tmp/rustup-init -y --default-toolchain stable --profile minimal
rustup component add rustfmt clippy
```

## 2. 安装前端依赖

```bash
pnpm install
```

## 3. 开发运行

```bash
pnpm tauri dev
```

该命令会启动 Vite（固定端口 1420）并编译运行 Tauri 应用。首次编译 Rust 依赖耗时较长。

## 4. 测试与检查

```bash
pnpm typecheck
pnpm test

cd src-tauri
cargo fmt --check
cargo clippy
cargo test
```

## 5. 生产构建

```bash
pnpm tauri build
```

产物：

- macOS：`src-tauri/target/release/bundle/macos/reminder-app.app`、`dmg/reminder-app_2.11.6_*.dmg`
- Windows：`src-tauri/target/release/bundle/msi/*.msi`、`nsis/*.exe`
- Linux：`src-tauri/target/release/bundle/deb/*.deb`、`appimage/*.AppImage`

仅构建前端静态资源：

```bash
pnpm build   # 输出到 dist/
```

## 6. 数据与升级

- 数据库：优先使用旧 Electron 数据目录中的 `office-software.db`；不存在时在 Tauri app data 下创建。
- 升级：应用启动时按 `PRAGMA user_version` 自动迁移到 v13；迁移在事务内执行，失败回滚。
- 备份：设置 → 数据 → 导出数据库，使用 `VACUUM INTO` 生成一致性 `.db` 快照。

## 7. 资源与外部依赖

- 通知：首次运行需在系统设置中允许应用发送通知。
- 网络：行情、金价、天气、热点、节假日与更新均依赖公网；离线时对应模块降级提示，不影响其他功能。

## 8. 签名与分发

- macOS：默认未签名。分发前请使用 Developer ID 证书对 `.app` 签名并公证：
  ```bash
  codesign --deep --force --options runtime --sign "Developer ID Application: ..." reminder-app.app
  xcrun notarytool submit reminder-app.dmg --keychain-profile ... --wait
  ```
- Windows：可使用 Authenticode 证书签名 `.exe` / `.msi`。
- Linux：按发行版打包规范分发 `.deb` / `.AppImage`。

## 9. 常见问题

| 问题 | 处理 |
| --- | --- |
| `cargo` 未找到 | 将 `$HOME/.cargo/bin` 加入 PATH，或重新打开终端 |
| 端口 1420 被占用 | 结束残留的 Vite / `pnpm dev` 进程后重试 |
| Tauri 版本不匹配警告 | 确保 `@tauri-apps/api` 与 Rust `tauri` 的 major/minor 一致（当前 2.12.x） |
| 窗口启动后空白 | 检查 Vite 是否运行、`dist/index.html` 是否存在；开发模式查看终端与 WebView 控制台 |
| 数据库被占用 | 关闭旧 Electron 版应用后启动 Rust 版，避免两个进程同时写同一 SQLite |
| 通知不显示 | 检查系统通知权限与勿扰模式；开发模式下通知可能受签名影响 |
| 天气城市搜索失败 | 第三方行政区划接口可能证书过期或不可用；可直接使用已有城市或等待接口恢复 |
| 热点 502 | `news.orz.ai` 上游异常，稍后重试或更换订阅平台 |
