// Windows release 构建使用 GUI 子系统，避免启动时弹出额外的命令行窗口；
// debug 构建（tauri dev）保留控制台，便于查看日志与 panic 信息。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    reminder_app_lib::run()
}
