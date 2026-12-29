import type { LukitConfig, SyncProtocol } from "../../types/config";

export type SettingsSection =
  | "appearance"
  | "behavior"
  | "runtimes"
  | "sync"
  | "config"
  | "fileAssociations"
  | "shortcuts"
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

export const KEYWORD_ROUTES: Array<{ section: SettingsSection; keywords: string[] }> = [
  {
    section: "fileAssociations",
    keywords: ["文件关联", "默认打开", "默认应用", "打开方式", "扩展名", "仲裁", "file association"],
  },
  {
    section: "appearance",
    keywords: [
      "常规",
      "开机",
      "自启",
      "自启动",
      "启动",
      "autostart",
      "startup",
      "外观",
      "材质",
      "主题",
      "深色",
      "浅色",
      "色彩",
      "mica",
      "acrylic",
      "亚克力",
      "柔雾",
      "冰霜",
      "失焦",
      "隐藏",
      "dark",
      "light",
    ],
  },
  {
    section: "behavior",
    keywords: [
      "导入",
      "快捷方式",
      "自定义应用",
      "本地应用",
      "正则",
      "regex",
      "匹配规则",
      "最近",
      "上限",
      "检索",
      "拼音",
      "正则",
      "扫描",
      "索引",
      "uwp",
      "recent",
      "pinyin",
      "regex",
      "scan",
    ],
  },
  {
    section: "runtimes",
    keywords: [
      "运行时",
      "模型",
      "runtime",
      "model",
      "sidecar",
      "自动下载",
      "插件依赖",
      "ocr",
      "文字识别",
      "识别",
      "rapidocr",
      "pp-ocr",
      "tts",
      "stt",
      "asr",
      "llm",
      "embedding",
      "空闲",
      "超时",
      "sha256",
    ],
  },
  {
    section: "sync",
    keywords: [
      "同步",
      "webdav",
      "git",
      "s3",
      "云",
      "加密",
      "解密",
      "密钥",
      "隐私",
      "aes",
      "定时",
      "自动同步",
      "频率",
      "interval",
      "sync",
      "crypto",
    ],
  },
  {
    section: "config",
    keywords: ["配置", "本地", "json", "路径", "目录", "数据", "config"],
  },
  {
    section: "shortcuts",
    keywords: [
      "快捷",
      "按键",
      "热键",
      "hotkey",
      "shortcut",
      "alt",
      "esc",
      "backspace",
      "网格",
    ],
  },
  {
    section: "about",
    keywords: [
      "关于",
      "about",
      "版本",
      "version",
      "更新",
      "update",
      "github",
      "仓库",
      "开源",
      "反馈",
      "issue",
      "release",
    ],
  },
];

export const PROTOCOL_META: Record<
  SyncProtocol,
  { name: string; statusText: string; nativeReady: boolean }
> = {
  webdav: {
    name: "WebDAV",
    statusText: "原生直连",
    nativeReady: true,
  },
  git: {
    name: "Git 仓库",
    statusText: "仅保存配置",
    nativeReady: false,
  },
  s3: {
    name: "S3 对象存储",
    statusText: "仅保存配置",
    nativeReady: false,
  },
};

export function formatTimestamp(unixSecs: number | null): string {
  if (!unixSecs) return "未同步";
  try {
    return `最近同步：${new Date(unixSecs * 1000).toLocaleString()}`;
  } catch {
    return "最近同步：已完成";
  }
}
