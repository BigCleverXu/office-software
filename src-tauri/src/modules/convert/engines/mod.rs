//! 引擎适配器：内置图片引擎、macOS 系统图像引擎与三个外部程序引擎。

pub mod ffmpeg;
pub mod magick;
pub mod native;
pub mod sips;
pub mod soffice;

/// 注册全部引擎（顺序即路由并列时的优先级）
pub fn all_engines() -> Vec<Box<dyn crate::modules::convert::engine::ConvertEngine>> {
    vec![
        Box::new(native::NativeEngine),
        Box::new(sips::SipsEngine),
        Box::new(ffmpeg::FfmpegEngine),
        Box::new(magick::MagickEngine),
        Box::new(soffice::SofficeEngine),
    ]
}
