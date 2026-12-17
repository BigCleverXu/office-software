//! macOS 图像引擎：用系统自带 `sips` 完成 PDF ↔ 图片与 heic / 图片重编码。
//!
//! macOS 官方的 ImageMagick 便携包链接了 `/opt/homebrew/opt/libomp/lib/libomp.dylib`
//! 绝对路径，未安装 Homebrew libomp 的机器装得上但跑不起来；`sips` 是系统自带工具，
//! 因此 macOS 上的 PDF ↔ 图片默认走本引擎。

#[cfg(target_os = "macos")]
use crate::modules::convert::engine::probe_program;
use crate::modules::convert::engine::{
    CommandSpec, ConvertEngine, ProbeResult, ProgressKind, StepRequest,
};
use crate::modules::convert::planner::{self, Edge};

/// macOS 系统自带命令
const PROGRAM: &str = "sips";
/// 找不到 sips 时的提示
const MISSING_REASON: &str = "未找到 sips（macOS 系统工具）";

/// macOS 图像引擎（进程外，`sips -s format <fmt> <input> --out <output>`）。
pub struct SipsEngine;

impl ConvertEngine for SipsEngine {
    fn id(&self) -> &'static str {
        "sips"
    }

    fn display_name(&self) -> &'static str {
        "macOS 图像引擎"
    }

    fn edges(&self) -> &'static [Edge] {
        planner::sips_edges()
    }

    fn probe(&self) -> ProbeResult {
        #[cfg(target_os = "macos")]
        {
            probe_program(PROGRAM, &["--version"], MISSING_REASON)
        }
        #[cfg(not(target_os = "macos"))]
        {
            ProbeResult {
                available: false,
                version: None,
                reason: Some("仅 macOS 可用".to_string()),
            }
        }
    }

    fn command(&self, request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>> {
        Some(build_args(request).map(|args| CommandSpec {
            program: program_of(request),
            args,
            progress: ProgressKind::Instant,
            produced_output: None,
        }))
    }
}

/// 托管二进制优先（本引擎无托管包），其次 PATH 上的系统程序名。
fn program_of(request: &StepRequest<'_>) -> String {
    request
        .program
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| PROGRAM.to_string())
}

/// 构造 `sips` 参数（不含 program 本身）。
pub fn build_args(request: &StepRequest<'_>) -> Result<Vec<String>, String> {
    let from = request.from.to_ascii_lowercase();
    let to = request.to.to_ascii_lowercase();
    let format = target_format(&from, &to)?;
    Ok(vec![
        "-s".to_string(),
        "format".to_string(),
        format.to_string(),
        request.input.to_string_lossy().into_owned(),
        "--out".to_string(),
        request.output.to_string_lossy().into_owned(),
    ])
}

/// `sips -s format` 的目标格式名（jpg 对应 `jpeg`）。
fn target_format(from: &str, to: &str) -> Result<&'static str, String> {
    match (from, to) {
        ("pdf", "png") => Ok("png"),
        ("pdf", "jpg" | "jpeg") => Ok("jpeg"),
        (_, "pdf") => Ok("pdf"),
        ("heic" | "png" | "jpg" | "jpeg" | "bmp" | "tiff" | "gif", "png") => Ok("png"),
        ("heic" | "png" | "jpg" | "jpeg" | "bmp" | "tiff" | "gif", "jpg" | "jpeg") => Ok("jpeg"),
        ("heic" | "png" | "jpg" | "jpeg" | "bmp" | "tiff" | "gif", "tiff") => Ok("tiff"),
        _ => Err(format!("macOS 图像引擎不支持 {from} → {to}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn args_for(from: &str, to: &str) -> Vec<String> {
        let input = PathBuf::from("/tmp/输入.pdf");
        let output = PathBuf::from(format!("/tmp/输出.{to}"));
        let request = StepRequest {
            from,
            to,
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 80,
            program: None,
        };
        build_args(&request).unwrap()
    }

    #[test]
    fn pdf_to_png_keeps_argument_order() {
        let args = args_for("pdf", "png");
        assert_eq!(
            args,
            vec![
                "-s".to_string(),
                "format".to_string(),
                "png".to_string(),
                "/tmp/输入.pdf".to_string(),
                "--out".to_string(),
                "/tmp/输出.png".to_string(),
            ]
        );
        assert_eq!(SipsEngine.id(), "sips");
        assert_eq!(SipsEngine.display_name(), "macOS 图像引擎");
        assert_eq!(SipsEngine.edges().len(), planner::sips_edges().len());
    }

    #[test]
    fn pdf_to_jpg_uses_jpeg_format() {
        let args = args_for("pdf", "jpg");
        assert_eq!(args[2], "jpeg");
        assert_eq!(args[3], "/tmp/输入.pdf");
        assert_eq!(args[5], "/tmp/输出.jpg");
    }

    #[test]
    fn png_to_pdf_writes_pdf() {
        let args = args_for("png", "pdf");
        assert_eq!(args[2], "pdf");
        assert_eq!(args[5], "/tmp/输出.pdf");
    }

    #[test]
    fn heic_to_jpg_uses_jpeg_format() {
        let args = args_for("heic", "jpg");
        assert_eq!(args[2], "jpeg");
        assert_eq!(args[3], "/tmp/输入.pdf");
    }

    #[test]
    fn unsupported_pair_is_rejected() {
        let input = PathBuf::from("/tmp/输入.pdf");
        let output = PathBuf::from("/tmp/输出.docx");
        let request = StepRequest {
            from: "pdf",
            to: "docx",
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 80,
            program: None,
        };
        assert!(build_args(&request).is_err());
    }

    #[test]
    fn managed_binary_is_used_as_program() {
        let input = PathBuf::from("/tmp/输入.png");
        let output = PathBuf::from("/tmp/输出.pdf");
        let managed = PathBuf::from("/tmp/engines/sips/sips");
        let request = StepRequest {
            from: "png",
            to: "pdf",
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 80,
            program: Some(&managed),
        };
        let spec = SipsEngine.command(&request).unwrap().unwrap();
        assert_eq!(spec.program, "/tmp/engines/sips/sips");
        assert_eq!(spec.progress, ProgressKind::Instant);
        assert!(spec.produced_output.is_none());
    }

    /// 非 macOS 平台上 sips 不可用，不会误参与路由。
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn probe_is_unavailable_off_macos() {
        let result = SipsEngine.probe();
        assert!(!result.available);
        assert!(result.version.is_none());
        assert_eq!(result.reason.as_deref(), Some("仅 macOS 可用"));
    }

    /// macOS 上系统自带 sips，应探测可用。
    #[cfg(target_os = "macos")]
    #[test]
    fn probe_finds_system_sips_on_macos() {
        let result = SipsEngine.probe();
        assert!(result.available, "探测失败：{:?}", result.reason);
        assert!(result.version.is_some());
    }
}
