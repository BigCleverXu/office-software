//! 「同桌」局域网第二屏模块。
//!
//! 分层：
//! - `model`：与前端共享的 DTO 契约（camelCase）
//! - `capture`：来源枚举、单帧预览与采集线程
//! - `encode`：H.264（openh264）/ JPEG 编码内核
//! - `adaptive`：自适应画质阶梯（纯逻辑）
//! - `discovery`：局域网地址、mDNS 广播与系统权限
//! - `store`：画质预设与已配对设备持久化
//! - `server`：局域网 HTTP / WebSocket 服务（不依赖 `AppHandle`）
//! - `service`：采集→编码管线、状态快照与事件
//! - `commands`：Tauri 命令

pub mod adaptive;
pub mod capture;
pub mod commands;
pub mod discovery;
pub mod encode;
pub mod model;
pub mod server;
pub mod service;
pub mod store;
