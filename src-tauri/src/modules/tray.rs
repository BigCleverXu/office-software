//! 系统托盘外设电量状态。
//!
//! 本模块只读取设备模块的快照（每轮仅刷新 `peripherals`），不参与设备采集。
//! 纯函数部分与 Tauri 解耦，便于单元测试；运行时负责标题、图标、菜单、tooltip
//! 与低电量通知的更新。

use std::collections::HashSet;
use std::time::Duration;

use parking_lot::Mutex;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIcon;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::models::AppSettings;
use crate::modules::devices::{DeviceRefreshScope, DeviceState, PeripheralInfo};
use crate::modules::market::MarketService;
use crate::state::AppState;

pub const TRAY_ID: &str = "main";
pub const MENU_HEADER: &str = "tray-header";
pub const MENU_SETTINGS: &str = "tray-settings";
pub const DEVICE_MENU_PREFIX: &str = "tray-device:";

/// 电量回升超过阈值该余量后重新允许低电量提醒。
const LOW_BATTERY_REARM_MARGIN: i64 = 5;
/// macOS 标题最多展示的设备数。
const TITLE_DEVICE_LIMIT: usize = 2;
/// tooltip 电量行最多展开的设备数。
const TOOLTIP_DEVICE_LIMIT: usize = 4;
/// 菜单与 tooltip 中设备名称的最大字符数。
const NAME_CHAR_LIMIT: usize = 16;

/// 托盘展示用的外设电量条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayDevice {
    /// 稳定键：优先设备 id，缺失时退回小写名称。
    pub key: String,
    /// 展示名称：设备名，缺失时退回品类文案。
    pub name: String,
    /// 设备类别原始值（mouse / keyboard / headset 等）。
    pub kind: String,
    /// 四舍五入后的电量百分比（0–100）。
    pub percent: i64,
    pub charging: bool,
    pub stale: bool,
}

/// 电量状态色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryLevel {
    Green,
    Amber,
    Red,
    Blue,
    Gray,
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "mouse" => "鼠标",
        "keyboard" => "键盘",
        "headset" => "耳机音箱",
        "speaker" => "音箱",
        "display" => "显示器",
        "gamepad" => "手柄",
        _ => "外设",
    }
}

fn device_key(peripheral: &PeripheralInfo) -> String {
    let id = peripheral.id.trim();
    if id.is_empty() {
        format!("name:{}", peripheral.name.trim().to_lowercase())
    } else {
        format!("id:{id}")
    }
}

fn display_name(peripheral: &PeripheralInfo) -> String {
    let name = peripheral.name.trim();
    if name.is_empty() {
        return kind_label(&peripheral.kind).to_string();
    }
    name.chars().take(NAME_CHAR_LIMIT).collect()
}

/// 从外设列表中筛出可上报电量的已连接设备。
///
/// 只保留 `connected === true` 且电量百分比为 0–100 有限数的设备；按稳定键去重，
/// 保留首次出现顺序。
pub fn battery_devices(peripherals: &[PeripheralInfo]) -> Vec<TrayDevice> {
    let mut seen = HashSet::new();
    let mut devices = Vec::new();
    for peripheral in peripherals {
        if !peripheral.connected {
            continue;
        }
        let Some(battery) = peripheral.battery.as_ref() else {
            continue;
        };
        let Some(percent) = battery.percent else {
            continue;
        };
        if !percent.is_finite() || !(0.0..=100.0).contains(&percent) {
            continue;
        }
        let key = device_key(peripheral);
        if !seen.insert(key.clone()) {
            continue;
        }
        devices.push(TrayDevice {
            key,
            name: display_name(peripheral),
            kind: peripheral.kind.clone(),
            percent: percent.round() as i64,
            charging: battery.charging,
            stale: battery.stale,
        });
    }
    devices
}

fn lowest_device(devices: &[TrayDevice]) -> Option<&TrayDevice> {
    // 电量相同时优先展示实时读数（stale = false）。
    devices
        .iter()
        .min_by_key(|device| (device.percent, u8::from(device.stale)))
}

/// 共用图标绘制：颜色可配置的画布与设备轮廓。
///
/// 平台渲染器先按超采样倍率绘制，再降采样，获得平滑边缘。
mod draw {
    #![allow(dead_code)]

    pub const WHITE: [u8; 4] = [255, 255, 255, 255];
    pub const CLEAR: [u8; 4] = [0, 0, 0, 0];

    pub struct Canvas {
        pub pixels: Vec<u8>,
        pub width: i32,
        pub height: i32,
    }

    impl Canvas {
        pub fn new(width: i32, height: i32) -> Self {
            Self {
                pixels: vec![0; (width * height * 4) as usize],
                width,
                height,
            }
        }

        pub fn set(&mut self, x: i32, y: i32, color: [u8; 4]) {
            if x < 0 || y < 0 || x >= self.width || y >= self.height {
                return;
            }
            let index = ((y * self.width + x) * 4) as usize;
            self.pixels[index..index + 4].copy_from_slice(&color);
        }

        pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
            for py in y..y + h {
                for px in x..x + w {
                    self.set(px, py, color);
                }
            }
        }

        pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, color: [u8; 4]) {
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    if dx * dx + dy * dy <= radius * radius {
                        self.set(cx + dx, cy + dy, color);
                    }
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn fill_round_rect(
            &mut self,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            radius: i32,
            color: [u8; 4],
        ) {
            for py in y..y + h {
                for px in x..x + w {
                    if inside_round_rect(x, y, w, h, radius, px, py) {
                        self.set(px, py, color);
                    }
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        pub fn stroke_round_rect(
            &mut self,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            radius: i32,
            thickness: i32,
            color: [u8; 4],
        ) {
            self.fill_round_rect(x, y, w, h, radius, color);
            self.fill_round_rect(
                x + thickness,
                y + thickness,
                w - thickness * 2,
                h - thickness * 2,
                (radius - thickness).max(0),
                CLEAR,
            );
        }

        #[allow(clippy::too_many_arguments)]
        pub fn stroke_arc(
            &mut self,
            cx: i32,
            cy: i32,
            radius: i32,
            thickness: i32,
            start_deg: f64,
            end_deg: f64,
            color: [u8; 4],
        ) {
            let steps = 120;
            for step in 0..=steps {
                let angle = start_deg + (end_deg - start_deg) * step as f64 / steps as f64;
                let radians = angle.to_radians();
                let px = cx + (radius as f64 * radians.cos()).round() as i32;
                let py = cy + (radius as f64 * radians.sin()).round() as i32;
                self.fill_circle(px, py, thickness / 2, color);
            }
        }

        pub fn stroke_line(
            &mut self,
            x0: i32,
            y0: i32,
            x1: i32,
            y1: i32,
            thickness: i32,
            color: [u8; 4],
        ) {
            let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
            for step in 0..=steps {
                let t = step as f64 / steps as f64;
                let x = x0 + ((x1 - x0) as f64 * t).round() as i32;
                let y = y0 + ((y1 - y0) as f64 * t).round() as i32;
                self.fill_circle(x, y, thickness / 2, color);
            }
        }

        pub fn into_image(self) -> image::RgbaImage {
            image::RgbaImage::from_raw(self.width as u32, self.height as u32, self.pixels)
                .unwrap_or_else(|| image::RgbaImage::new(self.width as u32, self.height as u32))
        }
    }

    fn inside_round_rect(x: i32, y: i32, w: i32, h: i32, radius: i32, px: i32, py: i32) -> bool {
        let lx = px - x;
        let ly = py - y;
        if lx < 0 || ly < 0 || lx >= w || ly >= h {
            return false;
        }
        let r = radius.min(w / 2).min(h / 2);
        if r <= 1 {
            return true;
        }
        let dx = if lx < r {
            r - lx
        } else if lx >= w - r {
            lx - (w - r) + 1
        } else {
            0
        };
        let dy = if ly < r {
            r - ly
        } else if ly >= h - r {
            ly - (h - r) + 1
        } else {
            0
        };
        dx * dx + dy * dy <= r * r
    }

    /// 在 52×52 绘制区内画出设备轮廓；未知类别回退为电池轮廓。
    pub fn draw_device_glyph(canvas: &mut Canvas, kind: &str, x: i32, y: i32, color: [u8; 4]) {
        match kind {
            "mouse" => {
                canvas.stroke_round_rect(x + 14, y + 4, 24, 44, 12, 4, color);
                canvas.stroke_line(x + 26, y + 6, x + 26, y + 18, 3, color);
                canvas.fill_rect(x + 16, y + 22, 20, 3, color);
            }
            "keyboard" => {
                canvas.stroke_round_rect(x + 2, y + 16, 48, 20, 4, 4, color);
                for row in 0..2 {
                    for col in 0..4 {
                        canvas.fill_rect(x + 10 + col * 8, y + 22 + row * 6, 4, 2, color);
                    }
                }
                canvas.fill_rect(x + 18, y + 32, 16, 2, color);
            }
            "headset" => {
                canvas.stroke_arc(x + 26, y + 28, 17, 5, 180.0, 360.0, color);
                canvas.fill_round_rect(x + 3, y + 26, 11, 18, 4, color);
                canvas.fill_round_rect(x + 38, y + 26, 11, 18, 4, color);
            }
            "speaker" => {
                canvas.stroke_round_rect(x + 14, y + 4, 24, 44, 7, 4, color);
                canvas.fill_circle(x + 26, y + 15, 4, color);
                canvas.fill_circle(x + 26, y + 32, 6, color);
            }
            "display" => {
                canvas.stroke_round_rect(x + 3, y + 8, 46, 28, 4, 4, color);
                canvas.fill_rect(x + 22, y + 36, 8, 8, color);
                canvas.fill_rect(x + 13, y + 44, 26, 4, color);
            }
            "gamepad" => {
                canvas.stroke_round_rect(x + 3, y + 16, 46, 20, 10, 4, color);
                canvas.fill_circle(x + 14, y + 26, 4, color);
                canvas.fill_circle(x + 38, y + 26, 4, color);
            }
            _ => {
                canvas.stroke_round_rect(x + 8, y + 12, 32, 28, 5, 4, color);
                canvas.fill_rect(x + 40, y + 20, 5, 12, color);
                canvas.fill_rect(x + 13, y + 21, 14, 10, color);
            }
        }
    }
}

/// macOS 单色合成图标：铃铛 + 设备轮廓 + 电量百分比。
///
/// 菜单栏模板图只使用 alpha 通道，绘制时统一填白色；先按 4× 超采样绘制，
/// 再降采样到 2×（36px 高，对应菜单栏 18pt），获得平滑边缘。
mod macos_icon {
    #![allow(dead_code)]

    use std::sync::OnceLock;

    use super::draw;
    use super::TrayDevice;

    /// 合成图最终高度（2× 像素）。
    pub const FINAL_HEIGHT: u32 = 36;
    /// 绘制超采样倍率（每 pt 4px）。
    const SCALE: i32 = 4;
    const ICON_HEIGHT: i32 = 18 * SCALE;
    const FONT_PIXEL: i32 = 6;
    const FONT_CHAR_WIDTH: i32 = FONT_PIXEL * 5;
    const FONT_CHAR_GAP: i32 = 4;
    const FONT_CHAR_ADVANCE: i32 = FONT_CHAR_WIDTH + FONT_CHAR_GAP;
    const FONT_HEIGHT: i32 = FONT_PIXEL * 7;
    const FONT_TOP: i32 = (ICON_HEIGHT - FONT_HEIGHT) / 2;
    const BELL_SIZE: i32 = 60;
    const BELL_GAP: i32 = 12;
    const GLYPH_SIZE: i32 = 52;
    const GLYPH_TEXT_GAP: i32 = 8;
    const DEVICE_SEPARATOR: i32 = 28;
    const RIGHT_PAD: i32 = 4;
    const DEVICE_LIMIT: usize = super::TITLE_DEVICE_LIMIT;

    pub const BELL_TEMPLATE_BYTES: &[u8] = include_bytes!("../../../resources/trayTemplate@2x.png");

    /// 5×7 点阵字模：0-9 与 `%`。
    fn font_rows(ch: char) -> Option<[u8; 7]> {
        let rows = match ch {
            '0' => [
                0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
            ],
            '1' => [
                0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
            ],
            '2' => [
                0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
            ],
            '3' => [
                0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
            ],
            '4' => [
                0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
            ],
            '5' => [
                0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
            ],
            '6' => [
                0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
            ],
            '7' => [
                0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
            ],
            '8' => [
                0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
            ],
            '9' => [
                0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
            ],
            '%' => [
                0b11000, 0b11001, 0b00010, 0b00100, 0b01000, 0b10011, 0b00011,
            ],
            _ => return None,
        };
        Some(rows)
    }

    fn text_width(text: &str) -> i32 {
        let count = text.chars().count() as i32;
        if count == 0 {
            0
        } else {
            count * FONT_CHAR_ADVANCE - FONT_CHAR_GAP
        }
    }

    fn draw_text(canvas: &mut draw::Canvas, x: i32, y: i32, text: &str) {
        for (index, ch) in text.chars().enumerate() {
            let Some(rows) = font_rows(ch) else {
                continue;
            };
            let origin_x = x + index as i32 * FONT_CHAR_ADVANCE;
            for (row, bits) in rows.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0b10000 >> col) != 0 {
                        canvas.fill_rect(
                            origin_x + col * FONT_PIXEL,
                            y + row as i32 * FONT_PIXEL,
                            FONT_PIXEL,
                            FONT_PIXEL,
                            draw::WHITE,
                        );
                    }
                }
            }
        }
    }

    fn bell_image() -> Option<&'static image::RgbaImage> {
        static BELL: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
        BELL.get_or_init(|| {
            let source = image::load_from_memory(BELL_TEMPLATE_BYTES)
                .ok()?
                .to_rgba8();
            Some(image::imageops::resize(
                &source,
                BELL_SIZE as u32,
                BELL_SIZE as u32,
                image::imageops::FilterType::Triangle,
            ))
        })
        .as_ref()
    }

    fn draw_bell(canvas: &mut draw::Canvas, x: i32, y: i32) {
        let Some(bell) = bell_image() else {
            return;
        };
        for (px, py, pixel) in bell.enumerate_pixels() {
            let alpha = pixel[3];
            if alpha > 0 {
                canvas.set(x + px as i32, y + py as i32, [255, 255, 255, alpha]);
            }
        }
    }

    /// 按电量升序取最低 2 台。
    pub fn display_devices(devices: &[TrayDevice]) -> Vec<&TrayDevice> {
        let mut sorted: Vec<&TrayDevice> = devices.iter().collect();
        sorted.sort_by_key(|device| device.percent);
        sorted.truncate(DEVICE_LIMIT);
        sorted
    }

    fn percent_text(device: &TrayDevice) -> String {
        format!("{}%", device.percent)
    }

    fn layout_width(devices: &[TrayDevice]) -> i32 {
        let shown = display_devices(devices);
        let mut width = BELL_SIZE;
        if !shown.is_empty() {
            width += BELL_GAP;
        }
        for (index, device) in shown.iter().enumerate() {
            if index > 0 {
                width += DEVICE_SEPARATOR;
            }
            width += GLYPH_SIZE + GLYPH_TEXT_GAP + text_width(&percent_text(device));
        }
        width + RIGHT_PAD
    }

    /// 合成图最终宽度（2× 像素，保证偶数便于降采样）。
    pub fn icon_width(devices: &[TrayDevice]) -> u32 {
        let width = layout_width(devices);
        (((width + 1) & !1) / 2) as u32
    }

    /// 渲染合成图，返回 RGBA 像素与最终宽度（2× 像素）。
    pub fn render(devices: &[TrayDevice]) -> (Vec<u8>, u32) {
        let width = (layout_width(devices) + 1) & !1;
        let mut canvas = draw::Canvas::new(width, ICON_HEIGHT);
        draw_bell(&mut canvas, 0, (ICON_HEIGHT - BELL_SIZE) / 2);

        let shown = display_devices(devices);
        if !shown.is_empty() {
            let mut x = BELL_SIZE + BELL_GAP;
            for (index, device) in shown.iter().enumerate() {
                if index > 0 {
                    canvas.fill_rect(x + DEVICE_SEPARATOR / 2 - 2, 28, 4, 16, draw::WHITE);
                    x += DEVICE_SEPARATOR;
                }
                draw::draw_device_glyph(
                    &mut canvas,
                    &device.kind,
                    x,
                    (ICON_HEIGHT - GLYPH_SIZE) / 2,
                    draw::WHITE,
                );
                x += GLYPH_SIZE + GLYPH_TEXT_GAP;
                let text = percent_text(device);
                draw_text(&mut canvas, x, FONT_TOP, &text);
                x += text_width(&text);
            }
        }

        let image = canvas.into_image();
        let resized = image::imageops::resize(
            &image,
            (width / 2) as u32,
            FINAL_HEIGHT,
            image::imageops::FilterType::Triangle,
        );
        (resized.into_raw(), (width / 2) as u32)
    }
}

/// Windows 方形托盘图标：设备轮廓 + 底部电量进度条（状态色）。
///
/// Windows 通知区域只显示方形图标且不支持图标旁文字，因此展示最低电量设备的
/// 轮廓，并用颜色与进度条长度表达电量；具体百分比仍在 tooltip 与菜单中。
mod windows_icon {
    #![allow(dead_code)]

    use super::draw;
    use super::{battery_level, lowest_device, BatteryLevel, TrayDevice};

    /// 输出图标边长（像素）。
    pub const SIZE: u32 = 32;
    /// 绘制画布边长（2× 超采样）。
    const CANVAS: i32 = 64;
    const GLYPH_X: i32 = 6;
    const GLYPH_Y: i32 = 1;
    const BAR_X: i32 = 10;
    const BAR_Y: i32 = 56;
    const BAR_W: i32 = 44;
    const BAR_H: i32 = 6;

    fn level_color(level: BatteryLevel) -> [u8; 4] {
        match level {
            BatteryLevel::Green => [34, 197, 94, 255],
            BatteryLevel::Amber => [234, 179, 8, 255],
            BatteryLevel::Red => [239, 68, 68, 255],
            BatteryLevel::Blue => [59, 130, 246, 255],
            BatteryLevel::Gray => [148, 163, 184, 255],
        }
    }

    /// 渲染 Windows 托盘图标；无设备时返回 `None`（由调用方恢复默认图标）。
    pub fn render(devices: &[TrayDevice]) -> Option<(Vec<u8>, u32)> {
        let primary = lowest_device(devices)?;
        let color = level_color(battery_level(devices));
        let mut canvas = draw::Canvas::new(CANVAS, CANVAS);

        draw::draw_device_glyph(&mut canvas, &primary.kind, GLYPH_X, GLYPH_Y, color);

        // 电量进度条：灰色底 + 状态色填充，长度按百分比缩放。
        canvas.fill_round_rect(BAR_X, BAR_Y, BAR_W, BAR_H, BAR_H / 2, [148, 163, 184, 96]);
        if primary.percent > 0 {
            let width =
                ((BAR_W as i64 * primary.percent + 50) / 100).clamp(BAR_H as i64, BAR_W as i64);
            canvas.fill_round_rect(BAR_X, BAR_Y, width as i32, BAR_H, BAR_H / 2, color);
        }

        let resized = image::imageops::resize(
            &canvas.into_image(),
            SIZE,
            SIZE,
            image::imageops::FilterType::Triangle,
        );
        Some((resized.into_raw(), SIZE))
    }
}

/// 菜单顶部的电量概览（禁用项文案）。
pub fn summary_line(devices: &[TrayDevice], enabled: bool) -> String {
    if !enabled {
        return "外设电量显示已关闭".to_string();
    }
    if devices.is_empty() {
        return "未检测到可读电量的设备".to_string();
    }
    format!("外设电量：{} 台设备", devices.len())
}

/// 单个设备的菜单条目文案。
pub fn device_menu_label(device: &TrayDevice) -> String {
    let mut label = format!("{} · {}%", device.name, device.percent);
    if device.charging {
        label.push_str("（充电中）");
    } else if device.stale {
        label.push_str("（上次读数）");
    }
    label
}

/// tooltip 的电量行。
pub fn tooltip_battery_line(devices: &[TrayDevice], enabled: bool) -> String {
    if !enabled {
        return "外设电量：已关闭".to_string();
    }
    if devices.is_empty() {
        return "外设电量：未检测到可读电量的设备".to_string();
    }
    let items: Vec<String> = devices
        .iter()
        .take(TOOLTIP_DEVICE_LIMIT)
        .map(|device| format!("{} {}%", device.name, device.percent))
        .collect();
    let mut line = format!("外设电量：{}", items.join(" · "));
    if devices.len() > TOOLTIP_DEVICE_LIMIT {
        line.push_str(&format!(" 等 {} 台", devices.len()));
    }
    line
}

/// 组合 tooltip：第一行行情，第二行外设电量。
pub fn compose_tooltip(market_line: &str, battery_line: &str) -> String {
    format!("{market_line}\n{battery_line}")
}

/// 当前最低电量设备对应的状态色。
pub fn battery_level(devices: &[TrayDevice]) -> BatteryLevel {
    let Some(primary) = lowest_device(devices) else {
        return BatteryLevel::Gray;
    };
    if primary.charging {
        return BatteryLevel::Blue;
    }
    if primary.percent <= 20 {
        BatteryLevel::Red
    } else if primary.percent <= 60 {
        BatteryLevel::Amber
    } else {
        BatteryLevel::Green
    }
}

/// 低电量通知去重状态机。
///
/// `notified` 保存已经提醒过且尚未重新武装的设备键；设备充电、读数变为 stale、
/// 电量回升超过阈值 +5 或从快照中消失时移除，下次跌破阈值重新提醒。
#[derive(Debug, Default)]
pub struct LowBatteryTracker {
    notified: HashSet<String>,
}

impl LowBatteryTracker {
    pub fn clear(&mut self) {
        self.notified.clear();
    }

    /// 观察一轮设备电量，返回本轮需要发送通知的设备。
    pub fn observe(&mut self, devices: &[TrayDevice], threshold: i64) -> Vec<TrayDevice> {
        let present: HashSet<&str> = devices.iter().map(|device| device.key.as_str()).collect();
        self.notified.retain(|key| present.contains(key.as_str()));

        let mut due = Vec::new();
        for device in devices {
            if device.charging || device.stale {
                self.notified.remove(&device.key);
                continue;
            }
            if device.percent <= threshold {
                if self.notified.insert(device.key.clone()) {
                    due.push(device.clone());
                }
            } else if device.percent > threshold + LOW_BATTERY_REARM_MARGIN {
                self.notified.remove(&device.key);
            }
        }
        due
    }
}

/// 托盘运行期状态：设置唤醒信号与各渲染产物的签名缓存。
#[derive(Default)]
pub struct TrayService {
    wake: tokio::sync::Notify,
    tracker: Mutex<LowBatteryTracker>,
    icon: Mutex<Option<String>>,
    menu: Mutex<Option<String>>,
}

impl TrayService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 唤醒调度器立即刷新（设置变更或手动刷新）。
    pub fn request_refresh(&self) {
        self.wake.notify_one();
    }

    /// macOS 菜单栏合成图标：铃铛 + 设备轮廓 + 电量百分比，模板图随系统深浅色反色。
    #[cfg(target_os = "macos")]
    fn set_macos_icon(&self, tray: &TrayIcon<tauri::Wry>, devices: &[TrayDevice], enabled: bool) {
        let shown = macos_icon::display_devices(devices);
        let signature = if !enabled || shown.is_empty() {
            "bell".to_string()
        } else {
            let mut signature = String::from("icon");
            for device in shown {
                signature.push_str(&format!(
                    ";{}|{}|{}|{}",
                    device.key, device.percent, device.charging, device.kind
                ));
            }
            signature
        };
        if self.icon.lock().as_deref() == Some(signature.as_str()) {
            return;
        }
        let result = if signature == "bell" {
            tauri::image::Image::from_bytes(macos_icon::BELL_TEMPLATE_BYTES)
                .and_then(|image| tray.set_icon_with_as_template(Some(image), true))
        } else {
            let (pixels, width) = macos_icon::render(devices);
            tray.set_icon_with_as_template(
                Some(tauri::image::Image::new_owned(
                    pixels,
                    width,
                    macos_icon::FINAL_HEIGHT,
                )),
                true,
            )
        };
        if result.is_ok() {
            *self.icon.lock() = Some(signature);
        }
    }

    /// Windows 托盘图标：设备轮廓 + 电量进度条；其他平台仅在单元测试中使用。
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn set_icon(&self, tray: &TrayIcon<tauri::Wry>, devices: &[TrayDevice], enabled: bool) {
        let rendered = if enabled {
            windows_icon::render(devices)
        } else {
            None
        };
        let signature = match &rendered {
            Some(_) => {
                let primary = lowest_device(devices);
                match primary {
                    Some(device) => format!(
                        "win:{:?}:{}:{}:{}",
                        battery_level(devices),
                        device.kind,
                        device.percent,
                        device.charging
                    ),
                    None => "default".to_string(),
                }
            }
            None => "default".to_string(),
        };
        if self.icon.lock().as_deref() == Some(signature.as_str()) {
            return;
        }
        let result = match rendered {
            Some((pixels, size)) => {
                tray.set_icon(Some(tauri::image::Image::new_owned(pixels, size, size)))
            }
            None => tauri::image::Image::from_bytes(DEFAULT_ICON_BYTES)
                .and_then(|image| tray.set_icon(Some(image))),
        };
        if result.is_ok() {
            *self.icon.lock() = Some(signature);
        }
    }

    fn set_menu(
        &self,
        app: &AppHandle,
        tray: &TrayIcon<tauri::Wry>,
        devices: &[TrayDevice],
        enabled: bool,
    ) {
        let mut signature = if enabled {
            "1".to_string()
        } else {
            "0".to_string()
        };
        for device in devices {
            signature.push_str(&format!(
                ";{}|{}|{}|{}",
                device.key, device.percent, device.charging, device.stale
            ));
        }
        if self.menu.lock().as_deref() == Some(signature.as_str()) {
            return;
        }
        let Ok(menu) = build_menu(app, devices, enabled) else {
            return;
        };
        if tray.set_menu(Some(menu)).is_ok() {
            *self.menu.lock() = Some(signature);
        }
    }
}

const DEFAULT_ICON_BYTES: &[u8] = include_bytes!("../../icons/32x32.png");

/// 构建完整托盘菜单：电量区 + 操作区 + 原有应用菜单。
fn build_menu(
    app: &AppHandle,
    devices: &[TrayDevice],
    enabled: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let header = MenuItem::with_id(
        app,
        MENU_HEADER,
        summary_line(devices, enabled),
        false,
        None::<&str>,
    )?;
    let mut device_items = Vec::with_capacity(devices.len());
    for device in devices {
        device_items.push(MenuItem::with_id(
            app,
            format!("{DEVICE_MENU_PREFIX}{}", device.key),
            device_menu_label(device),
            true,
            None::<&str>,
        )?);
    }
    let sep_top = PredefinedMenuItem::separator(app)?;
    let settings = MenuItem::with_id(app, MENU_SETTINGS, "设置", true, None::<&str>)?;
    let sep_middle = PredefinedMenuItem::separator(app)?;
    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let market = MenuItem::with_id(app, "market", "打开行情", true, None::<&str>)?;
    let sep_bottom = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    let mut items: Vec<&dyn IsMenuItem<tauri::Wry>> = Vec::new();
    items.push(&header);
    for item in &device_items {
        items.push(item);
    }
    items.push(&sep_top);
    items.push(&settings);
    items.push(&sep_middle);
    items.push(&show);
    items.push(&market);
    items.push(&sep_bottom);
    items.push(&quit);
    Menu::with_items(app, &items)
}

/// 初始菜单：应用启动时设备数据尚未采集，先构建「读取中」状态。
pub fn initial_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    build_menu(app, &[], true)
}

fn market_tooltip_line(service: &MarketService) -> String {
    let state = service.state();
    let shanghai = state
        .snapshot
        .indices
        .iter()
        .find(|quote| quote.symbol == "sh000001");
    match shanghai {
        Some(quote) if !quote.missing && quote.price.is_some() => format!(
            "上证指数 {:.2} {:+.2}%",
            quote.price.unwrap_or(0.0),
            quote.change_percent.unwrap_or(0.0)
        ),
        _ => "上证指数 --".to_string(),
    }
}

/// 统一刷新托盘 tooltip：行情行 + 外设电量行。
///
/// 行情调度器、电量调度器与设置变更都调用本函数，避免互相覆盖。
pub fn refresh_tooltip(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let settings = state.settings.get();
    let snapshot = state.devices.state().snapshot;
    let devices = battery_devices(&snapshot.peripherals);
    let text = compose_tooltip(
        &market_tooltip_line(&state.market),
        &tooltip_battery_line(&devices, settings.tray_battery_enabled),
    );
    let _ = tray.set_tooltip(Some(text));
}

fn apply_display(
    app: &AppHandle,
    service: &TrayService,
    devices: &[TrayDevice],
    settings: &AppSettings,
) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let enabled = settings.tray_battery_enabled;

    #[cfg(target_os = "macos")]
    {
        service.set_macos_icon(&tray, devices, enabled);
    }

    #[cfg(target_os = "windows")]
    {
        service.set_icon(&tray, devices, enabled);
    }

    service.set_menu(app, &tray, devices, enabled);
    refresh_tooltip(app);
}

/// 执行一轮托盘电量刷新并更新展示。
async fn refresh_once(app: &AppHandle) {
    let Some((devices, service, settings)) = app.try_state::<AppState>().map(|state| {
        (
            state.devices.clone(),
            state.tray.clone(),
            state.settings.get(),
        )
    }) else {
        return;
    };

    if !settings.tray_battery_enabled {
        service.tracker.lock().clear();
        let snapshot = devices.state().snapshot;
        apply_display(
            app,
            &service,
            &battery_devices(&snapshot.peripherals),
            &settings,
        );
        return;
    }

    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        devices.refresh(DeviceRefreshScope::Peripherals)
    })
    .await;
    let Ok(snapshot) = snapshot else {
        return;
    };

    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: snapshot.clone(),
        },
    );

    let display = battery_devices(&snapshot.peripherals);
    if settings.tray_low_battery_notify {
        let due = service
            .tracker
            .lock()
            .observe(&display, settings.tray_low_battery_threshold);
        for device in due {
            notify_low_battery(app, &device);
        }
    } else {
        service.tracker.lock().clear();
    }

    apply_display(app, &service, &display, &settings);
}

fn notify_low_battery(app: &AppHandle, device: &TrayDevice) {
    let _ = app
        .notification()
        .builder()
        .title("外设电量不足")
        .body(format!(
            "{} 电量仅剩 {}%，请及时充电",
            device.name, device.percent
        ))
        .show();
}

/// 启动托盘电量调度器：按设置间隔刷新，设置变更时立即唤醒。
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let Some((service, interval)) = app.try_state::<AppState>().map(|state| {
                (
                    state.tray.clone(),
                    state.settings.get().tray_battery_refresh_sec,
                )
            }) else {
                break;
            };
            refresh_once(&app).await;
            let seconds = interval.clamp(5, 3600) as u64;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
                _ = service.wake.notified() => {}
            }
        }
    });
}

fn open_devices(app: &AppHandle) {
    crate::show_main(app);
    let _ = app.emit("market:navigate", "devices");
}

/// 处理托盘菜单事件；返回 `true` 表示已处理。
pub fn handle_menu_event(app: &AppHandle, id: &str) -> bool {
    match id {
        MENU_SETTINGS => {
            crate::show_main(app);
            let _ = app.emit("settings:open", ());
            true
        }
        "show" => {
            crate::show_main(app);
            true
        }
        "market" => {
            crate::show_main(app);
            let _ = app.emit("market:navigate", "market");
            true
        }
        "quit" => {
            if let Some(state) = app.try_state::<AppState>() {
                state
                    .quitting
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                // 退出前停止采集、断开观看端并注销 mDNS，避免端口与设备残留。
                state.deskmate.shutdown();
            }
            app.exit(0);
            true
        }
        _ if id.starts_with(DEVICE_MENU_PREFIX) => {
            open_devices(app);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::devices::model::{BatteryInfo, ConnectionInfo};

    fn peripheral(id: &str, name: &str, percent: Option<f64>) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: "mouse".to_string(),
            connection: ConnectionInfo::default(),
            connected: true,
            battery: percent.map(|percent| BatteryInfo {
                percent: Some(percent),
                charging: false,
                source: "hidpp".to_string(),
                updated_at: Some(1_000),
                stale: false,
            }),
            ..PeripheralInfo::default()
        }
    }

    fn tray_device(key: &str, name: &str, percent: i64) -> TrayDevice {
        tray_device_of("mouse", key, name, percent)
    }

    fn tray_device_of(kind: &str, key: &str, name: &str, percent: i64) -> TrayDevice {
        TrayDevice {
            key: key.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            percent,
            charging: false,
            stale: false,
        }
    }

    #[test]
    fn battery_devices_keep_only_connected_readable() {
        let mut offline = peripheral("id-2", "离线鼠标", Some(50.0));
        offline.connected = false;
        let peripherals = vec![
            peripheral("id-1", "MX Master 3", Some(85.4)),
            peripheral("id-2", "无线键盘", None),
            offline,
            peripheral("id-3", "断连耳机", Some(10.0)),
        ];
        let devices = battery_devices(&peripherals);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "MX Master 3");
        assert_eq!(devices[0].percent, 85);
        assert_eq!(devices[0].key, "id:id-1");
        assert_eq!(devices[0].kind, "mouse");
        assert_eq!(devices[1].name, "断连耳机");
        assert_eq!(devices[1].percent, 10);
    }

    #[test]
    fn battery_devices_fallback_name_and_dedupe() {
        let mut nameless = peripheral("", "", Some(40.0));
        nameless.kind = "keyboard".to_string();
        let peripherals = vec![
            nameless,
            peripheral("", "", Some(30.0)),
            peripheral("id-1", "很长很长很长很长很长很长的设备名称", Some(99.0)),
        ];
        let devices = battery_devices(&peripherals);
        assert_eq!(devices.len(), 2);
        // 空 id 按小写名称去重；名称缺失时回退品类文案。
        assert_eq!(devices[0].name, "键盘");
        assert_eq!(devices[0].key, "name:");
        assert_eq!(devices[0].kind, "keyboard");
        assert!(devices[1].name.chars().count() <= NAME_CHAR_LIMIT);
    }

    #[test]
    fn battery_devices_skip_out_of_range_percent() {
        let peripherals = vec![
            peripheral("id-1", "A", Some(-1.0)),
            peripheral("id-2", "B", Some(101.0)),
            peripheral("id-3", "C", Some(f64::NAN)),
            peripheral("id-4", "D", Some(0.0)),
            peripheral("id-5", "E", Some(100.0)),
        ];
        let devices = battery_devices(&peripherals);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].percent, 0);
        assert_eq!(devices[1].percent, 100);
    }

    #[test]
    fn macos_icon_orders_and_limits_devices() {
        let devices = vec![
            tray_device("a", "A", 85),
            tray_device("b", "B", 15),
            tray_device("c", "C", 43),
        ];
        let shown = super::macos_icon::display_devices(&devices);
        assert_eq!(
            shown
                .iter()
                .map(|device| device.percent)
                .collect::<Vec<_>>(),
            vec![15, 43]
        );
    }

    #[test]
    fn macos_icon_width_grows_with_content() {
        let short = super::macos_icon::icon_width(&[tray_device_of("keyboard", "k", "K3", 9)]);
        let long = super::macos_icon::icon_width(&[tray_device_of("keyboard", "k", "K3", 100)]);
        assert!(long > short);

        let single = super::macos_icon::icon_width(&[tray_device_of("keyboard", "k", "K3", 97)]);
        let double = super::macos_icon::icon_width(&[
            tray_device_of("mouse", "m", "MX", 99),
            tray_device_of("keyboard", "k", "K3", 100),
        ]);
        assert!(double > single);
        // 两台三位数设备仍在菜单栏可接受宽度内。
        assert!(double <= 260);
    }

    #[test]
    fn macos_icon_limits_to_two_devices() {
        let three = super::macos_icon::icon_width(&[
            tray_device_of("mouse", "m", "MX", 50),
            tray_device_of("keyboard", "k", "K3", 50),
            tray_device_of("headset", "h", "Buds", 50),
        ]);
        let two = super::macos_icon::icon_width(&[
            tray_device_of("mouse", "m", "MX", 50),
            tray_device_of("keyboard", "k", "K3", 50),
        ]);
        assert_eq!(three, two);
    }

    #[test]
    fn macos_icon_render_produces_template_buffer() {
        let (pixels, width) =
            super::macos_icon::render(&[tray_device_of("keyboard", "k", "K3", 97)]);
        assert!(width > 0);
        assert_eq!(
            pixels.len(),
            (width * super::macos_icon::FINAL_HEIGHT * 4) as usize
        );
        assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        // 模板图只使用 alpha，颜色统一为白色。
        let opaque = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .find(|pixel| pixel[3] == 255)
            .expect("opaque pixel");
        assert_eq!(&opaque[..3], &[255, 255, 255]);
    }

    #[test]
    fn macos_icon_differs_by_device_kind() {
        let mouse = super::macos_icon::render(&[tray_device_of("mouse", "m", "MX", 50)]);
        let headset = super::macos_icon::render(&[tray_device_of("headset", "h", "Buds", 50)]);
        assert_eq!(mouse.1, headset.1);
        assert_ne!(mouse.0, headset.0);
    }

    #[test]
    fn macos_icon_without_devices_renders_bell_only() {
        let (pixels, width) = super::macos_icon::render(&[]);
        assert_eq!(width, super::macos_icon::icon_width(&[]));
        assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
    }

    #[test]
    fn summary_and_tooltip_lines_cover_states() {
        let devices = vec![tray_device("a", "MX", 85)];
        assert_eq!(summary_line(&devices, true), "外设电量：1 台设备");
        assert_eq!(summary_line(&devices, false), "外设电量显示已关闭");
        assert_eq!(summary_line(&[], true), "未检测到可读电量的设备");
        assert_eq!(tooltip_battery_line(&devices, true), "外设电量：MX 85%");
        assert_eq!(tooltip_battery_line(&devices, false), "外设电量：已关闭");
        assert_eq!(
            tooltip_battery_line(&[], true),
            "外设电量：未检测到可读电量的设备"
        );
        assert_eq!(
            compose_tooltip("上证指数 3200.00 +0.50%", "外设电量：MX 85%"),
            "上证指数 3200.00 +0.50%\n外设电量：MX 85%"
        );
    }

    #[test]
    fn tooltip_line_truncates_after_limit() {
        let devices: Vec<TrayDevice> = (0..6)
            .map(|index| tray_device(&format!("id-{index}"), "MX", 50))
            .collect();
        let line = tooltip_battery_line(&devices, true);
        assert!(line.contains("等 6 台"));
    }

    #[test]
    fn device_menu_label_marks_charging_and_stale() {
        let mut charging = tray_device("a", "MX", 85);
        charging.charging = true;
        assert_eq!(device_menu_label(&charging), "MX · 85%（充电中）");

        let mut stale = tray_device("a", "MX", 85);
        stale.stale = true;
        assert_eq!(device_menu_label(&stale), "MX · 85%（上次读数）");
        assert_eq!(device_menu_label(&tray_device("a", "MX", 85)), "MX · 85%");
    }

    #[test]
    fn battery_level_thresholds() {
        let level = |percent: i64, charging: bool| {
            let mut device = tray_device("a", "MX", percent);
            device.charging = charging;
            battery_level(&[device])
        };
        assert_eq!(level(100, false), BatteryLevel::Green);
        assert_eq!(level(61, false), BatteryLevel::Green);
        assert_eq!(level(60, false), BatteryLevel::Amber);
        assert_eq!(level(21, false), BatteryLevel::Amber);
        assert_eq!(level(20, false), BatteryLevel::Red);
        assert_eq!(level(0, false), BatteryLevel::Red);
        assert_eq!(level(15, true), BatteryLevel::Blue);
        assert_eq!(battery_level(&[]), BatteryLevel::Gray);
    }

    #[test]
    fn windows_icon_renders_colored_glyph_and_level_bar() {
        let (pixels, size) =
            super::windows_icon::render(&[tray_device_of("keyboard", "k", "K3", 97)])
                .expect("icon");
        assert_eq!(size, super::windows_icon::SIZE);
        assert_eq!(pixels.len(), (size * size * 4) as usize);
        // 绿色状态色出现在设备轮廓与进度条中。
        assert!(pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == [34, 197, 94]));
        // 左上角背景保持透明。
        assert_eq!(pixels[3], 0);
        // 无设备时由调用方恢复默认图标。
        assert!(super::windows_icon::render(&[]).is_none());
    }

    #[test]
    fn windows_icon_differs_by_kind_and_level() {
        let mouse =
            super::windows_icon::render(&[tray_device_of("mouse", "m", "MX", 80)]).expect("mouse");
        let keyboard = super::windows_icon::render(&[tray_device_of("keyboard", "k", "K3", 80)])
            .expect("keyboard");
        assert_eq!(mouse.1, keyboard.1);
        assert_ne!(mouse.0, keyboard.0);

        let low =
            super::windows_icon::render(&[tray_device_of("mouse", "m", "MX", 10)]).expect("low");
        let high =
            super::windows_icon::render(&[tray_device_of("mouse", "m", "MX", 90)]).expect("high");
        assert_ne!(low.0, high.0);

        let mut charging = tray_device_of("mouse", "m", "MX", 10);
        charging.charging = true;
        let blue = super::windows_icon::render(&[charging]).expect("charging");
        assert!(blue
            .0
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == [59, 130, 246]));
    }

    #[test]
    fn low_battery_notifies_once_and_rearms() {
        let mut tracker = LowBatteryTracker::default();
        let low = vec![tray_device("a", "MX", 15)];
        assert_eq!(tracker.observe(&low, 20).len(), 1);
        // 持续低电量不重复提醒。
        assert!(tracker.observe(&low, 20).is_empty());
        // 回升到阈值 +5 以上后重新武装。
        let recovered = vec![tray_device("a", "MX", 26)];
        assert!(tracker.observe(&recovered, 20).is_empty());
        assert_eq!(tracker.observe(&low, 20).len(), 1);
    }

    #[test]
    fn low_battery_ignores_charging_and_stale() {
        let mut tracker = LowBatteryTracker::default();
        let mut charging = tray_device("a", "MX", 10);
        charging.charging = true;
        assert!(tracker.observe(&[charging], 20).is_empty());

        let mut stale = tray_device("a", "MX", 10);
        stale.stale = true;
        assert!(tracker.observe(&[stale], 20).is_empty());

        // 充电会重新武装，断电后再次低电量可提醒。
        assert_eq!(tracker.observe(&[tray_device("a", "MX", 10)], 20).len(), 1);
    }

    #[test]
    fn low_battery_rearms_after_device_removed() {
        let mut tracker = LowBatteryTracker::default();
        assert_eq!(tracker.observe(&[tray_device("a", "MX", 15)], 20).len(), 1);
        assert!(tracker.observe(&[], 20).is_empty());
        assert_eq!(tracker.observe(&[tray_device("a", "MX", 15)], 20).len(), 1);
    }

    #[test]
    fn low_battery_tracks_devices_independently() {
        let mut tracker = LowBatteryTracker::default();
        let devices = vec![tray_device("a", "鼠标", 15), tray_device("b", "键盘", 19)];
        assert_eq!(tracker.observe(&devices, 20).len(), 2);
        assert!(tracker.observe(&devices, 20).is_empty());
    }
}
