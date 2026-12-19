//! 引擎契约与可用性探测。
//!
//! 引擎（native / sips / ffmpeg / soffice / magick）负责两件事：
//! 1. 声明自己能直接完成的转换边（`edges`），供路由规划筛选；
//! 2. 提供一次转换步骤的执行方式：进程外引擎返回命令（`command`），
//!    内置引擎直接在进程内执行（`run_in_process`）。
//!
//! 本模块只定义契约与探测工具，具体引擎实现见后续任务。

use super::planner::Edge;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 默认探测超时（外部引擎的常规探测）
pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 2_000;
/// 慢启动引擎（LibreOffice 首次执行 `--version`）的探测超时
pub const SLOW_PROBE_TIMEOUT_MS: u64 = 8_000;
/// 探测轮询间隔
const PROBE_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 引擎探测结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub available: bool,
    /// 版本首行（如 `ffmpeg version 7.1`）
    pub version: Option<String>,
    /// 不可用原因（中文，如「未安装 FFmpeg」）
    pub reason: Option<String>,
}

/// 引擎状态（前端 DTO）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub id: String,
    pub display_name: String,
    pub available: bool,
    pub version: Option<String>,
    pub reason: Option<String>,
}

/// 一次转换步骤的入参。
#[derive(Debug, Clone)]
pub struct StepRequest<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub input: &'a Path,
    pub output: &'a Path,
    /// 该任务项的临时目录（服务层创建并清理），供无法直接写到 output 的引擎落中间产物
    pub work_dir: &'a Path,
    /// 图片质量 1..100（仅图片类目标格式使用）
    pub image_quality: u8,
    /// 托管引擎的二进制绝对路径；None 时引擎使用 PATH 上的程序名
    pub program: Option<&'a Path>,
}

/// 托管二进制优先，其次 PATH 上的程序名。
pub fn program_of(request: &StepRequest<'_>, fallback: &str) -> String {
    request
        .program
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| fallback.to_string())
}

/// 进程外引擎的命令描述。
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    /// 进度上报方式
    pub progress: ProgressKind,
    /// 引擎实际写出的路径（与 output 不同时由服务层移动/改名到 output）
    pub produced_output: Option<std::path::PathBuf>,
}

/// 进度上报方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressKind {
    /// 立即 0 → 1
    Instant,
    /// 按阶段 0.2 → 0.8 → 1
    Phase,
    /// 解析 ffmpeg `-progress pipe:1` 的 out_time_ms 换算
    Ffmpeg,
}

/// 转换引擎契约。新增引擎 = 实现该 trait 并注册一行。
pub trait ConvertEngine: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    /// 该引擎能直接完成的全部边
    fn edges(&self) -> &'static [Edge];
    /// 探测可用性与版本
    fn probe(&self) -> ProbeResult;
    /// 优先使用托管二进制探测；默认忽略参数，回退到 probe()
    fn probe_with(&self, _binary: Option<&Path>) -> ProbeResult {
        self.probe()
    }
    /// 进程外引擎：返回命令；内置引擎返回 None
    fn command(&self, request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>>;
    /// 内置引擎：直接执行；进程外引擎默认返回错误
    fn run_in_process(&self, _request: &StepRequest<'_>) -> Result<(), String> {
        Err("该引擎不支持进程内转换".to_string())
    }
}

/// 2 秒超时探测外部程序，返回版本首行；找不到程序时 available=false。
pub fn probe_program(program: &str, version_args: &[&str], missing_reason: &str) -> ProbeResult {
    probe_executable(
        Path::new(program),
        program,
        version_args,
        missing_reason,
        DEFAULT_PROBE_TIMEOUT_MS,
    )
}

/// 优先探测指定二进制路径；不可用时回退到 PATH 上的 fallback 程序。
pub fn probe_binary(
    binary: Option<&Path>,
    fallback: &str,
    version_args: &[&str],
    missing_reason: &str,
) -> ProbeResult {
    probe_binary_with_timeout(
        binary,
        fallback,
        version_args,
        missing_reason,
        DEFAULT_PROBE_TIMEOUT_MS,
    )
}

/// 同 `probe_binary`，但可指定探测超时（毫秒）。
///
/// 慢启动引擎（如 LibreOffice 首次执行 `--version`）需要更长的等待时间，
/// 避免首次探测因超时被误判为不可用。
pub fn probe_binary_with_timeout(
    binary: Option<&Path>,
    fallback: &str,
    version_args: &[&str],
    missing_reason: &str,
    timeout_ms: u64,
) -> ProbeResult {
    if let Some(binary) = binary {
        let label = binary.to_string_lossy().into_owned();
        let result = probe_executable(binary, &label, version_args, missing_reason, timeout_ms);
        if result.available {
            return result;
        }
    }
    probe_executable(
        Path::new(fallback),
        fallback,
        version_args,
        missing_reason,
        timeout_ms,
    )
}

/// 探测指定路径的可执行文件；`label` 仅用于超时文案。
fn probe_executable(
    binary: &Path,
    label: &str,
    version_args: &[&str],
    missing_reason: &str,
    timeout_ms: u64,
) -> ProbeResult {
    let mut command = Command::new(binary);
    command
        .args(version_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 0x0800_0000 = CREATE_NO_WINDOW：探测时不弹出控制台窗口
        command.creation_flags(0x0800_0000);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return unavailable(missing_reason),
    };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return ProbeResult {
                        available: false,
                        version: None,
                        reason: Some(format!("检测 {label} 版本超时")),
                    };
                }
                std::thread::sleep(PROBE_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return unavailable(missing_reason);
            }
        }
    }
    // 进程已退出，读取管道不会阻塞
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(_) => return unavailable(missing_reason),
    };
    let version = first_line(&output.stdout).or_else(|| first_line(&output.stderr));
    match version {
        Some(version) => ProbeResult {
            available: true,
            version: Some(version),
            reason: None,
        },
        None => unavailable(missing_reason),
    }
}

fn unavailable(reason: &str) -> ProbeResult {
    ProbeResult {
        available: false,
        version: None,
        reason: Some(reason.to_string()),
    }
}

/// 取第一行非空文本（去掉行尾回车与空白）。
fn first_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用一个「一定输出 1.2.3」的系统命令验证解析，不依赖 ffmpeg 是否安装。
    #[cfg(unix)]
    fn echo_probe() -> ProbeResult {
        probe_program("sh", &["-c", "echo 1.2.3"], "未安装测试程序")
    }

    #[cfg(windows)]
    fn echo_probe() -> ProbeResult {
        probe_program("cmd", &["/C", "echo", "1.2.3"], "未安装测试程序")
    }

    #[test]
    fn probe_parses_version_line() {
        let result = echo_probe();
        assert!(result.available);
        assert_eq!(result.version.as_deref(), Some("1.2.3"));
        assert!(result.reason.is_none());
    }

    #[test]
    fn probe_missing_program_is_unavailable() {
        let result = probe_program(
            "convert-probe-missing-program",
            &["--version"],
            "未安装 FFmpeg",
        );
        assert!(!result.available);
        assert!(result.version.is_none());
        assert_eq!(result.reason.as_deref(), Some("未安装 FFmpeg"));
    }

    #[test]
    fn first_line_skips_blank_lines() {
        assert_eq!(first_line(b"\n\n 7.1 \r\nmore").as_deref(), Some("7.1"));
        assert_eq!(first_line(b"   \n"), None);
    }

    /// 托管二进制优先：给定路径可执行时直接用它探测。
    #[cfg(unix)]
    #[test]
    fn probe_binary_prefers_managed_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("convert-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-engine");
        std::fs::write(&script, "#!/bin/sh\necho 9.9.9\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let result = probe_binary(
            Some(&script),
            "convert-probe-missing-program",
            &["-version"],
            "未安装",
        );
        assert!(result.available);
        assert_eq!(result.version.as_deref(), Some("9.9.9"));
        assert!(result.reason.is_none());

        // 给的路径不可执行时回退到 PATH 上的程序
        let missing = dir.join("不存在");
        let fallback = probe_binary(Some(&missing), "sh", &["-c", "echo 3.3.3"], "未安装");
        assert!(fallback.available, "回退探测失败：{:?}", fallback.reason);
        assert_eq!(fallback.version.as_deref(), Some("3.3.3"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_binary_without_path_reports_missing() {
        let result = probe_binary(
            None,
            "convert-probe-missing-program",
            &["-version"],
            "未安装测试引擎",
        );
        assert!(!result.available);
        assert!(result.version.is_none());
        assert_eq!(result.reason.as_deref(), Some("未安装测试引擎"));
    }

    /// 慢启动引擎：脚本先 sleep 3 秒再输出版本，模拟 LibreOffice 首次探测。
    #[cfg(unix)]
    fn write_slow_script(dir: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let script = dir.join("slow-engine");
        std::fs::write(&script, "#!/bin/sh\nsleep 3\necho 9.9.9\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[cfg(unix)]
    #[test]
    fn slow_engine_is_available_with_slow_timeout() {
        let dir = std::env::temp_dir().join(format!("convert-probe-slow-{}", uuid::Uuid::new_v4()));
        let script = write_slow_script(&dir);

        let result = probe_binary_with_timeout(
            Some(&script),
            "convert-probe-missing-program",
            &["--version"],
            "未安装 LibreOffice",
            SLOW_PROBE_TIMEOUT_MS,
        );
        assert!(result.available, "慢脚本应被识别：{:?}", result.reason);
        assert_eq!(result.version.as_deref(), Some("9.9.9"));
        assert!(result.reason.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn slow_engine_times_out_with_short_timeout() {
        let dir = std::env::temp_dir().join(format!("convert-probe-fast-{}", uuid::Uuid::new_v4()));
        let script = write_slow_script(&dir);

        let started = Instant::now();
        let result = probe_binary_with_timeout(
            Some(&script),
            "convert-probe-missing-program",
            &["--version"],
            "未安装 LibreOffice",
            500,
        );
        let elapsed = started.elapsed();
        assert!(!result.available);
        assert!(result.version.is_none());
        // 超时后立即返回（脚本本身要跑 3 秒），回退探测也没有找到程序
        assert!(
            elapsed < Duration::from_secs(3),
            "短超时未生效，耗时 {elapsed:?}"
        );
        assert_eq!(result.reason.as_deref(), Some("未安装 LibreOffice"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
