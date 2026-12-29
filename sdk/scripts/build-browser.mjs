import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const here = dirname(fileURLToPath(import.meta.url));
const distRoot = resolve(here, "../dist");
const entryPath = resolve(distRoot, "lukit-sdk.js");
const outPath = resolve(here, "../lukit-sdk.js");

function resolveLocalModule(fromFile, specifier) {
  if (!specifier.startsWith("./") && !specifier.startsWith("../")) {
    throw new Error(
      `Unsupported external import "${specifier}" in ${relative(distRoot, fromFile)}`
    );
  }
  const base = resolve(dirname(fromFile), specifier);
  for (const candidate of [base, `${base}.js`, resolve(base, "index.js")]) {
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
  }
  throw new Error(
    `Cannot resolve import "${specifier}" from ${relative(distRoot, fromFile)}`
  );
}

const stripComments = (text) =>
  text.replace(/\/\*[\s\S]*?\*\//g, " ").replace(/\/\/[^\n]*/g, " ");

function parseNamedList(raw) {
  return stripComments(raw)
    .split(",")
    .map((p) => p.trim())
    .filter(Boolean)
    .map((part) => {
      const m = part.match(/^([A-Za-z_$][\w$]*)\s+as\s+([A-Za-z_$][\w$]*)$/);
      if (m) return { imported: m[1], local: m[2] };
      if (/^[A-Za-z_$][\w$]*$/.test(part)) return { imported: part, local: part };
      throw new Error(`Unsupported specifier item: "${part}"`);
    });
}

function skipString(code, i) {
  const quote = code[i++];
  while (i < code.length) {
    if (code[i] === "\\") i += 2;
    else if (code[i++] === quote) break;
  }
  return i;
}

function skipComment(code, i) {
  if (code[i] === "/" && code[i + 1] === "/") {
    i += 2;
    while (i < code.length && code[i] !== "\n") i++;
    return i;
  }
  if (code[i] === "/" && code[i + 1] === "*") {
    i += 2;
    while (i < code.length && !(code[i] === "*" && code[i + 1] === "/")) i++;
    return i + 2;
  }
  return i;
}

function skipTemplateChunk(code, i, braceDepth, templateStack) {
  while (i < code.length) {
    if (code[i] === "\\") {
      i += 2;
    } else if (code[i] === "`") {
      return { index: i + 1, braceDepth };
    } else if (code[i] === "$" && code[i + 1] === "{") {
      templateStack.push(braceDepth);
      return { index: i + 2, braceDepth: braceDepth + 1 };
    } else {
      i++;
    }
  }
  return { index: i, braceDepth };
}

function skipWsAndComments(code, i) {
  while (i < code.length) {
    if (/\s/.test(code[i])) {
      i++;
      continue;
    }
    const next = skipComment(code, i);
    if (next !== i) {
      i = next;
      continue;
    }
    break;
  }
  return i;
}

function readStatementEnd(code, i) {
  while (i < code.length) {
    if (code[i] === "'" || code[i] === '"') {
      i = skipString(code, i);
      continue;
    }
    const next = skipComment(code, i);
    if (next !== i) {
      i = next;
      continue;
    }
    if (code[i] === ";") return i + 1;
    i++;
  }
  return code.length;
}

const isRegexStartContext = (prev) =>
  prev === "" ||
  /^[(\[{,;:=!&|?~^+\-*%<>]$/.test(prev) ||
  /^(return|throw|case|in|of|typeof|void|delete|new|else|do|yield|await)$/.test(prev);

function scanModule(filePath) {
  const source = readFileSync(filePath, "utf8");
  const len = source.length;
  const deps = [];
  const replacements = [];
  const exportsList = [];

  let i = 0;
  let braceDepth = 0;
  const templateStack = [];
  let atStatementStart = true;
  let prevToken = "";

  while (i < len) {
    const ch = source[i];
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    const afterComment = skipComment(source, i);
    if (afterComment !== i) {
      i = afterComment;
      continue;
    }
    if (ch === "'" || ch === '"') {
      i = skipString(source, i);
      atStatementStart = false;
      prevToken = "str";
      continue;
    }
    if (ch === "`") {
      const res = skipTemplateChunk(source, i + 1, braceDepth, templateStack);
      i = res.index;
      braceDepth = res.braceDepth;
      atStatementStart = false;
      prevToken = "tpl";
      continue;
    }
    if (ch === "/" && isRegexStartContext(prevToken)) {
      i++;
      let inClass = false;
      while (i < len && source[i] !== "\n") {
        if (source[i] === "\\") i += 2;
        else if (source[i] === "[") { inClass = true; i++; }
        else if (source[i] === "]") { inClass = false; i++; }
        else if (source[i] === "/" && !inClass) {
          i++;
          while (i < len && /[a-z]/i.test(source[i])) i++;
          break;
        } else i++;
      }
      atStatementStart = false;
      prevToken = "regex";
      continue;
    }
    if (ch === "{") {
      braceDepth++;
      atStatementStart = true;
      prevToken = "{";
      i++;
      continue;
    }
    if (ch === "}") {
      braceDepth = Math.max(0, braceDepth - 1);
      if (templateStack.length > 0 && templateStack[templateStack.length - 1] === braceDepth) {
        templateStack.pop();
        const res = skipTemplateChunk(source, i + 1, braceDepth, templateStack);
        i = res.index;
        braceDepth = res.braceDepth;
        atStatementStart = false;
        prevToken = "tpl";
        continue;
      }
      atStatementStart = braceDepth === 0;
      prevToken = "}";
      i++;
      continue;
    }
    if (ch === ";") {
      atStatementStart = braceDepth === 0;
      prevToken = ";";
      i++;
      continue;
    }

    if (/[A-Za-z_$]/.test(ch)) {
      const wordStart = i;
      while (i < len && /[A-Za-z0-9_$]/.test(source[i])) i++;
      const word = source.slice(wordStart, i);

      if (braceDepth === 0 && atStatementStart && word === "import") {
        const nextCh = source[skipWsAndComments(source, i)];
        if (nextCh !== "(" && nextCh !== ".") {
          const stmtEnd = readStatementEnd(source, wordStart);
          const stmt = stripComments(source.slice(wordStart, stmtEnd)).trim();
          let m;
          if ((m = stmt.match(/^import\s+["']([^"']+)["']\s*;?$/))) {
            deps.push(resolveLocalModule(filePath, m[1]));
            replacements.push({ start: wordStart, end: stmtEnd, render: () => "" });
          } else if ((m = stmt.match(/^import\s+\*\s+as\s+([A-Za-z_$][\w$]*)\s+from\s+["']([^"']+)["']\s*;?$/))) {
            const depPath = resolveLocalModule(filePath, m[2]);
            const alias = m[1];
            deps.push(depPath);
            replacements.push({ start: wordStart, end: stmtEnd, render: (v) => `const ${alias} = ${v(depPath)};` });
          } else if ((m = stmt.match(/^import\s+\{([\s\S]*?)\}\s+from\s+["']([^"']+)["']\s*;?$/))) {
            const items = parseNamedList(m[1]);
            const depPath = resolveLocalModule(filePath, m[2]);
            deps.push(depPath);
            const bindings = items.map((x) => (x.imported === x.local ? x.local : `${x.imported}: ${x.local}`)).join(", ");
            replacements.push({
              start: wordStart,
              end: stmtEnd,
              render: (v) => (items.length ? `const { ${bindings} } = ${v(depPath)};` : ""),
            });
          } else if ((m = stmt.match(/^import\s+([A-Za-z_$][\w$]*)\s+from\s+["']([^"']+)["']\s*;?$/))) {
            const depPath = resolveLocalModule(filePath, m[2]);
            const defName = m[1];
            deps.push(depPath);
            replacements.push({ start: wordStart, end: stmtEnd, render: (v) => `const ${defName} = ${v(depPath)}.default;` });
          } else {
            throw new Error(`Unsupported import syntax in ${relative(distRoot, filePath)}: ${stmt}`);
          }
          i = stmtEnd;
          atStatementStart = true;
          prevToken = ";";
          continue;
        }
      }

      if (braceDepth === 0 && atStatementStart && word === "export") {
        const afterExport = skipWsAndComments(source, i);
        const rest = source.slice(afterExport);

        if (rest.startsWith("{")) {
          const stmtEnd = readStatementEnd(source, wordStart);
          const stmt = stripComments(source.slice(wordStart, stmtEnd)).trim();
          const reexport = stmt.match(/^export\s+\{([\s\S]*?)\}\s+from\s+["']([^"']+)["']\s*;?$/);
          if (reexport) {
            const depPath = resolveLocalModule(filePath, reexport[2]);
            deps.push(depPath);
            for (const { imported, local } of parseNamedList(reexport[1])) {
              exportsList.push({ kind: "reexport-named", depPath, imported, exported: local });
            }
          } else {
            const localExp = stmt.match(/^export\s+\{([\s\S]*?)\}\s*;?$/);
            if (!localExp) throw new Error(`Unsupported export syntax in ${relative(distRoot, filePath)}: ${stmt}`);
            for (const { imported, local } of parseNamedList(localExp[1])) {
              exportsList.push({ kind: "local", local: imported, exported: local });
            }
          }
          replacements.push({ start: wordStart, end: stmtEnd, render: () => "" });
          i = stmtEnd;
          atStatementStart = true;
          prevToken = ";";
          continue;
        }

        if (rest.startsWith("*")) {
          const stmtEnd = readStatementEnd(source, wordStart);
          const stmt = stripComments(source.slice(wordStart, stmtEnd)).trim();
          const star = stmt.match(/^export\s+\*\s+from\s+["']([^"']+)["']\s*;?$/);
          if (!star) throw new Error(`Unsupported star export in ${relative(distRoot, filePath)}: ${stmt}`);
          const depPath = resolveLocalModule(filePath, star[1]);
          deps.push(depPath);
          exportsList.push({ kind: "star", depPath });
          replacements.push({ start: wordStart, end: stmtEnd, render: () => "" });
          i = stmtEnd;
          atStatementStart = true;
          prevToken = ";";
          continue;
        }

        const decl = rest.match(/^(?:async\s+function|function|class|const|let|var)\s+([A-Za-z_$][\w$]*)/);
        if (decl) {
          exportsList.push({ kind: "local", local: decl[1], exported: decl[1] });
          replacements.push({ start: wordStart, end: afterExport, render: () => "" });
          i = afterExport;
          atStatementStart = false;
          prevToken = "export";
          continue;
        }

        if (/^default\b/.test(rest)) {
          exportsList.push({ kind: "local", local: "__default", exported: "default" });
          replacements.push({ start: wordStart, end: afterExport + 7, render: () => "const __default =" });
          i = afterExport + 7;
          atStatementStart = false;
          prevToken = "=";
          continue;
        }

        throw new Error(`Unsupported export statement in ${relative(distRoot, filePath)}: ${rest.slice(0, 60)}`);
      }

      atStatementStart = false;
      prevToken = word;
      continue;
    }

    atStatementStart = false;
    prevToken = ch;
    i++;
  }

  return { filePath, source, deps, replacements, exportsList };
}

// Topological post-order sort from entry
const ordered = [];
const visiting = new Set();
const visited = new Set();

function visit(filePath) {
  if (visited.has(filePath)) return;
  if (visiting.has(filePath)) {
    throw new Error(`Circular dependency detected involving ${relative(distRoot, filePath)}`);
  }
  visiting.add(filePath);
  const mod = scanModule(filePath);
  for (const dep of mod.deps) visit(dep);
  visiting.delete(filePath);
  visited.add(filePath);
  ordered.push(mod);
}

visit(entryPath);

const modVarMap = new Map(ordered.map((mod, idx) => [mod.filePath, `__mod_${idx}`]));
const modVarOf = (fp) => {
  const name = modVarMap.get(fp);
  if (!name) throw new Error(`Missing module var for ${fp}`);
  return name;
};

const chunks = ordered.map((mod) => {
  let out = "";
  let cursor = 0;
  for (const rep of mod.replacements) {
    out += mod.source.slice(cursor, rep.start) + rep.render(modVarOf);
    cursor = rep.end;
  }
  out += mod.source.slice(cursor);

  const exportEntries = mod.exportsList.map((exp) => {
    if (exp.kind === "star") return `...${modVarOf(exp.depPath)}`;
    if (exp.kind === "reexport-named") return `${exp.exported}: ${modVarOf(exp.depPath)}.${exp.imported}`;
    return exp.local === exp.exported ? exp.local : `${exp.exported}: ${exp.local}`;
  });
  const relLabel = relative(distRoot, mod.filePath).replace(/\\/g, "/");
  return `// --- ${relLabel} ---\nconst ${modVarOf(mod.filePath)} = (() => {\n${out.trim()}\nreturn { ${exportEntries.join(", ")} };\n})();`;
});

const entryVar = modVarOf(entryPath);
const banner = `/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（零构建浏览器版 JS，Protocol v2）
 * Auto-generated from sdk/lukit-sdk.ts & sdk/src/client/* by scripts/build-browser.mjs. Do not edit manually.
 *
 * 用法（无需打包器，直接在插件 index.html 中引入）：
 *   <script src="lukit-sdk.js"></script>
 *   <script>
 *     const lukit = window.LukitSDK.createClient();
 *     lukit.onEnter((ev) => console.log(ev));
 *   </script>
 */
`;

const wrapped = `${banner}(function (globalScope) {
"use strict";

${chunks.join("\n\n")}

globalScope.LukitSDK = {
  LUKIT_PROTOCOL_VERSION: ${entryVar}.LUKIT_PROTOCOL_VERSION,
  createClient: ${entryVar}.createLukitClient,
  createLukitClient: ${entryVar}.createLukitClient,
};
})(typeof window !== "undefined" ? window : globalThis);
`;

// Verify generated browser bundle syntax & runtime export surface
const sandboxGlobal = {};
const sandbox = vm.createContext({
  window: undefined,
  globalThis: sandboxGlobal,
  setTimeout,
  clearTimeout,
});
new vm.Script(wrapped, { filename: "lukit-sdk.js" }).runInContext(sandbox);
const sdk = sandboxGlobal.LukitSDK;
if (
  !sdk ||
  sdk.LUKIT_PROTOCOL_VERSION !== 2 ||
  typeof sdk.createClient !== "function" ||
  typeof sdk.createLukitClient !== "function"
) {
  throw new Error("Generated lukit-sdk.js failed runtime LukitSDK export check");
}
const smokeClient = sdk.createClient();
if (
  typeof smokeClient.invoke !== "function" ||
  typeof smokeClient.onSettingsChanged !== "function" ||
  typeof smokeClient.runtime?.invoke !== "function"
) {
  throw new Error("Generated lukit-sdk.js failed client method smoke check");
}
smokeClient.dispose();

writeFileSync(outPath, wrapped, "utf8");
console.log(
  `Generated ${outPath} (${wrapped.length} bytes, ${ordered.length} modules bundled)`
);
