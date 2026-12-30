import React, { useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, ShieldCheck } from "lucide-react";
import {
  describePermission,
  formatShaPreview,
  formatStoreUpdateTimeFull,
  type UnifiedPluginModel,
} from "./helpers";

export interface PluginPermissionsCardProps {
  selectedPlugin: UnifiedPluginModel;
}

export const PluginPermissionsCard: React.FC<PluginPermissionsCardProps> = ({
  selectedPlugin,
}) => {
  const [httpDomainsExpanded, setHttpDomainsExpanded] = useState(false);

  useEffect(() => {
    setHttpDomainsExpanded(false);
  }, [selectedPlugin.id]);

  const groupedPermissions = useMemo(() => {
    const httpDomains: string[] = [];
    const seenDomains = new Set<string>();
    const otherPerms: string[] = [];
    let httpInsertIndex = -1;

    for (const rawPerm of selectedPlugin.permissions) {
      const perm = rawPerm.trim();
      if (!perm) continue;
      if (perm.startsWith("http.fetch:")) {
        if (httpInsertIndex === -1) {
          httpInsertIndex = otherPerms.length;
        }
        const domain = perm.slice("http.fetch:".length).trim();
        if (domain && !seenDomains.has(domain)) {
          seenDomains.add(domain);
          httpDomains.push(domain);
        }
      } else if (perm === "http.fetch") {
        if (httpInsertIndex === -1) {
          httpInsertIndex = otherPerms.length;
        }
        if (!seenDomains.has("*")) {
          seenDomains.add("*");
          httpDomains.push("*");
        }
      } else {
        otherPerms.push(perm);
      }
    }

    return { httpDomains, otherPerms, httpInsertIndex };
  }, [selectedPlugin.permissions]);

  const renderHttpGroup = () => (
    <li
      key="__http_fetch_group__"
      className="store-perm-item store-perm-item-expandable"
    >
      <ShieldCheck size={13} className="store-perm-icon" />
      <div className="store-perm-body">
        <button
          type="button"
          className="store-perm-toggle"
          aria-expanded={httpDomainsExpanded}
          onClick={() => setHttpDomainsExpanded((prev) => !prev)}
        >
          <div className="store-perm-name-row">
            <span className="store-perm-name">网络请求</span>
            <span className="store-perm-count">
              {groupedPermissions.httpDomains.length} 个白名单域名
            </span>
            <span className="store-perm-chevron" aria-hidden="true">
              {httpDomainsExpanded ? (
                <ChevronDown size={13} />
              ) : (
                <ChevronRight size={13} />
              )}
            </span>
          </div>
          <div className="store-perm-desc">
            仅允许访问白名单域名，点击
            {httpDomainsExpanded ? "收起" : "展开"}列表
          </div>
        </button>
        {httpDomainsExpanded && (
          <div className="store-perm-domains">
            {groupedPermissions.httpDomains.map((domain) => (
              <code key={domain} className="store-perm-domain-chip">
                {domain}
              </code>
            ))}
          </div>
        )}
      </div>
    </li>
  );

  const permNodes: React.ReactNode[] = [];
  groupedPermissions.otherPerms.forEach((perm, idx) => {
    if (
      groupedPermissions.httpDomains.length > 0 &&
      idx === groupedPermissions.httpInsertIndex
    ) {
      permNodes.push(renderHttpGroup());
    }
    const info = describePermission(perm);
    permNodes.push(
      <li key={perm} className="store-perm-item">
        <ShieldCheck size={13} className="store-perm-icon" />
        <div className="store-perm-body">
          <div className="store-perm-name">{info.title}</div>
          <div className="store-perm-desc">{info.desc}</div>
        </div>
      </li>
    );
  });

  if (
    groupedPermissions.httpDomains.length > 0 &&
    groupedPermissions.httpInsertIndex >= groupedPermissions.otherPerms.length
  ) {
    permNodes.push(renderHttpGroup());
  }

  return (
    <div className="fluent-card store-detail-card">
      <div className="store-detail-card-title">沙箱权限声明</div>
      {selectedPlugin.permissions.length === 0 ? (
        <div className="store-muted-hint">无需系统权限，仅在沙箱内运行</div>
      ) : (
        <ul className="store-perm-list">{permNodes}</ul>
      )}

      <div className="store-detail-source-footer">
        <div className="store-source-line">
          <span>来源仓库</span>
          <strong>{selectedPlugin.sourceName}</strong>
        </div>
        {formatStoreUpdateTimeFull(selectedPlugin.updatedAt) && (
          <div className="store-source-line">
            <span>更新时间</span>
            <strong>{formatStoreUpdateTimeFull(selectedPlugin.updatedAt)}</strong>
          </div>
        )}
        <div className="store-source-line">
          <span>SHA-256</span>
          <code title={selectedPlugin.sha256}>
            {formatShaPreview(selectedPlugin.sha256)}
          </code>
        </div>
      </div>
    </div>
  );
};
