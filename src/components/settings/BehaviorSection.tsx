import React from "react";
import {
  AppWindow,
  ClipboardPaste,
  FolderOpen,
  HardDrive,
  Languages,
  Plus,
  RefreshCw,
  Save,
  Sparkles,
  TrendingUp,
  X,
} from "lucide-react";
import type {
  CustomAppEntry,
  CustomRegexRule,
  LukitConfig,
  RegexValidationResult,
} from "../../types/config";
import type { SectionFeedback } from "../../hooks/useSettingsController";
import {
  InlineBanner,
  SearchableComboBox,
  SegmentedControl,
  SettingsExpander,
  SettingsGroup,
  SettingsRow,
  WinToggleSwitch,
} from "./FluentControls";

export interface BehaviorSectionProps {
  config: LukitConfig;
  appCount: number;
  rescanning: boolean;
  rescanDone?: boolean;
  pickingAppFile: boolean;
  feedback: SectionFeedback | null;
  onDismissFeedback: () => void;
  showAddRegexForm: boolean;
  setShowAddRegexForm: React.Dispatch<React.SetStateAction<boolean>>;
  regexTargetId: string;
  setRegexTargetId: React.Dispatch<React.SetStateAction<string>>;
  regexPattern: string;
  setRegexPattern: React.Dispatch<React.SetStateAction<string>>;
  regexNote: string;
  setRegexNote: React.Dispatch<React.SetStateAction<string>>;
  regexSample: string;
  setRegexSample: React.Dispatch<React.SetStateAction<string>>;
  regexValidation: RegexValidationResult | null;
  targetOptions: Array<{
    value: string;
    label: string;
    badge?: string;
    subtitle?: string;
  }>;
  handlePinyinChange: (pinyin: boolean) => void;
  handleFrecencyChange: (frecency: boolean) => void;
  handleAppsFirstChange: (appsFirst: boolean) => void;
  handleClipboardAutoFillChange: (seconds: number) => void;
  handleRegexMatchChange: (regexMatch: boolean) => void;
  handleRescan: () => Promise<void>;
  handlePickLocalApp: () => Promise<void>;
  handleDeleteCustomApp: (entry: CustomAppEntry) => Promise<void>;
  handleSaveRegexRule: () => Promise<void>;
  handleToggleRegexRule: (ruleId: string, enabled: boolean) => Promise<void>;
  handleDeleteRegexRule: (rule: CustomRegexRule) => Promise<void>;
}

const CLIPBOARD_AUTOFILL_OPTIONS = [
  { value: 0, label: "关闭" },
  { value: 10, label: "10 秒" },
  { value: 30, label: "30 秒" },
  { value: 60, label: "60 秒" },
];

export const BehaviorSection: React.FC<BehaviorSectionProps> = ({
  config,
  appCount,
  rescanning,
  rescanDone = false,
  pickingAppFile,
  feedback,
  onDismissFeedback,
  showAddRegexForm,
  setShowAddRegexForm,
  regexTargetId,
  setRegexTargetId,
  regexPattern,
  setRegexPattern,
  regexNote,
  setRegexNote,
  regexSample,
  setRegexSample,
  regexValidation,
  targetOptions,
  handlePinyinChange,
  handleFrecencyChange,
  handleAppsFirstChange,
  handleClipboardAutoFillChange,
  handleRegexMatchChange,
  handleRescan,
  handlePickLocalApp,
  handleDeleteCustomApp,
  handleSaveRegexRule,
  handleToggleRegexRule,
  handleDeleteRegexRule,
}) => {
  const regexEnabled = config.search.regexMatch ?? true;
  const clipSec = config.search.clipboardAutoFillSeconds ?? 10;
  const matchedClipSec = CLIPBOARD_AUTOFILL_OPTIONS.some((o) => o.value === clipSec)
    ? clipSec
    : 10;
  const customApps = config.customApps ?? [];
  const customRegexRules = config.customRegexRules ?? [];

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">检索与索引</h2>
          <p className="win-pane-subtitle">
            管理搜索排序权重、智能正则识别与本地应用索引
          </p>
        </div>
      </header>

      {feedback && (
        <InlineBanner
          tone={feedback.tone}
          message={feedback.message}
          detail={feedback.detail}
          onDismiss={onDismissFeedback}
        />
      )}

      <SettingsGroup title="搜索与排序" settingId="behavior-search">
        <SettingsRow
          icon={<Languages size={15} />}
          title="中文全拼与首字母检索"
          description="支持拼音与首字母快速定位应用和插件，如 wx → 微信"
          action={
            <WinToggleSwitch
              checked={config.search.pinyin}
              onChange={handlePinyinChange}
              ariaLabel="中文全拼与首字母检索"
            />
          }
        />
        <SettingsRow
          icon={<TrendingUp size={15} />}
          title="常用频率优先（Frecency）"
          description="结合近期使用频次动态提升高频项排名"
          action={
            <WinToggleSwitch
              checked={config.search.frecency ?? true}
              onChange={handleFrecencyChange}
              ariaLabel="常用频率优先"
            />
          }
        />
        <SettingsRow
          icon={<AppWindow size={15} />}
          title="应用结果优先展示"
          description="匹配度相近时将本地桌面应用排在插件指令之前"
          action={
            <WinToggleSwitch
              checked={config.search.appsFirst ?? true}
              onChange={handleAppsFirstChange}
              ariaLabel="应用结果优先展示"
            />
          }
        />
        <SettingsRow
          icon={<ClipboardPaste size={15} />}
          title="剪贴板自动带入时限"
          description="唤起启动器时自动关联最近复制的文本/图片/文件，匹配对应插件"
          action={
            <SegmentedControl<number>
              value={matchedClipSec}
              onChange={handleClipboardAutoFillChange}
              options={CLIPBOARD_AUTOFILL_OPTIONS}
            />
          }
        />
      </SettingsGroup>

      {/* 父子层级：开启正则自动识别后，下方直接作为子项展示自定义正则规则 */}
      <SettingsExpander
        settingId="behavior-regex"
        icon={<Sparkles size={15} />}
        title="智能正则识别"
        description="自动识别算式、JSON、时间戳、色值等内容，并支持自定义正则直达规则"
        badge={
          customRegexRules.length > 0 ? (
            <span className="win-tag-pill">{customRegexRules.length} 条自定义</span>
          ) : undefined
        }
        expanded={regexEnabled}
        action={
          <WinToggleSwitch
            checked={regexEnabled}
            onChange={handleRegexMatchChange}
            ariaLabel="智能正则识别"
          />
        }
      >
        <div className="win-sub-toolbar">
          <div className="win-sub-toolbar-text">
            <span className="win-sub-toolbar-title">自定义匹配正则</span>
            <span className="win-sub-toolbar-desc">
              命中文本时自动置顶推荐绑定的应用或插件
            </span>
          </div>
          <button
            type="button"
            className={showAddRegexForm ? "win-btn-secondary" : "win-btn-primary"}
            onClick={() => setShowAddRegexForm((v) => !v)}
          >
            <Plus size={13} />
            <span>{showAddRegexForm ? "收起表单" : "新增正则"}</span>
          </button>
        </div>

        {showAddRegexForm && (
          <div className="win-custom-form">
            <div className="win-field">
              <span className="win-field-label">绑定目标（应用 / 插件）</span>
              <SearchableComboBox
                options={targetOptions}
                value={regexTargetId}
                onChange={setRegexTargetId}
                placeholder="请选择要绑定的应用或插件..."
                searchPlaceholder="输入名称或路径筛选..."
                emptyText="未找到匹配的应用或插件"
              />
            </div>
            <div className="win-custom-form-grid">
              <label className="win-field">
                <span className="win-field-label">正则表达式（Rust regex）</span>
                <input
                  className="win-input win-input-mono"
                  placeholder="例如：^[A-Z]{2,}-\d+$"
                  value={regexPattern}
                  onChange={(e) => setRegexPattern(e.target.value)}
                />
              </label>
              <label className="win-field">
                <span className="win-field-label">备注说明（可选）</span>
                <input
                  className="win-input"
                  placeholder="例如：工单号 / 链接 / 色值"
                  value={regexNote}
                  onChange={(e) => setRegexNote(e.target.value)}
                />
              </label>
            </div>
            <label className="win-field">
              <span className="win-field-label">实时测试文本（可选）</span>
              <input
                className="win-input"
                placeholder="输入一段示例文本验证是否命中..."
                value={regexSample}
                onChange={(e) => setRegexSample(e.target.value)}
              />
            </label>
            {regexValidation && (
              <div
                className={`win-regex-test-status ${
                  !regexValidation.valid
                    ? "is-error"
                    : regexValidation.matched === true
                      ? "is-match"
                      : "is-neutral"
                }`}
              >
                {!regexValidation.valid
                  ? regexValidation.error
                  : regexValidation.matched === true
                    ? "正则有效 · 示例文本已命中"
                    : regexValidation.matched === false
                      ? "正则有效 · 示例文本未命中"
                      : "正则语法校验通过"}
              </div>
            )}
            <div className="win-custom-form-actions">
              <button
                type="button"
                className="win-btn-secondary"
                onClick={() => setShowAddRegexForm(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="win-btn-primary"
                onClick={() => void handleSaveRegexRule()}
              >
                <Save size={13} />
                <span>保存规则</span>
              </button>
            </div>
          </div>
        )}

        {customRegexRules.length === 0 ? (
          <div className="win-plugin-shortcuts-empty">
            暂无自定义正则规则，点击右上角「新增正则」按需添加。
          </div>
        ) : (
          <div className="win-plugin-shortcuts-list">
            {customRegexRules.map((rule) => (
              <div key={rule.id} className="win-custom-row">
                <div className="win-custom-row-main">
                  <div className="win-custom-row-title-line">
                    <span className="win-tag-pill">
                      {rule.targetCategory === "plugin" ? "插件" : "应用"}
                    </span>
                    <span className="win-custom-row-title">
                      {rule.targetLabel || rule.targetId}
                    </span>
                    <code className="win-regex-pill">{rule.pattern}</code>
                  </div>
                  {rule.note && (
                    <div className="win-custom-row-sub">{rule.note}</div>
                  )}
                </div>
                <div className="win-custom-row-actions">
                  <WinToggleSwitch
                    checked={rule.enabled}
                    onChange={(checked) =>
                      void handleToggleRegexRule(rule.id, checked)
                    }
                    ariaLabel={`启用 ${rule.targetLabel} 正则规则`}
                  />
                  <button
                    type="button"
                    className="win-icon-btn-subtle"
                    title="删除此正则规则"
                    onClick={() => void handleDeleteRegexRule(rule)}
                  >
                    <X size={14} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </SettingsExpander>

      <SettingsGroup title="本地应用索引" settingId="behavior-apps">
        <SettingsRow
          icon={<HardDrive size={15} />}
          title="系统应用与 UWP 索引"
          description={`已索引 ${appCount} 个本地应用（含系统快捷方式、UWP 与手动导入项）`}
          action={
            <button
              type="button"
              className="win-btn-secondary"
              disabled={rescanning}
              onClick={() => void handleRescan()}
            >
              <RefreshCw
                size={13}
                className={rescanning ? "win-spin" : ""}
              />
              <span>
                {rescanning ? "扫描中..." : rescanDone ? "已更新 ✓" : "重新扫描"}
              </span>
            </button>
          }
        />

        <SettingsRow
          icon={<FolderOpen size={15} />}
          title="手动导入快捷方式与应用"
          description="导入 .lnk / .exe / 绿色软件或脚本，立即加入搜索索引"
          badge={
            customApps.length > 0 ? (
              <span className="win-tag-pill">{customApps.length} 项</span>
            ) : undefined
          }
          action={
            <button
              type="button"
              className="win-btn-primary"
              disabled={pickingAppFile}
              onClick={() => void handlePickLocalApp()}
            >
              <FolderOpen size={13} />
              <span>{pickingAppFile ? "选择中..." : "导入文件"}</span>
            </button>
          }
        >
          {customApps.length > 0 && (
            <div className="win-plugin-shortcuts-list">
              {customApps.map((entry) => (
                <div key={entry.id} className="win-custom-row">
                  <div className="win-custom-row-main">
                    <div className="win-custom-row-title-line">
                      <span className="win-custom-row-title">{entry.name}</span>
                      {entry.aliases.map((al) => (
                        <span key={al} className="win-tag-pill">
                          {al}
                        </span>
                      ))}
                    </div>
                    <div className="win-custom-row-sub" title={entry.exec}>
                      {entry.exec}
                    </div>
                  </div>
                  <button
                    type="button"
                    className="win-icon-btn-subtle"
                    title="移除此导入项"
                    onClick={() => void handleDeleteCustomApp(entry)}
                  >
                    <X size={14} />
                  </button>
                </div>
              ))}
            </div>
          )}
        </SettingsRow>
      </SettingsGroup>
    </>
  );
};
