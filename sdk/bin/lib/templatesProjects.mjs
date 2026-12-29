import fs from "node:fs";
import path from "node:path";
import { SDK_PKG, SDK_ROOT } from "./constants.mjs";
import {
  buildIconSvg,
  buildManifest,
  buildPackScript,
  buildReleaseAndRegisterWorkflow,
  buildSettingsHtml,
  buildVanillaDevScript,
} from "./templatesCommon.mjs";

export function buildVanillaFiles(cfg) {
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

export function buildViteTsFiles(cfg) {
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

export function buildReactTsFiles(cfg) {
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

