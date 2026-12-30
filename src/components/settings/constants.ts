import type { LukitConfig, SyncProtocol } from "../../types/config";

export type SettingsSection =
  | "appearance"
  | "behavior"
  | "shortcuts"
  | "sync"
  | "runtimes"
  | "fileAssociations"
  | "about";

export interface SettingsViewProps {
  config: LukitConfig;
  appCount: number;
  dataRoot: string;
  filterQuery: string;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
  onApplyRemoteConfig: (synced: LukitConfig) => void;
  onRescanned: (count: number) => void;
}

export interface SettingsSearchEntry {
  id: string;
  section: SettingsSection;
  sectionLabel: string;
  title: string;
  description: string;
  keywords: string[];
}

export const SETTINGS_SEARCH_INDEX: SettingsSearchEntry[] = [
  // 常规与外观
  {
    id: "appearance-theme",
    section: "appearance",
    sectionLabel: "常规与外观",
    title: "色彩模式（深色 / 浅色 / 跟随系统）",
    description: "切换深色柔雾、浅色冰霜或跟随系统外观",
    keywords: ["主题", "深色", "浅色", "色彩", "theme", "dark", "light", "system", "外观"],
  },
  {
    id: "appearance-material",
    section: "appearance",
    sectionLabel: "常规与外观",
    title: "窗口表面材质",
    description: "切换 Mica 柔雾或 Acrylic 半透明磨砂材质",
    keywords: ["材质", "mica", "acrylic", "亚克力", "云母", "柔雾", "磨砂"],
  },
  {
    id: "appearance-autostart",
    section: "appearance",
    sectionLabel: "常规与外观",
    title: "开机自动启动",
    description: "登录系统后在后台静默启动 Lukit",
    keywords: ["开机", "自启", "自启动", "启动", "autostart", "startup", "launch"],
  },
  {
    id: "appearance-blur",
    section: "appearance",
    sectionLabel: "常规与外观",
    title: "失焦时自动隐藏与视图保留时长",
    description: "切换窗口自动隐藏，并控制隐藏后插件/设置视图的保留时间",
    keywords: ["失焦", "隐藏", "blur", "视图", "保留", "retention", "超时"],
  },
  {
    id: "appearance-autoupdate",
    section: "appearance",
    sectionLabel: "常规与外观",
    title: "插件自动更新",
    description: "发现商店新版本时自动在后台静默升级插件",
    keywords: ["插件", "自动更新", "更新", "update", "autoupdate"],
  },
  // 检索与索引
  {
    id: "behavior-search",
    section: "behavior",
    sectionLabel: "检索与索引",
    title: "搜索排序与拼音检索",
    description: "中文全拼与首字母、智能常用排序、应用结果优先与剪贴板自动带入",
    keywords: ["拼音", "pinyin", "搜索", "检索", "排序", "常用", "frecency", "应用优先", "剪贴板", "clipboard"],
  },
  {
    id: "behavior-regex",
    section: "behavior",
    sectionLabel: "检索与索引",
    title: "智能正则识别与自定义规则",
    description: "自动识别 JSON/色值/算式并管理自定义正则表达式规则",
    keywords: ["正则", "regex", "匹配", "规则", "自动识别"],
  },
  {
    id: "behavior-apps",
    section: "behavior",
    sectionLabel: "检索与索引",
    title: "本地应用索引与手动导入",
    description: "重新扫描系统/UWP 应用，或导入 .lnk/.exe/脚本快捷方式",
    keywords: ["扫描", "索引", "应用", "uwp", "导入", "快捷方式", "exe", "lnk", "scan"],
  },
  // 快捷键
  {
    id: "shortcuts-main",
    section: "shortcuts",
    sectionLabel: "快捷键",
    title: "唤起 / 隐藏主搜索框快捷键",
    description: "自定义或恢复全局唤起热键",
    keywords: ["快捷键", "热键", "hotkey", "shortcut", "alt", "space", "唤起"],
  },
  {
    id: "shortcuts-plugins",
    section: "shortcuts",
    sectionLabel: "快捷键",
    title: "插件快捷键管理",
    description: "为已安装插件的主界面或独立窗口绑定全局快捷键",
    keywords: ["插件快捷键", "绑定", "独立窗口", "plugin shortcut"],
  },
  // 云同步与安全
  {
    id: "sync-connection",
    section: "sync",
    sectionLabel: "云同步与安全",
    title: "云同步协议配置与测试连接",
    description: "配置 WebDAV / Git / S3 连接参数、测试连通性并执行同步",
    keywords: ["云同步", "同步", "webdav", "git", "s3", "测试连接", "连接", "坚果云", "sync", "test"],
  },
  {
    id: "sync-schedule",
    section: "sync",
    sectionLabel: "云同步与安全",
    title: "定时自动同步",
    description: "按设定间隔在后台自动执行双向合并同步",
    keywords: ["定时", "自动同步", "频率", "interval", "schedule"],
  },
  {
    id: "sync-security",
    section: "sync",
    sectionLabel: "云同步与安全",
    title: "端到端加密主密钥与远端路径",
    description: "配置 AES-256-GCM 主密钥、同步目录、配额与手动推拉覆盖",
    keywords: ["加密", "密钥", "主密钥", "aes", "gcm", "覆盖", "拉取", "推送", "目录", "配额", "crypto"],
  },
  // 本地运行时
  {
    id: "runtimes-ocr",
    section: "runtimes",
    sectionLabel: "本地运行时",
    title: "本地运行时与 OCR 引擎",
    description: "管理共享离线运行时、OCR 模型、GPU 加速与空闲内存回收",
    keywords: ["运行时", "模型", "runtime", "model", "sidecar", "ocr", "rapidocr", "文字识别", "gpu", "directml", "自动下载"],
  },
  // 文件关联
  {
    id: "file-associations",
    section: "fileAssociations",
    sectionLabel: "文件关联",
    title: "文件扩展名关联与冲突仲裁",
    description: "管理插件声明的扩展名默认打开方式并同步至系统注册表",
    keywords: ["文件关联", "扩展名", "默认应用", "打开方式", "冲突", "仲裁", "file association"],
  },
  // 关于与数据
  {
    id: "about-version",
    section: "about",
    sectionLabel: "关于与数据",
    title: "版本信息与检查更新",
    description: "查看当前版本号、检查 GitHub Release 新版本与反馈问题",
    keywords: ["关于", "版本", "检查更新", "github", "release", "issue", "about", "version"],
  },
  {
    id: "about-config",
    section: "about",
    sectionLabel: "关于与数据",
    title: "本地数据目录与配置 JSON",
    description: "打开 ~/.lukit 数据目录，查看或复制脱敏后的 config.json",
    keywords: ["本地配置", "配置", "json", "目录", "数据目录", "路径", "config"],
  },
];

export const PROTOCOL_META: Record<
  SyncProtocol,
  { name: string; statusText: string; nativeReady: boolean }
> = {
  webdav: {
    name: "WebDAV",
    statusText: "双向合并同步 + 连通性检测",
    nativeReady: true,
  },
  git: {
    name: "Git 仓库",
    statusText: "支持测试连接 · 同步引擎规划中",
    nativeReady: false,
  },
  s3: {
    name: "S3 对象存储",
    statusText: "支持测试连接 · 同步引擎规划中",
    nativeReady: false,
  },
};

export function formatTimestamp(unixSecs: number | null): string {
  if (!unixSecs) return "尚未同步";
  try {
    const d = new Date(unixSecs * 1000);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `最近同步 ${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  } catch {
    return "最近同步：已完成";
  }
}
