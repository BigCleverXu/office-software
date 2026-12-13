//! H.264 / JPEG 编码内核。
//!
//! 拆成两部分：
//! - 纯逻辑：Annex-B 拆分、avcC 封装、codec 字符串与 JPEG 编码，全平台编译并单测；
//! - openh264 封装：仅在 macOS / Windows 编译，其他平台为「不支持」桩。

use image::codecs::jpeg::JpegEncoder;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use super::model::EncodeSettings;

/// NAL 单元类型：IDR 切片。
const NAL_TYPE_IDR: u8 = 5;
/// NAL 单元类型：序列参数集。
const NAL_TYPE_SPS: u8 = 7;
/// NAL 单元类型：图像参数集。
const NAL_TYPE_PPS: u8 = 8;
/// avcC 缺省 profile 回退值（Baseline 3.0），仅在参数集缺失时使用。
const FALLBACK_CODEC: &str = "avc1.42E01E";

/// 拆分 Annex-B 字节流：兼容 3 字节（`00 00 01`）与 4 字节（`00 00 00 01`）起始码，
/// 返回不含起始码的 NAL 单元，空白片段与末尾的 `trailing_zero_8bits` 会被剔除。
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    let mut start: Option<usize> = None;
    let mut index = 0usize;
    while index + 2 < data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            if let Some(unit_start) = start {
                units.push(&data[unit_start..trim_trailing_zeros(data, unit_start, index)]);
            }
            index += 3;
            start = Some(index);
            continue;
        }
        index += 1;
    }
    if let Some(unit_start) = start {
        units.push(&data[unit_start..trim_trailing_zeros(data, unit_start, data.len())]);
    }
    units.retain(|unit| !unit.is_empty());
    units
}

/// 4 字节起始码多出的那个 0 会被误计入上一个 NAL，这里按 H.264 语义剔除尾部零字节。
fn trim_trailing_zeros(data: &[u8], start: usize, end: usize) -> usize {
    let mut end = end;
    while end > start && data[end - 1] == 0 {
        end -= 1;
    }
    end
}

/// NAL 单元类型（`nal_unit_type` 5 位）。
pub fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |byte| byte & 0x1F)
}

/// 是否为关键帧：任一 NAL 为 IDR 切片即为关键帧。
pub fn is_keyframe(data: &[u8]) -> bool {
    split_annex_b(data)
        .into_iter()
        .any(|nal| nal_type(nal) == NAL_TYPE_IDR)
}

/// 由 SPS / PPS 构造标准 avcC（AVCDecoderConfigurationRecord）。
///
/// 参数集非法（SPS 不足 4 字节、PPS 为空或超长）时返回空 Vec，由调用方决定回退策略。
pub fn build_avcc(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let too_long = sps.len() > u16::MAX as usize || pps.len() > u16::MAX as usize;
    if sps.len() < 4 || pps.is_empty() || too_long {
        return Vec::new();
    }
    let mut avcc = Vec::with_capacity(11 + sps.len() + pps.len());
    avcc.push(1); // configurationVersion
    avcc.extend_from_slice(&sps[1..4]); // profile / compatibility / level
    avcc.push(0xFF); // lengthSizeMinusOne = 3（4 字节长度前缀）
    avcc.push(0xE1); // numOfSequenceParameterSets = 1
    avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(sps);
    avcc.push(1); // numOfPictureParameterSets
    avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    avcc.extend_from_slice(pps);
    avcc
}

/// Annex-B → AVCC：返回（4 字节大端长度前缀的负载, 首个 SPS, 首个 PPS）。
pub fn annex_b_to_avcc(data: &[u8]) -> (Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut payload = Vec::with_capacity(data.len());
    let mut sps: Option<Vec<u8>> = None;
    let mut pps: Option<Vec<u8>> = None;
    for nal in split_annex_b(data) {
        payload.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        payload.extend_from_slice(nal);
        match nal_type(nal) {
            NAL_TYPE_SPS if sps.is_none() => sps = Some(nal.to_vec()),
            NAL_TYPE_PPS if pps.is_none() => pps = Some(nal.to_vec()),
            _ => {}
        }
    }
    (payload, sps, pps)
}

/// 由 avcC 生成 RFC 6381 codec 字符串，如 `avc1.42E028`。
pub fn codec_string(avcc: &[u8]) -> String {
    if avcc.len() < 4 {
        return FALLBACK_CODEC.to_string();
    }
    format!("avc1.{:02X}{:02X}{:02X}", avcc[1], avcc[2], avcc[3])
}

/// 把紧排 RGBA 编码为 JPEG（JPEG 不支持 RGBA，内部先转 RGB）。
pub fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() < expected {
        return Err(format!(
            "图像数据无效：期望 {expected} 字节，实际 {}",
            rgba.len()
        ));
    }
    let pixels = rgba[..expected].as_chunks::<4>().0;
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for pixel in pixels {
        rgb.extend_from_slice(&pixel[..3]);
    }
    let mut buffer = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut buffer, quality.clamp(1, 100));
    encoder
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|error| format!("JPEG 编码失败：{error}"))?;
    Ok(buffer)
}

/// 一帧 AVCC 编码结果。
pub struct EncodedFrame {
    /// 4 字节大端长度前缀的 AVCC 负载。
    pub data: Vec<u8>,
    pub keyframe: bool,
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod h264 {
    use openh264::encoder::{
        BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, Profile,
        RateControlMode, UsageType,
    };
    use openh264::formats::{RgbaSliceU8, YUVBuffer};
    use openh264::{OpenH264API, Timestamp};

    use super::super::model::EncodeSettings;
    use super::{annex_b_to_avcc, build_avcc, codec_string, is_keyframe, EncodedFrame};

    /// openh264 编码器封装：输入紧排 RGBA，输出 AVCC 负载。
    pub struct VideoEncoder {
        encoder: Encoder,
        settings: EncodeSettings,
        avcc: Option<Vec<u8>>,
        codec: Option<String>,
        force_intra: bool,
        frame_index: u64,
    }

    impl VideoEncoder {
        pub fn new(settings: EncodeSettings) -> Result<Self, String> {
            if settings.width < 2 || settings.height < 2 {
                return Err("编码尺寸无效，宽高至少为 2".to_string());
            }
            if !settings.width.is_multiple_of(2) || !settings.height.is_multiple_of(2) {
                return Err("编码尺寸必须为偶数".to_string());
            }
            let fps = settings.fps.clamp(1, 120);
            let bitrate = settings.bitrate.max(100_000);
            let config = EncoderConfig::new()
                .usage_type(UsageType::ScreenContentRealTime)
                .profile(Profile::Baseline)
                .bitrate(BitRate::from_bps(bitrate))
                .max_frame_rate(FrameRate::from_hz(fps as f32))
                .rate_control_mode(RateControlMode::Bitrate)
                // 允许编码器主动丢帧：码率控制依赖它，否则拥塞时只涨延迟不降码率。
                .skip_frames(true)
                .complexity(Complexity::Low);
            let encoder = Encoder::with_api_config(OpenH264API::from_source(), config)
                .map_err(|error| format!("H.264 编码器初始化失败：{error}"))?;
            Ok(Self {
                encoder,
                settings: EncodeSettings {
                    width: settings.width,
                    height: settings.height,
                    fps,
                    bitrate,
                },
                avcc: None,
                codec: None,
                force_intra: false,
                frame_index: 0,
            })
        }

        /// 当前编码参数。
        #[allow(dead_code)]
        pub fn settings(&self) -> &EncodeSettings {
            &self.settings
        }

        pub fn avcc(&self) -> Option<&[u8]> {
            self.avcc.as_deref()
        }

        pub fn codec_string(&self) -> Option<&str> {
            self.codec.as_deref()
        }

        /// 请求下一帧输出 IDR；关键帧保证送达，避免观看端长时间等不到解码入口。
        pub fn force_keyframe(&mut self) {
            self.force_intra = true;
            self.encoder.force_intra_frame();
        }

        /// 编码一帧紧排 RGBA；编码器主动跳帧时返回 `Ok(None)`。
        pub fn encode_rgba(
            &mut self,
            rgba: &[u8],
            timestamp_ms: i64,
        ) -> Result<Option<EncodedFrame>, String> {
            let width = self.settings.width as usize;
            let height = self.settings.height as usize;
            let expected = width * height * 4;
            if rgba.len() < expected {
                return Err(format!(
                    "帧数据尺寸不匹配：期望 {expected} 字节，实际 {}",
                    rgba.len()
                ));
            }
            let timestamp = if timestamp_ms > 0 {
                timestamp_ms as u64
            } else {
                self.frame_index * 1000 / u64::from(self.settings.fps.max(1))
            };
            let source = RgbaSliceU8::new(&rgba[..expected], (width, height));
            let yuv = YUVBuffer::from_rgb_source(source);
            let (annex_b, frame_type) = {
                let stream = self
                    .encoder
                    .encode_at(&yuv, Timestamp::from_millis(timestamp))
                    .map_err(|error| format!("H.264 编码失败：{error}"))?;
                (stream.to_vec(), stream.frame_type())
            };
            self.frame_index = self.frame_index.wrapping_add(1);
            let requested_intra = std::mem::take(&mut self.force_intra);
            let skipped =
                annex_b.is_empty() || matches!(frame_type, FrameType::Skip | FrameType::Invalid);
            let keyframe = is_keyframe(&annex_b);
            if requested_intra && (skipped || !keyframe) {
                // 编码器未按请求给出 IDR（例如被跳帧），下一帧再次请求。
                self.force_intra = true;
                self.encoder.force_intra_frame();
            }
            if skipped {
                return Ok(None);
            }
            let (payload, sps, pps) = annex_b_to_avcc(&annex_b);
            if self.avcc.is_none() {
                if let (Some(sps), Some(pps)) = (sps.as_deref(), pps.as_deref()) {
                    let avcc = build_avcc(sps, pps);
                    if !avcc.is_empty() {
                        self.codec = Some(codec_string(&avcc));
                        self.avcc = Some(avcc);
                    }
                }
            }
            Ok(Some(EncodedFrame {
                data: payload,
                keyframe,
            }))
        }
    }
}

// 编码器尚未被命令层接线，先忽略「导出未使用」告警（Task 3 接入后自然消失）。
#[allow(unused_imports)]
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use h264::VideoEncoder;

/// 不支持平台的编码器桩：仅保证接口可编译。
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub struct VideoEncoder {
    settings: EncodeSettings,
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl VideoEncoder {
    pub fn new(_settings: EncodeSettings) -> Result<Self, String> {
        Err("当前平台暂不支持屏幕编码".to_string())
    }

    #[allow(dead_code)]
    pub fn settings(&self) -> &EncodeSettings {
        &self.settings
    }

    pub fn avcc(&self) -> Option<&[u8]> {
        None
    }

    pub fn codec_string(&self) -> Option<&str> {
        None
    }

    pub fn force_keyframe(&mut self) {}

    pub fn encode_rgba(
        &mut self,
        _rgba: &[u8],
        _timestamp_ms: i64,
    ) -> Result<Option<EncodedFrame>, String> {
        Err("当前平台暂不支持屏幕编码".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 由 NAL 载荷拼出 Annex-B 流，起始码长度由调用方指定。
    fn annex_b(units: &[(&[u8], bool)]) -> Vec<u8> {
        let mut stream = Vec::new();
        for (payload, long_start_code) in units {
            if *long_start_code {
                stream.extend_from_slice(&[0, 0, 0, 1]);
            } else {
                stream.extend_from_slice(&[0, 0, 1]);
            }
            stream.extend_from_slice(payload);
        }
        stream
    }

    #[test]
    fn split_annex_b_handles_mixed_start_codes() {
        let sps = [0x67, 0x42, 0xE0, 0x28, 0xAA];
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let idr = [0x65, 0x88, 0x84];
        let stream = annex_b(&[(&sps, true), (&pps, false), (&idr, true)]);
        let units = split_annex_b(&stream);
        assert_eq!(units, vec![sps.as_slice(), pps.as_slice(), idr.as_slice()]);
        assert!(split_annex_b(&[]).is_empty());
    }

    #[test]
    fn nal_type_and_keyframe_detection() {
        assert_eq!(nal_type(&[0x67, 0x42]), NAL_TYPE_SPS);
        assert_eq!(nal_type(&[0x65, 0x88]), NAL_TYPE_IDR);
        assert_eq!(nal_type(&[]), 0);
        let sps = [0x67, 0x42, 0xE0, 0x28];
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let idr = [0x65, 0x88, 0x84];
        let p_frame = [0x41, 0x9A, 0x02];
        assert!(is_keyframe(&annex_b(&[
            (&sps, true),
            (&pps, true),
            (&idr, false)
        ])));
        assert!(!is_keyframe(&annex_b(&[
            (&sps, true),
            (&pps, true),
            (&p_frame, false)
        ])));
    }

    #[test]
    fn build_avcc_writes_expected_header() {
        let sps = [0x67, 0x42, 0xE0, 0x28, 0xAA, 0xBB];
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let avcc = build_avcc(&sps, &pps);
        assert_eq!(avcc[0], 1);
        assert_eq!(&avcc[1..4], &[0x42, 0xE0, 0x28]);
        assert_eq!(avcc[4], 0xFF);
        assert_eq!(avcc[5], 0xE1);
        assert_eq!(&avcc[6..8], &(sps.len() as u16).to_be_bytes());
        assert_eq!(&avcc[8..8 + sps.len()], &sps);
        let pps_count = 8 + sps.len();
        assert_eq!(avcc[pps_count], 1);
        assert_eq!(
            &avcc[pps_count + 1..pps_count + 3],
            &(pps.len() as u16).to_be_bytes()
        );
        assert_eq!(&avcc[pps_count + 3..], &pps);
        assert_eq!(avcc.len(), 11 + sps.len() + pps.len());
        assert!(build_avcc(&[0x67, 0x42], &pps).is_empty());
        assert!(build_avcc(&sps, &[]).is_empty());
    }

    #[test]
    fn annex_b_to_avcc_prefixes_lengths() {
        let sps = [0x67, 0x42, 0xE0, 0x28, 0xAA];
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let idr = [0x65, 0x88, 0x84];
        let stream = annex_b(&[(&sps, true), (&pps, false), (&idr, true)]);
        let (payload, parsed_sps, parsed_pps) = annex_b_to_avcc(&stream);
        assert_eq!(parsed_sps.as_deref(), Some(sps.as_slice()));
        assert_eq!(parsed_pps.as_deref(), Some(pps.as_slice()));
        let mut expected = Vec::new();
        for unit in [sps.as_slice(), pps.as_slice(), idr.as_slice()] {
            expected.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            expected.extend_from_slice(unit);
        }
        assert_eq!(payload, expected);
    }

    #[test]
    fn codec_string_matches_avcc_profile() {
        let sps = [0x67, 0x42, 0xE0, 0x28, 0xAA];
        let pps = [0x68, 0xCE, 0x3C, 0x80];
        let avcc = build_avcc(&sps, &pps);
        assert_eq!(codec_string(&avcc), "avc1.42E028");
        assert_eq!(codec_string(&[]), FALLBACK_CODEC);
    }

    #[test]
    fn encode_jpeg_has_soi_and_eoi() {
        let width = 16u32;
        let height = 8u32;
        let rgba = vec![0x80u8; (width * height * 4) as usize];
        let jpeg = encode_jpeg(&rgba, width, height, 70).expect("JPEG 编码应成功");
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
        assert!(encode_jpeg(&[], width, height, 70).is_err());
        assert!(encode_jpeg(&rgba, 0, 0, 70).is_err());
    }

    /// openh264 真实编码冒烟测试：首帧应产出 avcC 与关键帧，强制关键帧后仍为 IDR。
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn video_encoder_produces_avcc_and_keyframe() {
        use super::super::model::EncodeSettings;

        let settings = EncodeSettings {
            width: 64,
            height: 64,
            fps: 30,
            bitrate: 1_000_000,
        };
        let mut encoder = VideoEncoder::new(settings).expect("编码器应初始化成功");
        let mut rgba = vec![0u8; 64 * 64 * 4];
        for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let value = index as u8;
            pixel[0] = value;
            pixel[1] = value / 2;
            pixel[2] = 255 - value;
            pixel[3] = 255;
        }

        let frame = encoder
            .encode_rgba(&rgba, 0)
            .expect("首帧编码应成功")
            .expect("首帧应为关键帧");
        assert!(frame.keyframe);
        assert!(!frame.data.is_empty());
        let avcc = encoder.avcc().expect("首帧后应得到 avcC").to_vec();
        assert_eq!(encoder.codec_string(), Some(codec_string(&avcc).as_str()));

        encoder.force_keyframe();
        let frame = encoder
            .encode_rgba(&rgba, 34)
            .expect("强制关键帧后编码应成功")
            .expect("强制关键帧后应输出帧");
        assert!(frame.keyframe);
    }
}
