//! 文件格式转换模块：格式目录、引擎契约、多步路由规划、任务队列与命令。
//!
//! 分层：
//! - `format`：格式目录（id / 显示名 / 类别 / 扩展名 / 是否可写出）与扩展名识别
//! - `planner`：引擎声明的转换边与带权最短路（最多 3 跳）
//! - `engine`：引擎契约与可用性探测
//! - `engines`：内置图片引擎与 ffmpeg / soffice / magick 适配器
//! - `installer`：应用内引擎安装（固定清单、下载、校验、解压、卸载）
//! - `service`：串行任务队列、进度与取消、输出路径分配、设置持久化
//! - `commands`：Tauri 命令

// 本模块的公开约定由后续任务（服务与命令）接入，
// 在此之前关闭死代码检查，避免整模块未接线时刷屏警告。
#![allow(dead_code)]

pub mod commands;
pub mod engine;
pub mod engines;
pub mod format;
pub mod installer;
pub mod planner;
pub mod service;
