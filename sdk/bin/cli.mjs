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
import path from "node:path";
import process from "node:process";
import readline from "node:readline/promises";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SDK_ROOT = path.resolve(__dirname, "..");
const SDK_PKG = JSON.parse(
  fs.readFileSync(path.join(SDK_ROOT, "package.json"), "utf8")
);

const VALID_TEMPLATES = ["vanilla", "vite-ts", "react-ts"];
const VALID_WINDOWS = ["embedded", "custom"];
const PLUGIN_ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;

function printHelp() {
  console.log(`
@taolito/lukit-plugin-sdk v${SDK_PKG.version} — Lukit 插件模板快速创建工具

用法:
  lukit-plugin create [plugin-id] [options]
  lukit-plugin init [plugin-id] [options]
  create-lukit-plugin [plugin-id] [options]

选项:
  -t, --template <type>   模板类型: vanilla (默认) | vite-ts | react-ts
  -d, --dir <path>        输出目录（默认与 plugin-id 同名）
  -n, --name <title>      插件展示名称（如 "JSON 格式化"）
      --desc <text>       插件简介
  -a, --author <name>     作者名（默认 "your-name"）
  -c, --cmd <a,b>         触发关键词，逗号分隔（默认使用 plugin-id）
  -w, --window <mode>     窗口模式: embedded (默认内嵌) | custom (独立浮窗)
  -y, --yes               跳过交互提示，使用参数与默认值直接生成
  -f, --force             允许写入非空目标目录
  -v, --version           显示版本号
  -h, --help              显示帮助信息

示例:
  lukit-plugin create my-tool
  lukit-plugin create json-tool -t react-ts -n "JSON 格式化" -c json,fmt -y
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
    template: "",
    name: "",
    desc: "",
    author: "",
    cmds: [],
    windowMode: "",
    yes: false,
    force: false,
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
    } else if (arg === "-t" || arg === "--template") {
      opts.template = String(argv[++i] || "").trim();
    } else if (arg === "-d" || arg === "--dir") {
      opts.dir = String(argv[++i] || "").trim();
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

    const dir = opts.dir || id;
    return {
      id,
      dir,
      template,
      name,
      desc,
      author,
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
    permissions: [
      "clipboard.read",
      "clipboard.write",
      "ui.notify",
      "theme.get",
      "fs.read",
      "fs.write",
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
    manifest.windowMode = {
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
    };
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
    </div>
    ${sdkScript}
    <script>
      window.addEventListener("DOMContentLoaded", async () => {
        if (!window.LukitSDK) return;
        const lukit = window.LukitSDK.createClient();
        lukit.onThemeChange((t) => {
          document.documentElement.dataset.theme = t.resolvedTheme;
        });
        const input = document.getElementById("greeting");
        const saveBtn = document.getElementById("saveBtn");
        try {
          const { value } = await lukit.storage.get("greeting");
          if (typeof value === "string") input.value = value;
        } catch {}
        saveBtn.addEventListener("click", async () => {
          await lukit.storage.set("greeting", input.value.trim() || "你好，Lukit！");
          await lukit.ui.notify("设置已保存");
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

lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

lukit.onInput((value) => {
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
    const { value } = await lukit.storage.get("greeting");
    const msg = typeof value === "string" && value ? value : "你好，Lukit！";
    await lukit.ui.notify(msg);
  } catch (err) {
    outputEl.textContent = \`通知失败：\${String(err)}\`;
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
    "scripts/pack.mjs": buildPackScript(false),
  };
}

function buildViteTsFiles(cfg) {
  const pkg = {
    name: `lukit-plugin-${cfg.id}`,
    version: "0.1.0",
    private: true,
    type: "module",
    scripts: {
      dev: "vite",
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

lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

lukit.onInput((value) => {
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
  const { value } = await lukit.storage.get<string>("greeting");
  await lukit.ui.notify(value || "你好，Lukit！");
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
  };
}

function buildReactTsFiles(cfg) {
  const pkg = {
    name: `lukit-plugin-${cfg.id}`,
    version: "0.1.0",
    private: true,
    type: "module",
    scripts: {
      dev: "vite",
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
    const offTheme = lukit.onThemeChange((theme) => {
      document.documentElement.dataset.theme = theme.resolvedTheme;
    });
    const offInput = lukit.onInput((value) => {
      setQuery(value);
    });
    return () => {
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
      const { value } = await lukit.storage.get<string>("greeting");
      await lukit.ui.notify(value || "你好，Lukit！");
    } catch (err) {
      setOutput(\`通知失败：\${String(err)}\`);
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
  };
}

function buildReadme(cfg) {
  const needsInstall = cfg.template !== "vanilla";
  return `# ${cfg.name}

> ${cfg.desc}

基于 \`@taolito/lukit-plugin-sdk\`（\`${cfg.template}\` 模板）创建的 Lukit 插件项目。

## 快速开始

${
  needsInstall
    ? `\`\`\`bash
npm install
npm run dev
\`\`\``
    : `零构建模板无需安装依赖，直接编辑 \`index.html\` / \`main.js\` / \`style.css\` 即可。`
}

## 打包与本地导入调试

\`\`\`bash
npm run pack
\`\`\`

执行后会在 \`release/\` 目录生成 \`${cfg.id}-v0.1.0.zip\` 并输出 \`SHA-256\`：
1. 打开 Lukit → 插件商店 → **导入本地插件包**，选择该 \`.zip\` 即可安装并热重载；
2. 触发关键词：${cfg.cmds.map((c) => `\`${c}\``).join(" / ")}。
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
  console.log("  npm run pack   # 生成可导入 Lukit 的 .zip 插件包与 SHA-256\n");
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
