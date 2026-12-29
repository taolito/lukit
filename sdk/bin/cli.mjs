#!/usr/bin/env node
/**
 * @taolito/lukit-plugin-sdk CLI — Lukit 插件模板快速创建工具（零外部依赖，Node.js >= 18）
 *
 * 用法：
 *   lukit-plugin create [plugin-id] [options]
 *   lukit-plugin validate [dir] [options]
 *   create-lukit-plugin [plugin-id] [options]
 *   npx @taolito/lukit-plugin-sdk create [plugin-id] [options]
 */

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import readline from "node:readline/promises";
import {
  PLUGIN_ID_RE,
  SDK_PKG,
  VALID_CATEGORIES,
  VALID_TEMPLATES,
  VALID_WINDOWS,
} from "./lib/constants.mjs";
import { runDevCommand, runUnlinkCommand } from "./lib/dev.mjs";
import { buildReadme } from "./lib/templatesCommon.mjs";
import {
  buildReactTsFiles,
  buildVanillaFiles,
  buildViteTsFiles,
} from "./lib/templatesProjects.mjs";
import { runValidateCommand } from "./lib/validate.mjs";

function printHelp() {
  console.log(`
@taolito/lukit-plugin-sdk v${SDK_PKG.version} — Lukit 插件模板创建与本地热重载工具

用法:
  lukit-plugin create [plugin-id] [options]   创建新插件项目（自带本地热重载与商店自动注册 Action）
  lukit-plugin validate [dir] [options]       校验插件 manifest.json 合法性与权限/入口一致性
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
    } else if (first === "validate" || first === "check") {
      opts.command = "validate";
      if (positionals[1] && !opts.dir) opts.dir = positionals[1];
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

  if (opts.command === "validate") {
    runValidateCommand(opts);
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

