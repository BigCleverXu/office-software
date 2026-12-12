//! 转换图与多步路由规划。
//!
//! 节点是格式 id，边是某个引擎能直接完成的 `from → to`，带成本。
//! `plan_route` 只保留探测后可用的引擎的边，在剩余子图上做带权最短路，
//! 最多 `MAX_HOPS` 跳；成本相同时按引擎优先级
//! `native < sips < ffmpeg < magick < soffice` 与路径字典序稳定选择。

use super::format::is_known_format;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::sync::OnceLock;

/// 一条转换边：某引擎可直接完成的 `from → to`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// native | sips | ffmpeg | soffice | magick
    pub engine: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    /// 越小越优先（10 为普通、损失大或更慢的更高）
    pub cost: u32,
}

/// 规划结果中的一步。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedStep {
    pub engine: String,
    pub from: String,
    pub to: String,
}

/// 最多允许的转换跳数
pub const MAX_HOPS: usize = 3;
/// 搜索展开上限，纯粹防御异常图，正常远达不到
const MAX_EXPANSIONS: usize = 4096;

/// 普通互转
const COST_DIRECT: u32 = 10;
/// 提取类转换（视频→音频、图片重编码、heic/svg→图片）
const COST_EXTRACT: u32 = 12;
/// ImageMagick 进出 PDF
const COST_PDF: u32 = 15;
/// 文档引擎（启动外部进程、较慢）
const COST_OFFICE: u32 = 20;

const NATIVE_IMAGE: &[&str] = &["png", "jpg", "webp", "gif", "bmp", "tiff", "ico"];
const FFMPEG_AUDIO: &[&str] = &["mp3", "wav", "m4a", "flac", "ogg", "aac"];
const FFMPEG_VIDEO: &[&str] = &["mp4", "mkv", "mov", "webm", "avi"];
/// ffmpeg 能读取的图片（含 native 不支持的 avif / heic）
const FFMPEG_IMAGE_SOURCE: &[&str] = &["png", "jpg", "webp", "bmp", "tiff", "avif", "heic", "gif"];
const FFMPEG_IMAGE_TARGET: &[&str] = &["png", "jpg", "webp", "bmp", "tiff"];
const MAGICK_TO_PDF: &[&str] = &["png", "jpg", "webp", "tiff", "bmp", "gif", "svg", "heic"];
const MAGICK_FROM_PDF: &[&str] = &["png", "jpg"];
const MAGICK_VECTOR: &[&str] = &["heic", "svg"];
const MAGICK_RASTER: &[&str] = &["png", "jpg", "webp"];
/// macOS `sips` 能读入 PDF 的目标格式
const SIPS_FROM_PDF: &[&str] = &["png", "jpg"];
/// macOS `sips` 能写出的图片格式
const SIPS_IMAGE_TARGET: &[&str] = &["png", "jpg", "tiff"];
/// macOS `sips` 能转成 PDF 的图片格式
const SIPS_TO_PDF: &[&str] = &["png", "jpg", "heic", "bmp", "tiff", "gif"];
/// macOS `sips` 能读入的图片格式（含 heic）
const SIPS_IMAGE: &[&str] = &["heic", "png", "jpg", "bmp", "tiff", "gif"];
/// 文档 → PDF / TXT 的源格式
const OFFICE_TEXT: &[&str] = &["docx", "doc", "odt", "rtf", "txt"];
const OFFICE_WORD: &[&str] = &["docx", "doc", "odt", "rtf"];
const OFFICE_SHEET: &[&str] = &["xlsx", "xls", "ods"];
const OFFICE_SLIDE: &[&str] = &["pptx", "ppt", "odp"];

/// 引擎优先级：数值越小越优先。
fn engine_rank(engine: &str) -> u8 {
    match engine {
        "native" => 0,
        "sips" => 1,
        "ffmpeg" => 2,
        "magick" => 3,
        "soffice" => 4,
        _ => 5,
    }
}

/// 由源格式集合与目标格式集合生成全有向边。
fn pairs(
    engine: &'static str,
    froms: &[&'static str],
    tos: &[&'static str],
    cost: u32,
) -> Vec<Edge> {
    let mut edges = Vec::with_capacity(froms.len() * tos.len());
    for from in froms {
        for to in tos {
            edges.push(Edge {
                engine,
                from,
                to,
                cost,
            });
        }
    }
    edges
}

/// native（内置图片引擎）：图片之间全部有向边，含同格式重编码。
pub fn native_edges() -> &'static [Edge] {
    static EDGES: OnceLock<Vec<Edge>> = OnceLock::new();
    EDGES.get_or_init(|| pairs("native", NATIVE_IMAGE, NATIVE_IMAGE, COST_DIRECT))
}

/// ffmpeg：音频互转、视频互转、视频→GIF、视频→音频、图片重编码。
pub fn ffmpeg_edges() -> &'static [Edge] {
    static EDGES: OnceLock<Vec<Edge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut edges = pairs("ffmpeg", FFMPEG_AUDIO, FFMPEG_AUDIO, COST_DIRECT);
        edges.extend(pairs("ffmpeg", FFMPEG_VIDEO, FFMPEG_VIDEO, COST_DIRECT));
        edges.extend(pairs("ffmpeg", FFMPEG_VIDEO, &["gif"], COST_DIRECT));
        edges.extend(pairs("ffmpeg", FFMPEG_VIDEO, FFMPEG_AUDIO, COST_EXTRACT));
        edges.extend(pairs(
            "ffmpeg",
            FFMPEG_IMAGE_SOURCE,
            FFMPEG_IMAGE_TARGET,
            COST_EXTRACT,
        ));
        edges
    })
}

/// soffice（LibreOffice）：文档 → PDF / TXT / CSV。
pub fn soffice_edges() -> &'static [Edge] {
    static EDGES: OnceLock<Vec<Edge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut edges = pairs("soffice", OFFICE_TEXT, &["pdf"], COST_OFFICE);
        edges.extend(pairs("soffice", OFFICE_WORD, &["txt"], COST_OFFICE));
        edges.extend(pairs("soffice", OFFICE_SHEET, &["pdf"], COST_OFFICE));
        edges.extend(pairs("soffice", OFFICE_SHEET, &["csv"], COST_OFFICE));
        edges.extend(pairs("soffice", OFFICE_SLIDE, &["pdf"], COST_OFFICE));
        edges
    })
}

/// magick（ImageMagick）：图片 ↔ PDF、heic / svg → 图片。
pub fn magick_edges() -> &'static [Edge] {
    static EDGES: OnceLock<Vec<Edge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut edges = pairs("magick", &["pdf"], MAGICK_FROM_PDF, COST_PDF);
        edges.extend(pairs("magick", MAGICK_TO_PDF, &["pdf"], COST_PDF));
        edges.extend(pairs("magick", MAGICK_VECTOR, MAGICK_RASTER, COST_EXTRACT));
        edges
    })
}

/// sips（macOS 系统工具）：PDF ↔ 图片、heic / 图片 → 图片。
pub fn sips_edges() -> &'static [Edge] {
    static EDGES: OnceLock<Vec<Edge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut edges = pairs("sips", &["pdf"], SIPS_FROM_PDF, COST_EXTRACT);
        edges.extend(pairs("sips", SIPS_TO_PDF, &["pdf"], COST_EXTRACT));
        edges.extend(pairs("sips", SIPS_IMAGE, SIPS_IMAGE_TARGET, COST_EXTRACT));
        edges
    })
}

/// 引擎声明的全部边（静态表，供探测后的可用引擎筛选）。
pub fn all_edges() -> Vec<Edge> {
    let mut edges = native_edges().to_vec();
    edges.extend_from_slice(sips_edges());
    edges.extend_from_slice(ffmpeg_edges());
    edges.extend_from_slice(soffice_edges());
    edges.extend_from_slice(magick_edges());
    edges
}

/// 搜索中的半成品路线；终点是最后一步的目标格式。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    cost: u32,
    at: String,
    steps: Vec<PlannedStep>,
}

impl Route {
    /// 各步引擎的优先级序列，用于同成本时的稳定比较。
    fn rank_key(&self) -> Vec<u8> {
        self.steps
            .iter()
            .map(|step| engine_rank(&step.engine))
            .collect()
    }

    /// 各步 (引擎, 源, 目标) 序列，用于兜底字典序比较。
    fn step_key(&self) -> Vec<(String, String, String)> {
        self.steps
            .iter()
            .map(|step| (step.engine.clone(), step.from.clone(), step.to.clone()))
            .collect()
    }
}

impl Ord for Route {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cost
            .cmp(&other.cost)
            .then_with(|| self.rank_key().cmp(&other.rank_key()))
            .then_with(|| self.step_key().cmp(&other.step_key()))
    }
}

impl PartialOrd for Route {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 按可用引擎筛选后找最低成本路线；最多 3 跳；无路线返回 None。
pub fn plan_route(from: &str, to: &str, available_engines: &[&str]) -> Option<Vec<PlannedStep>> {
    if !is_known_format(from) || !is_known_format(to) || available_engines.is_empty() {
        return None;
    }
    let edges: Vec<Edge> = all_edges()
        .into_iter()
        .filter(|edge| {
            available_engines
                .iter()
                .any(|id| id.eq_ignore_ascii_case(edge.engine))
        })
        .collect();
    if edges.is_empty() {
        return None;
    }
    // 同格式：只有 native / ffmpeg 的重编码（重新压缩）有意义，文档类无意义。
    if from == to {
        let best = edges
            .iter()
            .filter(|edge| {
                edge.from == from && edge.to == to && matches!(edge.engine, "native" | "ffmpeg")
            })
            .min_by(|a, b| {
                a.cost
                    .cmp(&b.cost)
                    .then_with(|| engine_rank(a.engine).cmp(&engine_rank(b.engine)))
            });
        return best.map(|edge| {
            vec![PlannedStep {
                engine: edge.engine.to_string(),
                from: edge.from.to_string(),
                to: edge.to.to_string(),
            }]
        });
    }

    let mut heap: BinaryHeap<std::cmp::Reverse<Route>> = BinaryHeap::new();
    let mut best: HashMap<String, u32> = HashMap::new();
    heap.push(std::cmp::Reverse(Route {
        cost: 0,
        at: from.to_string(),
        steps: Vec::new(),
    }));
    let mut expansions = 0usize;
    while let Some(std::cmp::Reverse(route)) = heap.pop() {
        if !route.steps.is_empty() && route.at == to {
            return Some(route.steps);
        }
        if route.steps.len() >= MAX_HOPS {
            continue;
        }
        // 同一格式已用更低成本展开过则跳过
        if let Some(&cost) = best.get(&route.at) {
            if cost < route.cost {
                continue;
            }
        } else {
            best.insert(route.at.clone(), route.cost);
        }
        expansions += 1;
        if expansions > MAX_EXPANSIONS {
            break;
        }
        for edge in &edges {
            if edge.from != route.at {
                continue;
            }
            let cost = route.cost + edge.cost;
            if let Some(&known) = best.get(edge.to) {
                if known < cost {
                    continue;
                }
            }
            let mut steps = route.steps.clone();
            steps.push(PlannedStep {
                engine: edge.engine.to_string(),
                from: edge.from.to_string(),
                to: edge.to.to_string(),
            });
            heap.push(std::cmp::Reverse(Route {
                cost,
                at: edge.to.to_string(),
                steps,
            }));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::convert::format::FORMATS;

    const ALL: &[&str] = &["native", "ffmpeg", "soffice", "magick"];

    fn steps_of(from: &str, to: &str) -> Vec<(String, String, String)> {
        plan_route(from, to, ALL)
            .unwrap_or_default()
            .into_iter()
            .map(|step| (step.engine, step.from, step.to))
            .collect()
    }

    fn step(engine: &str, from: &str, to: &str) -> (String, String, String) {
        (engine.to_string(), from.to_string(), to.to_string())
    }

    #[test]
    fn direct_image_route_uses_native() {
        let steps = steps_of("png", "jpg");
        assert_eq!(steps, vec![step("native", "png", "jpg")]);
    }

    #[test]
    fn direct_audio_route_uses_ffmpeg() {
        let steps = steps_of("mp4", "mp3");
        assert_eq!(steps, vec![step("ffmpeg", "mp4", "mp3")]);
    }

    #[test]
    fn direct_document_route_uses_soffice() {
        let steps = steps_of("docx", "pdf");
        assert_eq!(steps, vec![step("soffice", "docx", "pdf")]);
    }

    #[test]
    fn document_to_image_plans_two_hops() {
        let steps = steps_of("docx", "png");
        assert_eq!(
            steps,
            vec![step("soffice", "docx", "pdf"), step("magick", "pdf", "png")]
        );
    }

    #[test]
    fn missing_engine_means_no_route() {
        assert!(plan_route("docx", "png", &["native"]).is_none());
        assert!(plan_route("docx", "png", &[]).is_none());
        assert!(plan_route("mp4", "mp3", &["native", "magick"]).is_none());
    }

    #[test]
    fn reverse_direction_is_not_supported() {
        assert!(plan_route("pdf", "docx", ALL).is_none());
        assert!(plan_route("png", "mp4", ALL).is_none());
    }

    #[test]
    fn route_never_exceeds_max_hops() {
        for from in FORMATS.iter().map(|def| def.id) {
            for to in FORMATS.iter().map(|def| def.id) {
                if let Some(steps) = plan_route(from, to, ALL) {
                    assert!(
                        steps.len() <= MAX_HOPS,
                        "{from} → {to} 规划出 {} 跳",
                        steps.len()
                    );
                }
            }
        }
        // 需要超过 3 跳的组合直接判定不可达
        assert!(plan_route("docx", "mp3", ALL).is_none());
    }

    #[test]
    fn equal_cost_prefers_higher_priority_engine() {
        // ffmpeg 与 magick 都有 heic → png，成本相同
        let steps = plan_route("heic", "png", &["magick", "ffmpeg"]).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].engine, "ffmpeg");
        // 只有 magick 时才用 magick
        let steps = plan_route("heic", "png", &["magick"]).unwrap();
        assert_eq!(steps[0].engine, "magick");
    }

    #[test]
    fn sips_covers_pdf_and_back() {
        // macOS 上 [native, sips] 可用时 PDF → 图片走 sips
        let steps = plan_route("pdf", "png", &["native", "sips"]).unwrap();
        assert_eq!(
            steps,
            vec![PlannedStep {
                engine: "sips".to_string(),
                from: "pdf".to_string(),
                to: "png".to_string(),
            }]
        );
        // 图片 → PDF 同样走 sips
        let steps = plan_route("png", "pdf", &["native", "sips"]).unwrap();
        assert_eq!(
            steps,
            vec![PlannedStep {
                engine: "sips".to_string(),
                from: "png".to_string(),
                to: "pdf".to_string(),
            }]
        );
        // 没有 PDF 能力的内置图片引擎与 ffmpeg 无法完成 png → pdf
        assert!(plan_route("png", "pdf", &["native", "ffmpeg"]).is_none());
    }

    #[test]
    fn sips_takes_priority_over_magick() {
        let steps = plan_route("pdf", "png", &["magick", "sips"]).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].engine, "sips");
        // 仅 magick 时仍用 magick
        let steps = plan_route("pdf", "png", &["magick"]).unwrap();
        assert_eq!(steps[0].engine, "magick");
    }

    #[test]
    fn sips_converts_heic_images() {
        for (from, to) in [("heic", "jpg"), ("heic", "png"), ("heic", "tiff")] {
            let steps = plan_route(from, to, &["sips"]).unwrap();
            assert_eq!(steps.len(), 1, "{from} → {to} 应为一步");
            assert_eq!(steps[0].engine, "sips");
        }
    }

    #[test]
    fn same_format_needs_reencode_edge() {
        let steps = steps_of("png", "png");
        assert_eq!(steps, vec![step("native", "png", "png")]);
        let steps = steps_of("mp3", "mp3");
        assert_eq!(steps, vec![step("ffmpeg", "mp3", "mp3")]);
        assert!(plan_route("docx", "docx", ALL).is_none());
    }

    #[test]
    fn unknown_engine_and_unknown_format_are_rejected() {
        assert!(plan_route("png", "jpg", &["unknown"]).is_none());
        assert!(plan_route("zip", "rar", ALL).is_none());
    }

    #[test]
    fn edges_cover_declared_formats() {
        for edge in all_edges() {
            assert!(
                is_known_format(edge.from) && is_known_format(edge.to),
                "边 {} → {} 引用了未知格式",
                edge.from,
                edge.to
            );
        }
    }
}
