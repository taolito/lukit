use std::collections::{HashMap, HashSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::error::{LukitError, LukitResult};
use crate::paths::LukitPaths;
use crate::search::engine::{IndexedItem, ItemCategory, SearchItem};

fn default_entry() -> String {
    "main.js".to_string()
}

/// 兼容 JSON 中单个字符串或字符串数组的反序列化器
fn deserialize_string_or_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Single(String),
        Many(Vec<String>),
    }

    match Option::<StringOrVec>::deserialize(deserializer)? {
        None => Ok(Vec::new()),
        Some(StringOrVec::Single(s)) => {
            if s.trim().is_empty() {
                Ok(Vec::new())
            } else {
                Ok(vec![s])
            }
        }
        Some(StringOrVec::Many(list)) => Ok(list
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect()),
    }
}

/// 插件功能对任意文本的低优先级兜底匹配规则（over）
/// 命中时仍透传输入内容（carryInput），但排序优先级低于精确/模糊应用与指令匹配
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginOverMatchRule {
    /// 最小字符数（按 Unicode 字符数计，默认 1）
    #[serde(default)]
    pub min_length: Option<usize>,
    /// 最大字符数（None 表示不限）
    #[serde(default)]
    pub max_length: Option<usize>,
    /// 排除正则列表：只要命中任意一条即不触发（天然绕开 Rust regex 不支持 (?!...) 的限制）
    #[serde(default, alias = "excludeRegex", deserialize_with = "deserialize_string_or_vec")]
    pub exclude: Vec<String>,
    /// 可选包含正则列表：若非空，则文本还须至少命中其中一条（便于限定语种或字符集）
    #[serde(default, alias = "includeRegex", deserialize_with = "deserialize_string_or_vec")]
    pub include: Vec<String>,
    /// 可选展示标签（预留扩展，如 "翻译这段文本"）
    #[serde(default)]
    pub label: Option<String>,
}

/// 兼容 `over: true`、`over: { ... }`、`over: [{ ... }]` 三种声明写法
fn deserialize_over_rules<'de, D>(deserializer: D) -> Result<Vec<PluginOverMatchRule>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OverField {
        Bool(bool),
        Single(PluginOverMatchRule),
        Many(Vec<PluginOverMatchRule>),
    }

    match Option::<OverField>::deserialize(deserializer)? {
        None | Some(OverField::Bool(false)) => Ok(Vec::new()),
        Some(OverField::Bool(true)) => Ok(vec![PluginOverMatchRule::default()]),
        Some(OverField::Single(rule)) => Ok(vec![rule]),
        Some(OverField::Many(rules)) => Ok(rules),
    }
}

/// 插件功能对文件/目录附件的声明式匹配规则（支持扩展名、正则、类型与数量约束）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginFileMatchRule {
    /// 匹配目标类型："file" | "directory" | "any"（未指定时：若声明了 extensions 则默认 "file"，否则默认 "any"）
    #[serde(default)]
    pub file_type: Option<String>,
    /// 允许的扩展名列表（不区分大小写，带不带前导点均可，如 ["png", "jpg", "pdf"]）
    #[serde(default)]
    pub extensions: Vec<String>,
    /// 对文件名或完整路径匹配的正则表达式（如 "(?i)\.(png|webp)$"）
    #[serde(default, alias = "match")]
    pub regex: Option<String>,
    /// 最少匹配文件数（默认 1）
    #[serde(default)]
    pub min_length: Option<usize>,
    /// 最多匹配文件数（None 表示不限）
    #[serde(default)]
    pub max_length: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFeature {
    pub code: String,
    pub explain: String,
    #[serde(default)]
    pub cmds: Vec<String>,
    /// 正则匹配规则：当用户输入匹配任一正则时，自动命中该插件并透传输入内容
    #[serde(default, alias = "matchRegex")]
    pub regex_cmds: Vec<String>,
    /// 低优先级兜底任意文本匹配规则（支持 `over: true` / 单对象 / 规则数组）
    #[serde(default, alias = "overCmds", alias = "matchOver", deserialize_with = "deserialize_over_rules")]
    pub over: Vec<PluginOverMatchRule>,
    /// 文件/目录匹配规则：当搜索框附带文件且满足任一规则时自动命中该插件并透传文件列表
    #[serde(default, alias = "matchFiles")]
    pub file_cmds: Vec<PluginFileMatchRule>,
    /// 是否支持匹配剪贴板图片附件（如 OCR、图床、图片压缩等插件）
    #[serde(default, alias = "matchImage")]
    pub image_cmd: bool,
    /// 是否将插件名（manifest.name）与插件 ID（manifest.id）注入为该入口的匹配别名。
    /// 省略时：主入口（features[0]）默认 true，子入口（features[1..]）默认 false（独立匹配，不跟随主插件名）。
    #[serde(default, alias = "inheritPluginName")]
    pub match_plugin_name: Option<bool>,
    /// 功能级独立窗口配置（若设置，则优先于插件级 windowMode）
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    /// 功能级推荐全局快捷键（如 "Ctrl+Shift+V"）
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingOption {
    pub label: String,
    pub value: String,
}

/// 参考 Obsidian PluginSettingTab 与 DBX 声明式清单的插件配置字段定义
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingField {
    pub key: String,
    pub label: String,
    /// "text" | "password" | "boolean" | "number" | "select"
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub default_value: Option<serde_json::Value>,
    #[serde(default)]
    pub options: Vec<PluginSettingOption>,
    /// 为 true 时由宿主写入隔离加密凭证库（secrets.vault.json），前端仅见脱敏摘要
    #[serde(default)]
    pub secret: bool,
    /// 为 true 时写入 sync-data.json 参与 WebDAV 同步（secret 字段默认不随明文同步）
    #[serde(default)]
    pub sync: bool,
}

/// 参考 DBX Sidecar 协议的原生扩展声明（二进制必须位于 plugins/<id>/bin/ 内；支持多平台 entries 自动解析）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSidecarSpec {
    #[serde(default)]
    pub entry: String,
    /// 可选多平台二进制映射（优先匹配 "{os}-{arch}" 如 "windows-x86_64" / "macos-aarch64"，再匹配 "{os}"，最后回退 entry）
    #[serde(default)]
    pub entries: HashMap<String, String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// 为 true 时全局单实例运行（autostart / sidecar.spawn / sidecar.ensure 均原子复用已有活跃会话）
    #[serde(default)]
    pub singleton: bool,
    /// Sidecar 订阅的宿主事件列表（支持 "*" 或 "theme-changed" / "power-event" / "display-changed" / "fullscreen-changed" / "tray-menu-click"）
    #[serde(default)]
    pub events: Vec<String>,
}

impl PluginSidecarSpec {
    pub fn resolve_entry(&self) -> Option<&str> {
        let os_arch = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        if let Some(v) = self.entries.get(&os_arch).map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(v);
        }
        if let Some(v) = self.entries.get(std::env::consts::OS).map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(v);
        }
        let fallback = self.entry.trim();
        if fallback.is_empty() {
            None
        } else {
            Some(fallback)
        }
    }
}

fn default_autostart_mode() -> String {
    "window".to_string()
}

/// 插件随 Lukit 宿主静默自启动声明（仅声明支持能力，须经用户在设置或任务管理器中显式开启才会生效）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAutostartSpec {
    #[serde(default)]
    pub allow: bool,
    /// 自启动模式："window"（静默拉起无焦点独立悬浮窗）| "sidecar"（后台无头拉起流式 Sidecar）
    #[serde(default = "default_autostart_mode")]
    pub mode: String,
    /// mode="window" 时要拉起的页面 ID（对应 manifest.pages 中 kind="window" 的页面）
    #[serde(default)]
    pub page_id: Option<String>,
    /// 随宿主启动后额外延迟毫秒数（最大 15000ms）
    #[serde(default)]
    pub delay_ms: Option<u64>,
    /// mode="sidecar" 时的附加启动参数
    #[serde(default)]
    pub args: Vec<String>,
    /// Sidecar 自启动失败重启策略："never"（默认）| "on-failure"（指数退避 + 5 分钟 3 次熔断）
    #[serde(default)]
    pub restart_policy: Option<String>,
}

fn default_window_mode() -> String {
    "custom".to_string()
}

/// 插件独立窗口声明（支持预设模式以及自定义屏幕占比、像素尺寸与相对锚点定位）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowSpec {
    /// "fullscreen-overlay" | "floating" | "custom"（省略时默认 "custom"）
    #[serde(default = "default_window_mode")]
    pub mode: String,
    /// 独立窗口入口 HTML（默认回退到 manifest.entry 或 "index.html"）
    #[serde(default)]
    pub entry: Option<String>,
    /// 逻辑像素宽度（floating/custom 默认 720）
    #[serde(default)]
    pub width: Option<f64>,
    /// 逻辑像素高度（floating/custom 默认 480）
    #[serde(default)]
    pub height: Option<f64>,
    /// 占据屏幕工作区宽度的百分比（5..=100，优先于 width）
    #[serde(default)]
    pub width_percent: Option<f64>,
    /// 占据屏幕工作区高度的百分比（5..=100，优先于 height）
    #[serde(default)]
    pub height_percent: Option<f64>,
    /// 相对屏幕工作区或鼠标位置的锚点："center" | "cursor" | "top" | "bottom" | "left" | "right" | "top-left" | "top-right" | "bottom-left" | "bottom-right"
    #[serde(default)]
    pub anchor: Option<String>,
    /// 相对工作区左上角的逻辑像素 X 坐标
    #[serde(default)]
    pub x: Option<f64>,
    /// 相对工作区左上角的逻辑像素 Y 坐标
    #[serde(default)]
    pub y: Option<f64>,
    /// 相对可用水平空间的百分比位置（0 = 贴左，50 = 居中，100 = 贴右）
    #[serde(default)]
    pub x_percent: Option<f64>,
    /// 相对可用垂直空间的百分比位置（0 = 贴顶，50 = 居中，100 = 贴底）
    #[serde(default)]
    pub y_percent: Option<f64>,
    /// 在锚点/百分比计算基础上的水平微调偏移（逻辑像素）
    #[serde(default)]
    pub offset_x: Option<f64>,
    /// 在锚点/百分比计算基础上的垂直微调偏移（逻辑像素）
    #[serde(default)]
    pub offset_y: Option<f64>,
    /// 贴边锚点距离屏幕边缘的内边距（逻辑像素，0..=200）
    #[serde(default)]
    pub margin: Option<f64>,
    /// 是否透明背景（fullscreen-overlay 默认 true）
    #[serde(default)]
    pub transparent: Option<bool>,
    /// 是否置顶（fullscreen-overlay / custom 默认 true）
    #[serde(default)]
    pub always_on_top: Option<bool>,
    /// 失焦自动隐藏或关闭（默认 false）
    #[serde(default)]
    pub hide_on_blur: Option<bool>,
    /// 打开独立窗口前是否隐藏 Lukit 主窗口（默认 true）
    #[serde(default)]
    pub hide_main_window: Option<bool>,
    /// 是否显示系统标题栏边框（fullscreen-overlay/custom 默认 false，floating 默认 true）
    #[serde(default)]
    pub decorations: Option<bool>,
    /// 是否允许用户拖拽调整窗口大小
    #[serde(default)]
    pub resizable: Option<bool>,
    /// 是否隐藏任务栏图标
    #[serde(default)]
    pub skip_taskbar: Option<bool>,
    /// 失焦或切换时是否隐藏复用而非销毁 WebView 实例（高频工具窗建议 true）
    #[serde(default)]
    pub reusable: Option<bool>,
    /// 是否启用原生窗口阴影（默认：非全屏且非透明窗口为 true，透明无边框窗口为 false 以避免 Windows 11 四角白边）
    #[serde(default)]
    pub shadow: Option<bool>,
    /// 打开或唤起窗口时是否抢占系统焦点（默认 true；false 时无焦点弹出，适合贴图与取色器）
    #[serde(default)]
    pub focus: Option<bool>,
    /// 是否将该窗口从系统截屏/录屏画面中排除（Windows SetWindowDisplayAffinity）
    #[serde(default)]
    pub exclude_from_capture: Option<bool>,
    /// 是否启用鼠标事件穿透（点击/滚轮直达底层窗口）
    #[serde(default)]
    pub ignore_cursor_events: Option<bool>,
    /// 窗口整体不透明度（0.05..=1.0）
    #[serde(default)]
    pub opacity: Option<f64>,
    /// 目标显示器："cursor" | "primary" | "virtual"（跨多屏完整虚拟桌面）| 具体显示器 ID
    #[serde(default)]
    pub display: Option<String>,
    /// 窗口性能档位："balanced"（默认，显示时 Normal / 隐藏后 Low）| "high"（常驻 Normal，fullscreen-overlay 自动默认）| "low-memory"（常驻 Low）
    #[serde(default)]
    pub performance_profile: Option<String>,
}

impl PluginWindowSpec {
    /// 构造默认居中自定义独立窗口规格（720×480，打开前隐藏主搜索框）
    pub fn default_custom() -> Self {
        Self {
            mode: default_window_mode(),
            entry: None,
            width: Some(720.0),
            height: Some(480.0),
            width_percent: None,
            height_percent: None,
            anchor: Some("center".to_string()),
            x: None,
            y: None,
            x_percent: None,
            y_percent: None,
            offset_x: None,
            offset_y: None,
            margin: None,
            transparent: None,
            always_on_top: None,
            hide_on_blur: None,
            hide_main_window: Some(true),
            decorations: None,
            resizable: None,
            skip_taskbar: None,
            reusable: None,
            shadow: None,
            focus: None,
            exclude_from_capture: None,
            ignore_cursor_events: None,
            opacity: None,
            display: None,
            performance_profile: None,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_page_kind() -> String {
    "main".to_string()
}

/// 页面快捷键声明配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPageShortcutSpec {
    #[serde(default = "default_true")]
    pub allow: bool,
    #[serde(default)]
    pub suggested: Option<String>,
}

/// 插件页面标准声明（主界面、主界面子 Tab/路由页、独立窗口、全屏覆盖层均须在此声明）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPageDeclaration {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// "main"（主搜索框内嵌打开）| "window"（独立窗口打开）
    #[serde(default = "default_page_kind")]
    pub kind: String,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub route: Option<String>,
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    #[serde(default)]
    pub shortcut: Option<PluginPageShortcutSpec>,
}

/// 插件页面摘要（供前端详情页与设置页按具体页面渲染和绑定快捷键）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginPageSummary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub default: bool,
    pub entry: Option<String>,
    pub route: Option<String>,
    pub params: Option<serde_json::Value>,
    pub window_mode: Option<PluginWindowSpec>,
    pub allow_shortcut: bool,
    pub suggested_shortcut: Option<String>,
    pub bound_shortcut: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub styles: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub features: Vec<PluginFeature>,
    #[serde(default)]
    pub settings_schema: Vec<PluginSettingField>,
    #[serde(default)]
    pub sidecar: Option<PluginSidecarSpec>,
    #[serde(default)]
    pub autostart: Option<PluginAutostartSpec>,
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
    /// 插件自定义设置页面入口 HTML（如 "settings.html"，可在插件详情中点击打开）
    #[serde(default, alias = "settingsPage", alias = "settingsMain")]
    pub settings_entry: Option<String>,
    /// 插件自定义图标（包内相对路径如 "icon.png" 或远程 https:// URL）
    #[serde(default, alias = "iconUrl")]
    pub icon: Option<String>,
    /// 插件完整功能介绍（支持多段文本与轻量 Markdown 列表）
    #[serde(default)]
    pub detail_description: Option<String>,
    /// 插件预览图列表（包内相对路径或远程 https:// URL）
    #[serde(default, alias = "previews")]
    pub screenshots: Vec<String>,
    /// 插件核心功能亮点列表
    #[serde(default, alias = "featuresSummary")]
    pub highlights: Vec<String>,
    /// 插件声明式页面清单（主界面、子 Tab 页、独立窗口均需在此声明；未声明独立窗口不允许创建）
    #[serde(default)]
    pub pages: Vec<PluginPageDeclaration>,
    /// 插件停靠态下宿主顶部搜索框默认占位提示（取代宿主硬编码）
    #[serde(default)]
    pub placeholder: Option<String>,
    /// 携带剪贴板附件进入插件时是否自动预填顶部搜索框："none"（默认）| "text" | "all"
    #[serde(default)]
    pub seed_input_from_attachment: Option<String>,
}

/// 规范化附件自动预填顶部搜索框策略
pub fn normalize_seed_input_policy(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("none") => Some("none"),
        Some("text") => Some("text"),
        Some("all") => Some("all"),
        _ => None,
    }
}

/// 插件功能级摘要（供前端详情页展示每个入口及匹配规则，并单独绑定全局快捷键）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginFeatureSummary {
    pub code: String,
    pub explain: String,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default)]
    pub match_plugin_name: bool,
    #[serde(default)]
    pub cmds: Vec<String>,
    #[serde(default)]
    pub regex_cmds: Vec<String>,
    #[serde(default)]
    pub over: Vec<PluginOverMatchRule>,
    #[serde(default)]
    pub file_cmds: Vec<PluginFileMatchRule>,
    #[serde(default)]
    pub image_cmd: bool,
    #[serde(default)]
    pub window_mode: Option<PluginWindowSpec>,
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
    #[serde(default)]
    pub bound_shortcut: Option<String>,
}

/// 规范化快捷键打开目标模式："window"（独立窗口）| "main"（主页面）| None（按插件默认策略）
pub fn normalize_shortcut_open_mode(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("window") | Some("standalone") => Some("window"),
        Some("main") | Some("inline") | Some("launcher") => Some("main"),
        _ => None,
    }
}

/// 构造插件/功能级快捷键存储键："<plugin_id>[:<feature_code>][@window|@main]"
pub fn format_shortcut_target_with_mode(
    plugin_id: &str,
    feature_code: Option<&str>,
    open_mode: Option<&str>,
) -> String {
    let base = match feature_code.map(str::trim).filter(|s| !s.is_empty()) {
        Some(fc) => format!("{plugin_id}:{fc}"),
        None => plugin_id.to_string(),
    };
    match normalize_shortcut_open_mode(open_mode) {
        Some(mode) => format!("{base}@{mode}"),
        None => base,
    }
}

/// 构造插件/功能级快捷键存储键：插件级为 "<plugin_id>"，功能级为 "<plugin_id>:<feature_code>"
pub fn format_shortcut_target(plugin_id: &str, feature_code: Option<&str>) -> String {
    format_shortcut_target_with_mode(plugin_id, feature_code, None)
}

/// 解析快捷键存储键 -> (plugin_id, Option<feature_code>, Option<open_mode>)
pub fn parse_shortcut_target_full(target: &str) -> (&str, Option<&str>, Option<&str>) {
    let (base, mode_opt) = if let Some((left, right)) = target.rsplit_once('@') {
        if let Some(norm) = normalize_shortcut_open_mode(Some(right)) {
            (left, Some(norm))
        } else {
            (target, None)
        }
    } else {
        (target, None)
    };
    if let Some((pid, fc)) = base.split_once(':') {
        let fc_trim = fc.trim();
        if !fc_trim.is_empty() {
            return (pid, Some(fc_trim), mode_opt);
        }
        return (pid, None, mode_opt);
    }
    (base, None, mode_opt)
}

/// 解析快捷键存储键 -> (plugin_id, Option<feature_code>)
pub fn parse_shortcut_target(target: &str) -> (&str, Option<&str>) {
    let (pid, fc, _) = parse_shortcut_target_full(target);
    (pid, fc)
}

fn is_safe_relative_entry(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && !trimmed.contains("..")
        && !trimmed.starts_with('/')
        && !trimmed.starts_with('\\')
        && !trimmed.contains(':')
}

fn page_allowed_by_permissions(manifest: &PluginManifest, page: &PluginPageDeclaration) -> bool {
    if page.kind == "main" {
        return true;
    }
    let Some(spec) = page.window_mode.as_ref() else {
        return false;
    };
    let has_create = manifest.permissions.iter().any(|p| p == "window.create");
    if !has_create {
        return false;
    }
    if spec.mode.trim().eq_ignore_ascii_case("fullscreen-overlay") {
        return manifest.permissions.iter().any(|p| p == "window.overlay");
    }
    true
}

/// 解析并校验插件的声明式页面清单：
/// - 若 manifest.pages 为空：仅提供 1 个隐式主页面 `main`（不允许创建任何独立窗口）
/// - 若 manifest.pages 非空：严格校验 id 唯一性、entry 路径安全及 kind="window" 的 windowMode 与权限声明
pub fn resolve_declared_pages(manifest: &PluginManifest) -> Vec<PluginPageDeclaration> {
    if manifest.pages.is_empty() {
        return vec![PluginPageDeclaration {
            id: "main".to_string(),
            title: "主界面".to_string(),
            kind: "main".to_string(),
            default: true,
            entry: Some(manifest.entry.clone()),
            route: None,
            params: None,
            window_mode: None,
            shortcut: Some(PluginPageShortcutSpec {
                allow: true,
                suggested: manifest.suggested_shortcut.clone(),
            }),
        }];
    }

    let mut seen = HashSet::new();
    let mut valid = Vec::new();
    for raw in &manifest.pages {
        let id = raw.id.trim().to_string();
        if validate_plugin_id(&id).is_err() || !seen.insert(id.clone()) {
            continue;
        }
        let kind = match raw.kind.trim().to_ascii_lowercase().as_str() {
            "" | "main" => "main".to_string(),
            "window" => "window".to_string(),
            _ => continue,
        };
        let entry = match raw.entry.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(e) if is_safe_relative_entry(e) => Some(e.to_string()),
            Some(_) => continue,
            None => Some(manifest.entry.clone()),
        };
        let title = if raw.title.trim().is_empty() {
            if kind == "window" {
                format!("{id}（独立窗口）")
            } else {
                id.clone()
            }
        } else {
            raw.title.trim().to_string()
        };

        let normalized = PluginPageDeclaration {
            id,
            title,
            kind,
            default: raw.default,
            entry,
            route: raw
                .route
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            params: raw.params.clone(),
            window_mode: raw.window_mode.clone(),
            shortcut: raw.shortcut.clone(),
        };
        if !page_allowed_by_permissions(manifest, &normalized) {
            continue;
        }
        valid.push(normalized);
    }

    if valid.is_empty() {
        return vec![PluginPageDeclaration {
            id: "main".to_string(),
            title: "主界面".to_string(),
            kind: "main".to_string(),
            default: true,
            entry: Some(manifest.entry.clone()),
            route: None,
            params: None,
            window_mode: None,
            shortcut: Some(PluginPageShortcutSpec {
                allow: true,
                suggested: manifest.suggested_shortcut.clone(),
            }),
        }];
    }

    if !valid.iter().any(|p| p.default) {
        if let Some(first_main) = valid.iter_mut().find(|p| p.kind == "main") {
            first_main.default = true;
        } else if let Some(first) = valid.first_mut() {
            first.default = true;
        }
    }
    valid
}

/// 严格校验并查找已声明的独立窗口页面（未在 manifest.pages 中声明或缺少 windowMode/权限一律拒绝）
pub fn find_declared_window_page(
    manifest: &PluginManifest,
    page_id: &str,
) -> LukitResult<PluginPageDeclaration> {
    let clean_id = page_id.trim();
    if clean_id.is_empty() {
        return Err(LukitError::InvalidPluginAction(
            "创建独立窗口必须指定已在 manifest.json 的 pages 中声明的 pageId".to_string(),
        ));
    }
    let raw_page = manifest
        .pages
        .iter()
        .find(|p| p.id.trim() == clean_id)
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」未在 manifest.json 的 pages 中声明，拒绝创建"
            ))
        })?;
    if !raw_page.kind.trim().eq_ignore_ascii_case("window") {
        return Err(LukitError::InvalidPluginAction(format!(
            "页面「{clean_id}」声明为 main 类型，不能作为独立窗口创建"
        )));
    }
    let Some(spec) = raw_page.window_mode.as_ref() else {
        return Err(LukitError::InvalidPluginAction(format!(
            "独立窗口页面「{clean_id}」缺少 windowMode 声明，拒绝创建"
        )));
    };
    if !manifest.permissions.iter().any(|p| p == "window.create") {
        return Err(LukitError::PermissionDenied { plugin_id: manifest.id.clone(), permission: "window.create".to_string() });
    }
    if spec.mode.trim().eq_ignore_ascii_case("fullscreen-overlay")
        && !manifest.permissions.iter().any(|p| p == "window.overlay")
    {
        return Err(LukitError::PermissionDenied { plugin_id: manifest.id.clone(), permission: "window.overlay".to_string() });
    }
    if let Some(entry) = raw_page.entry.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if !is_safe_relative_entry(entry) {
            return Err(LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」的 entry 路径不合法"
            )));
        }
    }
    resolve_declared_pages(manifest)
        .into_iter()
        .find(|p| p.id == clean_id && p.kind == "window")
        .ok_or_else(|| {
            LukitError::InvalidPluginAction(format!(
                "独立窗口页面「{clean_id}」未通过声明与权限校验，拒绝创建"
            ))
        })
}

/// 辅助函数：将 PluginManifest 转换为 InstalledPluginSummary（统一包含声明式页面热键绑定）
pub fn build_installed_summary(
    m: PluginManifest,
    enabled: bool,
    plugin_shortcuts: &HashMap<String, String>,
) -> InstalledPluginSummary {
    let mut cmds = Vec::new();
    let mut regex_cmds = Vec::new();
    for feat in &m.features {
        for c in &feat.cmds {
            if !cmds.contains(c) {
                cmds.push(c.clone());
            }
        }
        for r in &feat.regex_cmds {
            if !regex_cmds.contains(r) {
                regex_cmds.push(r.clone());
            }
        }
    }
    let default_feature_code = m
        .features
        .first()
        .map(|f| f.code.clone())
        .unwrap_or_else(|| "default".to_string());
    let main_key = format_shortcut_target_with_mode(&m.id, None, Some("main"));
    let win_key = format_shortcut_target_with_mode(&m.id, None, Some("window"));
    let bound_shortcut = plugin_shortcuts
        .get(&main_key)
        .or_else(|| plugin_shortcuts.get(&m.id))
        .or_else(|| plugin_shortcuts.get(&win_key))
        .cloned();
    let declared_pages = resolve_declared_pages(&m);
    let pages: Vec<InstalledPluginPageSummary> = declared_pages
        .into_iter()
        .map(|p| {
            let key_plain = format_shortcut_target(&m.id, Some(&p.id));
            let key_mode = format_shortcut_target_with_mode(&m.id, Some(&p.id), Some(&p.kind));
            let mut bound = plugin_shortcuts
                .get(&key_plain)
                .or_else(|| plugin_shortcuts.get(&key_mode))
                .cloned();
            if bound.is_none() && p.default {
                bound = plugin_shortcuts
                    .get(&main_key)
                    .or_else(|| plugin_shortcuts.get(&m.id))
                    .or_else(|| plugin_shortcuts.get(&win_key))
                    .cloned();
            }
            let allow_shortcut = p.shortcut.as_ref().map(|s| s.allow).unwrap_or(true);
            let suggested_shortcut = p.shortcut.as_ref().and_then(|s| s.suggested.clone());
            InstalledPluginPageSummary {
                id: p.id,
                title: p.title,
                kind: p.kind,
                default: p.default,
                entry: p.entry,
                route: p.route,
                params: p.params,
                window_mode: p.window_mode,
                allow_shortcut,
                suggested_shortcut,
                bound_shortcut: bound,
            }
        })
        .collect();

    let features: Vec<InstalledPluginFeatureSummary> = m
        .features
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let is_main = idx == 0;
            let match_plugin_name = f.match_plugin_name.unwrap_or(is_main);
            let key = format_shortcut_target(&m.id, Some(&f.code));
            let key_win = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("window"));
            let key_main = format_shortcut_target_with_mode(&m.id, Some(&f.code), Some("main"));
            InstalledPluginFeatureSummary {
                code: f.code.clone(),
                explain: if f.explain.trim().is_empty() {
                    if is_main {
                        m.name.clone()
                    } else {
                        f.code.clone()
                    }
                } else {
                    f.explain.trim().to_string()
                },
                is_main,
                match_plugin_name,
                cmds: f.cmds.clone(),
                regex_cmds: f.regex_cmds.clone(),
                over: f.over.clone(),
                file_cmds: f.file_cmds.clone(),
                image_cmd: f.image_cmd,
                window_mode: f.window_mode.clone(),
                suggested_shortcut: f.suggested_shortcut.clone(),
                bound_shortcut: plugin_shortcuts
                    .get(&key_win)
                    .or_else(|| plugin_shortcuts.get(&key))
                    .or_else(|| plugin_shortcuts.get(&key_main))
                    .cloned(),
            }
        })
        .collect();

    let icon_url = m
        .icon
        .as_deref()
        .and_then(|raw| resolve_plugin_asset_url(&m.id, raw));
    let screenshots = m
        .screenshots
        .iter()
        .filter_map(|s| resolve_plugin_asset_url(&m.id, s))
        .collect();

    InstalledPluginSummary {
        id: m.id,
        name: m.name,
        version: m.version,
        description: m.description,
        detail_description: m.detail_description.filter(|s| !s.trim().is_empty()),
        icon_url,
        screenshots,
        highlights: m
            .highlights
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        author: m.author,
        permissions: m.permissions,
        enabled,
        feature_count: m.features.len().max(1),
        cmds,
        regex_cmds,
        default_feature_code,
        settings_schema: m.settings_schema,
        has_sidecar: m.sidecar.is_some(),
        window_mode: m.window_mode,
        suggested_shortcut: m.suggested_shortcut,
        settings_entry: m.settings_entry.filter(|s| !s.trim().is_empty()),
        bound_shortcut,
        features,
        pages,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub detail_description: Option<String>,
    pub icon_url: Option<String>,
    pub screenshots: Vec<String>,
    pub highlights: Vec<String>,
    pub author: String,
    pub permissions: Vec<String>,
    pub enabled: bool,
    pub feature_count: usize,
    pub cmds: Vec<String>,
    pub regex_cmds: Vec<String>,
    pub default_feature_code: String,
    pub settings_schema: Vec<PluginSettingField>,
    pub has_sidecar: bool,
    pub window_mode: Option<PluginWindowSpec>,
    pub suggested_shortcut: Option<String>,
    pub settings_entry: Option<String>,
    pub bound_shortcut: Option<String>,
    pub features: Vec<InstalledPluginFeatureSummary>,
    pub pages: Vec<InstalledPluginPageSummary>,
}

/// 严格校验插件 ID，防止目录穿越攻击
pub fn validate_plugin_id(id: &str) -> LukitResult<()> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(LukitError::InvalidPluginId(id.to_string()));
    }
    Ok(())
}

/// 声明式懒加载扫描：仅解析 ~/.lukit/plugins/<id>/manifest.json，不加载插件代码
pub fn scan_installed_manifests(paths: &LukitPaths) -> Vec<PluginManifest> {
    let Ok(entries) = fs::read_dir(&paths.plugins_dir) else {
        return Vec::new();
    };

    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("manifest.json");
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<PluginManifest>(&raw) else {
            continue;
        };
        if validate_plugin_id(&manifest.id).is_ok() {
            manifests.push(manifest);
        }
    }

    manifests.sort_by(|a, b| a.name.cmp(&b.name));
    manifests
}

pub fn list_installed_summaries(
    paths: &LukitPaths,
    enabled_ids: &[String],
    plugin_shortcuts: &HashMap<String, String>,
) -> Vec<InstalledPluginSummary> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    scan_installed_manifests(paths)
        .into_iter()
        .map(|m| {
            let enabled = enabled_set.contains(m.id.as_str());
            build_installed_summary(m, enabled, plugin_shortcuts)
        })
        .collect()
}

/// 将插件清单中的资源地址（https/http/data:image/plugin:// 或相对路径）规范化为可加载 URL
pub fn resolve_plugin_asset_url(plugin_id: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("data:image/")
        || lower.starts_with("plugin://")
    {
        Some(trimmed.to_string())
    } else {
        Some(crate::plugin::protocol::build_plugin_entry_url(plugin_id, trimmed))
    }
}

/// 解析已安装插件的图标 URL：优先使用 manifest.icon / iconUrl，若未声明则探测插件目录常见图标文件
pub fn resolve_plugin_icon_url(paths: &LukitPaths, manifest: &PluginManifest) -> Option<String> {
    if let Some(url) = manifest
        .icon
        .as_deref()
        .and_then(|raw| resolve_plugin_asset_url(&manifest.id, raw))
    {
        return Some(url);
    }
    let dir = paths.plugin_dir(&manifest.id);
    for candidate in [
        "icon.svg",
        "icon.png",
        "logo.svg",
        "logo.png",
        "assets/icon.svg",
        "assets/icon.png",
        "assets/logo.svg",
        "assets/logo.png",
    ] {
        if dir.join(candidate).is_file() {
            return Some(crate::plugin::protocol::build_plugin_entry_url(
                &manifest.id,
                candidate,
            ));
        }
    }
    None
}

/// 将单个插件 manifest 转换为 SearchEngine 索引项：
/// - 主入口（features[0]）默认匹配插件名/ID（matchPluginName 默认 true）
/// - 子入口（features[1..]）默认仅使用自身 explain 与 cmds/regexCmds/over/fileCmds/imageCmd 独立匹配（matchPluginName 默认 false）
pub fn build_indexed_items_for_manifest(
    manifest: &PluginManifest,
    resolved_icon: &str,
) -> Vec<IndexedItem> {
    if manifest.features.is_empty() {
        let item = SearchItem {
            id: format!("plugin:{}:default", manifest.id),
            title: manifest.name.clone(),
            subtitle: if manifest.description.is_empty() {
                format!("插件 · v{}", manifest.version)
            } else {
                manifest.description.clone()
            },
            category: ItemCategory::Plugin,
            icon: resolved_icon.to_string(),
            aliases: vec![manifest.id.clone()],
            regex_patterns: Vec::new(),
            over_rules: Vec::new(),
            file_rules: Vec::new(),
            accept_image: false,
            frecency: 40,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        };
        return vec![IndexedItem::from_item(item)];
    }

    let mut indexed = Vec::with_capacity(manifest.features.len());
    for (idx, feature) in manifest.features.iter().enumerate() {
        let is_main = idx == 0;
        let match_plugin_name = feature.match_plugin_name.unwrap_or(is_main);

        let mut aliases: Vec<String> = Vec::new();
        for raw_cmd in &feature.cmds {
            let trimmed = raw_cmd.trim();
            if !trimmed.is_empty() && !aliases.iter().any(|a| a == trimmed) {
                aliases.push(trimmed.to_string());
            }
        }
        if match_plugin_name {
            if !manifest.id.trim().is_empty() && !aliases.iter().any(|a| a == &manifest.id) {
                aliases.push(manifest.id.clone());
            }
            if !manifest.name.trim().is_empty() && !aliases.iter().any(|a| a == &manifest.name) {
                aliases.push(manifest.name.clone());
            }
        }

        let title = if feature.explain.trim().is_empty() {
            if is_main {
                manifest.name.clone()
            } else {
                feature.code.clone()
            }
        } else {
            feature.explain.trim().to_string()
        };

        let item = SearchItem {
            id: format!("plugin:{}:{}", manifest.id, feature.code),
            title,
            subtitle: format!("{} · v{}", manifest.name, manifest.version),
            category: ItemCategory::Plugin,
            icon: resolved_icon.to_string(),
            aliases,
            regex_patterns: feature.regex_cmds.clone(),
            over_rules: feature.over.clone(),
            file_rules: feature.file_cmds.clone(),
            accept_image: feature.image_cmd,
            frecency: 40,
            exec: None,
            args: Vec::new(),
            working_dir: None,
        };
        indexed.push(IndexedItem::from_item(item));
    }

    indexed
}

/// 将已启用插件的 manifest 声明转换为 SearchEngine 索引项
pub fn build_indexed_plugins(
    paths: &LukitPaths,
    enabled_ids: &[String],
) -> Vec<IndexedItem> {
    let enabled_set: HashSet<&str> = enabled_ids.iter().map(String::as_str).collect();
    let mut indexed = Vec::new();

    for manifest in scan_installed_manifests(paths) {
        if !enabled_set.contains(manifest.id.as_str()) {
            continue;
        }

        let resolved_icon = resolve_plugin_icon_url(paths, &manifest)
            .unwrap_or_else(|| "braces".to_string());
        indexed.extend(build_indexed_items_for_manifest(&manifest, &resolved_icon));
    }

    indexed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_plugin_id_blocks_traversal() {
        assert!(validate_plugin_id("json-formatter").is_ok());
        assert!(validate_plugin_id("com.lukit.calc_v2").is_ok());
        assert!(validate_plugin_id("../evil").is_err());
        assert!(validate_plugin_id("a/b").is_err());
        assert!(validate_plugin_id(".hidden").is_err());
        assert!(validate_plugin_id("").is_err());
    }

    #[test]
    fn test_manifest_over_deserialization_variants() {
        // 1. Boolean shorthand
        let f_bool: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": true
        }"#).unwrap();
        assert_eq!(f_bool.over.len(), 1);
        assert_eq!(f_bool.over[0], PluginOverMatchRule::default());

        // 2. Single object with exclude array and length bounds
        let f_obj: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": {
                "minLength": 2,
                "maxLength": 2000,
                "exclude": ["^https?://", "^\\s*[\\{\\[]"],
                "include": "[A-Za-z\\p{Han}]",
                "label": "翻译文本"
            }
        }"#).unwrap();
        assert_eq!(f_obj.over.len(), 1);
        assert_eq!(f_obj.over[0].min_length, Some(2));
        assert_eq!(f_obj.over[0].max_length, Some(2000));
        assert_eq!(f_obj.over[0].exclude.len(), 2);
        assert_eq!(f_obj.over[0].include.len(), 1);
        assert_eq!(f_obj.over[0].label.as_deref(), Some("翻译文本"));

        // 3. Array of rules & over: false
        let f_arr: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": [{ "minLength": 1, "exclude": "^https?://" }, { "minLength": 10 }]
        }"#).unwrap();
        assert_eq!(f_arr.over.len(), 2);
        assert_eq!(f_arr.over[0].exclude, vec!["^https?://"]);

        let f_false: PluginFeature = serde_json::from_str(r#"{
            "code": "tr",
            "explain": "翻译",
            "over": false
        }"#).unwrap();
        assert!(f_false.over.is_empty());
    }

    #[test]
    fn test_sub_feature_independent_matching_rules() {
        use crate::search::engine::{SearchEngine, SearchOptions};

        let manifest: PluginManifest = serde_json::from_str(r#"{
            "id": "calculator",
            "name": "计算器",
            "version": "1.0.0",
            "features": [
                {
                    "code": "calc",
                    "explain": "计算器",
                    "cmds": ["calc", "="],
                    "regexCmds": ["^\\s*\\d+\\s*[+\\-*/]\\s*\\d+\\s*$"]
                },
                {
                    "code": "sum",
                    "explain": "求和",
                    "cmds": ["sum"],
                    "regexCmds": ["^\\s*\\d+(?:\\s*,\\s*\\d+)+\\s*$"]
                },
                {
                    "code": "history",
                    "explain": "计算记录",
                    "cmds": ["hist"],
                    "matchPluginName": true
                }
            ]
        }"#).unwrap();

        let items = build_indexed_items_for_manifest(&manifest, "calculator");
        let mut engine = SearchEngine::from_indexed(items);
        let opts = SearchOptions::default();

        // 输入「计算器」应命中主入口 calc 与显式开启 matchPluginName 的 history，但绝不能命中子入口 sum
        let res_calc: Vec<String> = engine
            .search_with_options("计算器", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert!(res_calc.contains(&"plugin:calculator:calc".to_string()));
        assert!(res_calc.contains(&"plugin:calculator:history".to_string()));
        assert!(!res_calc.contains(&"plugin:calculator:sum".to_string()));

        // 输入「calculator」同样不应命中子入口 sum
        let res_id: Vec<String> = engine
            .search_with_options("calculator", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert!(res_id.contains(&"plugin:calculator:calc".to_string()));
        assert!(!res_id.contains(&"plugin:calculator:sum".to_string()));

        // 输入「求和」或「sum」仅命中子入口 sum
        let res_sum: Vec<String> = engine
            .search_with_options("求和", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_sum, vec!["plugin:calculator:sum".to_string()]);

        // 逗号分隔数字序列仅命中子入口 sum 的正则，不命中主入口 calc
        let res_sum_rx: Vec<String> = engine
            .search_with_options("10, 20, 30", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_sum_rx, vec!["plugin:calculator:sum".to_string()]);

        // 四则运算表达式仅命中主入口 calc 的正则，不命中子入口 sum
        let res_calc_rx: Vec<String> = engine
            .search_with_options("12 + 34", 10, &opts)
            .into_iter()
            .map(|r| r.item.id)
            .collect();
        assert_eq!(res_calc_rx, vec!["plugin:calculator:calc".to_string()]);

        // 校验 InstalledPluginSummary 中的逐入口元数据
        let summary = build_installed_summary(manifest, true, &HashMap::new());
        assert_eq!(summary.features.len(), 3);
        assert!(summary.features[0].is_main);
        assert!(summary.features[0].match_plugin_name);
        assert!(!summary.features[1].is_main);
        assert!(!summary.features[1].match_plugin_name);
        assert!(!summary.features[2].is_main);
        assert!(summary.features[2].match_plugin_name);
    }
}
