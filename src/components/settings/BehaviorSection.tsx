import React from "react";
import {
  FolderOpen,
  Languages,
  Plus,
  RefreshCw,
  HardDrive,
  Save,
  Sparkles,
  X,
} from "lucide-react";
import type {
  CustomAppEntry,
  CustomRegexRule,
  LukitConfig,
  RegexValidationResult,
} from "../../types/config";
import {
  SearchableComboBox,
  SettingsCard,
  WinToggleSwitch,
} from "./FluentControls";

export interface BehaviorSectionProps {
  config: LukitConfig;
  appCount: number;
  rescanning: boolean;
  behaviorNotice: string | null;
  pickingAppFile: boolean;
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
    subtitle?: string;
    keywords?: string;
  }>;
  handlePinyinChange: (pinyin: boolean) => void;
  handleRegexMatchChange: (regexMatch: boolean) => void;
  handleRescan: () => Promise<void>;
  handlePickLocalApp: () => Promise<void>;
  handleDeleteCustomApp: (entry: CustomAppEntry) => Promise<void>;
  handleSaveRegexRule: () => Promise<void>;
  handleToggleRegexRule: (ruleId: string, enabled: boolean) => Promise<void>;
  handleDeleteRegexRule: (rule: CustomRegexRule) => Promise<void>;
}

export const BehaviorSection: React.FC<BehaviorSectionProps> = ({
  config,
  appCount,
  rescanning,
  behaviorNotice,
  pickingAppFile,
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
  handleRegexMatchChange,
  handleRescan,
  handlePickLocalApp,
  handleDeleteCustomApp,
  handleSaveRegexRule,
  handleToggleRegexRule,
  handleDeleteRegexRule,
}) => {
  return (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">检索与索引</h2>
                <p className="win-pane-subtitle">
                  控制中文拼音检索、插件正则直达与本地应用索引（最近打开数量随窗口宽度自适应）
                </p>
              </div>
            </header>

            <SettingsCard
              icon={<Languages size={16} />}
              title="中文全拼与首字母检索"
              description="使用 nucleo-matcher 索引，应用始终优先于插件"
              action={
                <WinToggleSwitch
                  checked={config.search.pinyin}
                  onChange={handlePinyinChange}
                  ariaLabel="中文全拼与首字母检索"
                />
              }
            />

            <SettingsCard
              icon={<Sparkles size={16} />}
              title="插件正则自动识别"
              description="粘贴 JSON、色值或输入算式时自动置顶匹配插件"
              action={
                <WinToggleSwitch
                  checked={config.search.regexMatch ?? true}
                  onChange={handleRegexMatchChange}
                  ariaLabel="插件正则自动识别"
                />
              }
            />

            <SettingsCard
              icon={<HardDrive size={16} />}
              title="本地应用与 UWP 索引"
              description={`当前已索引 ${appCount} 个应用（含系统工具、Store 应用与手动导入项）`}
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  disabled={rescanning}
                  onClick={handleRescan}
                >
                  <RefreshCw
                    size={13}
                    className={rescanning ? "is-spinning" : ""}
                  />
                  <span>{rescanning ? "扫描中..." : "重新扫描"}</span>
                </button>
              }
            />

            {behaviorNotice && (
              <div className="win-inline-notice">{behaviorNotice}</div>
            )}

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-head">
                <div className="win-plugin-shortcuts-title-wrap">
                  <FolderOpen size={15} />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      导入本地快捷方式与应用
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      选择任意目录的 .lnk / .exe / 脚本等快捷方式或便携应用，选择后即自动加入搜索索引
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className="win-btn-primary"
                  disabled={pickingAppFile}
                  onClick={handlePickLocalApp}
                >
                  <FolderOpen size={13} />
                  <span>{pickingAppFile ? "选择中..." : "导入文件"}</span>
                </button>
              </div>

              {(config.customApps ?? []).length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未导入本地快捷方式或应用，点击右上角「导入文件」选择后即可自动添加。
                </div>
              ) : (
                <div className="win-plugin-shortcuts-list">
                  {(config.customApps ?? []).map((entry) => (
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
                        onClick={() => handleDeleteCustomApp(entry)}
                      >
                        <X size={14} />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-head">
                <div className="win-plugin-shortcuts-title-wrap">
                  <Sparkles size={15} />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      自定义匹配正则
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      为任意应用或插件添加正则表达式，输入或粘贴命中文本时自动置顶匹配
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className="win-btn-primary"
                  onClick={() => setShowAddRegexForm((v) => !v)}
                >
                  <Plus size={13} />
                  <span>{showAddRegexForm ? "收起" : "新增正则"}</span>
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
                      <span className="win-field-label">正则表达式（Rust regex 语法）</span>
                      <input
                        className="win-input win-input-mono"
                        placeholder="例如：^[A-Z]{2,}-\d+$ 或 ^https?://"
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
                      onClick={handleSaveRegexRule}
                    >
                      <Save size={13} />
                      <span>保存规则</span>
                    </button>
                  </div>
                </div>
              )}

              {(config.customRegexRules ?? []).length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未配置自定义匹配正则，点击右上角「新增正则」即可为常用应用或插件绑定快速匹配规则。
                </div>
              ) : (
                <div className="win-plugin-shortcuts-list">
                  {(config.customRegexRules ?? []).map((rule) => (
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
                            handleToggleRegexRule(rule.id, checked)
                          }
                          ariaLabel={`启用 ${rule.targetLabel} 正则规则`}
                        />
                        <button
                          type="button"
                          className="win-icon-btn-subtle"
                          title="删除此正则规则"
                          onClick={() => handleDeleteRegexRule(rule)}
                        >
                          <X size={14} />
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </>
  );
};
