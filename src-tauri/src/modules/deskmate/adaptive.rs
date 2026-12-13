//! 自适应画质：按观看端反馈在画质阶梯上升降档。
//!
//! 纯逻辑模块（无 IO、无平台依赖），便于单元测试：
//! - 任一观众「帧率低于目标 75% 且本秒有丢帧」、RTT > 200ms 或解码耗时 > 45ms，
//!   连续 3 个 tick 降一档；
//! - 全部观众 RTT < 120ms、解码耗时 < 25ms 且（帧率 ≥ 目标 90% 或无丢帧），
//!   连续 5 个 tick 升一档，但不得高于用户预设档位；
//! - 无观众时不做任何调整。
//!
//! 帧率单独下降不算劣化：静止画面时采集端只送低频保活帧，观众帧率天然很低，
//! 但链路完全健康，此时不应降档。

use super::model::DeskMateViewerStats;

/// 一档画质：输出高度、帧率与目标码率。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QualityStep {
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// 自动模式的画质阶梯，从高到低。
pub const AUTO_LADDER: [QualityStep; 5] = [
    QualityStep {
        height: 1080,
        fps: 30,
        bitrate: 8_000_000,
    },
    QualityStep {
        height: 1080,
        fps: 30,
        bitrate: 5_000_000,
    },
    QualityStep {
        height: 720,
        fps: 30,
        bitrate: 4_000_000,
    },
    QualityStep {
        height: 720,
        fps: 24,
        bitrate: 2_500_000,
    },
    QualityStep {
        height: 540,
        fps: 20,
        bitrate: 1_200_000,
    },
];

/// 降档所需的连续劣化 tick 数。
const DEGRADE_TICKS: u32 = 3;
/// 升档所需的连续稳定 tick 数。
const UPGRADE_TICKS: u32 = 5;
/// 劣化判定：帧率低于目标的该比例。
const DEGRADE_FPS_RATIO: f32 = 0.75;
/// 劣化判定：帧率不足之外还需有实际丢帧（静止画面的低帧率不算劣化）。
const DEGRADE_MIN_DROPPED: u64 = 2;
/// 劣化判定：RTT 上限（毫秒）。
const DEGRADE_RTT_MS: f32 = 200.0;
/// 劣化判定：解码耗时上限（毫秒）。
const DEGRADE_DECODE_MS: f32 = 45.0;
/// 稳定判定：帧率不低于目标的该比例。
const UPGRADE_FPS_RATIO: f32 = 0.9;
/// 稳定判定：RTT 上限（毫秒）。
const UPGRADE_RTT_MS: f32 = 120.0;
/// 稳定判定：解码耗时上限（毫秒）。
const UPGRADE_DECODE_MS: f32 = 25.0;

/// 画质预设对应的阶梯起点（同时是升档上限）。
pub fn step_for_quality(quality: &str) -> usize {
    match quality.trim() {
        "balanced" => 2,
        "saver" => 4,
        "auto" | "high" => 0,
        _ => 0,
    }
}

/// 画质档位的展示文案，如 `1080p30 · 8 Mbps`。
pub fn quality_label(step: &QualityStep) -> String {
    let mbps = step.bitrate as f64 / 1_000_000.0;
    let bitrate = if (mbps - mbps.round()).abs() < f64::EPSILON {
        format!("{mbps:.0} Mbps")
    } else {
        format!("{mbps:.1} Mbps")
    };
    format!("{}p{} · {bitrate}", step.height, step.fps)
}

/// 画质阶梯状态机。
#[derive(Debug, Clone)]
pub struct AdaptiveController {
    index: usize,
    degrade_ticks: u32,
    upgrade_ticks: u32,
}

impl AdaptiveController {
    pub fn new(quality: &str) -> Self {
        Self {
            index: step_for_quality(quality),
            degrade_ticks: 0,
            upgrade_ticks: 0,
        }
    }

    /// 用户切换预设后重置状态机。
    pub fn reset(&mut self, quality: &str) {
        *self = Self::new(quality);
    }

    /// 当前阶梯索引。
    pub fn index(&self) -> usize {
        self.index
    }

    /// 当前阶梯档位。
    pub fn step(&self) -> &'static QualityStep {
        &AUTO_LADDER[self.index.min(AUTO_LADDER.len() - 1)]
    }

    /// 每次统计 tick 调用；返回 `Some(new_index)` 表示需要重建编码器。
    pub fn evaluate(
        &mut self,
        viewers: &[DeskMateViewerStats],
        target_index_ceiling: usize,
    ) -> Option<usize> {
        let ceiling = target_index_ceiling.min(AUTO_LADDER.len() - 1);
        // 预设档位只能由调用方通过 `new` / `reset` 调整，这里只保证不越过它。
        if self.index < ceiling {
            self.index = ceiling;
        }
        if viewers.is_empty() {
            self.degrade_ticks = 0;
            self.upgrade_ticks = 0;
            return None;
        }

        let target = &AUTO_LADDER[self.index.min(AUTO_LADDER.len() - 1)];
        let target_fps = target.fps as f32;
        let degraded = viewers.iter().any(|viewer| {
            (viewer.fps < target_fps * DEGRADE_FPS_RATIO && viewer.dropped > DEGRADE_MIN_DROPPED)
                || viewer.rtt_ms > DEGRADE_RTT_MS
                || viewer.decode_ms > DEGRADE_DECODE_MS
        });
        let stable = viewers.iter().all(|viewer| {
            viewer.rtt_ms < UPGRADE_RTT_MS
                && viewer.decode_ms < UPGRADE_DECODE_MS
                && (viewer.fps >= target_fps * UPGRADE_FPS_RATIO || viewer.dropped == 0)
        });

        if degraded {
            self.upgrade_ticks = 0;
            self.degrade_ticks += 1;
            if self.degrade_ticks >= DEGRADE_TICKS {
                self.degrade_ticks = 0;
                if self.index + 1 < AUTO_LADDER.len() {
                    self.index += 1;
                    return Some(self.index);
                }
            }
            return None;
        }

        if stable {
            self.degrade_ticks = 0;
            self.upgrade_ticks += 1;
            if self.upgrade_ticks >= UPGRADE_TICKS {
                self.upgrade_ticks = 0;
                if self.index > ceiling {
                    self.index -= 1;
                    return Some(self.index);
                }
            }
            return None;
        }

        // 处于两者之间：清空计数，保持当前档位。
        self.degrade_ticks = 0;
        self.upgrade_ticks = 0;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(fps: f32, rtt_ms: f32, decode_ms: f32) -> DeskMateViewerStats {
        DeskMateViewerStats {
            recv: 30,
            dropped: 0,
            decode_ms,
            rtt_ms,
            fps,
        }
    }

    /// 同 `stats`，但带指定丢帧数（低帧率 + 丢帧才算劣化）。
    fn dropping(fps: f32, dropped: u64) -> DeskMateViewerStats {
        DeskMateViewerStats {
            recv: 30,
            dropped,
            decode_ms: 8.0,
            rtt_ms: 20.0,
            fps,
        }
    }

    fn good(fps: f32) -> DeskMateViewerStats {
        stats(fps, 20.0, 8.0)
    }

    #[test]
    fn step_for_quality_maps_presets() {
        assert_eq!(step_for_quality("auto"), 0);
        assert_eq!(step_for_quality("high"), 0);
        assert_eq!(step_for_quality("balanced"), 2);
        assert_eq!(step_for_quality("saver"), 4);
        assert_eq!(step_for_quality("unknown"), 0);
        assert_eq!(AUTO_LADDER.len(), 5);
        assert_eq!(quality_label(&AUTO_LADDER[0]), "1080p30 · 8 Mbps");
        assert_eq!(quality_label(&AUTO_LADDER[3]), "720p24 · 2.5 Mbps");
    }

    #[test]
    fn degrades_after_three_bad_ticks() {
        let mut controller = AdaptiveController::new("auto");
        assert_eq!(controller.index(), 0);
        // 帧率低于 30 * 0.75 = 22.5 且有丢帧，连续两次不降档。
        let weak = vec![dropping(15.0, 5)];
        assert_eq!(controller.evaluate(&weak, 0), None);
        assert_eq!(controller.evaluate(&weak, 0), None);
        assert_eq!(controller.evaluate(&weak, 0), Some(1));
        // 高 RTT / 高解码耗时同样触发降档。
        let laggy = vec![stats(30.0, 260.0, 10.0)];
        for _ in 0..3 {
            controller.evaluate(&laggy, 0);
        }
        assert_eq!(controller.index(), 2);
        let slow_decode = vec![stats(30.0, 40.0, 60.0)];
        for _ in 0..3 {
            controller.evaluate(&slow_decode, 0);
        }
        assert_eq!(controller.index(), 3);
    }

    #[test]
    fn degrades_only_down_to_last_step() {
        let mut controller = AdaptiveController::new("saver");
        let weak = vec![stats(1.0, 400.0, 100.0)];
        for _ in 0..20 {
            controller.evaluate(&weak, 0);
        }
        assert_eq!(controller.index(), 4);
        assert_eq!(controller.step(), &AUTO_LADDER[4]);
    }

    #[test]
    fn upgrades_after_five_stable_ticks() {
        let mut controller = AdaptiveController::new("auto");
        // 先降到 720p30 档。
        let weak = vec![stats(10.0, 300.0, 50.0)];
        for _ in 0..3 {
            controller.evaluate(&weak, 0);
        }
        assert_eq!(controller.index(), 1);

        let step_fps = AUTO_LADDER[1].fps as f32;
        let healthy = vec![good(step_fps)];
        for _ in 0..4 {
            assert_eq!(controller.evaluate(&healthy, 0), None);
        }
        assert_eq!(controller.evaluate(&healthy, 0), Some(0));
        assert_eq!(controller.index(), 0);
    }

    #[test]
    fn upgrade_never_exceeds_preset() {
        let mut controller = AdaptiveController::new("balanced");
        assert_eq!(controller.index(), 2);
        let step_fps = AUTO_LADDER[2].fps as f32;
        let healthy = vec![good(step_fps)];
        for _ in 0..12 {
            controller.evaluate(&healthy, step_for_quality("balanced"));
        }
        assert_eq!(controller.index(), 2, "均衡预设不应升到更高档");
    }

    #[test]
    fn no_viewers_keeps_current_step() {
        let mut controller = AdaptiveController::new("auto");
        for _ in 0..10 {
            assert_eq!(controller.evaluate(&[], 0), None);
        }
        assert_eq!(controller.index(), 0);

        let weak = vec![stats(5.0, 500.0, 90.0)];
        for _ in 0..3 {
            controller.evaluate(&weak, 0);
        }
        assert_eq!(controller.index(), 1);
        // 观众全部离开后既不再降档也不升档。
        for _ in 0..10 {
            assert_eq!(controller.evaluate(&[], 0), None);
        }
        assert_eq!(controller.index(), 1);
    }

    #[test]
    fn one_weak_viewer_blocks_upgrade() {
        let mut controller = AdaptiveController::new("auto");
        let weak = vec![stats(5.0, 500.0, 90.0)];
        for _ in 0..3 {
            controller.evaluate(&weak, 0);
        }
        assert_eq!(controller.index(), 1);
        let mixed = vec![good(30.0), stats(30.0, 30.0, 30.0)];
        // 解码耗时 30ms 高于升档上限，但未达降档阈值：保持不动。
        for _ in 0..10 {
            assert_eq!(controller.evaluate(&mixed, 0), None);
        }
        assert_eq!(controller.index(), 1);
    }

    #[test]
    fn reset_restores_preset_step() {
        let mut controller = AdaptiveController::new("auto");
        let weak = vec![stats(5.0, 500.0, 90.0)];
        for _ in 0..3 {
            controller.evaluate(&weak, 0);
        }
        assert_eq!(controller.index(), 1);
        controller.reset("saver");
        assert_eq!(controller.index(), 4);
        controller.reset("high");
        assert_eq!(controller.index(), 0);
    }

    #[test]
    fn static_scene_without_drops_never_degrades() {
        let mut controller = AdaptiveController::new("auto");
        // 静止画面：采集端只送 1fps 保活帧，但链路无丢帧、无延迟。
        let still = vec![dropping(1.0, 0)];
        for _ in 0..10 {
            assert_eq!(controller.evaluate(&still, 0), None);
        }
        assert_eq!(controller.index(), 0, "静止低帧率不应降档");
    }

    #[test]
    fn low_fps_with_drops_degrades_after_three_ticks() {
        let mut controller = AdaptiveController::new("auto");
        // 目标 30fps，实际 10fps 且本秒丢 5 帧：真实劣化。
        let weak = vec![dropping(10.0, 5)];
        assert_eq!(controller.evaluate(&weak, 0), None);
        assert_eq!(controller.evaluate(&weak, 0), None);
        assert_eq!(controller.evaluate(&weak, 0), Some(1));
        assert_eq!(controller.index(), 1);
    }

    #[test]
    fn low_fps_without_drops_can_upgrade() {
        let mut controller = AdaptiveController::new("auto");
        // 先因延迟劣化降一档。
        let laggy = vec![stats(30.0, 300.0, 10.0)];
        for _ in 0..3 {
            controller.evaluate(&laggy, 0);
        }
        assert_eq!(controller.index(), 1);
        // 画面静止导致帧率很低，但没有丢帧且 RTT / 解码耗时健康：可以升档。
        let still = vec![dropping(2.0, 0)];
        for _ in 0..4 {
            assert_eq!(controller.evaluate(&still, 0), None);
        }
        assert_eq!(controller.evaluate(&still, 0), Some(0));
        assert_eq!(controller.index(), 0);
    }
}
