import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { spawn, spawnSync } from "node:child_process";
import {
  PLUGIN_ID_RE,
  PRESERVED_RUNTIME_ENTRIES,
  VANILLA_EXCLUDE_NAMES,
} from "./constants.mjs";
import { readPluginManifestFromDir, validateManifestObject } from "./validate.mjs";

function resolveLukitHome(opts) {
  return path.resolve(
    opts.lukitHome || process.env.LUKIT_HOME || path.join(os.homedir(), ".lukit")
  );
}

function writeJsonAtomic(filePath, data) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const tmp = `${filePath}.tmp-${process.pid}-${Date.now()}`;
  fs.writeFileSync(tmp, `${JSON.stringify(data, null, 2)}\n`, "utf8");
  fs.renameSync(tmp, filePath);
}

function updateCommunityPluginsList(lukitHome, pluginId, enabled) {
  const filePath = path.join(lukitHome, "community-plugins.json");
  let list = [];
  if (fs.existsSync(filePath)) {
    try {
      const parsed = JSON.parse(fs.readFileSync(filePath, "utf8"));
      if (Array.isArray(parsed)) {
        list = parsed.filter((item) => typeof item === "string");
      }
    } catch {
      list = [];
    }
  }
  const exists = list.includes(pluginId);
  if (enabled && !exists) {
    list.push(pluginId);
    writeJsonAtomic(filePath, list);
    return true;
  }
  if (!enabled && exists) {
    list = list.filter((item) => item !== pluginId);
    writeJsonAtomic(filePath, list);
    return true;
  }
  return false;
}

function collectSyncFiles(dir, isBuiltDist, rel = "") {
  const out = [];
  if (!fs.existsSync(dir)) return out;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    if (ent.name === ".DS_Store" || ent.name === "Thumbs.db") continue;
    if (!rel && PRESERVED_RUNTIME_ENTRIES.has(ent.name)) continue;
    if (!isBuiltDist) {
      if (VANILLA_EXCLUDE_NAMES.has(ent.name) || ent.name.endsWith(".zip")) continue;
    }
    const nextRel = rel ? `${rel}/${ent.name}` : ent.name;
    const abs = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      out.push(...collectSyncFiles(abs, isBuiltDist, nextRel));
    } else if (ent.isFile()) {
      out.push(nextRel);
    }
  }
  return out;
}

function removeStaleTargetFiles(targetDir, validSet, rel = "") {
  if (!fs.existsSync(targetDir)) return;
  for (const ent of fs.readdirSync(targetDir, { withFileTypes: true })) {
    if (!rel && PRESERVED_RUNTIME_ENTRIES.has(ent.name)) continue;
    const nextRel = rel ? `${rel}/${ent.name}` : ent.name;
    const abs = path.join(targetDir, ent.name);
    if (ent.isDirectory()) {
      removeStaleTargetFiles(abs, validSet, nextRel);
      if (fs.existsSync(abs) && fs.readdirSync(abs).length === 0) {
        fs.rmdirSync(abs);
      }
    } else if (!validSet.has(nextRel)) {
      fs.unlinkSync(abs);
    }
  }
}


function syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist }) {
  const { manifest, manifestPath } = readPluginManifestFromDir(sourceDir, projectDir);
  const { errors, warnings } = validateManifestObject(manifest, sourceDir);
  for (const w of warnings) {
    console.warn(`⚠️  [manifest] ${w}`);
  }
  if (errors.length > 0) {
    throw new Error(`manifest.json 校验未通过:\n  - ${errors.join("\n  - ")}`);
  }
  const targetDir = path.join(lukitHome, "plugins", manifest.id);
  fs.mkdirSync(targetDir, { recursive: true });

  const files = collectSyncFiles(sourceDir, isBuiltDist);
  const validSet = new Set(files);
  validSet.add("manifest.json");
  removeStaleTargetFiles(targetDir, validSet);

  for (const rel of files) {
    if (rel === "manifest.json") continue;
    const dst = path.join(targetDir, rel);
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.copyFileSync(path.join(sourceDir, rel), dst);
  }
  fs.copyFileSync(manifestPath, path.join(targetDir, "manifest.json"));

  const newlyRegistered = updateCommunityPluginsList(lukitHome, manifest.id, true);
  return {
    id: manifest.id,
    name: manifest.name || manifest.id,
    version: manifest.version || "0.1.0",
    targetDir,
    newlyRegistered,
    fileCount: validSet.size,
  };
}

function detectViteProject(projectDir) {
  return (
    fs.existsSync(path.join(projectDir, "vite.config.ts")) ||
    fs.existsSync(path.join(projectDir, "vite.config.js")) ||
    fs.existsSync(path.join(projectDir, "vite.config.mjs"))
  );
}

function resolveViteCommand(projectDir) {
  const binName = process.platform === "win32" ? "vite.cmd" : "vite";
  const localBin = path.join(projectDir, "node_modules", ".bin", binName);
  if (fs.existsSync(localBin)) {
    return { cmd: localBin, prefixArgs: [] };
  }
  return {
    cmd: process.platform === "win32" ? "npx.cmd" : "npx",
    prefixArgs: ["vite"],
  };
}

export async function runDevCommand(opts) {
  const projectDir = path.resolve(process.cwd(), opts.dir || ".");
  const lukitHome = resolveLukitHome(opts);
  const isVite = detectViteProject(projectDir);
  const isBuiltDist = Boolean(opts.source)
    ? path.basename(path.resolve(projectDir, opts.source)) === "dist"
    : isVite;
  const sourceDir = opts.source
    ? path.resolve(projectDir, opts.source)
    : isVite
    ? path.join(projectDir, "dist")
    : projectDir;

  const logSync = (info) => {
    const now = new Date().toLocaleTimeString();
    const regNote = info.newlyRegistered ? "（已自动注册到 Lukit）" : "";
    console.log(
      `[${now}] ✅ 已同步 ${info.id} v${info.version} (${info.fileCount} 个文件) -> ${info.targetDir}${regNote}`
    );
  };

  if (isVite && !opts.noBuild) {
    const { cmd, prefixArgs } = resolveViteCommand(projectDir);
    if (opts.once) {
      const res = spawnSync(cmd, [...prefixArgs, "build"], {
        cwd: projectDir,
        stdio: "inherit",
        shell: process.platform === "win32",
      });
      if (res.status !== 0) {
        process.exit(res.status || 1);
      }
      logSync(syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist: true }));
      return;
    }

    // 首次构建并同步
    const initRes = spawnSync(cmd, [...prefixArgs, "build"], {
      cwd: projectDir,
      stdio: "inherit",
      shell: process.platform === "win32",
    });
    if (initRes.status !== 0) {
      process.exit(initRes.status || 1);
    }
    logSync(syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist: true }));

    console.log("👀 正在启动 Vite watch 并监听 dist/ 变更，保存后 Lukit 将自动热重载（按 Ctrl+C 退出）...");
    const child = spawn(cmd, [...prefixArgs, "build", "--watch"], {
      cwd: projectDir,
      stdio: "inherit",
      shell: process.platform === "win32",
    });

    let timer = null;
    const watcher = fs.watch(
      sourceDir,
      { recursive: process.platform === "win32" || process.platform === "darwin" },
      () => {
        if (timer) clearTimeout(timer);
        timer = setTimeout(() => {
          try {
            logSync(syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist: true }));
          } catch (err) {
            console.error("同步失败:", err instanceof Error ? err.message : String(err));
          }
        }, 250);
      }
    );

    const cleanup = () => {
      watcher.close();
      child.kill();
      process.exit(0);
    };
    process.on("SIGINT", cleanup);
    process.on("SIGTERM", cleanup);
    child.on("exit", (code) => {
      watcher.close();
      process.exit(code ?? 0);
    });
    return;
  }

  // 原生模板或 --no-build 模式
  logSync(syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist }));
  if (opts.once) return;

  console.log("👀 正在监听插件文件变更，保存后 Lukit 将自动热重载（按 Ctrl+C 退出）...");
  let timer = null;
  const watcher = fs.watch(
    sourceDir,
    { recursive: process.platform === "win32" || process.platform === "darwin" },
    (_evt, filename) => {
      if (filename) {
        const top = String(filename).split(/[\\/]/)[0];
        if (!isBuiltDist && (VANILLA_EXCLUDE_NAMES.has(top) || PRESERVED_RUNTIME_ENTRIES.has(top))) {
          return;
        }
      }
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        try {
          logSync(syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist }));
        } catch (err) {
          console.error("同步失败:", err instanceof Error ? err.message : String(err));
        }
      }, 250);
    }
  );
  const cleanup = () => {
    watcher.close();
    process.exit(0);
  };
  process.on("SIGINT", cleanup);
  process.on("SIGTERM", cleanup);
}

export function runUnlinkCommand(opts) {
  const projectDir = path.resolve(process.cwd(), opts.dir || ".");
  const lukitHome = resolveLukitHome(opts);
  let pluginId = opts.id;
  if (!pluginId) {
    const { manifest } = readPluginManifestFromDir(projectDir, projectDir);
    pluginId = manifest.id;
  }
  if (!PLUGIN_ID_RE.test(pluginId)) {
    throw new Error(`无效的插件 ID: "${pluginId}"`);
  }
  updateCommunityPluginsList(lukitHome, pluginId, false);
  const targetDir = path.join(lukitHome, "plugins", pluginId);
  if (fs.existsSync(targetDir)) {
    if (opts.keepData) {
      removeStaleTargetFiles(targetDir, new Set());
    } else {
      fs.rmSync(targetDir, { recursive: true, force: true });
    }
  }
  console.log(
    `✅ 已从本地 Lukit (${lukitHome}) 取消注册并移除插件 "${pluginId}"${opts.keepData ? "（已保留运行时数据）" : ""}`
  );
}

