//! FFmpeg 引擎：音频、视频互转，视频提取音频与视频转 GIF。

use crate::modules::convert::engine::{
    probe_binary, probe_program, CommandSpec, ConvertEngine, ProbeResult, ProgressKind, StepRequest,
};
use crate::modules::convert::planner::{self, Edge};
use std::path::Path;
use std::process::{Command, Stdio};

/// FFmpeg 命令行程序名
const PROGRAM: &str = "ffmpeg";
/// 未安装提示
const MISSING_REASON: &str = "未安装 FFmpeg（音视频转换需要）";

/// FFmpeg 引擎（进程外）。
pub struct FfmpegEngine;

impl ConvertEngine for FfmpegEngine {
    fn id(&self) -> &'static str {
        "ffmpeg"
    }

    fn display_name(&self) -> &'static str {
        "FFmpeg"
    }

    fn edges(&self) -> &'static [Edge] {
        planner::ffmpeg_edges()
    }

    fn probe(&self) -> ProbeResult {
        probe_program(PROGRAM, &["-version"], MISSING_REASON)
    }

    fn probe_with(&self, binary: Option<&Path>) -> ProbeResult {
        probe_binary(binary, PROGRAM, &["-version"], MISSING_REASON)
    }

    fn command(&self, request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>> {
        Some(build_args(request).map(|(args, progress)| CommandSpec {
            program: program_of(request),
            args,
            progress,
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

/// 视频转 GIF 的滤镜链（12fps、宽 480、调色板优化、循环播放）。
const GIF_FILTER: &str =
    "fps=12,scale=480:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse";

/// 构造 FFmpeg 参数（不含 program 本身），返回参数与进度上报方式。
pub fn build_args(request: &StepRequest<'_>) -> Result<(Vec<String>, ProgressKind), String> {
    let target = request.to.to_ascii_lowercase();
    let input = request.input.to_string_lossy().into_owned();
    let output = request.output.to_string_lossy().into_owned();

    // 统一前缀：覆盖已有输出 + 输入文件
    let mut args: Vec<String> = vec!["-y".to_string(), "-i".to_string(), input];
    let progress = match target.as_str() {
        "mp3" | "wav" | "m4a" | "flac" | "ogg" | "aac" => {
            args.push("-vn".to_string());
            args.extend(audio_codec_args(&target));
            ProgressKind::Ffmpeg
        }
        "mp4" | "mkv" | "mov" | "avi" => {
            args.extend(video_codec_args(&target));
            ProgressKind::Ffmpeg
        }
        "webm" => {
            args.extend(video_codec_args("webm"));
            ProgressKind::Ffmpeg
        }
        "gif" => {
            args.extend([
                "-vf".to_string(),
                GIF_FILTER.to_string(),
                "-loop".to_string(),
                "0".to_string(),
            ]);
            ProgressKind::Ffmpeg
        }
        "jpg" | "jpeg" => {
            args.extend([
                "-frames:v".to_string(),
                "1".to_string(),
                "-q:v".to_string(),
                jpeg_scale(request.image_quality).to_string(),
            ]);
            ProgressKind::Instant
        }
        "png" => {
            args.extend([
                "-frames:v".to_string(),
                "1".to_string(),
                "-compression_level".to_string(),
                "6".to_string(),
            ]);
            ProgressKind::Instant
        }
        "webp" => {
            args.extend([
                "-frames:v".to_string(),
                "1".to_string(),
                "-quality".to_string(),
                request.image_quality.clamp(1, 100).to_string(),
            ]);
            ProgressKind::Instant
        }
        "bmp" | "tiff" => {
            args.extend(["-frames:v".to_string(), "1".to_string()]);
            ProgressKind::Instant
        }
        other => return Err(format!("FFmpeg 不支持转换为 {other}")),
    };
    args.push(output);
    Ok((args, progress))
}

/// 音频编码参数。
fn audio_codec_args(target: &str) -> Vec<String> {
    let parts: &[&str] = match target {
        "mp3" => &["-c:a", "libmp3lame", "-q:a", "2"],
        "wav" => &["-c:a", "pcm_s16le"],
        "m4a" | "aac" => &["-c:a", "aac", "-b:a", "192k"],
        "flac" => &["-c:a", "flac"],
        "ogg" => &["-c:a", "libvorbis", "-q:a", "5"],
        _ => &[],
    };
    parts.iter().map(|part| part.to_string()).collect()
}

/// 视频编码参数。
fn video_codec_args(target: &str) -> Vec<String> {
    let parts: &[&str] = match target {
        "webm" => &[
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "32",
            "-b:v",
            "0",
            "-c:a",
            "libopus",
            "-b:a",
            "128k",
        ],
        "mkv" | "avi" => &[
            "-c:v", "libx264", "-preset", "medium", "-crf", "23", "-c:a", "aac", "-b:a", "192k",
        ],
        // mp4 / mov：额外要求 faststart
        _ => &[
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "23",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
        ],
    };
    parts.iter().map(|part| part.to_string()).collect()
}

/// 图片质量 1..100 映射到 JPEG 的 `-q:v` 2..31（质量越高数值越小）。
fn jpeg_scale(image_quality: u8) -> u32 {
    let quality = u32::from(image_quality.clamp(1, 100));
    (31 - quality * 29 / 100).clamp(2, 31)
}

/// 用 ffprobe 读媒体时长（秒），失败返回 None（供进度换算）。
pub fn ffprobe_duration(path: &Path) -> Option<f64> {
    let mut command = hidden_command("ffprobe");
    command
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// 创建不弹控制台窗口的命令（Windows）。
fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 0x0800_0000 = CREATE_NO_WINDOW
        command.creation_flags(0x0800_0000);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn paths() -> (PathBuf, PathBuf) {
        (
            PathBuf::from("/tmp/输入 素材.mp4"),
            PathBuf::from("/tmp/输出 结果.mp3"),
        )
    }

    fn args_for(from: &str, to: &str, quality: u8) -> (Vec<String>, ProgressKind) {
        let (input, output) = paths();
        let request = StepRequest {
            from,
            to,
            input: &input,
            output: &output,
            work_dir: &input,
            image_quality: quality,
            program: None,
        };
        build_args(&request).unwrap()
    }

    fn contains(args: &[String], value: &str) -> bool {
        args.iter().any(|arg| arg == value)
    }

    #[test]
    fn mp3_uses_lame_and_drops_video() {
        let (args, progress) = args_for("mp4", "mp3", 90);
        assert!(contains(&args, "libmp3lame"));
        assert!(contains(&args, "-vn"));
        assert_eq!(progress, ProgressKind::Ffmpeg);
    }

    #[test]
    fn webm_uses_vp9() {
        let (args, _) = args_for("mp4", "webm", 90);
        assert!(contains(&args, "libvpx-vp9"));
        assert!(contains(&args, "libopus"));
    }

    #[test]
    fn mp4_uses_h264_with_faststart() {
        let (args, _) = args_for("mkv", "mp4", 90);
        assert!(contains(&args, "libx264"));
        assert!(contains(&args, "+faststart"));
    }

    #[test]
    fn gif_uses_palette_filter_and_loop() {
        let (args, _) = args_for("mp4", "gif", 90);
        assert!(args.iter().any(|arg| arg.contains("palettegen")));
        assert!(contains(&args, "-loop"));
        let loop_index = args.iter().position(|arg| arg == "-loop").unwrap();
        assert_eq!(args[loop_index + 1], "0");
    }

    #[test]
    fn jpg_uses_single_frame_and_quality() {
        let (args, progress) = args_for("mp4", "jpg", 90);
        assert!(contains(&args, "-frames:v"));
        assert!(contains(&args, "-q:v"));
        let q_index = args.iter().position(|arg| arg == "-q:v").unwrap();
        let q: u32 = args[q_index + 1].parse().unwrap();
        assert!((2..=31).contains(&q), "-q:v 超出范围：{q}");
        assert_eq!(progress, ProgressKind::Instant);
    }

    #[test]
    fn input_and_output_are_separate_args() {
        let (input, output) = paths();
        let (args, _) = args_for("mp4", "mp3", 90);
        assert_eq!(args.first().map(String::as_str), Some("-y"));
        let input_index = args.iter().position(|arg| arg == "-i").unwrap();
        assert_eq!(args[input_index + 1], input.to_string_lossy());
        assert_eq!(args.last(), Some(&output.to_string_lossy().into_owned()));
    }

    #[test]
    fn unsupported_target_is_rejected() {
        let (input, output) = paths();
        let request = StepRequest {
            from: "mp4",
            to: "docx",
            input: &input,
            output: &output,
            work_dir: &input,
            image_quality: 90,
            program: None,
        };
        assert!(build_args(&request).is_err());
    }

    #[test]
    fn managed_binary_is_used_as_program() {
        let (input, output) = paths();
        let managed = PathBuf::from("/tmp/engines/ffmpeg/b6.1.1/ffmpeg");
        let request = StepRequest {
            from: "mp4",
            to: "mp3",
            input: &input,
            output: &output,
            work_dir: &input,
            image_quality: 90,
            program: Some(&managed),
        };
        let spec = FfmpegEngine.command(&request).unwrap().unwrap();
        assert_eq!(spec.program, "/tmp/engines/ffmpeg/b6.1.1/ffmpeg");
    }

    /// 真实转码测试（mp4 → mp3）：引擎未安装时跳过，环境缺少编码器时同样跳过（不误报失败）。
    #[test]
    fn real_transcodes_mp4_to_mp3_when_available() {
        if !FfmpegEngine.probe().available {
            return; // 引擎未安装时跳过
        }
        let dir = std::env::temp_dir().join(format!("convert-ffmpeg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.mp4");
        let output = dir.join("out.mp3");

        // 用 lavfi 生成 1 秒测试视频（视频轨 + 正弦音频轨）
        let sample = Command::new(PROGRAM)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=160x120:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&input)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match sample {
            Ok(status) if status.success() => {}
            // 环境缺少 libx264 / aac 编码器或无法执行，跳过而非失败
            _ => {
                let _ = fs::remove_dir_all(&dir);
                return;
            }
        }

        let request = StepRequest {
            from: "mp4",
            to: "mp3",
            input: &input,
            output: &output,
            work_dir: &dir,
            image_quality: 90,
            program: None,
        };
        let (args, _) = build_args(&request).unwrap();
        let status = Command::new(PROGRAM)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg 转码失败：{status}");

        let size = fs::metadata(&output).map(|meta| meta.len()).unwrap_or(0);
        assert!(size > 1000, "输出 mp3 缺失或过小：{size} 字节");
        let _ = fs::remove_dir_all(&dir);
    }
}
