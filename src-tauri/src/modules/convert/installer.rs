//! 转换引擎应用内安装：固定包清单、流式下载、SHA-256 校验、解压与卸载。
//!
//! 目录约定（`root` 即 `app_data_dir/engines`）：
//! - `root/<engine>/`：托管安装目录，含 `engine.json`
//! - `root/.downloads/<engine>-<version>.part`：下载临时文件
//! - `root/.staging/<engine>-<uuid>/`：解压暂存，成功后整体替换 `root/<engine>`
//!
//! 安装顺序：下载 → 校验 → 解压/安装 → 写 `engine.json` → 原子替换。
//! 任何失败都会清理 `.part` 与 staging，不影响已安装的旧版本。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 下载临时目录名（位于 root 下）
const DOWNLOAD_DIR: &str = ".downloads";
/// 解压暂存目录名（位于 root 下）
const STAGING_DIR: &str = ".staging";
/// 托管元数据文件名
const RECORD_FILE: &str = "engine.json";
/// 托管来源标识
const SOURCE_MANAGED: &str = "managed";
/// 进度回调最小间隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// 速度统计滑动窗口
const SPEED_WINDOW: Duration = Duration::from_secs(2);
/// 哈希分块大小
const HASH_CHUNK: usize = 64 * 1024;
/// 取消时的错误文案
const CANCELLED_MESSAGE: &str = "已取消";
/// 建立连接超时
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// 读取空闲超时（单次读取超过该时长即视为失败）
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// 错误汇总中每条原因最多保留的字符数
const FAILURE_REASON_CHARS: usize = 100;

const PHASE_DOWNLOADING: &str = "downloading";
const PHASE_VERIFYING: &str = "verifying";
const PHASE_EXTRACTING: &str = "extracting";
const PHASE_INSTALLING: &str = "installing";
const PHASE_DONE: &str = "done";
const PHASE_CANCELLED: &str = "cancelled";
const PHASE_FAILED: &str = "failed";

// ---------------- 清单 ----------------

/// 安装包封装格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageFormat {
    /// 单个可执行文件
    RawBinary,
    /// `.tar.xz`
    TarXz,
    /// `.7z`
    SevenZ,
    /// macOS `.dmg`（内含 `*.app`）
    DmgApp,
}

/// 一条固定安装包清单。
#[derive(Debug, Clone)]
pub struct EnginePackage {
    /// ffmpeg | magick | soffice
    pub engine_id: &'static str,
    /// b6.1.1 / 7.1.2-37 / 26.8.3
    pub version: &'static str,
    /// darwin-arm64 / darwin-x64 / linux-x64 / linux-arm64 / win32-x64 / win32-arm64
    pub platform: &'static str,
    pub url: &'static str,
    /// 小写 hex
    pub sha256: &'static str,
    pub size: u64,
    pub format: PackageFormat,
    /// GPLv3 / ImageMagick License / MPL-2.0
    pub license: &'static str,
    /// 项目或下载页
    pub source_url: &'static str,
}

const FFMPEG_SOURCE: &str = "https://github.com/eugeneware/ffmpeg-static";
const MAGICK_SOURCE: &str = "https://imagemagick.org";
const SOFFICE_SOURCE: &str = "https://www.libreoffice.org";

const FFMPEG_VERSION: &str = "b6.1.1";
const MAGICK_VERSION: &str = "7.1.2-37";
const SOFFICE_VERSION: &str = "26.8.3";

/// 全部平台的固定安装包（v1）。
pub const PACKAGES: &[EnginePackage] = &[
    EnginePackage {
        engine_id: "ffmpeg",
        version: FFMPEG_VERSION,
        platform: "darwin-arm64",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-darwin-arm64",
        sha256: "a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584",
        size: 45568216,
        format: PackageFormat::RawBinary,
        license: "GPLv3",
        source_url: FFMPEG_SOURCE,
    },
    EnginePackage {
        engine_id: "ffmpeg",
        version: FFMPEG_VERSION,
        platform: "darwin-x64",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-darwin-x64",
        sha256: "ebdddc936f61e14049a2d4b549a412b8a40deeff6540e58a9f2a2da9e6b18894",
        size: 78862176,
        format: PackageFormat::RawBinary,
        license: "GPLv3",
        source_url: FFMPEG_SOURCE,
    },
    EnginePackage {
        engine_id: "ffmpeg",
        version: FFMPEG_VERSION,
        platform: "linux-x64",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-linux-x64",
        sha256: "e7e7fb30477f717e6f55f9180a70386c62677ef8a4d4d1a5d948f4098aa3eb99",
        size: 79826272,
        format: PackageFormat::RawBinary,
        license: "GPLv3",
        source_url: FFMPEG_SOURCE,
    },
    EnginePackage {
        engine_id: "ffmpeg",
        version: FFMPEG_VERSION,
        platform: "linux-arm64",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-linux-arm64",
        sha256: "6bb182d0d75d23028db82e9e4f723ca69b853d055698486e6984ddb2c06fb8ce",
        size: 51134160,
        format: PackageFormat::RawBinary,
        license: "GPLv3",
        source_url: FFMPEG_SOURCE,
    },
    EnginePackage {
        engine_id: "ffmpeg",
        version: FFMPEG_VERSION,
        platform: "win32-x64",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-win32-x64",
        sha256: "04e1307997530f9cf2fe35cba2ca7e8875ca91da02f89d6c7243df819c94ad00",
        size: 82797568,
        format: PackageFormat::RawBinary,
        license: "GPLv3",
        source_url: FFMPEG_SOURCE,
    },
    EnginePackage {
        engine_id: "magick",
        version: MAGICK_VERSION,
        platform: "darwin-arm64",
        url: "https://github.com/ImageMagick/ImageMagick/releases/download/7.1.2-37/ImageMagick-7.1.2-37-portable-Q16-macos-arm64.tar.xz",
        sha256: "615bcf64604cd29451293e1e115cebbdfd28b568a8b16793fd6c6fff89e3d52c",
        size: 9059520,
        format: PackageFormat::TarXz,
        license: "ImageMagick License",
        source_url: MAGICK_SOURCE,
    },
    EnginePackage {
        engine_id: "magick",
        version: MAGICK_VERSION,
        platform: "linux-x64",
        url: "https://github.com/ImageMagick/ImageMagick/releases/download/7.1.2-37/ImageMagick-7.1.2-37-portable-Q16-linux-x64.tar.xz",
        sha256: "177989988faf438d0b0f111ade3ebba1365ff9b72ea96d76d2cfae4a1b8b17e8",
        size: 12957100,
        format: PackageFormat::TarXz,
        license: "ImageMagick License",
        source_url: MAGICK_SOURCE,
    },
    EnginePackage {
        engine_id: "magick",
        version: MAGICK_VERSION,
        platform: "linux-arm64",
        url: "https://github.com/ImageMagick/ImageMagick/releases/download/7.1.2-37/ImageMagick-7.1.2-37-portable-Q16-linux-arm64.tar.xz",
        sha256: "377d9f23fac3741e1198b716bcc2ebbe8b6a60ef9806c405d67b504c2c6a2744",
        size: 11774556,
        format: PackageFormat::TarXz,
        license: "ImageMagick License",
        source_url: MAGICK_SOURCE,
    },
    EnginePackage {
        engine_id: "magick",
        version: MAGICK_VERSION,
        platform: "win32-x64",
        url: "https://github.com/ImageMagick/ImageMagick/releases/download/7.1.2-37/ImageMagick-7.1.2-37-portable-Q16-x64.7z",
        sha256: "117ec3da8c47a8172b6872f5fffce720714e7b2800b3e2cdfe33423282268730",
        size: 12320818,
        format: PackageFormat::SevenZ,
        license: "ImageMagick License",
        source_url: MAGICK_SOURCE,
    },
    EnginePackage {
        engine_id: "magick",
        version: MAGICK_VERSION,
        platform: "win32-arm64",
        url: "https://github.com/ImageMagick/ImageMagick/releases/download/7.1.2-37/ImageMagick-7.1.2-37-portable-Q16-arm64.7z",
        sha256: "126d13606ee2bee53fe00ac1e8b325dff84678c5befdba24121686f886d3c455",
        size: 12800226,
        format: PackageFormat::SevenZ,
        license: "ImageMagick License",
        source_url: MAGICK_SOURCE,
    },
    EnginePackage {
        engine_id: "soffice",
        version: SOFFICE_VERSION,
        platform: "darwin-arm64",
        url: "https://download.documentfoundation.org/libreoffice/stable/26.8.3/mac/aarch64/LibreOffice_26.8.3_MacOS_aarch64.dmg",
        sha256: "66524a2350123ab7dfd48c76be86f3e8e371fb2e2acb606cd0e734e9aa455454",
        size: 300731117,
        format: PackageFormat::DmgApp,
        license: "MPL-2.0",
        source_url: SOFFICE_SOURCE,
    },
    EnginePackage {
        engine_id: "soffice",
        version: SOFFICE_VERSION,
        platform: "darwin-x64",
        url: "https://download.documentfoundation.org/libreoffice/stable/26.8.3/mac/x86_64/LibreOffice_26.8.3_MacOS_x86-64.dmg",
        sha256: "b9d0061af6f447c2aa3a866a11a77d66e56fe1b7cbd7020442ade7a92a3a6f6b",
        size: 309964250,
        format: PackageFormat::DmgApp,
        license: "MPL-2.0",
        source_url: SOFFICE_SOURCE,
    },
];

/// 归一化操作系统名：`macos` → `darwin`、`windows` → `win32`。
fn normalize_os(os: &str) -> String {
    match os.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" | "mac" | "osx" => "darwin".to_string(),
        "windows" | "win32" | "win" => "win32".to_string(),
        "linux" => "linux".to_string(),
        other => other.to_string(),
    }
}

/// 归一化架构名：`aarch64` → `arm64`、`x86_64` → `x64`。
fn normalize_arch(arch: &str) -> String {
    match arch.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" | "arm" => "arm64".to_string(),
        "x86_64" | "x64" | "amd64" | "x86-64" => "x64".to_string(),
        other => other.to_string(),
    }
}

/// `darwin-arm64` 形式的平台标识。
fn platform_key(os: &str, arch: &str) -> String {
    format!("{}-{}", normalize_os(os), normalize_arch(arch))
}

/// 指定引擎在指定平台的包；`os` / `arch` 可传 `std::env::consts` 值或已归一化形式。
pub fn package_for(engine_id: &str, os: &str, arch: &str) -> Option<&'static EnginePackage> {
    let platform = platform_key(os, arch);
    PACKAGES
        .iter()
        .find(|package| package.engine_id == engine_id && package.platform == platform.as_str())
}

/// 指定引擎在指定平台是否提供应用内安装。
///
/// macOS 的 ImageMagick 官方便携包链接了 `/opt/homebrew/opt/libomp/lib/libomp.dylib`
/// 绝对路径，未安装 Homebrew libomp 的机器上装得上但跑不起来，因此不提供应用内安装
/// （`packages_for` 仍保留条目，供设置页展示官方安装方式）。
fn installable_package(engine_id: &str, os: &str, arch: &str) -> Option<&'static EnginePackage> {
    if engine_id == "magick" && normalize_os(os) == "darwin" {
        return None;
    }
    package_for(engine_id, os, arch)
}

/// 当前平台上的包；平台不在清单内（或该平台已禁用应用内安装）返回 None。
pub fn current_package(engine_id: &str) -> Option<&'static EnginePackage> {
    installable_package(engine_id, std::env::consts::OS, std::env::consts::ARCH)
}

/// 该引擎在所有平台的包（用于 UI 说明）。
pub fn packages_for(engine_id: &str) -> Vec<&'static EnginePackage> {
    PACKAGES
        .iter()
        .filter(|package| package.engine_id == engine_id)
        .collect()
}

/// 该引擎的可执行文件名候选。
fn binary_names(engine_id: &str) -> &'static [&'static str] {
    match engine_id {
        "ffmpeg" => &["ffmpeg", "ffmpeg.exe"],
        "magick" => &["magick", "magick.exe"],
        "soffice" => &["soffice", "soffice.exe"],
        _ => &[],
    }
}

// ---------------- 下载源 ----------------

/// 下载源偏好（设置 →「转换引擎」→「下载源」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPreference {
    /// 自动：优先国内镜像，失败回退官方源
    Auto,
    /// 仅使用官方源
    Official,
    /// 国内镜像优先，失败回退官方源
    Mirror,
}

const PREFERENCE_AUTO: &str = "auto";
const PREFERENCE_OFFICIAL: &str = "official";
const PREFERENCE_MIRROR: &str = "mirror";

impl DownloadPreference {
    /// 解析设置值（auto / official / mirror）；非法值回退 `Auto`。
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            PREFERENCE_OFFICIAL => Self::Official,
            PREFERENCE_MIRROR => Self::Mirror,
            _ => Self::Auto,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => PREFERENCE_AUTO,
            Self::Official => PREFERENCE_OFFICIAL,
            Self::Mirror => PREFERENCE_MIRROR,
        }
    }
}

/// 一个候选下载源。
#[derive(Debug, Clone)]
pub struct DownloadSource {
    /// official | mirror
    pub kind: &'static str,
    /// 官方源 / 国内加速 / 国内加速备用 / 清华镜像
    pub label: String,
    pub url: String,
}

const SOURCE_OFFICIAL: &str = "official";
const SOURCE_MIRROR: &str = "mirror";
const LABEL_OFFICIAL: &str = "官方源";
const LABEL_GH_DDLC: &str = "国内加速";
const LABEL_GH_PROXY: &str = "国内加速备用";
const LABEL_TUNA: &str = "清华镜像";
/// GitHub Releases 国内加速前缀（实测速度最快）
const GH_DDLC_PREFIX: &str = "https://gh.ddlc.top/";
/// GitHub Releases 国内加速备用前缀
const GH_PROXY_PREFIX: &str = "https://ghproxy.net/";
/// LibreOffice 官方路径前缀
const SOFFICE_OFFICIAL_PREFIX: &str = "https://download.documentfoundation.org/libreoffice/";
/// LibreOffice 清华镜像路径前缀
const SOFFICE_TUNA_PREFIX: &str = "https://mirrors.tuna.tsinghua.edu.cn/libreoffice/libreoffice/";

/// 官方 URL 对应的国内镜像列表（label, url，按优先级）；没有镜像时返回空。
fn mirrors_of(url: &str) -> Vec<(&'static str, String)> {
    if url.starts_with("https://github.com/") {
        return vec![
            (LABEL_GH_DDLC, format!("{GH_DDLC_PREFIX}{url}")),
            (LABEL_GH_PROXY, format!("{GH_PROXY_PREFIX}{url}")),
        ];
    }
    url.strip_prefix(SOFFICE_OFFICIAL_PREFIX)
        .map(|rest| vec![(LABEL_TUNA, format!("{SOFFICE_TUNA_PREFIX}{rest}"))])
        .unwrap_or_default()
}

/// 按偏好生成候选源顺序：`Auto` / `Mirror` = [镜像…, 官方]，`Official` = [官方]；
/// 没有可用镜像时只返回官方源。
pub fn download_sources(
    package: &EnginePackage,
    preference: DownloadPreference,
) -> Vec<DownloadSource> {
    let official = DownloadSource {
        kind: SOURCE_OFFICIAL,
        label: LABEL_OFFICIAL.to_string(),
        url: package.url.to_string(),
    };
    if preference == DownloadPreference::Official {
        return vec![official];
    }
    let mut sources: Vec<DownloadSource> = mirrors_of(package.url)
        .into_iter()
        .map(|(label, url)| DownloadSource {
            kind: SOURCE_MIRROR,
            label: label.to_string(),
            url,
        })
        .collect();
    sources.push(official);
    sources
}

/// 候选源的 1-based 尝试序号。
fn attempt_of(index: usize) -> u32 {
    index as u32 + 1
}

/// 原始二进制包落盘时使用的文件名。
fn raw_binary_name(package: &EnginePackage) -> String {
    let name = binary_names(package.engine_id)
        .first()
        .copied()
        .unwrap_or("engine");
    if package.platform.starts_with("win32") {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

// ---------------- 进度 ----------------

/// 安装进度（前端事件载荷）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInstallProgress {
    pub engine_id: String,
    /// downloading | verifying | extracting | installing | done | failed | cancelled
    pub phase: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    /// 0..100；未知总大小 None
    pub percent: Option<f64>,
    pub bytes_per_second: Option<f64>,
    pub eta_seconds: Option<u64>,
    pub error: Option<String>,
    /// official | mirror（下载阶段为当前尝试的源，后续阶段保留最后成功的源）
    pub source: Option<String>,
    /// 官方源 / 国内加速 / 国内加速备用 / 清华镜像
    pub source_label: Option<String>,
    /// 1-based 尝试序号；未知时为 0
    pub attempt: u32,
}

/// 当前正在使用的下载源（进度字段与后续阶段沿用）。
#[derive(Debug, Clone)]
struct ActiveSource {
    kind: &'static str,
    label: String,
    attempt: u32,
}

impl ActiveSource {
    fn new(source: &DownloadSource, attempt: u32) -> Self {
        Self {
            kind: source.kind,
            label: source.label.clone(),
            attempt,
        }
    }
}

/// 剩余时间（秒）；速度未知或为 0 时返回 None。
fn estimate_eta(remaining_bytes: u64, bytes_per_second: Option<f64>) -> Option<u64> {
    match bytes_per_second {
        Some(speed) if speed > 0.0 => {
            if remaining_bytes == 0 {
                Some(0)
            } else {
                Some((remaining_bytes as f64 / speed).round() as u64)
            }
        }
        _ => None,
    }
}

/// 用滑动窗口内的采样点计算速度（字节/秒）。
///
/// 保留窗口之前的最后一个采样点作为锚点，使速度在采样稀疏时也稳定。
fn window_speed(samples: &mut VecDeque<(Instant, u64)>, now: Instant) -> Option<f64> {
    while samples.len() > 2 {
        let keep_anchor = samples
            .get(1)
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) <= SPEED_WINDOW);
        if keep_anchor {
            break;
        }
        samples.pop_front();
    }
    let (first_at, first_bytes) = *samples.front()?;
    let (last_at, last_bytes) = *samples.back()?;
    let seconds = last_at.saturating_duration_since(first_at).as_secs_f64();
    if seconds <= 0.0 || last_bytes <= first_bytes {
        return None;
    }
    Some((last_bytes - first_bytes) as f64 / seconds)
}

/// 组装一条进度。
fn make_progress(
    package: &EnginePackage,
    phase: &str,
    received_bytes: u64,
    total_bytes: u64,
    bytes_per_second: Option<f64>,
    source: Option<&ActiveSource>,
) -> EngineInstallProgress {
    let percent = if total_bytes == 0 {
        None
    } else {
        Some((received_bytes.min(total_bytes) as f64 / total_bytes as f64 * 100.0).min(100.0))
    };
    let remaining = total_bytes.saturating_sub(received_bytes);
    EngineInstallProgress {
        engine_id: package.engine_id.to_string(),
        phase: phase.to_string(),
        received_bytes,
        total_bytes,
        percent,
        bytes_per_second,
        eta_seconds: estimate_eta(remaining, bytes_per_second),
        error: None,
        source: source.map(|source| source.kind.to_string()),
        source_label: source.map(|source| source.label.clone()),
        attempt: source.map_or(0, |source| source.attempt),
    }
}

/// 取消阶段的进度（保留已下载字节数）。
fn cancelled_progress(
    package: &EnginePackage,
    received_bytes: u64,
    total_bytes: u64,
    source: Option<&ActiveSource>,
) -> EngineInstallProgress {
    make_progress(
        package,
        PHASE_CANCELLED,
        received_bytes,
        total_bytes,
        None,
        source,
    )
}

/// 失败阶段的进度。
fn failed_progress(package: &EnginePackage, error: &str) -> EngineInstallProgress {
    let mut progress = make_progress(package, PHASE_FAILED, 0, package.size, None, None);
    progress.error = Some(error.to_string());
    progress
}

// ---------------- 校验与路径 ----------------

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 字节内容的 SHA-256（小写 hex）。
fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// 分块计算文件 SHA-256（小写 hex）。
fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|err| format!("读取安装包失败：{err}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("读取安装包失败：{err}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

/// 拒绝绝对路径、`..` 与空路径的归档条目。
fn validate_archive_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("解压失败：安装包包含空路径".to_string());
    }
    for component in path.components() {
        match component {
            Component::ParentDir => {
                return Err("解压失败：安装包包含路径穿越".to_string());
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err("解压失败：安装包包含绝对路径".to_string());
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    if path.is_absolute() {
        return Err("解压失败：安装包包含绝对路径".to_string());
    }
    Ok(())
}

// ---------------- 托管元数据 ----------------

/// `root/<engine>/engine.json` 内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ManagedEngineRecord {
    version: String,
    /// 相对 `root/<engine>` 的二进制路径
    bin: String,
    source: String,
    #[serde(rename = "installedAt")]
    installed_at: i64,
}

fn write_record(dir: &Path, record: &ManagedEngineRecord) -> Result<(), String> {
    let path = dir.join(RECORD_FILE);
    let text =
        serde_json::to_vec_pretty(record).map_err(|err| format!("写入安装记录失败：{err}"))?;
    std::fs::write(&path, text).map_err(|err| format!("写入安装记录失败：{err}"))
}

// ---------------- 下载客户端与错误汇总 ----------------

/// 下载客户端：必须带非空 User-Agent（官方源重定向的国内镜像会拦截空 UA），
/// 并设置连接与读取超时，避免无限等待。
fn download_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("reminder-app/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(|err| format!("初始化下载失败：{err}"))
}

/// 请求失败的简短中文原因（用于错误汇总）。
fn network_reason(err: &reqwest::Error) -> String {
    if err.is_timeout() {
        "连接超时".to_string()
    } else if err.is_connect() {
        "连接失败".to_string()
    } else if err.is_body() || err.is_decode() {
        "下载中断".to_string()
    } else {
        "网络错误".to_string()
    }
}

/// 截断到最多 `max` 个字符（按字符边界，截断时以「…」结尾）。
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(max.saturating_sub(1)).collect();
    truncated.push('…');
    truncated
}

/// 全部来源失败时的汇总文案：`下载失败：官方源：HTTP 403；国内加速：连接超时`。
pub fn format_download_failures(failures: &[(String, String)]) -> String {
    if failures.is_empty() {
        return "下载失败：没有可用的下载源".to_string();
    }
    let detail = failures
        .iter()
        .map(|(label, reason)| format!("{label}：{}", truncate_chars(reason, FAILURE_REASON_CHARS)))
        .collect::<Vec<_>>()
        .join("；");
    format!("下载失败：{detail}")
}

/// 单个候选源的下载结果。
enum SourceOutcome {
    /// 完整下载并写入临时文件
    Done,
    /// 用户取消（已发出 cancelled 进度并删除临时文件）
    Cancelled,
    /// 该源失败（原因参与错误汇总）
    Failed(String),
}

/// 下载成功的临时文件与来源信息。
struct Downloaded {
    part: PathBuf,
    source: ActiveSource,
}

// ---------------- 安装器 ----------------

/// 应用内引擎安装器（`root` 为 `app_data_dir/engines`）。
#[derive(Clone)]
pub struct Installer {
    root: PathBuf,
}

impl Installer {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 引擎托管目录 `root/<id>`。
    pub fn managed_dir(&self, engine_id: &str) -> PathBuf {
        self.root.join(engine_id)
    }

    /// 是否存在 `engine.json`（即由应用内安装托管）。
    pub fn is_managed(&self, engine_id: &str) -> bool {
        self.managed_dir(engine_id).join(RECORD_FILE).is_file()
    }

    /// 已托管安装的版本。
    pub fn installed_version(&self, engine_id: &str) -> Option<String> {
        self.read_record(engine_id).map(|record| record.version)
    }

    /// 已托管二进制路径（记录存在且文件存在时返回）。
    pub fn managed_bin(&self, engine_id: &str) -> Option<PathBuf> {
        let record = self.read_record(engine_id)?;
        let path = self.managed_dir(engine_id).join(&record.bin);
        path.is_file().then_some(path)
    }

    /// 托管目录的递归体积（字节）。
    pub fn managed_size(&self, engine_id: &str) -> Option<u64> {
        let dir = self.managed_dir(engine_id);
        if !dir.is_dir() {
            return None;
        }
        let mut total = 0u64;
        for entry in walkdir::WalkDir::new(&dir).follow_links(false) {
            let entry = entry.ok()?;
            if entry.file_type().is_file() {
                total += entry.metadata().ok()?.len();
            }
        }
        Some(total)
    }

    /// 删除托管目录；不存在视为成功。
    pub fn uninstall(&self, engine_id: &str) -> Result<(), String> {
        let dir = self.managed_dir(engine_id);
        if !dir.exists() {
            return Ok(());
        }
        std::fs::remove_dir_all(&dir).map_err(|err| format!("卸载失败：{err}"))
    }

    fn read_record(&self, engine_id: &str) -> Option<ManagedEngineRecord> {
        let path = self.managed_dir(engine_id).join(RECORD_FILE);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// 下载 → 校验 → 解压/安装 → 写 `engine.json`；`on_progress` 每 ≤200ms 调用一次。
    pub async fn install(
        &self,
        package: &EnginePackage,
        preference: DownloadPreference,
        cancel: Arc<AtomicBool>,
        on_progress: impl Fn(EngineInstallProgress) + Send + Sync,
    ) -> Result<(), String> {
        let result = self
            .run_install(package, preference, cancel.as_ref(), &on_progress)
            .await;
        if let Err(err) = &result {
            if err != CANCELLED_MESSAGE {
                on_progress(failed_progress(package, err));
            }
        }
        result
    }

    async fn run_install(
        &self,
        package: &EnginePackage,
        preference: DownloadPreference,
        cancel: &AtomicBool,
        on_progress: &(impl Fn(EngineInstallProgress) + Send + Sync),
    ) -> Result<(), String> {
        let downloaded = self
            .download(package, preference, cancel, on_progress)
            .await?;
        let outcome = self.finish_install(
            package,
            &downloaded.part,
            Some(&downloaded.source),
            cancel,
            on_progress,
        );
        let _ = std::fs::remove_file(&downloaded.part);
        outcome
    }

    /// 按候选源依次尝试流式下载到 `.downloads/<engine>-<version>.<kind>.part`。
    async fn download(
        &self,
        package: &EnginePackage,
        preference: DownloadPreference,
        cancel: &AtomicBool,
        on_progress: &(impl Fn(EngineInstallProgress) + Send + Sync),
    ) -> Result<Downloaded, String> {
        let dir = self.root.join(DOWNLOAD_DIR);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|err| format!("创建下载目录失败：{err}"))?;
        let client = download_client()?;
        let sources = download_sources(package, preference);
        let mut failures: Vec<(String, String)> = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let attempt = attempt_of(index);
            let active = ActiveSource::new(source, attempt);
            let part = self.part_path(&dir, package, attempt);
            // 该源上一次残留的临时文件不参与本次下载
            let _ = tokio::fs::remove_file(&part).await;
            on_progress(make_progress(
                package,
                PHASE_DOWNLOADING,
                0,
                package.size,
                None,
                Some(&active),
            ));
            let outcome = self
                .download_from(
                    &client,
                    source,
                    &part,
                    package,
                    &active,
                    cancel,
                    on_progress,
                )
                .await;
            match outcome {
                SourceOutcome::Done => {
                    return Ok(Downloaded {
                        part,
                        source: active,
                    })
                }
                SourceOutcome::Cancelled => {
                    self.remove_parts(&dir, package, sources.len()).await;
                    return Err(CANCELLED_MESSAGE.to_string());
                }
                SourceOutcome::Failed(reason) => {
                    let _ = tokio::fs::remove_file(&part).await;
                    failures.push((source.label.clone(), reason));
                }
            }
        }
        Err(format_download_failures(&failures))
    }

    /// 从单个候选源下载；失败只影响当前源，由调用方切换到下一候选源。
    #[allow(clippy::too_many_arguments)]
    async fn download_from(
        &self,
        client: &reqwest::Client,
        source: &DownloadSource,
        part: &Path,
        package: &EnginePackage,
        active: &ActiveSource,
        cancel: &AtomicBool,
        on_progress: &(impl Fn(EngineInstallProgress) + Send + Sync),
    ) -> SourceOutcome {
        let response = match client.get(&source.url).send().await {
            Ok(response) => response,
            Err(err) => return SourceOutcome::Failed(network_reason(&err)),
        };
        let status = response.status();
        if !status.is_success() {
            return SourceOutcome::Failed(format!("HTTP {}", status.as_u16()));
        }
        let total = response.content_length().unwrap_or(package.size);
        let mut file = match tokio::fs::File::create(part).await {
            Ok(file) => file,
            Err(err) => return SourceOutcome::Failed(format!("创建临时文件失败：{err}")),
        };
        let mut stream = response.bytes_stream();
        let mut received: u64 = 0;
        let mut samples: VecDeque<(Instant, u64)> = VecDeque::new();
        let mut last_emit: Option<Instant> = None;
        let mut speed: Option<f64> = None;
        loop {
            if cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = tokio::fs::remove_file(part).await;
                on_progress(cancelled_progress(package, received, total, Some(active)));
                return SourceOutcome::Cancelled;
            }
            let chunk = match futures_util::StreamExt::next(&mut stream).await {
                Some(Ok(chunk)) => chunk,
                Some(Err(err)) => {
                    drop(file);
                    return SourceOutcome::Failed(format!("网络连接中断（{err}）"));
                }
                None => break,
            };
            if let Err(err) = tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await {
                drop(file);
                return SourceOutcome::Failed(format!("写入临时文件失败：{err}"));
            }
            received += chunk.len() as u64;
            let now = Instant::now();
            samples.push_back((now, received));
            speed = window_speed(&mut samples, now);
            let due = last_emit.is_none_or(|last| now.duration_since(last) >= PROGRESS_INTERVAL);
            if due {
                last_emit = Some(now);
                on_progress(make_progress(
                    package,
                    PHASE_DOWNLOADING,
                    received,
                    total,
                    speed,
                    Some(active),
                ));
            }
        }
        if let Err(err) = tokio::io::AsyncWriteExt::flush(&mut file).await {
            drop(file);
            return SourceOutcome::Failed(format!("写入临时文件失败：{err}"));
        }
        drop(file);
        on_progress(make_progress(
            package,
            PHASE_DOWNLOADING,
            received,
            total.max(received),
            speed,
            Some(active),
        ));
        SourceOutcome::Done
    }

    /// 该候选源对应的下载临时文件（每个源独立，避免互相污染）。
    fn part_path(&self, dir: &Path, package: &EnginePackage, attempt: u32) -> PathBuf {
        dir.join(format!(
            "{}-{}-{}.part",
            package.engine_id, package.version, attempt
        ))
    }

    /// 删除该安装包全部候选源的临时文件。
    async fn remove_parts(&self, dir: &Path, package: &EnginePackage, candidates: usize) {
        for index in 0..candidates {
            let _ = tokio::fs::remove_file(self.part_path(dir, package, attempt_of(index))).await;
        }
    }

    /// 校验、解压、写记录并原子替换托管目录。
    fn finish_install(
        &self,
        package: &EnginePackage,
        part: &Path,
        source: Option<&ActiveSource>,
        cancel: &AtomicBool,
        on_progress: &(impl Fn(EngineInstallProgress) + Send + Sync),
    ) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            on_progress(cancelled_progress(
                package,
                package.size,
                package.size,
                source,
            ));
            return Err(CANCELLED_MESSAGE.to_string());
        }
        let downloaded = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
        let total = package.size.max(downloaded);
        on_progress(make_progress(
            package,
            PHASE_VERIFYING,
            downloaded,
            total,
            None,
            source,
        ));
        let actual = sha256_file(part)?;
        if actual != package.sha256 {
            return Err("安装包校验失败".to_string());
        }
        if cancel.load(Ordering::SeqCst) {
            on_progress(cancelled_progress(package, downloaded, total, source));
            return Err(CANCELLED_MESSAGE.to_string());
        }

        on_progress(make_progress(
            package,
            PHASE_EXTRACTING,
            downloaded,
            total,
            None,
            source,
        ));
        let staging = self.root.join(STAGING_DIR).join(format!(
            "{}-{}",
            package.engine_id,
            uuid::Uuid::new_v4()
        ));
        if let Err(err) = std::fs::create_dir_all(&staging) {
            return Err(format!("创建安装目录失败：{err}"));
        }
        let bin = match self.extract_into(package, part, &staging) {
            Ok(bin) => bin,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(err);
            }
        };
        if cancel.load(Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&staging);
            on_progress(cancelled_progress(package, downloaded, total, source));
            return Err(CANCELLED_MESSAGE.to_string());
        }

        on_progress(make_progress(
            package,
            PHASE_INSTALLING,
            downloaded,
            total,
            None,
            source,
        ));
        let record = ManagedEngineRecord {
            version: package.version.to_string(),
            bin,
            source: SOURCE_MANAGED.to_string(),
            installed_at: crate::models::now_ms(),
        };
        if let Err(err) = write_record(&staging, &record) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(err);
        }
        let target = self.managed_dir(package.engine_id);
        if let Err(err) = self.replace_dir(&staging, &target) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(err);
        }
        on_progress(make_progress(
            package, PHASE_DONE, total, total, None, source,
        ));
        Ok(())
    }

    /// 用 staging 原子替换 `target`；目标已存在时先备份，失败则恢复。
    fn replace_dir(&self, staging: &Path, target: &Path) -> Result<(), String> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("创建安装目录失败：{err}"))?;
        }
        if !target.exists() {
            return std::fs::rename(staging, target).map_err(|err| format!("安装引擎失败：{err}"));
        }
        let backup = target.with_extension("old");
        if backup.exists() {
            std::fs::remove_dir_all(&backup).map_err(|err| format!("清理旧版本失败：{err}"))?;
        }
        std::fs::rename(target, &backup).map_err(|err| format!("备份旧版本失败：{err}"))?;
        match std::fs::rename(staging, target) {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&backup);
                Ok(())
            }
            Err(err) => {
                let _ = std::fs::rename(&backup, target);
                Err(format!("安装引擎失败：{err}"))
            }
        }
    }

    fn extract_into(
        &self,
        package: &EnginePackage,
        archive: &Path,
        staging: &Path,
    ) -> Result<String, String> {
        match package.format {
            PackageFormat::RawBinary => self.extract_raw(package, archive, staging),
            PackageFormat::TarXz => {
                self.extract_tar_xz(archive, staging)?;
                self.find_binary(package, staging)
            }
            PackageFormat::SevenZ => {
                self.extract_seven_z(archive, staging)?;
                self.find_binary(package, staging)
            }
            PackageFormat::DmgApp => self.extract_dmg_app(archive, staging),
        }
    }

    /// 原始二进制：写入 staging 根目录并赋予执行权限。
    fn extract_raw(
        &self,
        package: &EnginePackage,
        archive: &Path,
        staging: &Path,
    ) -> Result<String, String> {
        let name = raw_binary_name(package);
        let dest = staging.join(&name);
        std::fs::copy(archive, &dest).map_err(|err| format!("写入可执行文件失败：{err}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))
                .map_err(|err| format!("设置执行权限失败：{err}"))?;
        }
        Ok(name)
    }

    /// tar.xz：先解 xz 再逐条目校验路径后解包。
    fn extract_tar_xz(&self, archive: &Path, staging: &Path) -> Result<(), String> {
        let compressed = std::fs::read(archive).map_err(|err| format!("读取安装包失败：{err}"))?;
        let mut decompressed = Vec::new();
        lzma_rs::xz_decompress(&mut Cursor::new(compressed), &mut decompressed)
            .map_err(|err| format!("解压失败：{err}"))?;
        let mut tar = tar::Archive::new(Cursor::new(decompressed));
        let entries = tar.entries().map_err(|err| format!("解压失败：{err}"))?;
        for entry in entries {
            let mut entry = entry.map_err(|err| format!("解压失败：{err}"))?;
            let path = entry
                .path()
                .map_err(|err| format!("解压失败：{err}"))?
                .into_owned();
            validate_archive_path(&path)?;
            entry
                .unpack_in(staging)
                .map_err(|err| format!("解压失败：{err}"))?;
        }
        Ok(())
    }

    /// 7z：逐条目校验路径后解包，并再次确认所有文件仍在 staging 内。
    fn extract_seven_z(&self, archive: &Path, staging: &Path) -> Result<(), String> {
        let mut traversal: Option<String> = None;
        let mut extract = |entry: &sevenz_rust::SevenZArchiveEntry,
                           reader: &mut dyn Read,
                           dest: &PathBuf|
         -> Result<bool, sevenz_rust::Error> {
            if let Err(err) = validate_archive_path(Path::new(entry.name())) {
                traversal = Some(err);
                return Ok(false);
            }
            sevenz_rust::default_entry_extract_fn(entry, reader, dest)
        };
        let result = sevenz_rust::decompress_file_with_extract_fn(archive, staging, &mut extract);
        if let Some(err) = traversal {
            return Err(err);
        }
        result.map_err(|err| format!("解压失败：{err}"))?;
        self.ensure_inside(staging)
    }

    /// 所有条目 canonicalize 后必须仍在 staging 内（防路径穿越与符号链接逃逸）。
    fn ensure_inside(&self, staging: &Path) -> Result<(), String> {
        let root = staging
            .canonicalize()
            .map_err(|err| format!("解压失败：{err}"))?;
        for entry in walkdir::WalkDir::new(&root).follow_links(false) {
            let entry = entry.map_err(|err| format!("解压失败：{err}"))?;
            let path = entry.path();
            let resolved = path
                .canonicalize()
                .map_err(|err| format!("解压失败：{err}"))?;
            if !resolved.starts_with(&root) {
                return Err("解压失败：安装包包含路径穿越".to_string());
            }
        }
        Ok(())
    }

    /// 递归查找该引擎的可执行文件，返回相对 staging 的路径。
    fn find_binary(&self, package: &EnginePackage, staging: &Path) -> Result<String, String> {
        let names = binary_names(package.engine_id);
        let root = staging
            .canonicalize()
            .map_err(|err| format!("解压失败：{err}"))?;
        let mut direct: Option<PathBuf> = None;
        let mut linked: Option<PathBuf> = None;
        for entry in walkdir::WalkDir::new(&root).follow_links(false) {
            let entry = entry.map_err(|err| format!("解压失败：{err}"))?;
            let matched = entry
                .file_name()
                .to_str()
                .is_some_and(|name| names.contains(&name));
            if !matched {
                continue;
            }
            if entry.file_type().is_file() {
                direct = Some(entry.into_path());
                break;
            }
            if entry.file_type().is_symlink() && linked.is_none() {
                let path = entry.path().to_path_buf();
                let valid = path
                    .canonicalize()
                    .map(|resolved| resolved.starts_with(&root) && resolved.is_file())
                    .unwrap_or(false);
                if valid {
                    linked = Some(path);
                }
            }
        }
        let path = direct.or(linked).ok_or_else(|| {
            let name = names.first().copied().unwrap_or(package.engine_id);
            format!("安装包缺少 {name} 可执行文件")
        })?;
        let relative = path
            .strip_prefix(&root)
            .map_err(|err| format!("解压失败：{err}"))?;
        Ok(relative.to_string_lossy().replace('\\', "/"))
    }

    /// macOS dmg：挂载 → 复制 `*.app` → 卸载。
    #[cfg(target_os = "macos")]
    fn extract_dmg_app(&self, archive: &Path, staging: &Path) -> Result<String, String> {
        let mount = staging.join(".mnt");
        std::fs::create_dir_all(&mount).map_err(|err| format!("创建挂载点失败：{err}"))?;
        let attach = std::process::Command::new("hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
            .arg(&mount)
            .arg(archive)
            .output();
        let outcome = match attach {
            Ok(output) if output.status.success() => copy_app_from(&mount, staging),
            Ok(output) => Err(format!(
                "挂载安装包失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            Err(err) => Err(format!("挂载安装包失败：{err}")),
        };
        detach(&mount);
        let _ = std::fs::remove_dir_all(&mount);
        outcome
    }

    #[cfg(not(target_os = "macos"))]
    fn extract_dmg_app(&self, _archive: &Path, _staging: &Path) -> Result<String, String> {
        Err("当前平台不支持安装 dmg 包".to_string())
    }
}

/// 从挂载点复制第一个 `*.app` 到 staging，返回相对 staging 的二进制路径。
#[cfg(target_os = "macos")]
fn copy_app_from(mount: &Path, staging: &Path) -> Result<String, String> {
    let entries = std::fs::read_dir(mount).map_err(|err| format!("读取安装包失败：{err}"))?;
    let app = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "app") && path.is_dir())
        .ok_or_else(|| "安装包内未找到应用".to_string())?;
    let name = app
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "安装包内应用名无效".to_string())?
        .to_string();
    copy_dir_all(&app, &staging.join(&name))?;
    Ok(format!("{name}/Contents/MacOS/soffice"))
}

/// 递归复制目录（保留 Unix 权限位）。
#[cfg(target_os = "macos")]
fn copy_dir_all(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|err| format!("复制应用失败：{err}"))?;
    for entry in std::fs::read_dir(from).map_err(|err| format!("复制应用失败：{err}"))? {
        let entry = entry.map_err(|err| format!("复制应用失败：{err}"))?;
        let source = entry.path();
        let dest = to.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|err| format!("复制应用失败：{err}"))?;
        if file_type.is_dir() {
            copy_dir_all(&source, &dest)?;
        } else if file_type.is_symlink() {
            let target =
                std::fs::read_link(&source).map_err(|err| format!("复制应用失败：{err}"))?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &dest)
                .map_err(|err| format!("复制应用失败：{err}"))?;
            #[cfg(not(unix))]
            std::fs::copy(&source, &dest).map_err(|err| format!("复制应用失败：{err}"))?;
        } else {
            std::fs::copy(&source, &dest).map_err(|err| format!("复制应用失败：{err}"))?;
        }
    }
    Ok(())
}

/// 卸载挂载点（失败时再强制卸载一次，忽略结果）。
#[cfg(target_os = "macos")]
fn detach(mount: &Path) {
    let detached = std::process::Command::new("hdiutil")
        .arg("detach")
        .arg(mount)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !detached {
        let _ = std::process::Command::new("hdiutil")
            .arg("detach")
            .arg("-force")
            .arg(mount)
            .output();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("convert-installer-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_package() -> EnginePackage {
        EnginePackage {
            engine_id: "ffmpeg",
            version: "b6.1.1",
            platform: "darwin-arm64",
            url: "https://example.com/ffmpeg",
            sha256: "00",
            size: 4,
            format: PackageFormat::RawBinary,
            license: "GPLv3",
            source_url: "https://example.com",
        }
    }

    #[test]
    fn packages_cover_all_platforms() {
        assert_eq!(
            package_for("ffmpeg", "macos", "aarch64").unwrap().platform,
            "darwin-arm64"
        );
        assert_eq!(
            package_for("ffmpeg", "darwin", "arm64").unwrap().platform,
            "darwin-arm64"
        );
        assert_eq!(
            package_for("ffmpeg", "macos", "x86_64").unwrap().platform,
            "darwin-x64"
        );
        assert_eq!(
            package_for("ffmpeg", "linux", "x86_64").unwrap().platform,
            "linux-x64"
        );
        assert_eq!(
            package_for("ffmpeg", "linux", "aarch64").unwrap().platform,
            "linux-arm64"
        );
        assert_eq!(
            package_for("ffmpeg", "windows", "x86_64").unwrap().platform,
            "win32-x64"
        );
        assert_eq!(
            package_for("magick", "windows", "aarch64").unwrap().format,
            PackageFormat::SevenZ
        );
        assert_eq!(
            package_for("soffice", "macos", "aarch64").unwrap().format,
            PackageFormat::DmgApp
        );
    }

    #[test]
    fn unknown_engine_or_platform_is_none() {
        assert!(package_for("unknown", "macos", "aarch64").is_none());
        assert!(package_for("soffice", "linux", "x86_64").is_none());
        assert!(package_for("magick", "macos", "x86_64").is_none());
    }

    #[test]
    fn magick_install_is_disabled_on_macos_only() {
        // macOS 便携包链接 libomp 绝对路径：不提供应用内安装，但安装方式条目保留
        assert!(installable_package("magick", "macos", "aarch64").is_none());
        assert!(installable_package("magick", "darwin", "x86_64").is_none());
        assert!(!packages_for("magick").is_empty());
        // Windows / Linux 保持原逻辑
        assert!(installable_package("magick", "windows", "x86_64").is_some());
        assert!(installable_package("magick", "linux", "x86_64").is_some());
        assert!(installable_package("magick", "linux", "aarch64").is_some());
        // 其它引擎在 macOS 仍可应用内安装
        assert!(installable_package("ffmpeg", "macos", "aarch64").is_some());
        assert!(installable_package("soffice", "macos", "aarch64").is_some());
    }

    #[test]
    fn current_package_follows_platform_rules() {
        if cfg!(target_os = "macos") {
            assert!(current_package("magick").is_none());
            assert!(!packages_for("magick").is_empty());
        } else {
            assert!(current_package("magick").is_some());
        }
    }

    #[test]
    fn packages_for_lists_platforms() {
        assert_eq!(packages_for("ffmpeg").len(), 5);
        assert_eq!(packages_for("magick").len(), 5);
        assert_eq!(packages_for("soffice").len(), 2);
        assert_eq!(PACKAGES.len(), 12);
        assert!(packages_for("native").is_empty());
    }

    #[test]
    fn platform_key_normalizes_names() {
        assert_eq!(platform_key("macos", "aarch64"), "darwin-arm64");
        assert_eq!(platform_key("darwin", "arm64"), "darwin-arm64");
        assert_eq!(platform_key("windows", "x86_64"), "win32-x64");
        assert_eq!(platform_key("linux", "AMD64"), "linux-x64");
        assert_eq!(normalize_os(" Windows "), "win32");
    }

    #[test]
    fn package_urls_are_https_and_hashes_lowercase() {
        for package in PACKAGES {
            assert!(package.url.starts_with("https://"), "{}", package.url);
            assert_eq!(package.sha256.len(), 64);
            assert!(package
                .sha256
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(package.size > 0);
        }
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    // ---------------- 下载源 ----------------

    fn kinds_of(sources: &[DownloadSource]) -> Vec<&'static str> {
        sources.iter().map(|source| source.kind).collect()
    }

    #[test]
    fn download_sources_prefer_fast_mirror_for_github() {
        let package = package_for("ffmpeg", "macos", "aarch64").unwrap();
        let auto = download_sources(package, DownloadPreference::Auto);
        assert_eq!(kinds_of(&auto), vec!["mirror", "mirror", "official"]);
        // ddlc 优先，ghproxy 备用，官方兜底
        assert_eq!(auto[0].label, "国内加速");
        assert_eq!(auto[0].url, format!("https://gh.ddlc.top/{}", package.url));
        assert_eq!(auto[1].label, "国内加速备用");
        assert_eq!(auto[1].url, format!("https://ghproxy.net/{}", package.url));
        assert_eq!(auto[2].label, "官方源");
        assert_eq!(auto[2].url, package.url);

        // 官方源偏好：只用官方地址
        let official = download_sources(package, DownloadPreference::Official);
        assert_eq!(official.len(), 1);
        assert_eq!(kinds_of(&official), vec!["official"]);
        assert_eq!(official[0].label, "官方源");
        assert_eq!(official[0].url, package.url);

        // 国内镜像偏好：两个镜像优先，官方兜底
        let mirror = download_sources(package, DownloadPreference::Mirror);
        assert_eq!(kinds_of(&mirror), vec!["mirror", "mirror", "official"]);
        assert!(mirror[0]
            .url
            .starts_with("https://gh.ddlc.top/https://github.com/"));
        assert!(mirror[1]
            .url
            .starts_with("https://ghproxy.net/https://github.com/"));
    }

    #[test]
    fn download_sources_map_libreoffice_to_tuna() {
        let package = package_for("soffice", "macos", "aarch64").unwrap();
        let sources = download_sources(package, DownloadPreference::Auto);
        assert_eq!(kinds_of(&sources), vec!["mirror", "official"]);
        assert_eq!(sources[0].label, "清华镜像");
        assert_eq!(
            sources[0].url,
            "https://mirrors.tuna.tsinghua.edu.cn/libreoffice/libreoffice/stable/26.8.3/mac/aarch64/LibreOffice_26.8.3_MacOS_aarch64.dmg"
        );
        // 原始地址仍作为兜底
        assert_eq!(sources[1].url, package.url);
    }

    #[test]
    fn download_sources_without_mirror_only_use_official() {
        let package = sample_package();
        for preference in [
            DownloadPreference::Auto,
            DownloadPreference::Official,
            DownloadPreference::Mirror,
        ] {
            let sources = download_sources(&package, preference);
            assert_eq!(kinds_of(&sources), vec!["official"]);
            assert_eq!(sources[0].url, "https://example.com/ffmpeg");
        }
    }

    #[test]
    fn download_attempt_is_one_based() {
        assert_eq!(attempt_of(0), 1);
        assert_eq!(attempt_of(1), 2);
        let package = package_for("ffmpeg", "linux", "x86_64").unwrap();
        let sources = download_sources(package, DownloadPreference::Auto);
        assert_eq!(sources.len(), 3);
        let attempts: Vec<u32> = (0..sources.len()).map(attempt_of).collect();
        assert_eq!(attempts, vec![1, 2, 3]);
    }

    #[test]
    fn download_preference_parses_and_falls_back() {
        assert_eq!(
            DownloadPreference::from_str("auto"),
            DownloadPreference::Auto
        );
        assert_eq!(
            DownloadPreference::from_str(" Official "),
            DownloadPreference::Official
        );
        assert_eq!(
            DownloadPreference::from_str("MIRROR"),
            DownloadPreference::Mirror
        );
        for value in ["", "unknown", "direct", "0", "mirrors"] {
            assert_eq!(
                DownloadPreference::from_str(value),
                DownloadPreference::Auto,
                "非法值 {value:?} 应回退 auto"
            );
        }
        for preference in [
            DownloadPreference::Auto,
            DownloadPreference::Official,
            DownloadPreference::Mirror,
        ] {
            assert_eq!(
                DownloadPreference::from_str(preference.as_str()),
                preference
            );
        }
    }

    #[test]
    fn download_failures_are_summarized() {
        assert_eq!(format_download_failures(&[]), "下载失败：没有可用的下载源");
        let failures = vec![
            ("官方源".to_string(), "HTTP 403".to_string()),
            ("国内加速".to_string(), "连接超时".to_string()),
        ];
        assert_eq!(
            format_download_failures(&failures),
            "下载失败：官方源：HTTP 403；国内加速：连接超时"
        );

        // 每条原因截断到 100 字符（含省略号）
        let long = "错".repeat(300);
        let text = format_download_failures(&[("官方源".to_string(), long)]);
        let detail = text.strip_prefix("下载失败：官方源：").unwrap();
        assert_eq!(detail.chars().count(), FAILURE_REASON_CHARS);
        assert!(detail.ends_with('…'));

        // 短原因不改写
        assert_eq!(truncate_chars("短原因", FAILURE_REASON_CHARS), "短原因");
    }

    #[test]
    fn sha256_file_matches_bytes() {
        let root = temp_root("sha");
        let file = root.join("abc.bin");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(sha256_file(&file).unwrap(), sha256_hex(b"abc"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn estimate_eta_rounds_to_seconds() {
        assert_eq!(estimate_eta(1000, Some(300.0)), Some(3));
        assert_eq!(estimate_eta(0, Some(10.0)), Some(0));
        assert_eq!(estimate_eta(100, None), None);
        assert_eq!(estimate_eta(100, Some(0.0)), None);
    }

    #[test]
    fn window_speed_uses_recent_samples() {
        let now = Instant::now();
        let mut empty: VecDeque<(Instant, u64)> = VecDeque::new();
        assert_eq!(window_speed(&mut empty, now), None);

        let mut single = VecDeque::from(vec![(now, 1024u64)]);
        assert_eq!(window_speed(&mut single, now), None);

        let mut recent = VecDeque::from(vec![
            (now - Duration::from_millis(1000), 0u64),
            (now, 2_000_000),
        ]);
        assert_eq!(window_speed(&mut recent, now), Some(2_000_000.0));

        // 窗口外的旧样本被丢弃，仅保留一个锚点
        let mut stale = VecDeque::from(vec![
            (now - Duration::from_secs(6), 0u64),
            (now - Duration::from_secs(4), 1_000),
            (now - Duration::from_secs(1), 11_000),
        ]);
        let speed = window_speed(&mut stale, now).unwrap();
        assert!((speed - 10_000.0 / 3.0).abs() < 0.01, "{speed}");
        assert_eq!(stale.len(), 2);
    }

    #[test]
    fn tar_paths_are_validated() {
        assert!(validate_archive_path(Path::new("../evil")).is_err());
        assert!(validate_archive_path(Path::new("a/../../evil")).is_err());
        assert!(validate_archive_path(Path::new("/abs")).is_err());
        assert!(validate_archive_path(Path::new("")).is_err());
        assert!(validate_archive_path(Path::new("a/b")).is_ok());
        assert!(validate_archive_path(Path::new("./bin/magick")).is_ok());
    }

    #[test]
    fn raw_binary_extract_writes_executable() {
        let root = temp_root("raw");
        let installer = Installer::new(root.clone());
        let archive = root.join("download.part");
        std::fs::write(&archive, b"#!/bin/sh\necho ok\n").unwrap();
        let staging = root.join(".staging").join("ffmpeg-test");
        std::fs::create_dir_all(&staging).unwrap();
        let bin = installer
            .extract_into(&sample_package(), &archive, &staging)
            .unwrap();
        assert_eq!(bin, "ffmpeg");
        let installed = staging.join(&bin);
        assert!(installed.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&installed).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn record_roundtrip_size_and_uninstall() {
        let root = temp_root("record");
        let installer = Installer::new(root.clone());
        assert!(!installer.is_managed("ffmpeg"));
        assert!(installer.installed_version("ffmpeg").is_none());
        assert!(installer.managed_bin("ffmpeg").is_none());
        assert!(installer.managed_size("ffmpeg").is_none());

        let dir = installer.managed_dir("ffmpeg");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ffmpeg"), vec![0u8; 4096]).unwrap();
        write_record(
            &dir,
            &ManagedEngineRecord {
                version: "b6.1.1".to_string(),
                bin: "ffmpeg".to_string(),
                source: SOURCE_MANAGED.to_string(),
                installed_at: 1_700_000_000_000,
            },
        )
        .unwrap();

        assert!(installer.is_managed("ffmpeg"));
        assert_eq!(
            installer.installed_version("ffmpeg").as_deref(),
            Some("b6.1.1")
        );
        assert_eq!(installer.managed_bin("ffmpeg"), Some(dir.join("ffmpeg")));
        assert!(installer.managed_size("ffmpeg").unwrap() >= 4096);
        assert_eq!(installer.root(), root.as_path());

        installer.uninstall("ffmpeg").unwrap();
        assert!(!installer.is_managed("ffmpeg"));
        assert!(installer.uninstall("ffmpeg").is_ok());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn replace_dir_swaps_existing_install() {
        let root = temp_root("replace");
        let installer = Installer::new(root.clone());
        let target = installer.managed_dir("magick");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("old.txt"), b"old").unwrap();

        let staging = root.join(".staging").join("magick-new");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("magick"), b"new").unwrap();

        installer.replace_dir(&staging, &target).unwrap();
        assert!(target.join("magick").is_file());
        assert!(!target.join("old.txt").exists());
        assert!(!target.with_extension("old").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    // 以下两个测试会真实网络下载并安装引擎（FFmpeg 约 45MB、ImageMagick 约 9MB），
    // 默认 #[ignore]，只在显式运行时联网：
    //   cargo test --lib convert::installer::tests::real_install_ffmpeg_then_uninstall -- --ignored --nocapture

    /// 真实下载并安装 FFmpeg，跑一次 `-version` 后卸载，全程使用临时目录。
    #[test]
    #[ignore = "需要真实网络下载约 45MB，用 --ignored 运行"]
    fn real_install_ffmpeg_then_uninstall() {
        real_install_and_uninstall("ffmpeg", "-version", "ffmpeg version");
    }

    /// 真实下载并安装 ImageMagick，跑一次 `-version` 后卸载，全程使用临时目录。
    #[test]
    #[ignore = "需要真实网络下载约 9MB，用 --ignored 运行"]
    fn real_install_magick_then_uninstall() {
        real_install_and_uninstall("magick", "-version", "ImageMagick");
    }

    /// 真实网络下载约 2 秒后取消，默认 #[ignore]。
    ///
    /// 验证自动模式命中清华镜像（source=mirror、attempt=1），并在取消后清理临时文件。
    #[test]
    #[ignore = "需要真实网络下载约 2 秒后取消，用 --ignored 运行"]
    fn real_libreoffice_download_uses_mirror_and_cancels() {
        let Some(package) = current_package("soffice") else {
            println!("当前平台没有 LibreOffice 的安装包，跳过");
            return;
        };
        let root = temp_root("real-soffice-cancel");
        let installer = Installer::new(root.clone());
        let cancel = Arc::new(AtomicBool::new(false));

        // 下载 2 秒后取消，验证中途退出
        let flag = Arc::clone(&cancel);
        let trigger = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            flag.store(true, Ordering::SeqCst);
        });

        let seen: Arc<std::sync::Mutex<Option<EngineInstallProgress>>> =
            Arc::new(std::sync::Mutex::new(None));
        let sink = Arc::clone(&seen);
        let result = tauri::async_runtime::block_on(installer.install(
            package,
            DownloadPreference::Auto,
            Arc::clone(&cancel),
            move |progress| {
                if progress.phase == PHASE_DOWNLOADING && progress.received_bytes > 0 {
                    let mut slot = sink.lock().unwrap();
                    if slot.is_none() {
                        *slot = Some(progress);
                    }
                }
            },
        ));
        trigger.join().ok();

        let message = result.unwrap_err();
        println!("安装返回错误：{message}");
        assert!(
            message.contains("已取消"),
            "取消应返回「已取消」：{message}"
        );

        let progress = seen.lock().unwrap().clone().expect("应记录到下载中的进度");
        println!(
            "来源：{:?} / {:?}，attempt={}，已下载 {} 字节 / 共 {} 字节",
            progress.source,
            progress.source_label,
            progress.attempt,
            progress.received_bytes,
            progress.total_bytes
        );
        assert_eq!(progress.source.as_deref(), Some("mirror"));
        assert_eq!(progress.source_label.as_deref(), Some("清华镜像"));
        assert_eq!(progress.attempt, 1);
        assert!(progress.received_bytes > 0);

        // 取消后不应残留 .part
        let downloads = root.join(DOWNLOAD_DIR);
        if downloads.is_dir() {
            let leftovers: Vec<String> = std::fs::read_dir(&downloads)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect();
            assert!(leftovers.is_empty(), "临时文件未清理：{leftovers:?}");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// 安装 → 执行 `version_arg` → 断言版本输出 → 卸载 → 清理临时目录。
    fn real_install_and_uninstall(engine_id: &str, version_arg: &str, expected: &str) {
        let Some(package) = current_package(engine_id) else {
            println!("当前平台没有 {engine_id} 的安装包，跳过");
            return;
        };
        let root = std::env::temp_dir().join(format!(
            "convert-installer-real-{engine_id}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let installer = Installer::new(root.clone());

        let started = Instant::now();
        let result = tauri::async_runtime::block_on(installer.install(
            package,
            DownloadPreference::Auto,
            Arc::new(AtomicBool::new(false)),
            |_progress| {},
        ));
        let elapsed = started.elapsed();
        result.unwrap_or_else(|err| panic!("安装 {engine_id} 失败：{err}"));
        println!(
            "{engine_id} 安装完成：版本 {}，包 {} 字节，耗时 {:.1} 秒（含 SHA-256 校验）",
            package.version,
            package.size,
            elapsed.as_secs_f64()
        );

        assert!(installer.is_managed(engine_id));
        assert_eq!(
            installer.installed_version(engine_id).as_deref(),
            Some(package.version)
        );
        let bin = installer
            .managed_bin(engine_id)
            .unwrap_or_else(|| panic!("{engine_id} 托管二进制不存在"));
        assert!(bin.is_file(), "{}", bin.display());
        println!(
            "{engine_id} 托管体积：{} 字节，二进制：{}",
            installer.managed_size(engine_id).unwrap_or(0),
            bin.display()
        );

        let output = std::process::Command::new(&bin)
            .arg(version_arg)
            .output()
            .unwrap_or_else(|err| panic!("执行 {engine_id} 失败：{err}"));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{engine_id} 退出码异常：{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains(expected),
            "{engine_id} 版本输出不含「{expected}」：{stdout}"
        );
        println!(
            "{engine_id} 版本输出：{}",
            stdout.lines().next().unwrap_or_default()
        );

        installer.uninstall(engine_id).unwrap();
        assert!(!installer.managed_dir(engine_id).exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
