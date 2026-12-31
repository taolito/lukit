use std::collections::HashMap;

use serde::{Deserialize, Serialize};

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

/// 无头功能直执行声明（entryMode="headless" 时跳过 WebView/iframe，直接执行一次性 Sidecar RPC 并可选复制结果）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHeadlessActionSpec {
    /// 目标 Sidecar JSON-RPC 方法名
    pub sidecar_method: String,
    /// 透传给 Sidecar 的静态参数对象
    #[serde(default)]
    pub params: serde_json::Value,
    /// 可选：从返回结果中提取指定字段（传 "." 表示根字符串）写入系统剪贴板
    #[serde(default)]
    pub copy_field: Option<String>,
}

/// 0-WebView 插件自定义搜索行内预览声明（Kind A 本地索引 / Kind B 无头 Sidecar 实时求值）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInlineProviderSpec {
    /// "index" | "sidecar"
    pub kind: String,
    /// kind="sidecar" 时的 JSON-RPC 方法名
    #[serde(default)]
    pub sidecar_method: Option<String>,
    /// 触发门控："regex" | "prefix" | "over"（缺省时有 regexCmds 用 regex，否则用 prefix）
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub min_query_len: Option<usize>,
    #[serde(default)]
    pub debounce_ms: Option<u64>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_items: Option<usize>,
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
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
    /// 入口承载模式："inline"（默认内嵌）| "window"（直开独立窗口）| "headless"（0-WebView 无头直执行）
    #[serde(default)]
    pub entry_mode: Option<String>,
    /// 关联的声明式独立窗口页面 ID（对应 manifest.pages 中 kind="window" 的条目）
    #[serde(default)]
    pub window_page_id: Option<String>,
    /// 无头动作声明（配合 entryMode="headless" 使用）
    #[serde(default)]
    pub headless_action: Option<PluginHeadlessActionSpec>,
    /// 0-WebView 搜索行内预览提供器声明
    #[serde(default)]
    pub inline_provider: Option<PluginInlineProviderSpec>,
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
    /// 失焦自动隐藏或关闭（默认 false；进入系统任务栏的窗口 skipTaskbar: false 时固定不生效，需按 Esc 或显式关闭）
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
    /// 是否隐藏任务栏图标（默认 true；插件须显式声明 skipTaskbar: false 方可进入系统任务栏）
    #[serde(default)]
    pub skip_taskbar: Option<bool>,
    /// 任务栏分组策略（仅当显式声明 skipTaskbar: false 时生效）：
    /// - 省略 / "plugin"（默认）：按插件独立分组（与 Lukit 宿主及其他插件隔离）
    /// - "window" / "isolated"：每个独立窗口各自拥有独立任务栏图标，不合并分组
    /// - "host"：显式并入 Lukit 宿主任务栏分组
    /// - 自定义非空标识（如 "editor" / "viewer"）：按插件内自定义分组聚合
    #[serde(default)]
    pub taskbar_group: Option<String>,
    /// 任务栏与窗口自定义图标（插件包内相对路径，支持 .png / .ico；省略时自动回退至 manifest.icon 或插件目录默认图标）
    #[serde(default)]
    pub taskbar_icon: Option<String>,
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
            taskbar_group: None,
            taskbar_icon: None,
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
    /// 可选：显式声明插件依赖的宿主本地运行时能力列表（如 ["ocr"]、["tts"]、["stt"]）
    #[serde(default)]
    pub runtimes: Vec<String>,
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
    pub entry_mode: Option<String>,
    #[serde(default)]
    pub window_page_id: Option<String>,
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
    /// 插件内嵌生命周期策略："warm"（默认，短时 LRU 保活且隐藏闲置超时后自动卸载）| "ephemeral"（用完即走，退出即卸载 iframe）
    #[serde(default)]
    pub lifecycle: Option<String>,
    /// 插件声明要求的最低 Lukit 宿主版本号（如 "0.2.56"，供商店兼容性提示与安装校验）
    #[serde(default)]
    pub min_host_version: Option<String>,
    /// 可选：声明插件可接管的系统文件关联（支持外部双击/“打开方式”直达独立窗口）
    #[serde(default)]
    pub file_associations: Vec<PluginFileAssociation>,
}

/// 规范化插件内嵌生命周期策略（默认 "warm"）
pub fn normalize_plugin_lifecycle(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("ephemeral") | Some("oneshot") | Some("disposable") => "ephemeral",
        _ => "warm",
    }
}

/// 插件声明的系统文件关联条目（可用于 Windows HKCU 默认打开方式注册）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginFileAssociation {
    /// 支持的扩展名列表（不带前导点，例如 ["png", "jpg", "webp"]）
    #[serde(default)]
    pub extensions: Vec<String>,
    /// 面向系统“打开方式”展示的名称
    #[serde(default)]
    pub label: Option<String>,
    /// 可选 MIME 类型列表
    #[serde(default)]
    pub mime_types: Vec<String>,
    /// 打开时路由到的 feature code
    #[serde(default)]
    pub feature_code: Option<String>,
    /// 打开时拉起的声明式独立窗口 ID
    #[serde(default)]
    pub window_id: Option<String>,
    /// 多个插件声明相同扩展名时是否优先作为默认处理器
    #[serde(default)]
    pub default_handler: bool,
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
    pub entry_mode: Option<String>,
    #[serde(default)]
    pub window_page_id: Option<String>,
    #[serde(default)]
    pub suggested_shortcut: Option<String>,
    #[serde(default)]
    pub bound_shortcut: Option<String>,
}

/// 规范化快捷键打开目标模式："window"（独立窗口）| "main"（主页面）| None（按插件默认策略）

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_host_version: Option<String>,
}
