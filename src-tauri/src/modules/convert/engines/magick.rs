//! ImageMagick 引擎：图片 ↔ PDF、heic / svg → 图片。

use crate::modules::convert::engine::{
    probe_binary, probe_program, CommandSpec, ConvertEngine, ProbeResult, ProgressKind, StepRequest,
};
use crate::modules::convert::planner::{self, Edge};
use std::path::Path;

/// ImageMagick 7 的命令行程序名（`magick`）
const PROGRAM: &str = "magick";
/// 未安装提示
const MISSING_REASON: &str = "未安装 ImageMagick（PDF 转换需要）";
/// PDF 栅格化精度
const DENSITY: &str = "150";

/// ImageMagick 引擎（进程外）。
pub struct MagickEngine;

impl ConvertEngine for MagickEngine {
    fn id(&self) -> &'static str {
        "magick"
    }

    fn display_name(&self) -> &'static str {
        "ImageMagick"
    }

    fn edges(&self) -> &'static [Edge] {
        planner::magick_edges()
    }

    fn probe(&self) -> ProbeResult {
        probe_program(PROGRAM, &["-version"], MISSING_REASON)
    }

    fn probe_with(&self, binary: Option<&Path>) -> ProbeResult {
        probe_binary(binary, PROGRAM, &["-version"], MISSING_REASON)
    }

    fn command(&self, request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>> {
        Some(build_args(request).map(|args| CommandSpec {
            program: program_of(request),
            args,
            progress: ProgressKind::Phase,
            produced_output: None,
        }))
    }
}

/// 托管二进制优先，其次 PATH 上的程序名。
fn program_of(request: &StepRequest<'_>) -> String {
    request
        .program
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| PROGRAM.to_string())
}

/// 构造 ImageMagick 参数（不含 program 本身）。
pub fn build_args(request: &StepRequest<'_>) -> Result<Vec<String>, String> {
    let from = request.from.to_ascii_lowercase();
    let to = request.to.to_ascii_lowercase();
    let input = request.input.to_string_lossy().into_owned();
    let output = request.output.to_string_lossy().into_owned();
    let quality = request.image_quality.clamp(1, 100).to_string();
    let jpeg_target = matches!(to.as_str(), "jpg" | "jpeg");
    let mut args: Vec<String> = Vec::new();

    match (from.as_str(), to.as_str()) {
        // PDF → 图片：只取第一页，白底去透明
        ("pdf", "png" | "jpg" | "jpeg") => {
            args.extend(["-density".to_string(), DENSITY.to_string()]);
            args.push(format!("{input}[0]"));
            args.extend([
                "-background".to_string(),
                "white".to_string(),
                "-alpha".to_string(),
                "remove".to_string(),
            ]);
            if jpeg_target {
                args.extend(["-quality".to_string(), quality.clone()]);
            }
        }
        // 图片 → PDF
        (_, "pdf") => {
            args.extend(["-density".to_string(), DENSITY.to_string()]);
            args.push(input.clone());
            args.extend(["-quality".to_string(), quality.clone()]);
        }
        // heic / svg → 图片
        ("heic" | "svg", "png" | "jpg" | "jpeg" | "webp") => {
            args.push(input.clone());
            if jpeg_target {
                args.extend([
                    "-background".to_string(),
                    "white".to_string(),
                    "-alpha".to_string(),
                    "remove".to_string(),
                ]);
            }
            args.extend(["-quality".to_string(), quality.clone()]);
        }
        _ => return Err(format!("ImageMagick 不支持 {from} → {to}")),
    }
    args.push(output);
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn args_for(from: &str, to: &str) -> Vec<String> {
        let input = PathBuf::from("/tmp/输入.png");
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

    fn has(args: &[String], value: &str) -> bool {
        args.iter().any(|arg| arg == value)
    }

    #[test]
    fn pdf_to_png_takes_first_page_on_white() {
        let args = args_for("pdf", "png");
        assert!(args.iter().any(|arg| arg.ends_with("[0]")));
        assert!(has(&args, "-density"));
        assert!(has(&args, "-background"));
        assert!(has(&args, "white"));
        // PNG 不加 quality
        assert!(!has(&args, "-quality"));
    }

    #[test]
    fn pdf_to_jpg_adds_quality() {
        let args = args_for("pdf", "jpg");
        assert!(has(&args, "-quality"));
        assert_eq!(args.last().map(String::as_str), Some("/tmp/输出.jpg"));
    }

    #[test]
    fn image_to_pdf_keeps_density_then_input_then_quality() {
        let args = args_for("png", "pdf");
        assert_eq!(args[0], "-density");
        assert_eq!(args[1], DENSITY);
        assert_eq!(args[2], "/tmp/输入.png");
        assert_eq!(args[3], "-quality");
        assert_eq!(args[4], "80");
        assert_eq!(args.last().map(String::as_str), Some("/tmp/输出.pdf"));
    }

    #[test]
    fn heic_to_jpg_flattens_on_white() {
        let args = args_for("heic", "jpg");
        assert!(has(&args, "-quality"));
        assert!(has(&args, "-background"));
        assert!(has(&args, "-alpha"));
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
        let managed = PathBuf::from("/tmp/engines/magick/7.1.2-37/magick");
        let request = StepRequest {
            from: "png",
            to: "pdf",
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 80,
            program: Some(&managed),
        };
        let spec = MagickEngine.command(&request).unwrap().unwrap();
        assert_eq!(spec.program, "/tmp/engines/magick/7.1.2-37/magick");
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 16) as u8, (y * 16) as u8, 128])
        });
        image.save(path).unwrap();
    }

    /// 真实转换测试（png → pdf）：引擎未安装时跳过。
    #[test]
    fn real_converts_png_to_pdf_when_available() {
        if !MagickEngine.probe().available {
            return; // 引擎未安装时跳过
        }
        let dir = std::env::temp_dir().join(format!("convert-magick-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.png");
        let output = dir.join("out.pdf");
        write_png(&input, 32, 32);

        let request = StepRequest {
            from: "png",
            to: "pdf",
            input: &input,
            output: &output,
            work_dir: &dir,
            image_quality: 90,
            program: None,
        };
        let spec = MagickEngine.command(&request).unwrap().unwrap();
        let status = Command::new(&spec.program)
            .args(&spec.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "magick 转换失败：{status}");

        let size = fs::metadata(&output).map(|meta| meta.len()).unwrap_or(0);
        assert!(size > 0, "输出 pdf 缺失或为空");
        let _ = fs::remove_dir_all(&dir);
    }
}
