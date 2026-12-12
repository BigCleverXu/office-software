//! 内置图片引擎：进程内用 `image` crate 完成图片互转，不依赖任何外部程序。

use crate::modules::convert::engine::{CommandSpec, ConvertEngine, ProbeResult, StepRequest};
use crate::modules::convert::planner::{self, Edge};
use image::ImageEncoder;
use std::fs;
use std::path::{Path, PathBuf};

/// 内置引擎可写出的格式
const WRITABLE: &[&str] = &["png", "jpg", "webp", "gif", "bmp", "tiff", "ico"];
/// ICO 单尺寸上限（更大尺寸直接报可读错误）
const ICO_MAX_SIZE: u32 = 256;

/// 内置图片引擎（始终可用）。
pub struct NativeEngine;

impl ConvertEngine for NativeEngine {
    fn id(&self) -> &'static str {
        "native"
    }

    fn display_name(&self) -> &'static str {
        "内置图片引擎"
    }

    fn edges(&self) -> &'static [Edge] {
        planner::native_edges()
    }

    fn probe(&self) -> ProbeResult {
        ProbeResult {
            available: true,
            version: Some("built-in".to_string()),
            reason: None,
        }
    }

    fn command(&self, _request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>> {
        None
    }

    fn run_in_process(&self, request: &StepRequest<'_>) -> Result<(), String> {
        convert_image(
            request.input,
            request.output,
            request.to,
            request.image_quality,
        )
    }
}

/// 把源文件按目标格式重新编码到 output（先写 `.part` 再改名，失败时清理）。
pub fn convert_image(input: &Path, output: &Path, to: &str, quality: u8) -> Result<(), String> {
    let target = to.to_ascii_lowercase();
    if !WRITABLE.contains(&target.as_str()) {
        return Err(format!("内置图片引擎不支持转换为 {to}"));
    }
    let source = image::ImageReader::open(input)
        .map_err(|err| format!("无法打开源文件：{err}"))?
        .with_guessed_format()
        .map_err(|err| format!("无法识别源文件格式：{err}"))?
        .decode()
        .map_err(|err| format!("无法解码源文件：{err}"))?;

    if target == "ico" {
        let (width, height) = (source.width(), source.height());
        if width > ICO_MAX_SIZE || height > ICO_MAX_SIZE {
            return Err(format!(
                "ICO 仅支持 256×256 以内的图片（当前 {width}×{height}）"
            ));
        }
    }

    let parent = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent).map_err(|err| format!("无法创建输出目录：{err}"))?;
    let file_name = output
        .file_name()
        .ok_or_else(|| "输出路径缺少文件名".to_string())?
        .to_string_lossy()
        .to_string();
    let temp = parent.join(format!(".{file_name}.part"));

    let encoded = encode(&source, &target, &temp, quality);
    if let Err(err) = encoded {
        let _ = fs::remove_file(&temp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&temp, output) {
        let _ = fs::remove_file(&temp);
        return Err(format!("无法写入输出文件：{err}"));
    }
    Ok(())
}

/// 按目标格式编码到指定路径。
fn encode(
    source: &image::DynamicImage,
    target: &str,
    path: &Path,
    quality: u8,
) -> Result<(), String> {
    match target {
        "jpg" => {
            let rgb = source.to_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            let file = fs::File::create(path).map_err(|err| format!("无法创建临时文件：{err}"))?;
            image::codecs::jpeg::JpegEncoder::new_with_quality(file, quality.clamp(1, 100))
                .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
                .map_err(|err| format!("编码 JPG 失败：{err}"))
        }
        "webp" => {
            // image 0.25 的 WebP 编码器仅支持无损
            let rgb = source.to_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            let file = fs::File::create(path).map_err(|err| format!("无法创建临时文件：{err}"))?;
            image::codecs::webp::WebPEncoder::new_lossless(file)
                .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
                .map_err(|err| format!("编码 WEBP 失败：{err}"))
        }
        _ => {
            let format = match target {
                "png" => image::ImageFormat::Png,
                "gif" => image::ImageFormat::Gif,
                "bmp" => image::ImageFormat::Bmp,
                "tiff" => image::ImageFormat::Tiff,
                "ico" => image::ImageFormat::Ico,
                other => return Err(format!("内置图片引擎不支持转换为 {other}")),
            };
            source
                .save_with_format(path, format)
                .map_err(|err| format!("编码 {} 失败：{err}", target.to_uppercase()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "convert-native-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 16) as u8, (y * 16) as u8, 128])
        });
        image.save(path).unwrap();
    }

    fn request<'a>(
        from: &'a str,
        to: &'a str,
        input: &'a Path,
        output: &'a Path,
        work_dir: &'a Path,
    ) -> StepRequest<'a> {
        StepRequest {
            from,
            to,
            input,
            output,
            work_dir,
            image_quality: 90,
            program: None,
        }
    }

    #[test]
    fn probe_is_always_available() {
        let result = NativeEngine.probe();
        assert!(result.available);
        assert_eq!(result.version.as_deref(), Some("built-in"));
        assert!(result.reason.is_none());
        assert_eq!(NativeEngine.id(), "native");
        assert_eq!(NativeEngine.display_name(), "内置图片引擎");
        assert_eq!(NativeEngine.edges().len(), planner::native_edges().len());
    }

    #[test]
    fn converts_png_to_jpg() {
        let dir = temp_dir("png-jpg");
        let input = dir.join("source.png");
        let output = dir.join("result.jpg");
        write_png(&input, 4, 4);

        NativeEngine
            .run_in_process(&request("png", "jpg", &input, &output, &dir))
            .unwrap();

        assert!(output.exists());
        let decoded = image::open(&output).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converts_png_to_webp() {
        let dir = temp_dir("png-webp");
        let input = dir.join("source.png");
        let output = dir.join("result.webp");
        write_png(&input, 4, 4);

        NativeEngine
            .run_in_process(&request("png", "webp", &input, &output, &dir))
            .unwrap();

        assert!(output.exists());
        let decoded = image::open(&output).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_target_returns_error() {
        let dir = temp_dir("unsupported");
        let input = dir.join("source.png");
        let output = dir.join("result.mp4");
        write_png(&input, 4, 4);

        let error = NativeEngine
            .run_in_process(&request("png", "mp4", &input, &output, &dir))
            .unwrap_err();
        assert!(error.contains("不支持转换为 mp4"), "错误文案：{error}");
        assert!(!output.exists());
        assert!(fs::read_dir(&dir).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".part")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_ico_is_rejected() {
        let dir = temp_dir("ico");
        let input = dir.join("source.png");
        let output = dir.join("result.ico");
        write_png(&input, 300, 300);

        let error = NativeEngine
            .run_in_process(&request("png", "ico", &input, &output, &dir))
            .unwrap_err();
        assert!(
            error.contains("ICO 仅支持 256×256 以内"),
            "错误文案：{error}"
        );
        assert!(!output.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_file_is_cleaned_after_success() {
        let dir = temp_dir("cleanup");
        let input = dir.join("source.png");
        let output = dir.join("result.bmp");
        write_png(&input, 4, 4);

        NativeEngine
            .run_in_process(&request("png", "bmp", &input, &output, &dir))
            .unwrap();

        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert!(names.iter().any(|name| name == "result.bmp"));
        assert!(
            names.iter().all(|name| !name.contains(".part")),
            "残留临时文件：{names:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
