#!/usr/bin/env node
/**
 * @taolito/lukit-plugin-sdk CLI — Lukit 插件模板快速创建工具（零外部依赖，Node.js >= 18）
 *
 * 用法：
 *   lukit-plugin create [plugin-id] [options]
 *   create-lukit-plugin [plugin-id] [options]
 *   npx @taolito/lukit-plugin-sdk create [plugin-id] [options]
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import readline from "node:readline/promises";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SDK_ROOT = path.resolve(__dirname, "..");
const SDK_PKG = JSON.parse(
  fs.readFileSync(path.join(SDK_ROOT, "package.json"), "utf8")
);

const VALID_TEMPLATES = ["vanilla", "vite-ts", "react-ts"];
const VALID_WINDOWS = ["embedded", "custom"];
const VALID_CATEGORIES = ["dev", "productivity", "design"];
const PLUGIN_ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const PRESERVED_RUNTIME_ENTRIES = new Set([
  "data.json",
  "sync-data.json",
  "secrets.vault.json",
  "blobs",
]);
const VANILLA_EXCLUDE_NAMES = new Set([
  "node_modules",
  ".git",
  ".github",
  ".vscode",
  ".idea",
  "release",
  "dist",
  "scripts",
  "src",
  "package.json",
  "package-lock.json",
  "pnpm-lock.yaml",
  "yarn.lock",
  "tsconfig.json",
  "README.md",
  ".gitignore",
  ".DS_Store",
  "Thumbs.db",
]);

function printHelp() {
  console.log(`
@taolito/lukit-plugin-sdk v${SDK_PKG.version} — Lukit 插件模板创建与本地热重载工具

用法:
  lukit-plugin create [plugin-id] [options]   创建新插件项目（自带本地热重载与商店自动注册 Action）
  lukit-plugin dev [options]                  运行后自动注册到本地 Lukit 并监听改动热重载
  lukit-plugin link [options]                 单次同步并注册当前插件到本地 Lukit
  lukit-plugin unlink [plugin-id] [options]   从本地 Lukit 取消注册并移除开发插件
  create-lukit-plugin [plugin-id] [options]   等同于 lukit-plugin create

create 选项:
  -t, --template <type>   模板类型: vanilla (默认) | vite-ts | react-ts
  -d, --dir <path>        输出目录（默认与 plugin-id 同名）
  -n, --name <title>      插件展示名称（如 "JSON 格式化"）
      --desc <text>       插件简介
  -a, --author <name>     作者名（默认 "your-name"）
  -c, --cmd <a,b>         触发关键词，逗号分隔（默认使用 plugin-id）
      --category <cat>    商店分类: productivity (默认) | dev | design
  -w, --window <mode>     窗口模式: embedded (默认内嵌) | custom (独立浮窗)
  -y, --yes               跳过交互提示，使用参数与默认值直接生成
  -f, --force             允许写入非空目标目录

dev / link / unlink 选项:
  -d, --dir <path>        插件项目根目录（默认当前目录）
      --source <path>     指定同步源目录（默认 Vite 为 dist，原生模板为项目根目录）
      --lukit-home <path> 指定 Lukit 数据目录（默认 $LUKIT_HOME 或 ~/.lukit）
      --once              仅同步注册一次后退出，不持续监听
      --no-build          跳过 Vite 构建，直接同步已有产物
      --keep-data         unlink 时保留 data.json / blobs 等用户运行时数据

通用选项:
  -v, --version           显示版本号
  -h, --help              显示帮助信息

示例:
  lukit-plugin create my-tool
  lukit-plugin create json-tool -t react-ts -n "JSON 格式化" -c json,fmt --category dev -y
  lukit-plugin dev
  lukit-plugin unlink
`);
}

function sanitizePluginId(raw) {
  const cleaned = String(raw || "")
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^[-_]+|[-_]+$/g, "")
    .slice(0, 64);
  return cleaned || "my-lukit-plugin";
}

function parseArgs(argv) {
  const opts = {
    command: "create",
    id: "",
    dir: "",
    source: "",
    lukitHome: "",
    template: "",
    name: "",
    desc: "",
    author: "",
    category: "",
    cmds: [],
    windowMode: "",
    yes: false,
    force: false,
    once: false,
    noBuild: false,
    keepData: false,
    help: false,
    version: false,
  };

  const positionals = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "-h" || arg === "--help") {
      opts.help = true;
    } else if (arg === "-v" || arg === "--version") {
      opts.version = true;
    } else if (arg === "-y" || arg === "--yes") {
      opts.yes = true;
    } else if (arg === "-f" || arg === "--force") {
      opts.force = true;
    } else if (arg === "--once") {
      opts.once = true;
    } else if (arg === "--no-build") {
      opts.noBuild = true;
    } else if (arg === "--keep-data") {
      opts.keepData = true;
    } else if (arg === "-t" || arg === "--template") {
      opts.template = String(argv[++i] || "").trim();
    } else if (arg === "-d" || arg === "--dir") {
      opts.dir = String(argv[++i] || "").trim();
    } else if (arg === "--source") {
      opts.source = String(argv[++i] || "").trim();
    } else if (arg === "--lukit-home") {
      opts.lukitHome = String(argv[++i] || "").trim();
    } else if (arg === "--category") {
      opts.category = String(argv[++i] || "").trim();
    } else if (arg === "-n" || arg === "--name") {
      opts.name = String(argv[++i] || "").trim();
    } else if (arg === "--desc" || arg === "--description") {
      opts.desc = String(argv[++i] || "").trim();
    } else if (arg === "-a" || arg === "--author") {
      opts.author = String(argv[++i] || "").trim();
    } else if (arg === "-c" || arg === "--cmd" || arg === "--cmds") {
      const raw = String(argv[++i] || "");
      opts.cmds = raw
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
    } else if (arg === "-w" || arg === "--window") {
      opts.windowMode = String(argv[++i] || "").trim();
    } else if (!arg.startsWith("-")) {
      positionals.push(arg);
    } else {
      console.error(`未知选项: ${arg}\n运行 lukit-plugin --help 查看帮助。`);
      process.exit(1);
    }
  }

  if (positionals.length > 0) {
    const first = positionals[0].toLowerCase();
    if (first === "create" || first === "init" || first === "new") {
      opts.command = "create";
      if (positionals[1]) opts.id = positionals[1];
    } else if (first === "dev" || first === "link" || first === "unlink") {
      opts.command = first;
      if (positionals[1]) opts.id = positionals[1];
    } else if (first === "help") {
      opts.help = true;
    } else {
      opts.id = positionals[0];
    }
  }

  return opts;
}

async function promptConfig(opts) {
  const nonInteractive = opts.yes || !process.stdin.isTTY;
  if (nonInteractive) {
    const id = sanitizePluginId(opts.id || "my-lukit-plugin");
    const template = VALID_TEMPLATES.includes(opts.template)
      ? opts.template
      : "vanilla";
    const windowMode = VALID_WINDOWS.includes(opts.windowMode)
      ? opts.windowMode
      : "embedded";
    return {
      id,
      dir: opts.dir || id,
      template,
      name: opts.name || id,
      desc: opts.desc || "Lukit 沙箱扩展插件",
      author: opts.author || "your-name",
      category: VALID_CATEGORIES.includes(opts.category) ? opts.category : "productivity",
      cmds: opts.cmds.length > 0 ? opts.cmds : [id],
      windowMode,
    };
  }

  const rl = readline.createInterface({
    input: process.stdin,
    output: process.stdout,
  });

  const ask = async (label, fallback) => {
    const suffix = fallback ? ` (${fallback})` : "";
    const ans = (await rl.question(`${label}${suffix}: `)).trim();
    return ans || fallback;
  };

  try {
    console.log(`\n✨ 创建新的 Lukit 插件项目 (@taolito/lukit-plugin-sdk v${SDK_PKG.version})\n`);

    let id = sanitizePluginId(opts.id || "my-lukit-plugin");
    while (true) {
      const inputId = await ask("插件 ID（小写字母/数字/-/_）", id);
      if (PLUGIN_ID_RE.test(inputId)) {
        id = inputId;
        break;
      }
      console.log("  ! 插件 ID 必须以小写字母或数字开头，仅允许小写字母、数字、- 和 _");
    }

    const name = await ask("插件展示名称", opts.name || id);
    const desc = await ask("插件简介", opts.desc || "基于 Lukit SDK 构建的效率插件");
    const author = await ask("作者名", opts.author || "your-name");
    const cmdStr = await ask(
      "触发关键词（逗号分隔）",
      opts.cmds.length > 0 ? opts.cmds.join(",") : id
    );
    const cmds = cmdStr
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);

    let template = VALID_TEMPLATES.includes(opts.template) ? opts.template : "vanilla";
    if (!opts.template) {
      console.log("\n选择模板:");
      console.log("  1) vanilla   — 零构建原生 HTML/JS（推荐，开箱即用）");
      console.log("  2) vite-ts   — Vite + TypeScript（完整 SDK 类型提示）");
      console.log("  3) react-ts  — Vite + React + TypeScript");
      const pick = await ask("输入编号或名称", "1");
      if (pick === "2" || pick === "vite-ts") template = "vite-ts";
      else if (pick === "3" || pick === "react-ts") template = "react-ts";
      else template = "vanilla";
    }

    let windowMode = VALID_WINDOWS.includes(opts.windowMode)
      ? opts.windowMode
      : "embedded";
    if (!opts.windowMode) {
      const winPick = await ask("窗口模式 [embedded=内嵌主窗 / custom=独立浮窗]", "embedded");
      windowMode = winPick === "custom" ? "custom" : "embedded";
    }

    const category = VALID_CATEGORIES.includes(opts.category)
      ? opts.category
      : "productivity";
    const dir = opts.dir || id;
    return {
      id,
      dir,
      template,
      name,
      desc,
      author,
      category,
      cmds: cmds.length > 0 ? cmds : [id],
      windowMode,
    };
  } finally {
    rl.close();
  }
}

function buildManifest(cfg) {
  const manifest = {
    id: cfg.id,
    name: cfg.name,
    version: "0.1.0",
    description: cfg.desc,
    author: cfg.author,
    icon: "icon.svg",
    entry: "index.html",
    settingsEntry: "settings.html",
    placeholder: `输入内容给 ${cfg.name}`,
    seedInputFromAttachment: "none",
    permissions: [
      "clipboard.read",
      "clipboard.write",
      "theme.get",
      "fs.read",
      "fs.write",
    ],
    pages: [
      {
        id: "main",
        title: "主界面",
        kind: "main",
        default: true,
        shortcut: { allow: true },
      },
    ],
    features: [
      {
        code: "default",
        explain: cfg.desc,
        cmds: cfg.cmds,
        regexCmds: [],
      },
    ],
    settingsSchema: [
      {
        key: "greeting",
        label: "欢迎语",
        type: "text",
        defaultValue: "你好，Lukit！",
        sync: true,
      },
    ],
  };

  if (cfg.windowMode === "custom") {
    manifest.permissions.push("window.create");
    manifest.pages.push({
      id: "popup",
      title: "独立浮窗",
      kind: "window",
      entry: "index.html",
      windowMode: {
        mode: "custom",
        entry: "index.html",
        width: 680,
        height: 440,
        anchor: "center",
        transparent: true,
        alwaysOnTop: true,
        hideOnBlur: true,
        hideMainWindow: true,
        decorations: false,
        reusable: true,
      },
      shortcut: { allow: true },
    });
  }

  return `${JSON.stringify(manifest, null, 2)}\n`;
}

function buildIconSvg() {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <defs>
    <linearGradient id="bg" x1="8" y1="6" x2="56" y2="58" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#68C6F8"/>
      <stop offset="100%" stop-color="#2563EB"/>
    </linearGradient>
  </defs>
  <rect x="4" y="4" width="56" height="56" rx="16" fill="url(#bg)"/>
  <path d="M22 22h8v8h-8v-8zm12 0h8v8h-8v-8zM22 34h8v8h-8v-8zm12 4a4 4 0 1 1 8 0 4 4 0 0 1-8 0z" fill="#fff"/>
</svg>
`;
}

function buildPackScript(isBuiltDist) {
  const sourceDirExpr = isBuiltDist
    ? 'path.resolve(__dirname, "..", "dist")'
    : 'path.resolve(__dirname, "..")';

  return `#!/usr/bin/env node
/**
 * 零外部依赖的跨平台 Lukit 插件打包脚本（生成 .zip 并输出 SHA-256）
 */
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const srcDir = ${sourceDirExpr};

const EXCLUDE = new Set([
  ".git",
  "node_modules",
  "scripts",
  "release",
  ".DS_Store",
  "package.json",
  "package-lock.json",
  "tsconfig.json",
  "vite.config.ts",
  "README.md",
]);

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    c ^= buf[i];
    for (let k = 0; k < 8; k += 1) {
      c = (c >>> 1) ^ (0xedb88320 & -(c & 1));
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function collectFiles(dir, base = "") {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!base && EXCLUDE.has(entry.name)) continue;
    if (entry.name.endsWith(".zip")) continue;
    const full = path.join(dir, entry.name);
    const rel = base ? \`\${base}/\${entry.name}\` : entry.name;
    if (entry.isDirectory()) {
      out.push(...collectFiles(full, rel));
    } else if (entry.isFile()) {
      out.push({ full, rel });
    }
  }
  return out;
}

function createZipBuffer(files) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const file of files) {
    const raw = fs.readFileSync(file.full);
    const compressed = zlib.deflateRawSync(raw, { level: 9 });
    const nameBuf = Buffer.from(file.rel, "utf8");
    const crc = crc32(raw);

    const localHeader = Buffer.alloc(30);
    localHeader.writeUInt32LE(0x04034b50, 0);
    localHeader.writeUInt16LE(20, 4);
    localHeader.writeUInt16LE(0x0800, 6);
    localHeader.writeUInt16LE(8, 8);
    localHeader.writeUInt16LE(0, 10);
    localHeader.writeUInt16LE(0, 12);
    localHeader.writeUInt32LE(crc, 14);
    localHeader.writeUInt32LE(compressed.length, 18);
    localHeader.writeUInt32LE(raw.length, 22);
    localHeader.writeUInt16LE(nameBuf.length, 26);
    localHeader.writeUInt16LE(0, 28);

    localParts.push(localHeader, nameBuf, compressed);

    const centralHeader = Buffer.alloc(46);
    centralHeader.writeUInt32LE(0x02014b50, 0);
    centralHeader.writeUInt16LE(20, 4);
    centralHeader.writeUInt16LE(20, 6);
    centralHeader.writeUInt16LE(0x0800, 8);
    centralHeader.writeUInt16LE(8, 10);
    centralHeader.writeUInt16LE(0, 12);
    centralHeader.writeUInt16LE(0, 14);
    centralHeader.writeUInt32LE(crc, 16);
    centralHeader.writeUInt32LE(compressed.length, 20);
    centralHeader.writeUInt32LE(raw.length, 24);
    centralHeader.writeUInt16LE(nameBuf.length, 28);
    centralHeader.writeUInt16LE(0, 30);
    centralHeader.writeUInt16LE(0, 32);
    centralHeader.writeUInt16LE(0, 34);
    centralHeader.writeUInt16LE(0, 36);
    centralHeader.writeUInt32LE(0, 38);
    centralHeader.writeUInt32LE(offset, 42);

    centralParts.push(centralHeader, nameBuf);
    offset += localHeader.length + nameBuf.length + compressed.length;
  }

  const centralBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(files.length, 8);
  eocd.writeUInt16LE(files.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, centralBuf, eocd]);
}

const manifestPath = path.join(srcDir, "manifest.json");
if (!fs.existsSync(manifestPath)) {
  console.error(\`未找到 \${manifestPath}，请先构建项目或确认目录结构。\`);
  process.exit(1);
}

const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
const files = collectFiles(srcDir);
const zipBuf = createZipBuffer(files);
const releaseDir = path.join(rootDir, "release");
fs.mkdirSync(releaseDir, { recursive: true });

const zipName = \`\${manifest.id}-v\${manifest.version}.zip\`;
const outPath = path.join(releaseDir, zipName);
fs.writeFileSync(outPath, zipBuf);

const sha256 = crypto.createHash("sha256").update(zipBuf).digest("hex");
console.log(\`\\n打包完成: \${outPath}\`);
console.log(\`文件大小: \${(zipBuf.length / 1024).toFixed(1)} KB\`);
console.log(\`SHA-256 : \${sha256}\\n\`);
`;
}

function buildSettingsHtml(cfg, useBrowserSdk) {
  const sdkScript = useBrowserSdk
    ? '<script src="./lukit-sdk.js"></script>'
    : '<script type="module">\n      import { createLukitClient } from "@taolito/lukit-plugin-sdk";\n      window.LukitSDK = { createClient: createLukitClient };\n    </script>';

  return `<!DOCTYPE html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>${cfg.name} - 设置</title>
    <style>
      :root {
        --bg: #1e1e1e;
        --card: rgba(255, 255, 255, 0.05);
        --border: rgba(255, 255, 255, 0.1);
        --text: #f3f3f3;
        --muted: #a1a1aa;
        --accent: #68c6f8;
      }
      :root[data-theme="light"] {
        --bg: #f6f7f9;
        --card: rgba(255, 255, 255, 0.85);
        --border: rgba(0, 0, 0, 0.08);
        --text: #18181b;
        --muted: #52525b;
        --accent: #0067c0;
      }
      * { box-sizing: border-box; }
      body {
        margin: 0;
        padding: 18px;
        font-family: "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
        background: var(--bg);
        color: var(--text);
      }
      .card {
        background: var(--card);
        border: 1px solid var(--border);
        border-radius: 10px;
        padding: 16px;
        max-width: 520px;
      }
      h2 { margin: 0 0 6px; font-size: 16px; }
      p { margin: 0 0 14px; font-size: 12.5px; color: var(--muted); }
      label { display: block; font-size: 12.5px; margin-bottom: 6px; }
      input {
        width: 100%;
        padding: 8px 10px;
        border-radius: 7px;
        border: 1px solid var(--border);
        background: transparent;
        color: var(--text);
        font-size: 13px;
      }
      button {
        margin-top: 12px;
        padding: 7px 14px;
        border-radius: 7px;
        border: none;
        background: var(--accent);
        color: #0b1220;
        font-weight: 600;
        cursor: pointer;
      }
    </style>
  </head>
  <body>
    <div class="card">
      <h2>${cfg.name} 设置</h2>
      <p>配置通过 Lukit 宿主存储 API 持久化至插件本地目录。</p>
      <label for="greeting">欢迎语</label>
      <input id="greeting" type="text" placeholder="你好，Lukit！" />
      <button id="saveBtn" type="button">保存设置</button>
      <p id="status" class="desc" style="margin-top: 10px;"></p>
    </div>
    ${sdkScript}
    <script>
      window.addEventListener("DOMContentLoaded", async () => {
        if (!window.LukitSDK) return;
        const lukit = window.LukitSDK.createClient();
        lukit.onEnter((ev) => {
          document.documentElement.dataset.theme = ev.theme.resolvedTheme;
        });
        lukit.onThemeChange((t) => {
          document.documentElement.dataset.theme = t.resolvedTheme;
        });
        const input = document.getElementById("greeting");
        const saveBtn = document.getElementById("saveBtn");
        const statusEl = document.getElementById("status");
        try {
          const data = await lukit.fs.read();
          if (data && typeof data.greeting === "string") input.value = data.greeting;
        } catch {}
        saveBtn.addEventListener("click", async () => {
          try {
            const next = input.value.trim() || "你好，Lukit！";
            const prev = await lukit.fs.read().catch(() => ({}));
            await lukit.fs.write({ ...(prev || {}), greeting: next });
            statusEl.textContent = "设置已保存";
          } catch (err) {
            statusEl.textContent = "保存失败：" + String(err);
          }
        });
      });
    </script>
  </body>
</html>
`;
}

function buildVanillaFiles(cfg) {
  const pkg = {
    name: `lukit-plugin-${cfg.id}`,
    version: "0.1.0",
    private: true,
    type: "module",
    scripts: {
      dev: "node scripts/dev.mjs",
      link: "node scripts/dev.mjs --once",
      unlink: "node scripts/dev.mjs --unlink",
      pack: "node scripts/pack.mjs",
    },
  };

  const indexHtml = `<!DOCTYPE html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>${cfg.name}</title>
    <link rel="stylesheet" href="./style.css" />
  </head>
  <body>
    <main class="app">
      <header class="header">
        <img src="./icon.svg" alt="${cfg.name}" class="logo" />
        <div>
          <h1>${cfg.name}</h1>
          <p class="subtitle">${cfg.desc}</p>
        </div>
      </header>

      <section class="panel">
        <div class="row">
          <span class="label">搜索框实时输入</span>
          <code id="queryValue">（等待输入...）</code>
        </div>
        <div class="actions">
          <button id="readClipBtn" class="btn primary" type="button">读取剪贴板</button>
          <button id="notifyBtn" class="btn" type="button">发送通知</button>
        </div>
        <pre id="output" class="output">点击上方按钮体验 @taolito/lukit-plugin-sdk 宿主能力。</pre>
      </section>
    </main>

    <script src="./lukit-sdk.js"></script>
    <script src="./main.js"></script>
  </body>
</html>
`;

  const styleCss = `:root {
  --bg: #1e1e1e;
  --surface: rgba(255, 255, 255, 0.05);
  --border: rgba(255, 255, 255, 0.1);
  --text: #f4f4f5;
  --muted: #a1a1aa;
  --accent: #68c6f8;
}
:root[data-theme="light"] {
  --bg: #f6f7f9;
  --surface: rgba(255, 255, 255, 0.9);
  --border: rgba(0, 0, 0, 0.08);
  --text: #18181b;
  --muted: #52525b;
  --accent: #0067c0;
}
* { box-sizing: border-box; }
body {
  margin: 0;
  padding: 16px;
  font-family: "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
  background: var(--bg);
  color: var(--text);
}
.app { display: flex; flex-direction: column; gap: 14px; }
.header { display: flex; align-items: center; gap: 12px; }
.logo { width: 38px; height: 38px; border-radius: 10px; }
h1 { margin: 0; font-size: 16px; font-weight: 600; }
.subtitle { margin: 2px 0 0; font-size: 12px; color: var(--muted); }
.panel {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.row { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 12.5px; }
.label { color: var(--muted); }
.actions { display: flex; gap: 8px; }
.btn {
  padding: 6px 12px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--text);
  font-size: 12.5px;
  cursor: pointer;
}
.btn.primary {
  background: var(--accent);
  border-color: transparent;
  color: #0b1220;
  font-weight: 600;
}
.output {
  margin: 0;
  padding: 10px 12px;
  border-radius: 8px;
  background: rgba(0, 0, 0, 0.18);
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-word;
}
`;

  const mainJs = `const lukit = window.LukitSDK.createClient();

const queryEl = document.getElementById("queryValue");
const outputEl = document.getElementById("output");
const readClipBtn = document.getElementById("readClipBtn");
const notifyBtn = document.getElementById("notifyBtn");

lukit.onEnter((ev) => {
  document.documentElement.dataset.theme = ev.theme.resolvedTheme;
  if (ev.input.value) {
    queryEl.textContent = ev.input.value;
  }
});

lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

lukit.onInput((value, _meta) => {
  queryEl.textContent = value || "（等待输入...）";
});

readClipBtn.addEventListener("click", async () => {
  try {
    const { text } = await lukit.clipboard.read();
    outputEl.textContent = text ? \`剪贴板文本：\${text}\` : "当前剪贴板无文本内容";
  } catch (err) {
    outputEl.textContent = \`读取失败：\${String(err)}\`;
  }
});

notifyBtn.addEventListener("click", async () => {
  try {
    const data = await lukit.fs.read();
    const msg = data && typeof data.greeting === "string" && data.greeting ? data.greeting : "你好，Lukit！";
    outputEl.textContent = \`问候语：\${msg}\`;
  } catch (err) {
    outputEl.textContent = \`读取设置失败：\${String(err)}\`;
  }
});
`;

  const browserSdk = fs.readFileSync(path.join(SDK_ROOT, "lukit-sdk.js"), "utf8");

  return {
    "manifest.json": buildManifest(cfg),
    "icon.svg": buildIconSvg(),
    "index.html": indexHtml,
    "style.css": styleCss,
    "main.js": mainJs,
    "settings.html": buildSettingsHtml(cfg, true),
    "lukit-sdk.js": browserSdk,
    "package.json": `${JSON.stringify(pkg, null, 2)}\n`,
    "scripts/dev.mjs": buildVanillaDevScript(),
    "scripts/pack.mjs": buildPackScript(false),
    ".github/workflows/release-and-register.yml": buildReleaseAndRegisterWorkflow(cfg, false),
  };
}

function buildViteTsFiles(cfg) {
  const pkg = {
    name: `lukit-plugin-${cfg.id}`,
    version: "0.1.0",
    private: true,
    type: "module",
    scripts: {
      dev: "lukit-plugin dev",
      "dev:web": "vite",
      link: "lukit-plugin link",
      unlink: "lukit-plugin unlink",
      build: "tsc --noEmit && vite build",
      pack: "npm run build && node scripts/pack.mjs",
    },
    dependencies: {
      "@taolito/lukit-plugin-sdk": `^${SDK_PKG.version}`,
    },
    devDependencies: {
      typescript: "^5.7.2",
      vite: "^6.0.0",
    },
  };

  const tsconfig = {
    compilerOptions: {
      target: "ES2020",
      module: "ESNext",
      moduleResolution: "bundler",
      strict: true,
      noEmit: true,
      skipLibCheck: true,
      lib: ["ES2020", "DOM", "DOM.Iterable"],
    },
    include: ["src"],
  };

  const viteConfig = `import { defineConfig } from "vite";
import path from "node:path";

export default defineConfig({
  base: "./",
  publicDir: "public",
  build: {
    outDir: "dist",
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: path.resolve(__dirname, "index.html"),
        settings: path.resolve(__dirname, "settings.html"),
      },
    },
  },
});
`;

  const indexHtml = `<!DOCTYPE html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>${cfg.name}</title>
  </head>
  <body>
    <div id="app"></div>
    <script type="module" src="/src/main.ts"></script>
  </body>
</html>
`;

  const mainTs = `import { createLukitClient } from "@taolito/lukit-plugin-sdk";
import "./style.css";

const lukit = createLukitClient();

const root = document.getElementById("app")!;
root.innerHTML = \`
  <main class="app">
    <header class="header">
      <img src="./icon.svg" alt="${cfg.name}" class="logo" />
      <div>
        <h1>${cfg.name}</h1>
        <p class="subtitle">${cfg.desc}</p>
      </div>
    </header>
    <section class="panel">
      <div class="row">
        <span class="label">搜索框实时输入</span>
        <code id="queryValue">（等待输入...）</code>
      </div>
      <div class="actions">
        <button id="readClipBtn" class="btn primary" type="button">读取剪贴板</button>
        <button id="notifyBtn" class="btn" type="button">发送通知</button>
      </div>
      <pre id="output" class="output">点击上方按钮体验 @taolito/lukit-plugin-sdk 宿主能力。</pre>
    </section>
  </main>
\`;

const queryEl = document.getElementById("queryValue")!;
const outputEl = document.getElementById("output")!;

lukit.onEnter((ev) => {
  document.documentElement.dataset.theme = ev.theme.resolvedTheme;
  if (ev.input.value) {
    queryEl.textContent = ev.input.value;
  }
});

lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

lukit.onInput((value, _meta) => {
  queryEl.textContent = value || "（等待输入...）";
});

document.getElementById("readClipBtn")!.addEventListener("click", async () => {
  try {
    const { text } = await lukit.clipboard.read();
    outputEl.textContent = text ? \`剪贴板文本：\${text}\` : "当前剪贴板无文本内容";
  } catch (err) {
    outputEl.textContent = \`读取失败：\${String(err)}\`;
  }
});

document.getElementById("notifyBtn")!.addEventListener("click", async () => {
  try {
    const data = await lukit.fs.read();
    const msg = typeof data?.greeting === "string" && data.greeting ? data.greeting : "你好，Lukit！";
    outputEl.textContent = \`问候语：\${msg}\`;
  } catch (err) {
    outputEl.textContent = \`读取设置失败：\${String(err)}\`;
  }
});
`;

  const styleCss = `:root {
  --bg: #1e1e1e;
  --surface: rgba(255, 255, 255, 0.05);
  --border: rgba(255, 255, 255, 0.1);
  --text: #f4f4f5;
  --muted: #a1a1aa;
  --accent: #68c6f8;
}
:root[data-theme="light"] {
  --bg: #f6f7f9;
  --surface: rgba(255, 255, 255, 0.9);
  --border: rgba(0, 0, 0, 0.08);
  --text: #18181b;
  --muted: #52525b;
  --accent: #0067c0;
}
* { box-sizing: border-box; }
body {
  margin: 0;
  padding: 16px;
  font-family: "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
  background: var(--bg);
  color: var(--text);
}
.app { display: flex; flex-direction: column; gap: 14px; }
.header { display: flex; align-items: center; gap: 12px; }
.logo { width: 38px; height: 38px; border-radius: 10px; }
h1 { margin: 0; font-size: 16px; font-weight: 600; }
.subtitle { margin: 2px 0 0; font-size: 12px; color: var(--muted); }
.panel {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.row { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 12.5px; }
.label { color: var(--muted); }
.actions { display: flex; gap: 8px; }
.btn {
  padding: 6px 12px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--text);
  font-size: 12.5px;
  cursor: pointer;
}
.btn.primary {
  background: var(--accent);
  border-color: transparent;
  color: #0b1220;
  font-weight: 600;
}
.output {
  margin: 0;
  padding: 10px 12px;
  border-radius: 8px;
  background: rgba(0, 0, 0, 0.18);
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-word;
}
`;

  const manifestJson = buildManifest(cfg);

  return {
    "manifest.json": manifestJson,
    "public/manifest.json": manifestJson,
    "public/icon.svg": buildIconSvg(),
    "index.html": indexHtml,
    "settings.html": buildSettingsHtml(cfg, false),
    "src/main.ts": mainTs,
    "src/style.css": styleCss,
    "package.json": `${JSON.stringify(pkg, null, 2)}\n`,
    "tsconfig.json": `${JSON.stringify(tsconfig, null, 2)}\n`,
    "vite.config.ts": viteConfig,
    "scripts/pack.mjs": buildPackScript(true),
    ".github/workflows/release-and-register.yml": buildReleaseAndRegisterWorkflow(cfg, true),
  };
}

function buildReactTsFiles(cfg) {
  const pkg = {
    name: `lukit-plugin-${cfg.id}`,
    version: "0.1.0",
    private: true,
    type: "module",
    scripts: {
      dev: "lukit-plugin dev",
      "dev:web": "vite",
      link: "lukit-plugin link",
      unlink: "lukit-plugin unlink",
      build: "tsc --noEmit && vite build",
      pack: "npm run build && node scripts/pack.mjs",
    },
    dependencies: {
      "@taolito/lukit-plugin-sdk": `^${SDK_PKG.version}`,
      react: "^18.3.1",
      "react-dom": "^18.3.1",
    },
    devDependencies: {
      "@types/react": "^18.3.12",
      "@types/react-dom": "^18.3.1",
      "@vitejs/plugin-react": "^4.3.4",
      typescript: "^5.7.2",
      vite: "^6.0.0",
    },
  };

  const tsconfig = {
    compilerOptions: {
      target: "ES2020",
      module: "ESNext",
      moduleResolution: "bundler",
      jsx: "react-jsx",
      strict: true,
      noEmit: true,
      skipLibCheck: true,
      lib: ["ES2020", "DOM", "DOM.Iterable"],
    },
    include: ["src"],
  };

  const viteConfig = `import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "node:path";

export default defineConfig({
  base: "./",
  publicDir: "public",
  plugins: [react()],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: path.resolve(__dirname, "index.html"),
        settings: path.resolve(__dirname, "settings.html"),
      },
    },
  },
});
`;

  const indexHtml = `<!DOCTYPE html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>${cfg.name}</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
`;

  const mainTsx = `import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./style.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
`;

  const appTsx = `import React, { useEffect, useMemo, useState } from "react";
import { createLukitClient } from "@taolito/lukit-plugin-sdk";

export const App: React.FC = () => {
  const lukit = useMemo(() => createLukitClient(), []);
  const [query, setQuery] = useState("");
  const [output, setOutput] = useState("点击上方按钮体验 @taolito/lukit-plugin-sdk 宿主能力。");

  useEffect(() => {
    const offEnter = lukit.onEnter((ev) => {
      document.documentElement.dataset.theme = ev.theme.resolvedTheme;
      setQuery(ev.input.value);
    });
    const offTheme = lukit.onThemeChange((theme) => {
      document.documentElement.dataset.theme = theme.resolvedTheme;
    });
    const offInput = lukit.onInput((value, _meta) => {
      setQuery(value);
    });
    return () => {
      offEnter();
      offTheme();
      offInput();
      lukit.dispose();
    };
  }, [lukit]);

  const handleReadClipboard = async () => {
    try {
      const { text } = await lukit.clipboard.read();
      setOutput(text ? \`剪贴板文本：\${text}\` : "当前剪贴板无文本内容");
    } catch (err) {
      setOutput(\`读取失败：\${String(err)}\`);
    }
  };

  const handleNotify = async () => {
    try {
      const data = await lukit.fs.read();
      const msg = typeof data?.greeting === "string" && data.greeting ? data.greeting : "你好，Lukit！";
      setOutput(\`问候语：\${msg}\`);
    } catch (err) {
      setOutput(\`读取设置失败：\${String(err)}\`);
    }
  };

  return (
    <main className="app">
      <header className="header">
        <img src="./icon.svg" alt="${cfg.name}" className="logo" />
        <div>
          <h1>${cfg.name}</h1>
          <p className="subtitle">${cfg.desc}</p>
        </div>
      </header>
      <section className="panel">
        <div className="row">
          <span className="label">搜索框实时输入</span>
          <code>{query || "（等待输入...）"}</code>
        </div>
        <div className="actions">
          <button className="btn primary" type="button" onClick={handleReadClipboard}>
            读取剪贴板
          </button>
          <button className="btn" type="button" onClick={handleNotify}>
            发送通知
          </button>
        </div>
        <pre className="output">{output}</pre>
      </section>
    </main>
  );
};
`;

  const styleCss = `:root {
  --bg: #1e1e1e;
  --surface: rgba(255, 255, 255, 0.05);
  --border: rgba(255, 255, 255, 0.1);
  --text: #f4f4f5;
  --muted: #a1a1aa;
  --accent: #68c6f8;
}
:root[data-theme="light"] {
  --bg: #f6f7f9;
  --surface: rgba(255, 255, 255, 0.9);
  --border: rgba(0, 0, 0, 0.08);
  --text: #18181b;
  --muted: #52525b;
  --accent: #0067c0;
}
* { box-sizing: border-box; }
body {
  margin: 0;
  padding: 16px;
  font-family: "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
  background: var(--bg);
  color: var(--text);
}
.app { display: flex; flex-direction: column; gap: 14px; }
.header { display: flex; align-items: center; gap: 12px; }
.logo { width: 38px; height: 38px; border-radius: 10px; }
h1 { margin: 0; font-size: 16px; font-weight: 600; }
.subtitle { margin: 2px 0 0; font-size: 12px; color: var(--muted); }
.panel {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.row { display: flex; align-items: center; justify-content: space-between; gap: 10px; font-size: 12.5px; }
.label { color: var(--muted); }
.actions { display: flex; gap: 8px; }
.btn {
  padding: 6px 12px;
  border-radius: 7px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--text);
  font-size: 12.5px;
  cursor: pointer;
}
.btn.primary {
  background: var(--accent);
  border-color: transparent;
  color: #0b1220;
  font-weight: 600;
}
.output {
  margin: 0;
  padding: 10px 12px;
  border-radius: 8px;
  background: rgba(0, 0, 0, 0.18);
  font-size: 12px;
  white-space: pre-wrap;
  word-break: break-word;
}
`;

  const manifestJson = buildManifest(cfg);

  return {
    "manifest.json": manifestJson,
    "public/manifest.json": manifestJson,
    "public/icon.svg": buildIconSvg(),
    "index.html": indexHtml,
    "settings.html": buildSettingsHtml(cfg, false),
    "src/main.tsx": mainTsx,
    "src/App.tsx": appTsx,
    "src/style.css": styleCss,
    "package.json": `${JSON.stringify(pkg, null, 2)}\n`,
    "tsconfig.json": `${JSON.stringify(tsconfig, null, 2)}\n`,
    "vite.config.ts": viteConfig,
    "scripts/pack.mjs": buildPackScript(true),
    ".github/workflows/release-and-register.yml": buildReleaseAndRegisterWorkflow(cfg, true),
  };
}

function buildVanillaDevScript() {
  return `#!/usr/bin/env node
/**
 * 零依赖本地开发脚本：自动同步当前插件至 ~/.lukit/plugins/<id> 并注册到 community-plugins.json
 * 运行后 Lukit 客户端会在 ~1.5 秒内自动热重载，无需重启或手动导入 .zip。
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";

const ROOT = process.cwd();
const ARGS = new Set(process.argv.slice(2));
const LUKIT_HOME = process.env.LUKIT_HOME || path.join(os.homedir(), ".lukit");
const PRESERVED = new Set(["data.json", "sync-data.json", "secrets.vault.json", "blobs"]);
const EXCLUDED = new Set([
  "node_modules", ".git", ".github", ".vscode", ".idea", "release", "dist",
  "scripts", "package.json", "package-lock.json", "pnpm-lock.yaml", "yarn.lock",
  "README.md", ".gitignore", ".DS_Store", "Thumbs.db",
]);

function readManifest() {
  const raw = fs.readFileSync(path.join(ROOT, "manifest.json"), "utf8");
  const m = JSON.parse(raw);
  if (!m.id || !/^[a-z0-9][a-z0-9_-]{0,63}$/.test(m.id)) {
    throw new Error(\`无效的 manifest.json id: \${m.id}\`);
  }
  return m;
}

function writeJsonAtomic(filePath, data) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const tmp = \`\${filePath}.tmp-\${process.pid}-\${Date.now()}\`;
  fs.writeFileSync(tmp, \`\${JSON.stringify(data, null, 2)}\\n\`, "utf8");
  fs.renameSync(tmp, filePath);
}

function updateCommunityPlugins(id, enabled) {
  const file = path.join(LUKIT_HOME, "community-plugins.json");
  let list = [];
  if (fs.existsSync(file)) {
    try {
      const parsed = JSON.parse(fs.readFileSync(file, "utf8"));
      if (Array.isArray(parsed)) list = parsed.filter((x) => typeof x === "string");
    } catch {}
  }
  const has = list.includes(id);
  if (enabled && !has) {
    list.push(id);
    writeJsonAtomic(file, list);
    return true;
  }
  if (!enabled && has) {
    list = list.filter((x) => x !== id);
    writeJsonAtomic(file, list);
    return true;
  }
  return false;
}

function collectFiles(dir, rel = "") {
  const out = [];
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    if (EXCLUDED.has(ent.name) || PRESERVED.has(ent.name) || ent.name.endsWith(".zip")) continue;
    const nextRel = rel ? \`\${rel}/\${ent.name}\` : ent.name;
    const abs = path.join(dir, ent.name);
    if (ent.isDirectory()) out.push(...collectFiles(abs, nextRel));
    else if (ent.isFile()) out.push(nextRel);
  }
  return out;
}

function removeStaleFiles(targetDir, validSet, rel = "") {
  if (!fs.existsSync(targetDir)) return;
  for (const ent of fs.readdirSync(targetDir, { withFileTypes: true })) {
    if (!rel && PRESERVED.has(ent.name)) continue;
    const nextRel = rel ? \`\${rel}/\${ent.name}\` : ent.name;
    const abs = path.join(targetDir, ent.name);
    if (ent.isDirectory()) {
      removeStaleFiles(abs, validSet, nextRel);
      if (fs.readdirSync(abs).length === 0) fs.rmdirSync(abs);
    } else if (!validSet.has(nextRel)) {
      fs.unlinkSync(abs);
    }
  }
}

function syncOnce() {
  const manifest = readManifest();
  const targetDir = path.join(LUKIT_HOME, "plugins", manifest.id);
  fs.mkdirSync(targetDir, { recursive: true });
  const files = collectFiles(ROOT);
  const validSet = new Set(files);
  removeStaleFiles(targetDir, validSet);
  for (const rel of files) {
    if (rel === "manifest.json") continue;
    const dst = path.join(targetDir, rel);
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.copyFileSync(path.join(ROOT, rel), dst);
  }
  if (validSet.has("manifest.json")) {
    fs.copyFileSync(path.join(ROOT, "manifest.json"), path.join(targetDir, "manifest.json"));
  }
  const newlyRegistered = updateCommunityPlugins(manifest.id, true);
  const now = new Date().toLocaleTimeString();
  console.log(\`[\${now}] ✅ 已同步 \${manifest.id} v\${manifest.version || "0.1.0"} -> \${targetDir}\${newlyRegistered ? "（已自动注册到 Lukit）" : ""}\`);
}

if (ARGS.has("--unlink")) {
  const manifest = readManifest();
  updateCommunityPlugins(manifest.id, false);
  const targetDir = path.join(LUKIT_HOME, "plugins", manifest.id);
  if (fs.existsSync(targetDir)) {
    fs.rmSync(targetDir, { recursive: true, force: true });
  }
  console.log(\`✅ 已从本地 Lukit 取消注册并移除 \${manifest.id}\`);
  process.exit(0);
}

syncOnce();
if (ARGS.has("--once")) process.exit(0);

console.log("👀 正在监听文件变更，保存后 Lukit 将自动热重载（按 Ctrl+C 退出）...");
let timer = null;
const scheduleSync = () => {
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    try {
      syncOnce();
    } catch (err) {
      console.error("同步失败:", err instanceof Error ? err.message : String(err));
    }
  }, 250);
};
fs.watch(ROOT, { recursive: process.platform === "win32" || process.platform === "darwin" }, (_evt, filename) => {
  if (!filename) return;
  const top = String(filename).split(/[\\\\/]/)[0];
  if (EXCLUDED.has(top) || PRESERVED.has(top)) return;
  scheduleSync();
});
`;
}

function buildReleaseAndRegisterWorkflow(cfg, needsInstall) {
  const category = VALID_CATEGORIES.includes(cfg.category) ? cfg.category : "productivity";
  const installStep = needsInstall
    ? `      - name: Install dependencies
        run: npm ci || npm install
`
    : "";
  return `name: Release & Auto-Register to Lukit Store

on:
  push:
    tags:
      - "v*"
  workflow_dispatch:
    inputs:
      category:
        description: "Lukit 插件商店分类 (dev | productivity | design)"
        required: false
        default: "${category}"

permissions:
  contents: write

jobs:
  release:
    name: Build, Pack & GitHub Release
    runs-on: ubuntu-latest
    outputs:
      plugin_id: \${{ steps.pack.outputs.plugin_id }}
      version: \${{ steps.pack.outputs.version }}
      category: \${{ steps.pack.outputs.category }}
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4

      - name: Setup Node.js
        uses: actions/setup-node@v4
        with:
          node-version: "20"

${installStep}      - name: Pack plugin archive
        id: pack
        shell: bash
        run: |
          npm run pack
          PLUGIN_ID=$(node -e 'console.log(JSON.parse(require("fs").readFileSync("manifest.json","utf8")).id)')
          VERSION=$(node -e 'console.log(JSON.parse(require("fs").readFileSync("manifest.json","utf8")).version)')
          ZIP_PATH="release/\${PLUGIN_ID}-v\${VERSION}.zip"
          if [ ! -f "$ZIP_PATH" ]; then
            echo "::error::未找到插件压缩包: $ZIP_PATH"
            exit 1
          fi
          SHA256=$(sha256sum "$ZIP_PATH" | awk '{print $1}')
          CATEGORY="\${{ github.event.inputs.category || '${category}' }}"
          echo "plugin_id=$PLUGIN_ID" >> "$GITHUB_OUTPUT"
          echo "version=$VERSION" >> "$GITHUB_OUTPUT"
          echo "zip_path=$ZIP_PATH" >> "$GITHUB_OUTPUT"
          echo "sha256=$SHA256" >> "$GITHUB_OUTPUT"
          echo "category=$CATEGORY" >> "$GITHUB_OUTPUT"

      - name: Create or update GitHub Release
        env:
          GH_TOKEN: \${{ github.token }}
          TAG_NAME: \${{ startsWith(github.ref, 'refs/tags/') && github.ref_name || format('v{0}', steps.pack.outputs.version) }}
          ZIP_PATH: \${{ steps.pack.outputs.zip_path }}
          SHA256: \${{ steps.pack.outputs.sha256 }}
          PLUGIN_ID: \${{ steps.pack.outputs.plugin_id }}
        run: |
          if gh release view "$TAG_NAME" >/dev/null 2>&1; then
            gh release upload "$TAG_NAME" "$ZIP_PATH" --clobber
          else
            gh release create "$TAG_NAME" "$ZIP_PATH" \\
              --title "\${PLUGIN_ID} \${TAG_NAME}" \\
              --notes "SHA-256: \`\${SHA256}\`"
          fi

  register-to-store:
    name: Auto-Register to taolito/lukit-store (Idempotent)
    needs: release
    runs-on: ubuntu-latest
    steps:
      - name: Register plugin if not already in store
        env:
          LUKIT_STORE_TOKEN: \${{ secrets.LUKIT_STORE_TOKEN }}
          STORE_REPO: taolito/lukit-store
          PLUGIN_ID: \${{ needs.release.outputs.plugin_id }}
          PLUGIN_REPO: \${{ github.repository }}
          PLUGIN_CATEGORY: \${{ needs.release.outputs.category }}
        run: |
          node - << 'EOF'
          const token = (process.env.LUKIT_STORE_TOKEN || "").trim();
          const storeRepo = process.env.STORE_REPO || "taolito/lukit-store";
          const pluginId = (process.env.PLUGIN_ID || "").trim();
          const pluginRepo = (process.env.PLUGIN_REPO || "").trim();
          const category = (process.env.PLUGIN_CATEGORY || "productivity").trim();

          if (!token) {
            console.log("ℹ️ 未配置 LUKIT_STORE_TOKEN Secret，跳过自动向 taolito/lukit-store 注册。");
            console.log("   如需开启首次发布自动提 PR，请在仓库 Settings → Secrets and variables → Actions 中添加 LUKIT_STORE_TOKEN。");
            process.exit(0);
          }

          const headers = {
            Authorization: \`Bearer \${token}\`,
            Accept: "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "lukit-plugin-auto-register",
          };

          async function gh(path, init = {}) {
            const res = await fetch(\`https://api.github.com\${path}\`, {
              ...init,
              headers: { ...headers, ...(init.headers || {}) },
            });
            const text = await res.text();
            let data = null;
            try { data = text ? JSON.parse(text) : null; } catch { data = text; }
            return { ok: res.ok, status: res.status, data };
          }

          async function main() {
            // 1. 检查 registry.json 是否已收录该插件（按 id 或 repo 判重）
            const regRes = await gh(\`/repos/\${storeRepo}/contents/registry.json?ref=main\`);
            if (!regRes.ok) {
              throw new Error(\`读取 \${storeRepo}/registry.json 失败: HTTP \${regRes.status}\`);
            }
            const decoded = Buffer.from(regRes.data.content, "base64").toString("utf8");
            const parsed = JSON.parse(decoded);
            const isArrayRoot = Array.isArray(parsed);
            const list = isArrayRoot ? parsed : Array.isArray(parsed.plugins) ? parsed.plugins : [];

            const existing = list.find(
              (item) =>
                item &&
                (String(item.id || "").toLowerCase() === pluginId.toLowerCase() ||
                  String(item.repo || "").toLowerCase() === pluginRepo.toLowerCase())
            );
            if (existing) {
              console.log(\`✅ 插件 "\${pluginId}" (\${pluginRepo}) 已在 \${storeRepo}/registry.json 中注册，跳过重复提 PR。\`);
              // 可选：尝试触发商店同步工作流，若无 workflow 权限则静默等待商店定时同步
              const dispatch = await gh(\`/repos/\${storeRepo}/actions/workflows/sync-store.yml/dispatches\`, {
                method: "POST",
                body: JSON.stringify({ ref: "main" }),
              });
              if (dispatch.ok) {
                console.log("🚀 已触发 taolito/lukit-store 立即同步最新 Release。");
              }
              return;
            }

            // 2. 检查是否已存在该插件的未合并 PR，避免重复提 PR
            const branchName = \`register-plugin/\${pluginId}\`;
            const prsRes = await gh(\`/repos/\${storeRepo}/pulls?state=open&per_page=100\`);
            if (prsRes.ok && Array.isArray(prsRes.data)) {
              const dupPr = prsRes.data.find(
                (pr) =>
                  pr.head?.ref === branchName ||
                  String(pr.title || "").toLowerCase().includes(pluginId.toLowerCase()) ||
                  String(pr.body || "").toLowerCase().includes(pluginRepo.toLowerCase())
              );
              if (dupPr) {
                console.log(\`ℹ️ \${storeRepo} 已存在待合并注册 PR #\${dupPr.number} (\${dupPr.html_url})，跳过重复提 PR。\`);
                return;
              }
            }

            // 3. 决定推送目标仓库（有直接写权限则用主仓库，否则自动 Fork）
            const storeInfo = await gh(\`/repos/\${storeRepo}\`);
            if (!storeInfo.ok) throw new Error(\`读取 \${storeRepo} 信息失败: HTTP \${storeInfo.status}\`);
            const defaultBranch = storeInfo.data.default_branch || "main";
            const canPushDirect = Boolean(storeInfo.data.permissions?.push);

            const meRes = await gh("/user");
            if (!meRes.ok) throw new Error(\`读取当前 Token 用户失败: HTTP \${meRes.status}\`);
            const meLogin = meRes.data.login;

            let targetRepo = storeRepo;
            let headRef = branchName;
            if (!canPushDirect) {
              const forkRes = await gh(\`/repos/\${storeRepo}/forks\`, { method: "POST" });
              if (!forkRes.ok && forkRes.status !== 202) {
                throw new Error(\`Fork \${storeRepo} 失败: HTTP \${forkRes.status}\`);
              }
              targetRepo = \`\${meLogin}/\${storeRepo.split("/")[1]}\`;
              headRef = \`\${meLogin}:\${branchName}\`;
              await new Promise((r) => setTimeout(r, 3000));
            }

            // 4. 基于上游 main 创建或更新分支
            const mainRef = await gh(\`/repos/\${storeRepo}/git/ref/heads/\${defaultBranch}\`);
            if (!mainRef.ok) throw new Error(\`获取 \${defaultBranch} SHA 失败: HTTP \${mainRef.status}\`);
            const baseSha = mainRef.data.object.sha;

            const existingBranch = await gh(\`/repos/\${targetRepo}/git/ref/heads/\${branchName}\`);
            if (existingBranch.ok) {
              await gh(\`/repos/\${targetRepo}/git/refs/heads/\${branchName}\`, {
                method: "PATCH",
                body: JSON.stringify({ sha: baseSha, force: true }),
              });
            } else {
              const created = await gh(\`/repos/\${targetRepo}/git/refs\`, {
                method: "POST",
                body: JSON.stringify({ ref: \`refs/heads/\${branchName}\`, sha: baseSha }),
              });
              if (!created.ok) throw new Error(\`创建分支 \${branchName} 失败: HTTP \${created.status}\`);
            }

            // 5. 追加新插件条目并提交 registry.json
            const nextEntry = { id: pluginId, repo: pluginRepo, category };
            const nextList = [...list, nextEntry];
            const nextDoc = isArrayRoot ? nextList : { ...parsed, plugins: nextList };
            const nextContent = Buffer.from(\`\${JSON.stringify(nextDoc, null, 2)}\\n\`, "utf8").toString("base64");

            const branchFile = await gh(\`/repos/\${targetRepo}/contents/registry.json?ref=\${branchName}\`);
            const putRes = await gh(\`/repos/\${targetRepo}/contents/registry.json\`, {
              method: "PUT",
              body: JSON.stringify({
                message: \`feat(registry): register plugin \${pluginId}\`,
                content: nextContent,
                sha: branchFile.ok ? branchFile.data.sha : regRes.data.sha,
                branch: branchName,
              }),
            });
            if (!putRes.ok) throw new Error(\`更新 registry.json 失败: HTTP \${putRes.status}\`);

            // 6. 发起单个 PR
            const prRes = await gh(\`/repos/\${storeRepo}/pulls\`, {
              method: "POST",
              body: JSON.stringify({
                title: \`feat(registry): register plugin \${pluginId}\`,
                head: headRef,
                base: defaultBranch,
                body: [
                  \`自动注册插件 **\${pluginId}** 至 Lukit 官方插件商店：\`,
                  "",
                  "\`\`\`json",
                  JSON.stringify(nextEntry, null, 2),
                  "\`\`\`",
                  "",
                  \`源仓库：https://github.com/\${pluginRepo}\`,
                ].join("\\n"),
              }),
            });
            if (!prRes.ok) {
              throw new Error(\`创建 PR 失败: HTTP \${prRes.status} \${JSON.stringify(prRes.data)}\`);
            }
            console.log(\`🎉 已自动向 \${storeRepo} 提交注册 PR: \${prRes.data.html_url}\`);
          }

          main().catch((err) => {
            console.error(err instanceof Error ? err.message : String(err));
            process.exit(1);
          });
          EOF
`;
}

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

function readPluginManifestFromDir(sourceDir, projectDir) {
  const candidates = [
    path.join(sourceDir, "manifest.json"),
    path.join(projectDir, "manifest.json"),
  ];
  for (const p of candidates) {
    if (fs.existsSync(p)) {
      const parsed = JSON.parse(fs.readFileSync(p, "utf8"));
      if (!parsed.id || !PLUGIN_ID_RE.test(parsed.id)) {
        throw new Error(`manifest.json 中的插件 ID 无效: "${parsed.id || ""}"`);
      }
      return { manifest: parsed, manifestPath: p };
    }
  }
  throw new Error(`未在 ${sourceDir} 或 ${projectDir} 找到 manifest.json`);
}

function syncPluginToLukit({ projectDir, sourceDir, lukitHome, isBuiltDist }) {
  const { manifest, manifestPath } = readPluginManifestFromDir(sourceDir, projectDir);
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

async function runDevCommand(opts) {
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

function runUnlinkCommand(opts) {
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

function buildReadme(cfg) {
  const needsInstall = cfg.template !== "vanilla";
  return `# ${cfg.name}

> ${cfg.desc}

基于 \`@taolito/lukit-plugin-sdk\`（\`${cfg.template}\` 模板）创建的 Lukit 插件项目。

## 本地运行与自动注册热重载

${
  needsInstall
    ? `\`\`\`bash
npm install
npm run dev
\`\`\``
    : `\`\`\`bash
npm run dev
\`\`\``
}

运行后会自动将插件同步到 \`~/.lukit/plugins/${cfg.id}\` 并写入 \`~/.lukit/community-plugins.json\`；若 Lukit 正在运行，约 1.5 秒内会自动热重载，保存代码即时生效。

如需取消本地开发注册：

\`\`\`bash
npm run unlink
\`\`\`

## 打包与发布到官方插件商店

\`\`\`bash
npm run pack
\`\`\`

项目内置 \`.github/workflows/release-and-register.yml\`：
1. 推送 \`v*\` 标签（如 \`git tag v0.1.0 && git push origin v0.1.0\`）后会自动打包并发布 GitHub Release；
2. 若在仓库 Secrets 中配置了 \`LUKIT_STORE_TOKEN\`，首次发布会自动向 \`taolito/lukit-store\` 发起注册 PR；
3. **自动防重**：若插件已在 \`taolito/lukit-store/registry.json\` 中注册或已有未合并 PR，将自动跳过提 PR（不会产生重复 PR）。

触发关键词：${cfg.cmds.map((c) => `\`${c}\``).join(" / ")}。
`;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    return;
  }
  if (opts.version) {
    console.log(SDK_PKG.version);
    return;
  }

  if (opts.command === "dev") {
    await runDevCommand(opts);
    return;
  }
  if (opts.command === "link") {
    await runDevCommand({ ...opts, once: true });
    return;
  }
  if (opts.command === "unlink") {
    runUnlinkCommand(opts);
    return;
  }

  const cfg = await promptConfig(opts);
  if (!PLUGIN_ID_RE.test(cfg.id)) {
    console.error(`无效的插件 ID: "${cfg.id}"（仅允许小写字母、数字、- 和 _，且以字母或数字开头）`);
    process.exit(1);
  }

  const targetDir = path.resolve(process.cwd(), cfg.dir);
  if (fs.existsSync(targetDir)) {
    const existing = fs.readdirSync(targetDir);
    if (existing.length > 0 && !opts.force) {
      console.error(`目标目录非空: ${targetDir}\n如需覆盖请添加 --force 参数。`);
      process.exit(1);
    }
  }

  const files =
    cfg.template === "react-ts"
      ? buildReactTsFiles(cfg)
      : cfg.template === "vite-ts"
      ? buildViteTsFiles(cfg)
      : buildVanillaFiles(cfg);

  files["README.md"] = buildReadme(cfg);

  fs.mkdirSync(targetDir, { recursive: true });
  for (const [relPath, content] of Object.entries(files)) {
    const absPath = path.join(targetDir, relPath);
    fs.mkdirSync(path.dirname(absPath), { recursive: true });
    fs.writeFileSync(absPath, content, "utf8");
  }

  console.log(`\n✅ 已创建 Lukit 插件项目「${cfg.name}」(${cfg.template})`);
  console.log(`   目录: ${targetDir}\n`);
  console.log("下一步:");
  console.log(`  cd ${path.relative(process.cwd(), targetDir) || "."}`);
  if (cfg.template !== "vanilla") {
    console.log("  npm install");
  }
  console.log("  npm run dev    # 自动注册到本地 Lukit 并开启热重载");
  console.log("  npm run pack   # 生成可导入 Lukit 的 .zip 插件包与 SHA-256\n");
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
