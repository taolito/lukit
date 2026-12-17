import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Copy,
  FileJson,
  Keyboard,
  Monitor,
  Moon,
  Palette,
  RefreshCw,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import type { LukitConfig, MaterialMode, ThemeMode } from "../types/config";

type SettingsSection = "appearance" | "behavior" | "config" | "shortcuts";

interface SettingsViewProps {
  config: LukitConfig;
  appCount: number;
  dataRoot: string;
  filterQuery: string;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
  onRescanned: (count: number) => void;
}

const DEFAULT_STORE_URL =
  "https://raw.githubusercontent.com/taolito/lukit-store/main/store.json";

const KEYWORD_ROUTES: Array<{ section: SettingsSection; keywords: string[] }> = [
  {
    section: "appearance",
    keywords: ["外观", "材质", "主题", "深色", "浅色", "mica", "acrylic", "亚克力", "柔雾", "dark", "light"],
  },
  {
    section: "behavior",
    keywords: ["最近", "数量", "启动", "检索", "拼音", "扫描", "失焦", "隐藏", "recent", "pinyin", "scan"],
  },
  {
    section: "config",
    keywords: ["配置", "本地", "json", "路径", "数据", "商店", "store", "config"],
  },
  {
    section: "shortcuts",
    keywords: ["快捷", "按键", "热键", "hotkey", "shortcut", "alt", "esc", "backspace"],
  },
];

export const SettingsView: React.FC<SettingsViewProps> = ({
  config,
  appCount,
  dataRoot,
  filterQuery,
  onUpdateConfig,
  onRescanned,
}) => {
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [rescanning, setRescanning] = useState(false);
  const [copied, setCopied] = useState(false);

  // 顶部输入框在设置模式下输入关键字时，自动切换至对应左侧导航分区
  useEffect(() => {
    const q = filterQuery.trim().toLowerCase();
    if (!q) return;
    for (const route of KEYWORD_ROUTES) {
      if (route.keywords.some((kw) => q.includes(kw) || kw.includes(q))) {
        setSection(route.section);
        break;
      }
    }
  }, [filterQuery]);

  const configJsonText = useMemo(
    () => JSON.stringify(config, null, 2),
    [config]
  );

  const handleThemeChange = (theme: ThemeMode) => {
    onUpdateConfig({ ...config, theme });
  };

  const handleMaterialChange = (material: MaterialMode) => {
    onUpdateConfig({ ...config, material });
  };

  const handleMaxRecentChange = (maxRecentItems: number) => {
    onUpdateConfig({ ...config, maxRecentItems });
  };

  const handleTogglePinyin = () => {
    onUpdateConfig({
      ...config,
      search: { ...config.search, pinyin: !config.search.pinyin },
    });
  };

  const handleToggleHideOnBlur = () => {
    onUpdateConfig({
      ...config,
      window: { ...config.window, hideOnBlur: !config.window.hideOnBlur },
    });
  };

  const handleRescan = async () => {
    setRescanning(true);
    try {
      const count = await invoke<number>("rescan_apps");
      onRescanned(count);
    } finally {
      setRescanning(false);
    }
  };

  const handleCopyConfig = async () => {
    try {
      await navigator.clipboard.writeText(configJsonText);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <div className="settings-nav-layout">
      <aside className="settings-sidebar" aria-label="设置导航">
        <div className="nav-group">
          <div className="nav-group-label">常规</div>
          <button
            type="button"
            className={`nav-item ${section === "appearance" ? "is-active" : ""}`}
            onClick={() => setSection("appearance")}
          >
            <Palette size={15} />
            <span>外观与材质</span>
          </button>
          <button
            type="button"
            className={`nav-item ${section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>启动与检索</span>
          </button>
        </div>

        <div className="nav-group">
          <div className="nav-group-label">系统与数据</div>
          <button
            type="button"
            className={`nav-item ${section === "config" ? "is-active" : ""}`}
            onClick={() => setSection("config")}
          >
            <FileJson size={15} />
            <span>本地配置</span>
          </button>
          <button
            type="button"
            className={`nav-item ${section === "shortcuts" ? "is-active" : ""}`}
            onClick={() => setSection("shortcuts")}
          >
            <Keyboard size={15} />
            <span>快捷键</span>
          </button>
        </div>
      </aside>

      <section className="settings-content">
        {section === "appearance" && (
          <>
            <div className="settings-pane-title">外观与材质</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">色彩模式</div>
                  <div className="fluent-row-desc">
                    深色柔雾与浅色冰霜两种 Fluent 2 配色
                  </div>
                </div>
                <div className="segmented-group">
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "dark" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("dark")}
                  >
                    <Moon size={12} />
                    <span>深色</span>
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "light" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("light")}
                  >
                    <Sun size={12} />
                    <span>浅色</span>
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "system" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("system")}
                  >
                    <Monitor size={12} />
                    <span>跟随系统</span>
                  </button>
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">窗口材质</div>
                  <div className="fluent-row-desc">
                    Mica 高不透明柔雾（默认）或 Acrylic 亚克力通透模糊
                  </div>
                </div>
                <div className="segmented-group">
                  <button
                    type="button"
                    className={`segmented-btn ${config.material === "mica" ? "is-active" : ""}`}
                    onClick={() => handleMaterialChange("mica")}
                  >
                    Mica 柔雾
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.material === "acrylic" ? "is-active" : ""}`}
                    onClick={() => handleMaterialChange("acrylic")}
                  >
                    Acrylic 亚克力
                  </button>
                </div>
              </div>
            </div>
          </>
        )}

        {section === "behavior" && (
          <>
            <div className="settings-pane-title">启动与检索</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">最近打开显示上限</div>
                  <div className="fluent-row-desc">
                    控制空输入状态下「最近打开」展示的快捷条目数量，调整后立即生效
                  </div>
                </div>
                <div className="segmented-group">
                  {[5, 8, 10].map((num) => (
                    <button
                      key={num}
                      type="button"
                      className={`segmented-btn ${
                        config.maxRecentItems === num ? "is-active" : ""
                      }`}
                      onClick={() => handleMaxRecentChange(num)}
                    >
                      {num}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">拼音与首字母模糊匹配</div>
                  <div className="fluent-row-desc">
                    支持中文全拼与拼音首字母快速检索本地应用与插件
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={config.search.pinyin}
                  className={`fluent-switch ${config.search.pinyin ? "is-on" : ""}`}
                  onClick={handleTogglePinyin}
                />
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">失焦自动隐藏</div>
                  <div className="fluent-row-desc">
                    点击窗口外部区域时自动隐藏启动器
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={config.window.hideOnBlur}
                  className={`fluent-switch ${
                    config.window.hideOnBlur ? "is-on" : ""
                  }`}
                  onClick={handleToggleHideOnBlur}
                />
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">本地应用索引</div>
                  <div className="fluent-row-desc">
                    当前已索引 {appCount} 个本地应用（检索结果严格优先展示本地应用）
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={handleRescan}
                  disabled={rescanning}
                >
                  <RefreshCw size={13} className={rescanning ? "spin" : ""} />
                  <span>{rescanning ? "扫描中..." : "重新扫描"}</span>
                </button>
              </div>
            </div>
          </>
        )}

        {section === "config" && (
          <>
            <div className="settings-pane-title">本地配置</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">配置文件实时预览</div>
                  <div className="fluent-row-desc">
                    {dataRoot}/config.json
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleCopyConfig}
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{copied ? "已复制" : "复制配置"}</span>
                </button>
              </div>
              <pre className="config-preview">{configJsonText}</pre>
            </div>

            <div className="fluent-card">
              <div className="fluent-row-info">
                <div className="fluent-row-title">默认插件商店源</div>
                <div className="mono-url" style={{ marginTop: 4 }}>
                  {DEFAULT_STORE_URL}
                </div>
              </div>
            </div>
          </>
        )}

        {section === "shortcuts" && (
          <>
            <div className="settings-pane-title">快捷键</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">全局唤起 / 隐藏</div>
                  <div className="fluent-row-desc">
                    在当前鼠标所在屏幕中间靠上位置唤起 Lukit
                  </div>
                </div>
                <span className="kbd-chip">{config.shortcut || "Alt + Space"}</span>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">退出插件 / 清空输入 / 隐藏</div>
                  <div className="fluent-row-desc">
                    插件模式下输入框为空时按 Backspace 亦可快速退出插件
                  </div>
                </div>
                <span className="kbd-chip">Esc / Backspace</span>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">网格移动与执行</div>
                  <div className="fluent-row-desc">
                    在 6 列紧凑网格中快速移动焦点并启动目标应用或插件
                  </div>
                </div>
                <span className="kbd-chip">← ↑ ↓ → / Enter</span>
              </div>
            </div>
          </>
        )}
      </section>
    </div>
  );
};
