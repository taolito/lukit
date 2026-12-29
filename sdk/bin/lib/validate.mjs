import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import {
  PLUGIN_ID_RE,
  SDK_PKG,
  SEMVER_RE,
  VALID_ENTRY_MODES,
  VALID_LIFECYCLES,
  VALID_PAGE_KINDS,
} from "./constants.mjs";

const KNOWN_EXACT_PERMISSIONS = new Set([
  "attachment.read",
  "clipboard.read",
  "clipboard.readImage",
  "clipboard.write",
  "clipboard.writeImage",
  "clipboardHistory.read",
  "clipboardHistory.write",
  "crypto",
  "dialog.openFile",
  "dialog.saveFile",
  "fs.read",
  "fs.trash",
  "fs.write",
  "http.fetch",
  "input.simulate",
  "media.read",
  "notification.send",
  "ocr.read",
  "runtime.invoke",
  "screen.capture",
  "search.inline",
  "secrets.manage",
  "secrets.read",
  "secrets.use",
  "selection.read",
  "shell.exec",
  "shell.open",
  "shell.openExternal",
  "shell.revealInExplorer",
  "sidecar.exec",
  "storage.read",
  "storage.write",
  "sync.read",
  "sync.write",
  "system.fileAssociation",
  "system.settings",
  "system.wallpaper",
  "tray.menu",
  "window.create",
  "window.hideAndPaste",
  "window.overlay",
]);

function isKnownPermission(perm) {
  if (KNOWN_EXACT_PERMISSIONS.has(perm)) return true;
  if (perm.startsWith("http.fetch:") && perm.slice("http.fetch:".length).trim().length > 0) {
    return true;
  }
  if (perm.startsWith("shell.exec:") && perm.slice("shell.exec:".length).trim().length > 0) {
    return true;
  }
  if (perm.startsWith("runtime.") && perm.slice("runtime.".length).trim().length > 0) {
    return true;
  }
  return false;
}

export function isSafeRelativeAssetPath(raw) {
  if (typeof raw !== "string") return false;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("/") || trimmed.startsWith("\\") || /^[a-zA-Z]:/.test(trimmed)) {
    return false;
  }
  return !trimmed.split(/[\\/]/).some((seg) => seg === "..");
}

/** 校验插件 manifest.json（规则与 Rust 宿主 schema/gateway 保持一致） */
export function validateManifestObject(manifest, baseDir = "") {
  const errors = [];
  const warnings = [];
  if (!manifest || typeof manifest !== "object" || Array.isArray(manifest)) {
    return { errors: ["manifest.json 根节点必须是 JSON 对象"], warnings };
  }

  if (typeof manifest.id !== "string" || !PLUGIN_ID_RE.test(manifest.id)) {
    errors.push(`id 无效: "${manifest.id ?? ""}"（需以小写字母/数字开头，仅含 a-z/0-9/-/_，长度 <= 64）`);
  }
  if (typeof manifest.name !== "string" || !manifest.name.trim()) {
    errors.push("缺少非空字段 name");
  }
  if (typeof manifest.version !== "string" || !manifest.version.trim()) {
    errors.push("缺少非空字段 version");
  } else if (!SEMVER_RE.test(manifest.version.trim())) {
    warnings.push(`version "${manifest.version}" 非标准 semver（建议 x.y.z）`);
  }

  if (manifest.minHostVersion !== undefined && manifest.minHostVersion !== null && manifest.minHostVersion !== "") {
    if (typeof manifest.minHostVersion !== "string" || !SEMVER_RE.test(manifest.minHostVersion.trim())) {
      errors.push(`minHostVersion 无效: "${manifest.minHostVersion}"（应为 semver，如 "${SDK_PKG.version}"）`);
    }
  }

  if (manifest.lifecycle !== undefined && manifest.lifecycle !== null && manifest.lifecycle !== "") {
    const lc = String(manifest.lifecycle).trim().toLowerCase();
    if (!VALID_LIFECYCLES.has(lc)) {
      errors.push(`lifecycle 无效: "${manifest.lifecycle}"（仅允许 "warm" 或 "ephemeral"）`);
    } else if (lc === "oneshot" || lc === "disposable") {
      warnings.push(`lifecycle "${manifest.lifecycle}" 建议使用规范名 "ephemeral"`);
    }
  }

  if (manifest.entryMode !== undefined && manifest.entryMode !== null && manifest.entryMode !== "") {
    const em = String(manifest.entryMode).trim().toLowerCase();
    if (!VALID_ENTRY_MODES.has(em)) {
      errors.push(`顶层 entryMode 无效: "${manifest.entryMode}"（仅允许 "inline" | "window" | "headless"）`);
    }
  }

  const perms = new Set(Array.isArray(manifest.permissions) ? manifest.permissions.map((p) => String(p).trim()) : []);
  if (manifest.permissions !== undefined && !Array.isArray(manifest.permissions)) {
    errors.push("permissions 必须是字符串数组");
  } else if (Array.isArray(manifest.permissions)) {
    for (const rawPerm of manifest.permissions) {
      const p = String(rawPerm ?? "").trim();
      if (!p) {
        warnings.push("permissions 包含空字符串项");
      } else if (!isKnownPermission(p)) {
        warnings.push(`permissions 包含未识别权限 "${p}"（请核对拼写；若为新宿主能力可忽略）`);
      }
    }
  }

  if (manifest.runtimes !== undefined) {
    if (!Array.isArray(manifest.runtimes) || manifest.runtimes.some((r) => typeof r !== "string" || !r.trim())) {
      errors.push("runtimes 必须是非空字符串数组（如 [\"ocr\"]）");
    }
  }

  if (manifest.entry !== undefined && !isSafeRelativeAssetPath(manifest.entry)) {
    errors.push(`entry 路径不安全或无效: "${manifest.entry}"`);
  }
  if (manifest.settingsEntry !== undefined && manifest.settingsEntry !== null && manifest.settingsEntry !== "") {
    if (!isSafeRelativeAssetPath(manifest.settingsEntry)) {
      errors.push(`settingsEntry 路径不安全或无效: "${manifest.settingsEntry}"`);
    }
  }

  // 校验 pages 声明
  const declaredWindowPages = new Set();
  const seenPageIds = new Set();
  if (manifest.pages !== undefined) {
    if (!Array.isArray(manifest.pages)) {
      errors.push("pages 必须是数组");
    } else {
      for (let i = 0; i < manifest.pages.length; i += 1) {
        const p = manifest.pages[i];
        const prefix = `pages[${i}]`;
        if (!p || typeof p !== "object") {
          errors.push(`${prefix} 必须是对象`);
          continue;
        }
        const pid = typeof p.id === "string" ? p.id.trim() : "";
        if (!PLUGIN_ID_RE.test(pid)) {
          errors.push(`${prefix}.id 无效: "${p.id ?? ""}"`);
        } else if (seenPageIds.has(pid)) {
          errors.push(`${prefix}.id 重复: "${pid}"`);
        } else {
          seenPageIds.add(pid);
        }
        const kind = p.kind === undefined || p.kind === "" ? "main" : String(p.kind).trim().toLowerCase();
        if (!VALID_PAGE_KINDS.has(kind)) {
          errors.push(`${prefix}.kind 无效: "${p.kind}"（仅允许 "main" | "window"）`);
        }
        if (p.entry !== undefined && p.entry !== null && p.entry !== "" && !isSafeRelativeAssetPath(p.entry)) {
          errors.push(`${prefix}.entry 路径不安全: "${p.entry}"`);
        }
        if (kind === "window") {
          declaredWindowPages.add(pid);
          if (!p.windowMode || typeof p.windowMode !== "object") {
            errors.push(`${prefix} (kind="window") 缺少 windowMode 配置`);
          } else {
            if (!perms.has("window.create")) {
              errors.push(`${prefix} (kind="window") 需要在 permissions 中声明 "window.create"`);
            }
            if (String(p.windowMode.mode || "").trim() === "fullscreen-overlay" && !perms.has("window.overlay")) {
              errors.push(`${prefix} 使用 fullscreen-overlay 模式需同时声明 "window.overlay" 权限`);
            }
          }
        }
      }
    }
  }

  // 校验 features 声明
  const hasSidecarEntry = Boolean(
    manifest.sidecar &&
      typeof manifest.sidecar === "object" &&
      ((typeof manifest.sidecar.entry === "string" && manifest.sidecar.entry.trim()) ||
        (manifest.sidecar.entries &&
          typeof manifest.sidecar.entries === "object" &&
          Object.keys(manifest.sidecar.entries).length > 0))
  );
  const seenFeatureCodes = new Set();
  if (manifest.features !== undefined) {
    if (!Array.isArray(manifest.features)) {
      errors.push("features 必须是数组");
    } else {
      for (let i = 0; i < manifest.features.length; i += 1) {
        const f = manifest.features[i];
        const prefix = `features[${i}]`;
        if (!f || typeof f !== "object") {
          errors.push(`${prefix} 必须是对象`);
          continue;
        }
        const code = typeof f.code === "string" ? f.code.trim() : "";
        if (!code) {
          errors.push(`${prefix}.code 不能为空`);
        } else if (seenFeatureCodes.has(code)) {
          errors.push(`${prefix}.code 重复: "${code}"`);
        } else {
          seenFeatureCodes.add(code);
        }

        const em =
          f.entryMode !== undefined && f.entryMode !== null && f.entryMode !== ""
            ? String(f.entryMode).trim().toLowerCase()
            : "";
        if (em && !VALID_ENTRY_MODES.has(em)) {
          errors.push(`${prefix}.entryMode 无效: "${f.entryMode}"（仅允许 "inline" | "window" | "headless"）`);
        }

        if (em === "headless" || f.headlessAction) {
          if (!f.headlessAction || typeof f.headlessAction !== "object") {
            errors.push(`${prefix} 声明了 entryMode="headless"，但缺少 headlessAction 配置`);
          } else if (typeof f.headlessAction.sidecarMethod !== "string" || !f.headlessAction.sidecarMethod.trim()) {
            errors.push(`${prefix}.headlessAction.sidecarMethod 不能为空`);
          }
          if (!hasSidecarEntry) {
            errors.push(`${prefix} 为无头动作，但 manifest 缺少有效的 sidecar.entry / sidecar.entries`);
          }
          if (!perms.has("sidecar.exec")) {
            errors.push(`${prefix} 为无头动作，需在 permissions 中声明 "sidecar.exec"`);
          }
        }

        const wpId = typeof f.windowPageId === "string" ? f.windowPageId.trim() : "";
        if (wpId && !declaredWindowPages.has(wpId)) {
          errors.push(`${prefix}.windowPageId "${wpId}" 未指向 pages 中声明的 kind="window" 页面`);
        }
        if (em === "window" && !wpId && declaredWindowPages.size === 0 && !f.windowMode && !manifest.windowMode) {
          errors.push(`${prefix} 声明了 entryMode="window"，但未配置 windowPageId、独立窗口 page 或 windowMode`);
        }

        if (f.inlineProvider !== undefined && f.inlineProvider !== null) {
          const ip = f.inlineProvider;
          if (typeof ip !== "object" || Array.isArray(ip)) {
            errors.push(`${prefix}.inlineProvider 必须是对象`);
          } else {
            const ipKind = typeof ip.kind === "string" ? ip.kind.trim().toLowerCase() : "";
            if (ipKind !== "index" && ipKind !== "sidecar") {
              errors.push(`${prefix}.inlineProvider.kind 无效: "${ip.kind ?? ""}"（仅允许 "index" | "sidecar"）`);
            }
            if (!perms.has("search.inline")) {
              errors.push(`${prefix}.inlineProvider 需要在 permissions 中声明 "search.inline"`);
            }
            if (ip.trigger !== undefined && ip.trigger !== null && ip.trigger !== "") {
              const tr = String(ip.trigger).trim().toLowerCase();
              if (tr !== "regex" && tr !== "prefix" && tr !== "over") {
                errors.push(`${prefix}.inlineProvider.trigger 无效: "${ip.trigger}"（仅允许 "regex" | "prefix" | "over"）`);
              }
            }
            if (ipKind === "sidecar") {
              if (typeof ip.sidecarMethod !== "string" || !ip.sidecarMethod.trim()) {
                errors.push(`${prefix}.inlineProvider.sidecarMethod 不能为空`);
              }
              if (!hasSidecarEntry) {
                errors.push(`${prefix}.inlineProvider (kind="sidecar") 需要 manifest 声明有效的 sidecar.entry / sidecar.entries`);
              }
              if (!perms.has("sidecar.exec")) {
                errors.push(`${prefix}.inlineProvider (kind="sidecar") 需要在 permissions 中声明 "sidecar.exec"`);
              }
            }
          }
        }
      }
    }
  }

  if (baseDir && manifest.entry && isSafeRelativeAssetPath(manifest.entry)) {
    const entryFull = path.join(baseDir, manifest.entry);
    const allHeadless =
      Array.isArray(manifest.features) &&
      manifest.features.length > 0 &&
      manifest.features.every(
        (f) => String(f?.entryMode || "").trim().toLowerCase() === "headless" || Boolean(f?.headlessAction)
      );
    if (!allHeadless && !fs.existsSync(entryFull)) {
      warnings.push(`未在当前目录找到入口文件 ${manifest.entry}（若由构建产物生成可忽略）`);
    }
  }

  return { errors, warnings };
}

export function runValidateCommand(opts) {
  const projectDir = path.resolve(process.cwd(), opts.dir || ".");
  const sourceDir = opts.source ? path.resolve(projectDir, opts.source) : projectDir;
  const { manifest, manifestPath } = readPluginManifestFromDir(sourceDir, projectDir);
  const { errors, warnings } = validateManifestObject(manifest, path.dirname(manifestPath));
  for (const w of warnings) {
    console.warn(`⚠️  ${w}`);
  }
  if (errors.length > 0) {
    console.error(`❌ manifest 校验失败 (${manifestPath}):`);
    for (const e of errors) {
      console.error(`   - ${e}`);
    }
    process.exit(1);
  }
  console.log(`✅ manifest 校验通过: ${manifest.id} v${manifest.version} (${manifestPath})`);
}

export function readPluginManifestFromDir(sourceDir, projectDir) {
  const candidates = [];
  for (const base of [sourceDir, projectDir]) {
    if (!base) continue;
    if (fs.existsSync(base) && fs.statSync(base).isFile()) {
      candidates.push(base);
    } else {
      candidates.push(path.join(base, "manifest.json"));
      candidates.push(path.join(base, "public", "manifest.json"));
    }
  }
  const seen = new Set();
  for (const p of candidates) {
    const resolved = path.resolve(p);
    if (seen.has(resolved)) continue;
    seen.add(resolved);
    if (fs.existsSync(resolved) && fs.statSync(resolved).isFile()) {
      const raw = fs.readFileSync(resolved, "utf8").replace(/^\uFEFF/, "");
      const parsed = JSON.parse(raw);
      return { manifest: parsed, manifestPath: resolved };
    }
  }
  throw new Error(`未在 ${sourceDir} 或 ${projectDir}（含 public/）找到 manifest.json`);
}

