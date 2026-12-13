//! 局域网发现与系统权限：可用地址枚举、mDNS 广播、屏幕录制权限与观看端名称推断。
//!
//! 纯逻辑（地址排序、UA 解析、权限 URL）与平台调用分开，便于单元测试。

use std::net::{IpAddr, Ipv4Addr};

use mdns_sd::{ServiceDaemon, ServiceInfo};

/// mDNS 服务类型。
pub const SERVICE_TYPE: &str = "_deskmate._tcp.local.";
/// mDNS 广播的服务名后缀（主机名，避免与系统服务冲突）。
const HOST_SUFFIX: &str = "deskmate.local.";
/// 无法判定时的观看端名称。
const UNKNOWN_VIEWER: &str = "未知设备";
/// 优先级：桌面端最常用的家庭 / 办公网段优先展示。
const PRIORITY_HOME: u8 = 0;
const PRIORITY_TEN: u8 = 1;
const PRIORITY_PRIVATE_172: u8 = 2;
const PRIORITY_OTHER: u8 = 3;

/// 枚举本机局域网 IPv4 地址（排除回环与 169.254 链路本地）。
///
/// 排序：192.168 优先，其次 10.，再 172.16–31，最后其他私网地址；
/// 同优先级按接口名升序，保证每次展示顺序稳定。
pub fn lan_addresses() -> Vec<String> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut entries: Vec<(u8, String, String)> = interfaces
        .into_iter()
        .filter_map(|interface| match interface.addr.ip() {
            IpAddr::V4(ip) if is_usable_lan_address(ip) => {
                Some((address_priority(ip), interface.name, ip.to_string()))
            }
            _ => None,
        })
        .collect();
    entries.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    entries.into_iter().map(|(_, _, ip)| ip).collect()
}

/// 单个 IPv4 地址的展示优先级；回环与链路本地返回 None（不参与排序）。
fn address_priority(ip: Ipv4Addr) -> u8 {
    let octets = ip.octets();
    match (octets[0], octets[1]) {
        (192, 168) => PRIORITY_HOME,
        (10, _) => PRIORITY_TEN,
        (172, second) if (16..=31).contains(&second) => PRIORITY_PRIVATE_172,
        _ => PRIORITY_OTHER,
    }
}

/// 是否为可参与访问的局域网 IPv4（非回环、非链路本地）。
pub fn is_usable_lan_address(ip: Ipv4Addr) -> bool {
    !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified()
}

/// mDNS 广播句柄：`start` 失败时返回 None，不阻断局域网服务。
pub struct MdnsAdvertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl MdnsAdvertiser {
    /// 在指定端口上注册 `_deskmate._tcp.local.`；广播失败只记录日志。
    pub fn start(port: u16, name: &str) -> Option<Self> {
        let addresses: Vec<String> = lan_addresses()
            .into_iter()
            .filter(|ip| ip.parse::<Ipv4Addr>().is_ok_and(is_usable_lan_address))
            .collect();
        if addresses.is_empty() {
            eprintln!("[deskmate] 未检测到局域网地址，跳过 mDNS 广播");
            return None;
        }
        let daemon = match ServiceDaemon::new() {
            Ok(daemon) => daemon,
            Err(error) => {
                eprintln!("[deskmate] 启动 mDNS 服务失败：{error}");
                return None;
            }
        };
        let host = format!("{}.{}", sanitize_label(name), HOST_SUFFIX);
        let instance = sanitize_label(name);
        let properties = [("v", "1"), ("name", name)];
        let service = match ServiceInfo::new(
            SERVICE_TYPE,
            &instance,
            &host,
            addresses.join(",").as_str(),
            port,
            &properties[..],
        ) {
            Ok(service) => service,
            Err(error) => {
                eprintln!("[deskmate] 构造 mDNS 服务信息失败：{error}");
                let _ = daemon.shutdown();
                return None;
            }
        };
        let fullname = service.get_fullname().to_string();
        if let Err(error) = daemon.register(service) {
            eprintln!("[deskmate] 注册 mDNS 服务失败：{error}");
            let _ = daemon.shutdown();
            return None;
        }
        Some(Self { daemon, fullname })
    }

    /// 注销广播并关闭 mDNS 守护线程。
    pub fn stop(&mut self) {
        if self.fullname.is_empty() {
            return;
        }
        if let Err(error) = self.daemon.unregister(&self.fullname) {
            eprintln!("[deskmate] 注销 mDNS 服务失败：{error}");
        }
        self.fullname.clear();
        if let Err(error) = self.daemon.shutdown() {
            eprintln!("[deskmate] 关闭 mDNS 服务失败：{error}");
        }
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        self.stop();
    }
}

/// mDNS 实例名只保留 ASCII 字母数字与 `-`，空值回退 `deskmate`。
fn sanitize_label(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "deskmate".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

/// 当前平台是否支持屏幕采集。
pub fn platform_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

/// 屏幕录制权限：macOS 用 `preflight` 预检（不弹窗），其他平台未知。
#[cfg(target_os = "macos")]
pub fn screen_permission() -> super::model::DeskMatePermission {
    use core_graphics::access::ScreenCaptureAccess;

    let access = ScreenCaptureAccess;
    // `preflight` 只查询不弹窗，避免每次状态刷新都打扰用户。
    if access.preflight() {
        super::model::DeskMatePermission::Granted
    } else {
        super::model::DeskMatePermission::Denied
    }
}

#[cfg(not(target_os = "macos"))]
pub fn screen_permission() -> super::model::DeskMatePermission {
    super::model::DeskMatePermission::Unknown
}

/// 权限设置页 URL：`kind` 为 `screen` 或 `localNetwork`。
pub fn permission_settings_url(kind: &str) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let anchor = match kind {
            "screen" => "Privacy_ScreenCapture",
            "localNetwork" => "Privacy_LocalNetwork",
            _ => return Err("未知的权限类型".to_string()),
        };
        Ok(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
    }
    #[cfg(target_os = "windows")]
    {
        match kind {
            "screen" | "localNetwork" => Ok("ms-settings:privacy".to_string()),
            _ => Err("未知的权限类型".to_string()),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = kind;
        Err("当前平台暂不支持屏幕采集权限设置".to_string())
    }
}

/// 打开系统权限设置页。
pub fn open_permission_settings(app: &tauri::AppHandle, kind: &str) -> Result<(), String> {
    let url = permission_settings_url(kind)?;
    tauri_plugin_opener::OpenerExt::opener(app)
        .open_url(url, None::<String>)
        .map_err(|error| format!("打开系统设置失败：{error}"))
}

/// 观看端平台识别规则：按特异性从高到低。
const VIEWER_PLATFORMS: [(&[&str], &str); 5] = [
    (&["ipad"], "iPad"),
    (&["iphone", "ipod"], "iPhone"),
    (&["android"], "Android 平板"),
    (&["macintosh", "mac os x"], "Mac"),
    (&["windows"], "Windows"),
];

/// 浏览器识别顺序：Edge → 国产浏览器 → Chrome → Firefox → Safari。
const VIEWER_BROWSERS: [(&[&str], &str); 6] = [
    (&["edg/", "edge/"], "Edge"),
    (&["huaweibrowser", "harmonyos"], "华为浏览器"),
    (&["miuibrowser", "xiaomi", "mibro"], "小米浏览器"),
    (&["chrome", "crios"], "Chrome"),
    (&["firefox", "fxios"], "Firefox"),
    (&["safari"], "Safari"),
];

/// 由 User-Agent 推断观看端名称，如 `iPad · Safari`；与前端 `describeViewerName` 一致。
pub fn viewer_name_from_ua(ua: &str) -> String {
    let agent = ua.trim().to_lowercase();
    if agent.is_empty() {
        return UNKNOWN_VIEWER.to_string();
    }
    let platform = match_label(&VIEWER_PLATFORMS, &agent);
    let browser = match_label(&VIEWER_BROWSERS, &agent);
    match (platform, browser) {
        (Some(platform), Some(browser)) => format!("{platform} · {browser}"),
        (Some(platform), None) => platform.to_string(),
        (None, Some(browser)) => browser.to_string(),
        (None, None) => UNKNOWN_VIEWER.to_string(),
    }
}

fn match_label<'a>(rules: &[(&'a [&'a str], &'a str)], agent: &str) -> Option<&'a str> {
    rules
        .iter()
        .find(|(patterns, _)| patterns.iter().any(|pattern| agent.contains(pattern)))
        .map(|(_, label)| *label)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IPAD_SAFARI: &str = "Mozilla/5.0 (iPad; CPU OS 16_6 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.6 Mobile/15E148 Safari/604.1";
    const ANDROID_CHROME: &str = "Mozilla/5.0 (Linux; Android 13; SM-X700) \
        AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36";
    const WINDOWS_EDGE: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
        AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36 Edg/119.0.0.0";
    const MAC_FIREFOX: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:120.0) \
        Gecko/20100101 Firefox/120.0";

    #[test]
    fn viewer_name_matches_shared_contract() {
        assert_eq!(viewer_name_from_ua(IPAD_SAFARI), "iPad · Safari");
        assert_eq!(viewer_name_from_ua(ANDROID_CHROME), "Android 平板 · Chrome");
        assert_eq!(viewer_name_from_ua(WINDOWS_EDGE), "Windows · Edge");
        assert_eq!(viewer_name_from_ua(MAC_FIREFOX), "Mac · Firefox");
        assert_eq!(
            viewer_name_from_ua("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) CriOS/120"),
            "iPhone · Chrome"
        );
        // 华为 / 小米浏览器的 UA 同时包含 Chrome 关键字，必须优先识别。
        assert_eq!(
            viewer_name_from_ua("Mozilla/5.0 (Linux; Android 12) HuaweiBrowser/12.0 Chrome/99"),
            "Android 平板 · 华为浏览器"
        );
        assert_eq!(
            viewer_name_from_ua("Mozilla/5.0 (Linux; Android 11) MiuiBrowser/17.0 Chrome/99"),
            "Android 平板 · 小米浏览器"
        );
    }

    #[test]
    fn viewer_name_falls_back_to_unknown() {
        assert_eq!(viewer_name_from_ua(""), "未知设备");
        assert_eq!(viewer_name_from_ua("   "), "未知设备");
        assert_eq!(viewer_name_from_ua("curl/8.4.0"), "未知设备");
        // 只识别到一项时仅返回该项。
        assert_eq!(viewer_name_from_ua("iPad"), "iPad");
        assert_eq!(viewer_name_from_ua("Safari"), "Safari");
    }

    #[test]
    fn address_priority_orders_common_networks() {
        let priority = |ip: &str| address_priority(ip.parse().expect("合法 IPv4"));
        assert_eq!(priority("192.168.1.5"), PRIORITY_HOME);
        assert_eq!(priority("10.0.0.3"), PRIORITY_TEN);
        assert_eq!(priority("172.16.0.9"), PRIORITY_PRIVATE_172);
        assert_eq!(priority("172.31.0.9"), PRIORITY_PRIVATE_172);
        assert_eq!(priority("172.32.0.9"), PRIORITY_OTHER);
        assert_eq!(priority("8.8.8.8"), PRIORITY_OTHER);
    }

    #[test]
    fn usable_lan_address_rejects_loopback_and_link_local() {
        assert!(is_usable_lan_address("192.168.1.5".parse().expect("IPv4")));
        assert!(!is_usable_lan_address("127.0.0.1".parse().expect("IPv4")));
        assert!(!is_usable_lan_address("169.254.1.1".parse().expect("IPv4")));
        assert!(!is_usable_lan_address("0.0.0.0".parse().expect("IPv4")));
    }

    #[test]
    fn lan_addresses_exclude_loopback_and_link_local() {
        // 真实网卡列表因机器而异，这里只校验过滤与排序不变量。
        let addresses = lan_addresses();
        for address in &addresses {
            let ip: Ipv4Addr = address.parse().expect("应只返回 IPv4");
            assert!(!ip.is_loopback(), "不应包含回环地址 {ip}");
            assert!(!ip.is_link_local(), "不应包含链路本地地址 {ip}");
        }
        let priorities: Vec<u8> = addresses
            .iter()
            .map(|address| address_priority(address.parse().expect("IPv4")))
            .collect();
        let sorted = {
            let mut clone = priorities.clone();
            clone.sort_unstable();
            clone
        };
        assert_eq!(priorities, sorted, "结果应按优先级排序");
    }

    #[test]
    fn sanitize_label_keeps_ascii_only() {
        assert_eq!(sanitize_label(""), "deskmate");
        assert_eq!(sanitize_label("我的 MacBook"), "MacBook");
        assert_eq!(sanitize_label("a b"), "a-b");
        assert_eq!(sanitize_label("---"), "deskmate");
    }

    #[test]
    fn permission_url_matches_platform() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                permission_settings_url("screen").expect("屏幕录制 URL"),
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            );
            assert_eq!(
                permission_settings_url("localNetwork").expect("本地网络 URL"),
                "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork"
            );
            assert!(permission_settings_url("bogus").is_err());
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(
                permission_settings_url("screen").expect("屏幕录制 URL"),
                "ms-settings:privacy"
            );
            assert!(permission_settings_url("bogus").is_err());
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        assert!(permission_settings_url("screen").is_err());
    }
}
