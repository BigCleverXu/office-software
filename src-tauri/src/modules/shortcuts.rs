//! 全局快捷键服务。
//!
//! 负责快捷键的校验、注册、录制暂停与失败回滚；连按两次绑定额外依赖 rdev
//! 的全局按键监听。插件内部通过 `run_on_main_thread` 阻塞等待主线程执行，
//! 因此所有注册/注销动作只能在异步命令或后台线程中调用，禁止在同步命令与
//! setup 主线程内调用。同理，所有访问快捷键服务状态的命令都必须异步，避免
//! 与主线程注册互相等待。

use std::sync::Arc;

use parking_lot::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut};

use crate::models::{now_ms, DEFAULT_GLOBAL_SHORTCUT};
use crate::modules::settings::emit_settings_changed;
use crate::state::AppState;

/// 快捷键文本无法解析为组合键。
const ERR_INVALID: &str = "快捷键格式无效，请重新录制";
/// 组合键缺少 Ctrl / Alt / ⌘（Win）之一。
const ERR_NO_PRIMARY_MODIFIER: &str = "快捷键需包含 Ctrl / Alt / ⌘（Win）中至少一个修饰键";
/// 系统或其他应用已占用该组合。
const ERR_OCCUPIED: &str = "该快捷键已被系统或其他应用占用，请更换组合";
/// 新旧组合都注册失败。
const ERR_ROLLBACK_FAILED: &str = "快捷键未生效：新组合被占用，且旧组合恢复失败";
/// 连按两次在 macOS 上需要「辅助功能」权限。
const ERR_PERMISSION_REQUIRED: &str = "连按两次需要「辅助功能」权限，请在系统设置中允许后重试";
/// 全局按键监听线程启动失败（macOS 上通常是缺少辅助功能权限）。
const ERR_LISTENER_FAILED: &str = "无法启动全局按键监听，请检查辅助功能权限";
/// 连按两次只支持 Ctrl / Alt / Shift / ⌘（Win）四种修饰键。
pub const ERR_DOUBLE_TAP_UNSUPPORTED: &str = "连按两次仅支持 Ctrl / Alt / Shift / ⌘（Win）";

/// 连按两次判定窗口（毫秒），与前端 DOUBLE_TAP_INTERVAL_MS 保持一致。
pub const DOUBLE_TAP_INTERVAL_MS: i64 = 400;

/// 连按支持的修饰键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleTapModifier {
    Control,
    Alt,
    Shift,
    /// macOS ⌘ / Windows Win。
    Super,
}

impl DoubleTapModifier {
    /// 规范化 token：Control / Alt / Shift / Super。
    pub fn token(self) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Alt => "Alt",
            Self::Shift => "Shift",
            Self::Super => "Super",
        }
    }
}

/// 快捷键绑定：组合键或连按两次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutBinding {
    Combo(Shortcut),
    DoubleTap(DoubleTapModifier),
}

/// 前端展示与命令返回的快捷键状态。
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    pub accelerator: String,
    pub registered: bool,
    pub recording: bool,
    pub error: Option<String>,
    /// 当前绑定类型："combo" 或 "doubleTap"。
    pub mode: String,
    /// 当前绑定是否需要系统辅助功能权限（仅 macOS 的连按绑定需要）。
    pub permission_required: bool,
    /// 辅助功能权限是否已授予（非 macOS 恒为 true）。
    pub permission_granted: bool,
}

/// 服务运行期状态，全部字段由内部 Mutex 保护。
struct RuntimeState {
    /// 当前（或最近一次尝试的）绑定，统一存放规范化字符串。
    accelerator: String,
    /// 当前（或最近一次成功）的绑定。
    binding: ShortcutBinding,
    /// 当前绑定是否已在系统中生效（组合键注册成功或连按已激活）。
    registered: bool,
    /// 是否处于录制态（录制时暂停当前绑定）。
    recording: bool,
    /// 最近一次操作的错误文案。
    error: Option<String>,
    /// 连按触发是否激活（录制时暂停）。
    double_tap_active: bool,
    /// 全局监听线程是否已启动（进程内只启动一次）。
    listener_started: bool,
    /// 连按检测器，仅监听线程与状态机访问。
    detector: DoubleTapDetector,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            accelerator: DEFAULT_GLOBAL_SHORTCUT.to_string(),
            binding: default_binding(),
            registered: false,
            recording: false,
            error: None,
            double_tap_active: false,
            listener_started: false,
            detector: DoubleTapDetector::new(DoubleTapModifier::Control),
        }
    }
}

/// 监听线程需要 'static 访问状态，因此内部状态用 Arc 共享。
struct Inner {
    state: Mutex<RuntimeState>,
}

pub struct ShortcutService {
    inner: Arc<Inner>,
}

/// 默认绑定：配置缺失或非法时回退到内置组合键。
fn default_binding() -> ShortcutBinding {
    ShortcutBinding::Combo(
        DEFAULT_GLOBAL_SHORTCUT
            .parse::<Shortcut>()
            .expect("默认快捷键必须可解析"),
    )
}

/// 解析并校验快捷键文本。
fn parse_accelerator(raw: &str) -> Result<Shortcut, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ERR_INVALID.to_string());
    }
    let shortcut = trimmed
        .parse::<Shortcut>()
        .map_err(|_| ERR_INVALID.to_string())?;
    let mods = &shortcut.mods;
    if !(mods.contains(Modifiers::CONTROL)
        || mods.contains(Modifiers::ALT)
        || mods.contains(Modifiers::SUPER))
    {
        return Err(ERR_NO_PRIMARY_MODIFIER.to_string());
    }
    Ok(shortcut)
}

/// 解析连按修饰键别名：ctrl/control、alt/option、shift、super/cmd/command/meta/win。
fn parse_double_tap_modifier(token: &str) -> Option<DoubleTapModifier> {
    let token = token.trim();
    let hit = |candidate: &str| token.eq_ignore_ascii_case(candidate);
    if hit("ctrl") || hit("control") {
        Some(DoubleTapModifier::Control)
    } else if hit("alt") || hit("option") {
        Some(DoubleTapModifier::Alt)
    } else if hit("shift") {
        Some(DoubleTapModifier::Shift)
    } else if hit("super") || hit("cmd") || hit("command") || hit("meta") || hit("win") {
        Some(DoubleTapModifier::Super)
    } else {
        None
    }
}

/// 解析绑定：`DoubleTap+<修饰键>` 走连按，其余沿用组合键规则。
pub fn parse_binding(raw: &str) -> Result<ShortcutBinding, String> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split('+');
    let head = parts.next().unwrap_or("").trim();
    if head.eq_ignore_ascii_case("DoubleTap") {
        // 连按只接受「DoubleTap + 一个修饰键」两段形式。
        let rest: Vec<&str> = parts.map(str::trim).collect();
        if rest.len() != 1 {
            return Err(ERR_DOUBLE_TAP_UNSUPPORTED.to_string());
        }
        let modifier = parse_double_tap_modifier(rest[0])
            .ok_or_else(|| ERR_DOUBLE_TAP_UNSUPPORTED.to_string())?;
        return Ok(ShortcutBinding::DoubleTap(modifier));
    }
    Ok(ShortcutBinding::Combo(parse_accelerator(trimmed)?))
}

/// 规范化字符串：Combo 用 `to_string()`，DoubleTap 输出 `DoubleTap+Control` 形式。
pub fn binding_canonical(binding: ShortcutBinding) -> String {
    match binding {
        ShortcutBinding::Combo(shortcut) => shortcut.to_string(),
        ShortcutBinding::DoubleTap(modifier) => format!("DoubleTap+{}", modifier.token()),
    }
}

/// 连按检测器：跟踪目标修饰键的按下/松开序列。
///
/// 判定规则与前端 `trackDoubleTap` 一致：同键松开后 400ms 内再次按下视为连按；
/// 长按产生的自动重复按下会被忽略；非目标修饰键或其它按键由调用方 `reset()`。
#[derive(Debug, Clone)]
pub struct DoubleTapDetector {
    target: DoubleTapModifier,
    /// 最近一次有效按下的时间戳（毫秒），None 表示当前没有待配对的首次按下。
    last_press_ms: Option<i64>,
    /// 首次按下之后是否已经松开。
    released: bool,
}

impl DoubleTapDetector {
    pub fn new(target: DoubleTapModifier) -> Self {
        Self {
            target,
            last_press_ms: None,
            released: false,
        }
    }

    /// 切换目标修饰键，目标变化时重置序列。
    pub fn set_target(&mut self, target: DoubleTapModifier) {
        if self.target != target {
            self.target = target;
            self.reset();
        }
    }

    /// 判断修饰键是否为当前目标，供监听回调过滤无关按键。
    pub fn matches_target(&self, modifier: DoubleTapModifier) -> bool {
        self.target == modifier
    }

    pub fn reset(&mut self) {
        self.last_press_ms = None;
        self.released = false;
    }

    /// 目标修饰键按下：命中连按返回 true（命中后自动重置）。
    pub fn on_press(&mut self, now_ms: i64) -> bool {
        if let Some(last) = self.last_press_ms {
            if !self.released {
                // 长按自动重复：忽略本次按下，不打断已有序列。
                return false;
            }
            if now_ms - last <= DOUBLE_TAP_INTERVAL_MS {
                self.reset();
                return true;
            }
        }
        // 首次按下，或距上次按下已超窗口：开始新的序列。
        self.last_press_ms = Some(now_ms);
        self.released = false;
        false
    }

    /// 目标修饰键松开：标记已松开。
    pub fn on_release(&mut self) {
        self.released = true;
    }
}

/// 绑定类型标识，供前端区分展示与权限提示。
fn mode_of(binding: ShortcutBinding) -> &'static str {
    match binding {
        ShortcutBinding::Combo(_) => "combo",
        ShortcutBinding::DoubleTap(_) => "doubleTap",
    }
}

/// macOS 辅助功能权限：连按监听（CGEventTap）依赖它。
#[cfg(target_os = "macos")]
fn accessibility_granted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    unsafe { AXIsProcessTrusted() }
}

#[cfg(not(target_os = "macos"))]
fn accessibility_granted() -> bool {
    true
}

/// 该绑定是否需要辅助功能权限：仅 macOS 上的连按绑定需要。
fn permission_required_for(binding: ShortcutBinding) -> bool {
    cfg!(target_os = "macos") && matches!(binding, ShortcutBinding::DoubleTap(_))
}

fn snapshot(state: &RuntimeState) -> ShortcutStatus {
    ShortcutStatus {
        accelerator: state.accelerator.clone(),
        registered: state.registered,
        recording: state.recording,
        error: state.error.clone(),
        mode: mode_of(state.binding).to_string(),
        permission_required: permission_required_for(state.binding),
        permission_granted: accessibility_granted(),
    }
}

/// 注册组合键，失败仅返回 false，由调用方决定回滚或提示。
fn register(app: &AppHandle, shortcut: Shortcut) -> bool {
    app.global_shortcut().register(shortcut).is_ok()
}

/// 注销本服务记录的单个组合键，不动其他插件注册的快捷键。
fn unregister(app: &AppHandle, shortcut: Shortcut) {
    let _ = app.global_shortcut().unregister(shortcut);
}

/// rdev 按键 → 连按修饰键；非修饰键返回 None（仅用于打断序列）。
fn map_modifier(key: rdev::Key) -> Option<DoubleTapModifier> {
    match key {
        rdev::Key::ControlLeft | rdev::Key::ControlRight => Some(DoubleTapModifier::Control),
        rdev::Key::Alt | rdev::Key::AltGr => Some(DoubleTapModifier::Alt),
        rdev::Key::ShiftLeft | rdev::Key::ShiftRight => Some(DoubleTapModifier::Shift),
        rdev::Key::MetaLeft | rdev::Key::MetaRight => Some(DoubleTapModifier::Super),
        _ => None,
    }
}

/// 全局按键回调：只关心目标修饰键的按下/松开序列。
///
/// 回调运行在 rdev 监听线程，锁内只做检测器更新，唤起窗口交给主线程，
/// 避免阻塞事件循环。
fn handle_global_event(shared: &Inner, app: &AppHandle, event: &rdev::Event) {
    let (pressed, key) = match event.event_type {
        rdev::EventType::KeyPress(key) => (true, key),
        rdev::EventType::KeyRelease(key) => (false, key),
        _ => return,
    };

    let hit = {
        let mut state = shared.state.lock();
        if !state.double_tap_active || state.recording {
            state.detector.reset();
            return;
        }
        match map_modifier(key) {
            Some(modifier) => {
                if !state.detector.matches_target(modifier) {
                    // 非目标修饰键按下/松开都会打断连按序列。
                    state.detector.reset();
                    return;
                }
                if pressed {
                    state.detector.on_press(now_ms())
                } else {
                    state.detector.on_release();
                    false
                }
            }
            None => {
                // 其它按键按下即打断序列；松开不影响判定。
                if pressed {
                    state.detector.reset();
                }
                return;
            }
        }
    };

    if hit {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || crate::toggle_main(&handle));
    }
}

/// 启动 rdev 全局监听线程；监听失败时回写状态并允许后续重试。
fn spawn_listener(shared: Arc<Inner>, app: AppHandle) {
    std::thread::spawn(move || {
        eprintln!("[shortcut] 启动全局连按监听");
        // 监听回调需要独占 Arc，失败回写状态仍需持有同一个 Arc。
        let listening = shared.clone();
        let result = rdev::listen(move |event| handle_global_event(&listening, &app, &event));
        if let Err(error) = result {
            eprintln!("[shortcut] 全局监听失败: {error:?}");
            let mut state = shared.state.lock();
            state.listener_started = false;
            state.double_tap_active = false;
            state.registered = false;
            state.error = Some(ERR_LISTENER_FAILED.to_string());
        }
    });
}

impl ShortcutService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(RuntimeState::default()),
            }),
        }
    }

    pub fn status(&self) -> ShortcutStatus {
        snapshot(&self.inner.state.lock())
    }

    /// 启动注册：配置非法（含空值）时回退默认绑定；失败只记录错误，不 panic。
    /// 返回最终使用的 accelerator 字符串。
    pub fn initialize(&self, app: &AppHandle, accelerator: &str) -> String {
        let binding = parse_binding(accelerator).unwrap_or_else(|_| default_binding());
        let used = binding_canonical(binding);
        let mut spawn_needed = false;

        let mut state = self.inner.state.lock();
        state.accelerator = used.clone();
        state.binding = binding;
        state.registered = false;
        state.recording = false;
        state.error = None;
        state.double_tap_active = false;
        match binding {
            ShortcutBinding::Combo(shortcut) => {
                state.detector.reset();
                if register(app, shortcut) {
                    state.registered = true;
                    eprintln!("[shortcut] 已注册全局快捷键: {used}");
                } else {
                    state.error = Some(ERR_OCCUPIED.to_string());
                    eprintln!("[shortcut] 注册失败（可能被占用）: {used}");
                }
            }
            ShortcutBinding::DoubleTap(modifier) => {
                state.detector.set_target(modifier);
                state.detector.reset();
                if permission_required_for(binding) && !accessibility_granted() {
                    state.error = Some(ERR_PERMISSION_REQUIRED.to_string());
                    eprintln!("[shortcut] 连按两次未启用：缺少辅助功能权限");
                } else {
                    if !state.listener_started {
                        state.listener_started = true;
                        spawn_needed = true;
                    }
                    state.double_tap_active = true;
                    state.registered = true;
                    eprintln!("[shortcut] 已启用连按两次: {used}");
                }
            }
        }
        drop(state);

        if spawn_needed {
            spawn_listener(self.inner.clone(), app.clone());
        }
        used
    }

    /// 应用新绑定：校验 → 暂停旧绑定 → 激活新绑定 → 失败回滚旧绑定。
    /// 整个流程持有 Mutex 串行化，且不跨 await。
    pub fn apply(&self, app: &AppHandle, accelerator: &str) -> Result<ShortcutStatus, String> {
        let next = parse_binding(accelerator)?;
        // macOS 缺少辅助功能权限时直接拒绝，且不改动当前绑定状态。
        if permission_required_for(next) && !accessibility_granted() {
            return Err(ERR_PERMISSION_REQUIRED.to_string());
        }

        let mut spawn_needed = false;
        let outcome = {
            let mut state = self.inner.state.lock();
            // 新绑定已生效：幂等返回，仅结束录制态。
            let is_active = state.registered
                && state.binding == next
                && (!matches!(next, ShortcutBinding::DoubleTap(_)) || state.double_tap_active);
            if is_active {
                state.recording = false;
                state.error = None;
                Ok(snapshot(&state))
            } else {
                let previous = state.binding;
                // 旧绑定可能仍在生效、或因录制被暂停，两种情况都需要可恢复。
                let restorable = state.registered || state.recording || state.double_tap_active;

                // 1. 注销 / 暂停旧绑定。
                match previous {
                    ShortcutBinding::Combo(shortcut) => {
                        if state.registered {
                            unregister(app, shortcut);
                        }
                    }
                    ShortcutBinding::DoubleTap(_) => state.double_tap_active = false,
                }
                state.registered = false;
                state.detector.reset();

                // 2. 激活新绑定。
                match next {
                    ShortcutBinding::Combo(shortcut) => {
                        if register(app, shortcut) {
                            state.accelerator = binding_canonical(next);
                            state.binding = next;
                            state.registered = true;
                            state.recording = false;
                            state.error = None;
                            eprintln!("[shortcut] 已注册全局快捷键: {}", state.accelerator);
                            Ok(snapshot(&state))
                        } else {
                            // 新组合被占用：尽力恢复旧绑定，避免用户失去唤起窗口的手段。
                            eprintln!(
                                "[shortcut] 注册失败（可能被占用）: {}",
                                binding_canonical(next)
                            );
                            state.recording = false;
                            let restored = match previous {
                                ShortcutBinding::Combo(old) => restorable && register(app, old),
                                ShortcutBinding::DoubleTap(modifier) => {
                                    state.detector.set_target(modifier);
                                    state.detector.reset();
                                    let active = restorable && state.listener_started;
                                    state.double_tap_active = active;
                                    active
                                }
                            };
                            state.binding = previous;
                            state.accelerator = binding_canonical(previous);
                            state.registered = restored;
                            state.error = Some(if restorable && !restored {
                                ERR_ROLLBACK_FAILED.to_string()
                            } else {
                                ERR_OCCUPIED.to_string()
                            });
                            Err(ERR_OCCUPIED.to_string())
                        }
                    }
                    ShortcutBinding::DoubleTap(modifier) => {
                        state.detector.set_target(modifier);
                        state.detector.reset();
                        if !state.listener_started {
                            state.listener_started = true;
                            spawn_needed = true;
                        }
                        state.accelerator = binding_canonical(next);
                        state.binding = next;
                        state.double_tap_active = true;
                        state.registered = true;
                        state.recording = false;
                        state.error = None;
                        eprintln!("[shortcut] 已启用连按两次: {}", state.accelerator);
                        Ok(snapshot(&state))
                    }
                }
            }
        };

        if spawn_needed {
            spawn_listener(self.inner.clone(), app.clone());
        }
        outcome
    }

    /// 录制开始：暂停当前绑定，避免录制过程中触发唤起窗口。
    pub fn begin_recording(&self, app: &AppHandle) -> Result<(), String> {
        let mut state = self.inner.state.lock();
        if state.recording {
            return Ok(());
        }
        match state.binding {
            ShortcutBinding::Combo(shortcut) => {
                if state.registered {
                    unregister(app, shortcut);
                }
            }
            ShortcutBinding::DoubleTap(_) => state.double_tap_active = false,
        }
        state.detector.reset();
        state.registered = false;
        state.recording = true;
        state.error = None;
        Ok(())
    }

    /// 录制取消：按当前绑定恢复生效，失败只写入状态，不返回 Err。
    pub fn cancel_recording(&self, app: &AppHandle) -> Result<ShortcutStatus, String> {
        let mut state = self.inner.state.lock();
        state.recording = false;
        if !state.registered {
            match state.binding {
                ShortcutBinding::Combo(shortcut) => {
                    if register(app, shortcut) {
                        state.registered = true;
                        state.error = None;
                    } else {
                        state.error = Some(ERR_OCCUPIED.to_string());
                    }
                }
                ShortcutBinding::DoubleTap(modifier) => {
                    if accessibility_granted() && state.listener_started {
                        state.detector.set_target(modifier);
                        state.detector.reset();
                        state.double_tap_active = true;
                        state.registered = true;
                        state.error = None;
                    } else {
                        state.error = Some(ERR_PERMISSION_REQUIRED.to_string());
                    }
                }
            }
        }
        Ok(snapshot(&state))
    }

    /// 用户授权后重新检测辅助功能权限，并按当前绑定恢复连按激活。
    pub fn recheck_permission(&self, app: &AppHandle) -> ShortcutStatus {
        let mut spawn_needed = false;
        let status = {
            let mut state = self.inner.state.lock();
            if let ShortcutBinding::DoubleTap(modifier) = state.binding {
                if accessibility_granted() {
                    state.detector.set_target(modifier);
                    if !state.listener_started {
                        state.listener_started = true;
                        spawn_needed = true;
                    }
                    state.double_tap_active = !state.recording;
                    state.registered = state.double_tap_active;
                    state.error = None;
                    eprintln!("[shortcut] 连按监听的辅助功能权限已授予");
                } else {
                    state.registered = false;
                    state.error = Some(ERR_PERMISSION_REQUIRED.to_string());
                    eprintln!("[shortcut] 连按两次仍未启用：缺少辅助功能权限");
                }
            }
            snapshot(&state)
        };

        if spawn_needed {
            spawn_listener(self.inner.clone(), app.clone());
        }
        status
    }
}

#[tauri::command]
pub async fn shortcuts_get(state: State<'_, AppState>) -> Result<ShortcutStatus, String> {
    Ok(state.shortcuts.status())
}

#[tauri::command]
pub async fn shortcuts_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    accelerator: String,
) -> Result<ShortcutStatus, String> {
    let status = state.shortcuts.apply(&app, &accelerator)?;
    state
        .settings
        .update(&serde_json::json!({ "globalShortcut": status.accelerator.clone() }));
    emit_settings_changed(&app);
    Ok(status)
}

#[tauri::command]
pub async fn shortcuts_reset(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ShortcutStatus, String> {
    let status = state.shortcuts.apply(&app, DEFAULT_GLOBAL_SHORTCUT)?;
    state
        .settings
        .update(&serde_json::json!({ "globalShortcut": status.accelerator.clone() }));
    emit_settings_changed(&app);
    Ok(status)
}

#[tauri::command]
pub async fn shortcuts_begin_recording(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.shortcuts.begin_recording(&app)
}

#[tauri::command]
pub async fn shortcuts_cancel_recording(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ShortcutStatus, String> {
    state.shortcuts.cancel_recording(&app)
}

/// 打开系统「辅助功能」设置页（仅 macOS 有意义，其它平台直接成功）。
#[tauri::command]
pub async fn shortcuts_open_accessibility_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn()
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// 用户授权后重新检测权限，并按当前绑定恢复连按激活。
#[tauri::command]
pub async fn shortcuts_recheck_permission(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ShortcutStatus, String> {
    Ok(state.shortcuts.recheck_permission(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cross_platform_accelerator() {
        // CommandOrControl 在 macOS 映射为 ⌘（SUPER），其他平台映射为 Ctrl。
        let shortcut = parse_accelerator("CommandOrControl+Shift+Space").unwrap();
        assert!(shortcut.mods.contains(Modifiers::SHIFT));
        #[cfg(target_os = "macos")]
        assert!(shortcut.mods.contains(Modifiers::SUPER));
        #[cfg(not(target_os = "macos"))]
        assert!(shortcut.mods.contains(Modifiers::CONTROL));
    }

    #[test]
    fn parses_lowercase_modifiers_and_function_key() {
        let shortcut = parse_accelerator("control+alt+f5").unwrap();
        assert!(shortcut.mods.contains(Modifiers::CONTROL));
        assert!(shortcut.mods.contains(Modifiers::ALT));
        assert!(!shortcut.mods.contains(Modifiers::SHIFT));
    }

    #[test]
    fn trims_surrounding_whitespace() {
        assert!(parse_accelerator("  Control+Alt+K  ").is_ok());
    }

    #[test]
    fn rejects_empty_accelerator() {
        assert_eq!(parse_accelerator("").unwrap_err(), ERR_INVALID);
        assert_eq!(parse_accelerator("   ").unwrap_err(), ERR_INVALID);
    }

    #[test]
    fn rejects_modifier_only_accelerator() {
        // 只有修饰键、没有主键，无法作为组合键。
        assert_eq!(parse_accelerator("Control+Shift").unwrap_err(), ERR_INVALID);
    }

    #[test]
    fn rejects_unknown_key() {
        assert_eq!(
            parse_accelerator("Control+Alt+NotAKey").unwrap_err(),
            ERR_INVALID
        );
    }

    #[test]
    fn rejects_accelerator_without_primary_modifier() {
        assert_eq!(
            parse_accelerator("Shift+Space").unwrap_err(),
            ERR_NO_PRIMARY_MODIFIER
        );
        // 单键同样缺少主修饰键。
        assert_eq!(
            parse_accelerator("F5").unwrap_err(),
            ERR_NO_PRIMARY_MODIFIER
        );
    }

    #[test]
    fn normalized_accelerator_round_trips() {
        for raw in [
            "CommandOrControl+Shift+Space",
            "control+alt+f5",
            "Super+Alt+K",
        ] {
            let shortcut = raw.parse::<Shortcut>().unwrap();
            let normalized = shortcut.to_string();
            let again = normalized.parse::<Shortcut>().unwrap();
            assert_eq!(again, shortcut, "规范化结果 {normalized} 应可再次解析");
        }
    }

    #[test]
    fn default_status_is_unregistered() {
        let status = ShortcutService::new().status();
        assert_eq!(status.accelerator, DEFAULT_GLOBAL_SHORTCUT);
        assert!(!status.registered);
        assert!(!status.recording);
        assert!(status.error.is_none());
    }

    #[test]
    fn parses_double_tap_bindings() {
        // 修饰键别名大小写不敏感，且允许两端空白。
        for (raw, expected) in [
            ("DoubleTap+Control", DoubleTapModifier::Control),
            ("doubletap+ctrl", DoubleTapModifier::Control),
            (" DoubleTap+win ", DoubleTapModifier::Super),
            ("DoubleTap+Option", DoubleTapModifier::Alt),
            ("DoubleTap+shift", DoubleTapModifier::Shift),
            ("DoubleTap+cmd", DoubleTapModifier::Super),
            ("DoubleTap+Command", DoubleTapModifier::Super),
            ("DoubleTap+meta", DoubleTapModifier::Super),
            ("DoubleTap+alt", DoubleTapModifier::Alt),
        ] {
            assert_eq!(
                parse_binding(raw),
                Ok(ShortcutBinding::DoubleTap(expected)),
                "{raw} 应解析为连按 {expected:?}"
            );
        }
    }

    #[test]
    fn rejects_unsupported_double_tap_bindings() {
        // 非修饰键、空第二段、多余段一律视为不支持。
        for raw in [
            "DoubleTap+Space",
            "DoubleTap+F5",
            "DoubleTap+",
            "DoubleTap+Control+Shift",
        ] {
            assert_eq!(
                parse_binding(raw).unwrap_err(),
                ERR_DOUBLE_TAP_UNSUPPORTED,
                "{raw} 应被连按规则拒绝"
            );
        }
    }

    #[test]
    fn canonical_binding_matches_expected_text() {
        // 连按输出 DoubleTap+<规范 token>。
        for (raw, expected) in [
            ("doubletap+ctrl", "DoubleTap+Control"),
            ("DoubleTap+option", "DoubleTap+Alt"),
            ("DoubleTap+Shift", "DoubleTap+Shift"),
            (" DoubleTap+win ", "DoubleTap+Super"),
        ] {
            let binding = parse_binding(raw).unwrap();
            assert_eq!(binding_canonical(binding), expected);
        }

        // 组合键沿用 Shortcut::to_string() 的规范化结果。
        let combo = parse_binding("CommandOrControl+Shift+Space").unwrap();
        let parsed = "CommandOrControl+Shift+Space".parse::<Shortcut>().unwrap();
        assert_eq!(binding_canonical(combo), parsed.to_string());

        // 规范化结果应可再次解析回同一个绑定。
        for raw in [
            "DoubleTap+control",
            "DoubleTap+alt",
            "CommandOrControl+Shift+Space",
        ] {
            let binding = parse_binding(raw).unwrap();
            let again = parse_binding(&binding_canonical(binding)).unwrap();
            assert_eq!(again, binding, "{raw} 规范化后应可再次解析");
        }
    }

    #[test]
    fn combo_bindings_keep_existing_rules() {
        let combo = parse_binding("CommandOrControl+Shift+Space").unwrap();
        match combo {
            ShortcutBinding::Combo(shortcut) => {
                assert!(shortcut.mods.contains(Modifiers::SHIFT));
                #[cfg(target_os = "macos")]
                assert!(shortcut.mods.contains(Modifiers::SUPER));
                #[cfg(not(target_os = "macos"))]
                assert!(shortcut.mods.contains(Modifiers::CONTROL));
            }
            ShortcutBinding::DoubleTap(modifier) => {
                panic!("组合键不应解析为连按: {modifier:?}")
            }
        }

        // 组合键错误文案沿用既有常量。
        assert_eq!(
            parse_binding("Shift+Space").unwrap_err(),
            ERR_NO_PRIMARY_MODIFIER
        );
        assert_eq!(parse_binding("   ").unwrap_err(), ERR_INVALID);
    }

    #[test]
    fn detector_hits_within_window() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Control);
        assert!(!detector.on_press(0));
        detector.on_release();
        assert!(detector.on_press(DOUBLE_TAP_INTERVAL_MS));
    }

    #[test]
    fn detector_misses_beyond_window() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Control);
        assert!(!detector.on_press(0));
        detector.on_release();
        // 超过窗口视为新的第一次按下。
        assert!(!detector.on_press(DOUBLE_TAP_INTERVAL_MS + 1));
        detector.on_release();
        // 新序列从 401ms 起算，100ms 后再次按下命中。
        assert!(detector.on_press(DOUBLE_TAP_INTERVAL_MS + 101));
    }

    #[test]
    fn detector_ignores_long_press_autorepeat() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Control);
        assert!(!detector.on_press(0));
        // 未松开时的重复按下（长按自动重复）不命中，也不刷新时间基准。
        assert!(!detector.on_press(100));
        assert!(!detector.on_press(200));
        detector.on_release();
        // 基准仍是 0ms，因此 150ms 处按下命中。
        assert!(detector.on_press(150));
    }

    #[test]
    fn detector_resets_after_hit() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Control);
        assert!(!detector.on_press(0));
        detector.on_release();
        assert!(detector.on_press(100));
        // 命中后状态已重置，需要重新按两次。
        assert!(!detector.on_press(150));
        detector.on_release();
        assert!(detector.on_press(200));
    }

    #[test]
    fn detector_set_target_resets_sequence() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Control);
        assert!(!detector.on_press(0));
        detector.on_release();
        detector.set_target(DoubleTapModifier::Alt);
        // 切换目标后旧序列失效，第一次按下只作为新的起点。
        assert!(!detector.on_press(50));
        detector.on_release();
        assert!(detector.on_press(100));
    }

    #[test]
    fn detector_reset_requires_two_presses_again() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Super);
        assert!(!detector.on_press(0));
        detector.on_release();
        detector.reset();
        assert!(!detector.on_press(50));
        detector.on_release();
        assert!(detector.on_press(100));
    }

    #[test]
    fn detector_repeated_release_is_harmless() {
        let mut detector = DoubleTapDetector::new(DoubleTapModifier::Shift);
        detector.on_release();
        detector.on_release();
        assert!(!detector.on_press(0));
        detector.on_release();
        detector.on_release();
        assert!(detector.on_press(10));
    }

    #[test]
    fn detector_reports_target_match() {
        let detector = DoubleTapDetector::new(DoubleTapModifier::Alt);
        assert!(detector.matches_target(DoubleTapModifier::Alt));
        assert!(!detector.matches_target(DoubleTapModifier::Control));
        assert!(!detector.matches_target(DoubleTapModifier::Super));
    }

    #[test]
    fn permission_required_only_for_double_tap_on_macos() {
        let double_tap = ShortcutBinding::DoubleTap(DoubleTapModifier::Control);
        let combo = parse_binding(DEFAULT_GLOBAL_SHORTCUT).unwrap();
        // 连按是否需要权限取决于平台：仅 macOS 需要。
        assert_eq!(
            permission_required_for(double_tap),
            cfg!(target_os = "macos")
        );
        assert!(!permission_required_for(combo));
        assert_eq!(mode_of(double_tap), "doubleTap");
        assert_eq!(mode_of(combo), "combo");
    }

    #[test]
    fn default_state_reports_combo_mode() {
        let status = ShortcutService::new().status();
        assert_eq!(status.mode, "combo");
        assert!(!status.permission_required);
        // 非 macOS 不存在辅助功能权限概念，恒为已授予。
        #[cfg(not(target_os = "macos"))]
        assert!(status.permission_granted);
    }
}
