import React from "react";
import { ExternalLink } from "lucide-react";
import type {
  InstalledPluginFeatureSummary,
  PluginFileMatchRule,
  PluginOverMatchRule,
} from "../../types/store";
import type { UnifiedPluginModel } from "./helpers";

function formatOverRule(rule: PluginOverMatchRule) {
  const base = rule.label?.trim()
    ? `兜底 · ${rule.label.trim()}`
    : "任意文本兜底";
  const min = rule.minLength ?? null;
  const max = rule.maxLength ?? null;
  const lenPart =
    min && max
      ? `${min}~${max} 字`
      : min
      ? `≥${min} 字`
      : max
      ? `≤${max} 字`
      : "";
  const label = lenPart ? `${base} (${lenPart})` : base;
  const tipParts = [base];
  if (lenPart) tipParts.push(`长度 ${lenPart}`);
  if (rule.include && rule.include.length > 0) {
    tipParts.push(`包含：${rule.include.join(" | ")}`);
  }
  if (rule.exclude && rule.exclude.length > 0) {
    tipParts.push(`排除：${rule.exclude.join(" | ")}`);
  }
  return { label, title: tipParts.join(" · ") };
}

function formatFileRule(rule: PluginFileMatchRule) {
  const typeNorm = (rule.fileType ?? "").trim().toLowerCase();
  const typeLabel =
    typeNorm === "directory" || typeNorm === "dir" || typeNorm === "folder"
      ? "目录"
      : typeNorm === "any"
      ? "文件/目录"
      : "文件";
  const exts = (rule.extensions ?? [])
    .map((e) => e.trim().replace(/^\.+/, ""))
    .filter(Boolean);
  let detail = "";
  if (exts.length > 0) {
    const shown = exts.slice(0, 4).map((e) => `.${e}`).join(" / ");
    detail = exts.length > 4 ? `${shown} 等 ${exts.length} 类` : shown;
  } else if (rule.regex?.trim()) {
    detail = `/${rule.regex.trim()}/`;
  }
  const min = rule.minLength ?? null;
  const max = rule.maxLength ?? null;
  const countPart =
    min && max
      ? `${min}~${max} 个`
      : min && min > 1
      ? `≥${min} 个`
      : max
      ? `≤${max} 个`
      : "";
  const parts = [typeLabel, detail, countPart].filter(Boolean);
  return {
    label: parts.join(" · "),
    title: [
      `附件匹配：${typeLabel}`,
      exts.length > 0 ? `扩展名：${exts.map((e) => `.${e}`).join(", ")}` : "",
      rule.regex?.trim() ? `正则：${rule.regex.trim()}` : "",
      countPart ? `数量：${countPart}` : "",
    ]
      .filter(Boolean)
      .join(" | "),
  };
}

export interface PluginFeaturesSectionProps {
  selectedPlugin: UnifiedPluginModel;
  effectiveFeatures: InstalledPluginFeatureSummary[];
  onOpenPlugin: (pluginId: string, featureCode?: string) => void;
}

export const PluginFeaturesSection: React.FC<PluginFeaturesSectionProps> = ({
  selectedPlugin,
  effectiveFeatures,
  onOpenPlugin,
}) => {
  const entryList: InstalledPluginFeatureSummary[] =
    effectiveFeatures.length > 0
      ? effectiveFeatures
      : [
          {
            code: selectedPlugin.defaultFeatureCode || "default",
            explain: selectedPlugin.name,
            isMain: true,
            matchPluginName: true,
            cmds: selectedPlugin.cmds,
            regexCmds: selectedPlugin.regexCmds,
            over: [],
            fileCmds: [],
            imageCmd: false,
          },
        ];

  return (
    <>
      <div className="store-feature-section-head" style={{ marginTop: 14 }}>
        <div className="store-detail-card-title">功能入口与匹配规则</div>
        {entryList.length > 1 && (
          <span className="store-pill">共 {entryList.length} 个入口</span>
        )}
      </div>

      <div className="store-feature-list">
        {entryList.map((feat, idx) => {
          const isMain = feat.isMain ?? idx === 0;
          const matchPluginName = feat.matchPluginName ?? isMain;
          const displayName =
            feat.explain?.trim() || (isMain ? selectedPlugin.name : feat.code);
          const cmds = feat.cmds ?? [];
          const regexCmds = feat.regexCmds ?? [];
          const overRules = feat.over ?? [];
          const fileRules = feat.fileCmds ?? [];
          const hasImageCmd = Boolean(feat.imageCmd);
          const showImplicitPluginName =
            matchPluginName &&
            selectedPlugin.name.trim().length > 0 &&
            displayName !== selectedPlugin.name &&
            !cmds.includes(selectedPlugin.name);
          const hasAnyRule =
            cmds.length > 0 ||
            regexCmds.length > 0 ||
            overRules.length > 0 ||
            fileRules.length > 0 ||
            hasImageCmd ||
            showImplicitPluginName;

          return (
            <div key={`${feat.code}-${idx}`} className="store-feature-card">
              <div className="store-feature-head">
                <div className="store-feature-title-group">
                  <span className="store-feature-name">{displayName}</span>
                  <span
                    className={`store-feature-badge${isMain ? " is-main" : ""}`}
                  >
                    {isMain ? "主入口" : "子入口"}
                  </span>
                  {feat.code && feat.code !== displayName && (
                    <code className="store-feature-code">{feat.code}</code>
                  )}
                  {!isMain && (
                    <span
                      className={`store-feature-scope${
                        matchPluginName ? " is-shared" : ""
                      }`}
                      title={
                        matchPluginName
                          ? `搜索插件名「${selectedPlugin.name}」时也会匹配此子入口`
                          : `仅按此子入口自身名称与规则匹配，搜索「${selectedPlugin.name}」不会命中`
                      }
                    >
                      {matchPluginName ? "跟随插件名" : "独立匹配"}
                    </span>
                  )}
                  {isMain && !matchPluginName && (
                    <span
                      className="store-feature-scope"
                      title="不自动注入插件名/ID，仅按此入口自身名称与规则匹配"
                    >
                      独立匹配
                    </span>
                  )}
                </div>

                {selectedPlugin.installed &&
                  selectedPlugin.enabled &&
                  entryList.length > 1 && (
                    <button
                      type="button"
                      className="store-feature-open-btn"
                      title={`打开「${displayName}」入口`}
                      onClick={() => onOpenPlugin(selectedPlugin.id, feat.code)}
                    >
                      <ExternalLink size={11} />
                      <span>打开</span>
                    </button>
                  )}
              </div>

              {!hasAnyRule ? (
                <div className="store-muted-hint">
                  {matchPluginName && displayName !== selectedPlugin.name
                    ? `搜索「${displayName}」或「${selectedPlugin.name}」即可打开`
                    : matchPluginName
                    ? `搜索「${displayName}」即可打开`
                    : `仅搜索「${displayName}」触发（不跟随主插件名）`}
                </div>
              ) : (
                <div className="store-trigger-list">
                  {cmds.map((cmd) => (
                    <span
                      key={`cmd-${cmd}`}
                      className="kbd-chip"
                      title={`关键词触发：${cmd}`}
                    >
                      {cmd}
                    </span>
                  ))}
                  {showImplicitPluginName && (
                    <span
                      className="kbd-chip is-implicit"
                      title={`可通过插件名「${selectedPlugin.name}」触发`}
                    >
                      插件名：{selectedPlugin.name}
                    </span>
                  )}
                  {regexCmds.map((rx, rIdx) => (
                    <span
                      key={`rx-${rIdx}`}
                      className="regex-chip"
                      title={`正则自动匹配：${rx}`}
                    >
                      /{rx}/
                    </span>
                  ))}
                  {overRules.map((rule, oIdx) => {
                    const info = formatOverRule(rule);
                    return (
                      <span
                        key={`over-${oIdx}`}
                        className="store-rule-chip is-over"
                        title={info.title}
                      >
                        {info.label}
                      </span>
                    );
                  })}
                  {fileRules.map((rule, fIdx) => {
                    const info = formatFileRule(rule);
                    return (
                      <span
                        key={`file-${fIdx}`}
                        className="store-rule-chip is-file"
                        title={info.title}
                      >
                        {info.label}
                      </span>
                    );
                  })}
                  {hasImageCmd && (
                    <span
                      className="store-rule-chip is-media"
                      title="剪贴板携带图片附件时自动匹配"
                    >
                      剪贴板图片
                    </span>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </>
  );
};
