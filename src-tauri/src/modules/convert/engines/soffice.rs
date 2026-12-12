//! LibreOffice 引擎：文档 → PDF / TXT / CSV。
//!
//! LibreOffice 只能把结果写到 `--outdir` 指定的目录（文件名由它决定），
//! 因此命令里声明 `produced_output`，由服务层移动到最终输出路径。

use crate::modules::convert::engine::{
    probe_binary_with_timeout, probe_program, CommandSpec, ConvertEngine, ProbeResult,
    ProgressKind, StepRequest, SLOW_PROBE_TIMEOUT_MS,
};
use crate::modules::convert::planner::{self, Edge};
use std::fs;
use std::path::{Path, PathBuf};

/// LibreOffice 命令行程序名
const PROGRAM: &str = "soffice";
/// 未安装提示
const MISSING_REASON: &str = "未安装 LibreOffice（文档转换需要）";

/// LibreOffice 引擎（进程外）。
pub struct SofficeEngine;

impl ConvertEngine for SofficeEngine {
    fn id(&self) -> &'static str {
        "soffice"
    }

    fn display_name(&self) -> &'static str {
        "LibreOffice"
    }

    fn edges(&self) -> &'static [Edge] {
        planner::soffice_edges()
    }

    fn probe(&self) -> ProbeResult {
        probe_program(PROGRAM, &["--version"], MISSING_REASON)
    }

    fn probe_with(&self, binary: Option<&Path>) -> ProbeResult {
        // LibreOffice 首次执行 `--version` 需要初始化配置目录，可能超过 2 秒
        probe_binary_with_timeout(
            binary,
            PROGRAM,
            &["--version"],
            MISSING_REASON,
            SLOW_PROBE_TIMEOUT_MS,
        )
    }

    fn command(&self, request: &StepRequest<'_>) -> Option<Result<CommandSpec, String>> {
        Some(build_spec(request))
    }
}

/// 托管二进制优先，其次 PATH 上的程序名。
fn program_of(request: &StepRequest<'_>) -> String {
    request
        .program
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| PROGRAM.to_string())
}

/// 目标格式对应的 `--convert-to` 过滤器。
fn convert_filter(target: &str) -> Option<&'static str> {
    match target {
        // 逗号=分隔符、双引号=文本定界符、76=UTF-8
        "csv" => Some("csv:Text - txt - csv (StarCalc):44,34,76"),
        "txt" => Some("txt:Text (encoded):UTF8"),
        "pdf" => Some("pdf"),
        _ => None,
    }
}

/// 构造 LibreOffice 命令描述。
pub fn build_spec(request: &StepRequest<'_>) -> Result<CommandSpec, String> {
    let target = request.to.to_ascii_lowercase();
    let filter =
        convert_filter(&target).ok_or_else(|| format!("LibreOffice 不支持导出为 {target}"))?;
    let stem = request
        .input
        .file_stem()
        .ok_or_else(|| "源文件缺少文件名".to_string())?
        .to_string_lossy()
        .to_string();
    // 输出目录固定在任务临时目录下；创建失败不阻塞，执行前服务层也会准备
    let out_dir = request.work_dir.join("soffice");
    let _ = fs::create_dir_all(&out_dir);

    let args = vec![
        "--headless".to_string(),
        "--norestore".to_string(),
        "--nologo".to_string(),
        "--nodefault".to_string(),
        "--nofirststartwizard".to_string(),
        "--convert-to".to_string(),
        filter.to_string(),
        "--outdir".to_string(),
        out_dir.to_string_lossy().into_owned(),
        request.input.to_string_lossy().into_owned(),
    ];
    Ok(CommandSpec {
        program: program_of(request),
        args,
        progress: ProgressKind::Phase,
        produced_output: Some(PathBuf::from(&out_dir).join(format!("{stem}.{target}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn spec(from: &str, to: &str) -> CommandSpec {
        let input = PathBuf::from("/tmp/报告.docx");
        let output = PathBuf::from("/tmp/报告.pdf");
        let request = StepRequest {
            from,
            to,
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 90,
            program: None,
        };
        SofficeEngine.command(&request).unwrap().unwrap()
    }

    fn value_after(args: &[String], flag: &str) -> Option<String> {
        let index = args.iter().position(|arg| arg == flag)?;
        args.get(index + 1).cloned()
    }

    #[test]
    fn csv_uses_calc_filter() {
        let spec = spec("xlsx", "csv");
        assert_eq!(spec.program, "soffice");
        assert_eq!(
            value_after(&spec.args, "--convert-to").as_deref(),
            Some("csv:Text - txt - csv (StarCalc):44,34,76")
        );
        assert!(spec.args.iter().any(|arg| arg == "--headless"));
        assert_eq!(spec.progress, ProgressKind::Phase);
    }

    #[test]
    fn pdf_uses_default_filter() {
        let spec = spec("docx", "pdf");
        assert_eq!(
            value_after(&spec.args, "--convert-to").as_deref(),
            Some("pdf")
        );
        assert_eq!(spec.args.last().map(String::as_str), Some("/tmp/报告.docx"));
        assert!(spec.args.iter().any(|arg| arg == "--norestore"));
        assert!(spec.args.iter().any(|arg| arg == "--nofirststartwizard"));
        assert_eq!(
            value_after(&spec.args, "--outdir").as_deref(),
            Some("/tmp/convert-job/item-1/soffice")
        );
    }

    #[test]
    fn produced_output_uses_input_stem() {
        let spec = spec("docx", "pdf");
        assert_eq!(
            spec.produced_output,
            Some(PathBuf::from("/tmp/convert-job/item-1/soffice/报告.pdf"))
        );
    }

    #[test]
    fn unsupported_target_is_rejected() {
        let input = PathBuf::from("/tmp/报告.docx");
        let output = PathBuf::from("/tmp/报告.mp4");
        let request = StepRequest {
            from: "docx",
            to: "mp4",
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 90,
            program: None,
        };
        assert!(SofficeEngine.command(&request).unwrap().is_err());
    }

    #[test]
    fn managed_binary_is_used_as_program() {
        let input = PathBuf::from("/tmp/报告.docx");
        let output = PathBuf::from("/tmp/报告.pdf");
        let managed =
            PathBuf::from("/tmp/engines/soffice/26.8.3/LibreOffice.app/Contents/MacOS/soffice");
        let request = StepRequest {
            from: "docx",
            to: "pdf",
            input: &input,
            output: &output,
            work_dir: Path::new("/tmp/convert-job/item-1"),
            image_quality: 90,
            program: Some(&managed),
        };
        let spec = SofficeEngine.command(&request).unwrap().unwrap();
        assert_eq!(
            spec.program,
            "/tmp/engines/soffice/26.8.3/LibreOffice.app/Contents/MacOS/soffice"
        );
    }
}
