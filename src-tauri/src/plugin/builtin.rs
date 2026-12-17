use std::fs;

use crate::config::{load_enabled_plugins, save_enabled_plugins};
use crate::error::LukitResult;
use crate::paths::LukitPaths;

pub const BUILTIN_JSON_FORMATTER_ID: &str = "json-formatter";
const JSON_FORMATTER_VERSION: &str = "1.2.0";

pub const BUILTIN_CALCULATOR_ID: &str = "calculator";
const CALCULATOR_VERSION: &str = "1.0.0";

const JSON_MANIFEST_JSON: &str = r#"{
  "id": "json-formatter",
  "name": "JSON 格式化",
  "version": "1.2.0",
  "description": "格式化、压缩、校验 JSON，支持粘贴任意 JSON 字符串自动正则匹配",
  "author": "Lukit",
  "entry": "index.html",
  "styles": "styles.css",
  "permissions": [
    "clipboard.read",
    "clipboard.write",
    "fs.read",
    "fs.write"
  ],
  "features": [
    {
      "code": "format",
      "explain": "JSON 格式化",
      "cmds": ["json", "format", "格式化", "压缩", "校验"],
      "regexCmds": [
        "^\\s*\\{[\\s\\S]*\\}\\s*$",
        "^\\s*\\[[\\s\\S]*\\]\\s*$"
      ]
    }
  ]
}
"#;

const DEFAULT_DATA_JSON: &str = r#"{
  "indent": 2
}
"#;

const JSON_INDEX_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>JSON 格式化</title>
    <link rel="stylesheet" href="styles.css" />
  </head>
  <body>
    <div class="jf-root">
      <div class="jf-toolbar">
        <div class="jf-group">
          <button id="btn-paste" class="jf-btn">读取剪贴板</button>
          <button id="btn-format" class="jf-btn primary">格式化</button>
          <button id="btn-minify" class="jf-btn">压缩</button>
          <button id="btn-copy" class="jf-btn">复制结果</button>
        </div>
        <div class="jf-group">
          <select id="indent-select" class="jf-select" title="缩进空格数">
            <option value="2">2 空格</option>
            <option value="4">4 空格</option>
          </select>
          <button id="btn-test-deny" class="jf-btn warn" title="验证未声明的 shell.exec 权限会被 Rust 网关拦截">
            权限测试
          </button>
        </div>
      </div>

      <textarea
        id="json-input"
        class="jf-editor"
        spellcheck="false"
        placeholder='在此粘贴或通过顶部输入框输入 JSON，例如：{"name":"Lukit","fast":true}'
      ></textarea>

      <div id="jf-status" class="jf-status">就绪 · 运行于 plugin://json-formatter/ 沙箱</div>
    </div>
    <script src="main.js"></script>
  </body>
</html>
"#;

const JSON_STYLES_CSS: &str = r#":root {
  --jf-text: rgba(255, 255, 255, 0.92);
  --jf-muted: rgba(255, 255, 255, 0.56);
  --jf-card: rgba(255, 255, 255, 0.045);
  --jf-card-hover: rgba(255, 255, 255, 0.085);
  --jf-stroke: rgba(255, 255, 255, 0.09);
  --jf-editor-bg: rgba(0, 0, 0, 0.24);
  --jf-accent: #68c6f8;
  --jf-accent-soft: rgba(104, 198, 248, 0.14);
  --jf-accent-border: rgba(104, 198, 248, 0.34);
  --jf-ok: #78e09e;
  --jf-err: #f87171;
  --jf-warn: #f5b971;
}

:root[data-theme="light"] {
  --jf-text: rgba(24, 25, 28, 0.92);
  --jf-muted: rgba(24, 25, 28, 0.56);
  --jf-card: rgba(255, 255, 255, 0.78);
  --jf-card-hover: rgba(255, 255, 255, 0.96);
  --jf-stroke: rgba(0, 0, 0, 0.09);
  --jf-editor-bg: rgba(255, 255, 255, 0.84);
  --jf-accent: #0b66c3;
  --jf-accent-soft: rgba(11, 102, 195, 0.1);
  --jf-accent-border: rgba(11, 102, 195, 0.3);
  --jf-ok: #15803d;
  --jf-err: #dc2626;
  --jf-warn: #b45309;
}

* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

html,
body {
  width: 100%;
  height: 100%;
  background: transparent;
  color: var(--jf-text);
  font-family: "Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI",
    -apple-system, BlinkMacSystemFont, sans-serif;
}

.jf-root {
  display: flex;
  flex-direction: column;
  height: 100%;
  padding: 12px 16px 14px;
  gap: 10px;
}

.jf-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.jf-group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.jf-btn,
.jf-select {
  padding: 6px 12px;
  border-radius: 9px;
  border: 1px solid var(--jf-stroke);
  background: var(--jf-card);
  color: var(--jf-text);
  font-size: 12px;
  cursor: pointer;
  outline: none;
  transition: background 0.14s ease, border-color 0.14s ease;
}

.jf-btn:hover,
.jf-select:hover {
  background: var(--jf-card-hover);
}

.jf-btn.primary {
  background: var(--jf-accent-soft);
  border-color: var(--jf-accent-border);
  color: var(--jf-accent);
  font-weight: 600;
}

.jf-btn.warn {
  color: var(--jf-warn);
}

.jf-editor {
  flex: 1;
  width: 100%;
  resize: none;
  padding: 12px 14px;
  border-radius: 12px;
  border: 1px solid var(--jf-stroke);
  background: var(--jf-editor-bg);
  color: var(--jf-text);
  font-family: "Cascadia Code", Consolas, ui-monospace, SFMono-Regular, monospace;
  font-size: 12.5px;
  line-height: 1.55;
  outline: none;
}

.jf-editor:focus {
  border-color: var(--jf-accent-border);
}

.jf-status {
  font-size: 11.5px;
  color: var(--jf-muted);
  padding: 0 2px;
}

.jf-status.error {
  color: var(--jf-err);
}

.jf-status.ok {
  color: var(--jf-ok);
}
"#;

const JSON_MAIN_JS: &str = r#"(function () {
  let reqSeq = 0;
  const pending = new Map();

  const editor = document.getElementById("json-input");
  const statusEl = document.getElementById("jf-status");
  const indentSelect = document.getElementById("indent-select");

  function setStatus(text, kind) {
    statusEl.textContent = text;
    statusEl.className = "jf-status" + (kind ? " " + kind : "");
  }

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (!msg || typeof msg !== "object") return;

    if (msg.type === "lukit:theme") {
      document.documentElement.setAttribute("data-theme", msg.theme === "light" ? "light" : "dark");
      return;
    }

    if (msg.type === "lukit:input") {
      const incoming = typeof msg.value === "string" ? msg.value : "";
      editor.value = incoming;
      if (!incoming.trim()) {
        setStatus("就绪 · 等待输入或粘贴 JSON", "");
        return;
      }
      try {
        const parsed = JSON.parse(incoming);
        const indent = Number(indentSelect.value) || 2;
        editor.value = JSON.stringify(parsed, null, indent);
        setStatus(`已从顶部输入框实时格式化（${indent} 空格）`, "ok");
      } catch (err) {
        setStatus(`实时输入中 · 尚未构成有效 JSON：${err.message}`, "");
      }
      return;
    }

    if (msg.type !== "lukit:response") return;
    const handler = pending.get(msg.reqId);
    if (!handler) return;
    pending.delete(msg.reqId);
    if (msg.ok) handler.resolve(msg.data);
    else handler.reject(new Error(msg.error || "Unknown gateway error"));
  });

  function callGateway(action, payload = {}) {
    return new Promise((resolve, reject) => {
      const reqId = ++reqSeq;
      pending.set(reqId, { resolve, reject });
      window.parent.postMessage({ type: "lukit:invoke", reqId, action, payload }, "*");
    });
  }

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      window.parent.postMessage({ type: "lukit:escape" }, "*");
    }
  });

  callGateway("fs.read", {})
    .then((data) => {
      if (data && (data.indent === 2 || data.indent === 4)) {
        indentSelect.value = String(data.indent);
      }
    })
    .catch(() => {});

  indentSelect.addEventListener("change", () => {
    const indent = Number(indentSelect.value);
    callGateway("fs.write", { data: { indent } })
      .then(() => setStatus(`已保存缩进偏好（${indent} 空格）至 data.json`, "ok"))
      .catch((err) => setStatus(`保存偏好失败：${err.message}`, "error"));
  });

  document.getElementById("btn-paste").addEventListener("click", async () => {
    try {
      const res = await callGateway("clipboard.read");
      editor.value = res.text || "";
      setStatus("已通过权限网关读取剪贴板", "ok");
    } catch (err) {
      setStatus(`读取剪贴板失败：${err.message}`, "error");
    }
  });

  document.getElementById("btn-format").addEventListener("click", () => {
    try {
      const parsed = JSON.parse(editor.value);
      const indent = Number(indentSelect.value) || 2;
      editor.value = JSON.stringify(parsed, null, indent);
      setStatus(`格式化成功（${indent} 空格缩进）`, "ok");
    } catch (err) {
      setStatus(`JSON 语法错误：${err.message}`, "error");
    }
  });

  document.getElementById("btn-minify").addEventListener("click", () => {
    try {
      const parsed = JSON.parse(editor.value);
      editor.value = JSON.stringify(parsed);
      setStatus("已压缩为单行 JSON", "ok");
    } catch (err) {
      setStatus(`JSON 语法错误：${err.message}`, "error");
    }
  });

  document.getElementById("btn-copy").addEventListener("click", async () => {
    try {
      await callGateway("clipboard.write", { text: editor.value });
      setStatus("已通过权限网关写入剪贴板", "ok");
    } catch (err) {
      setStatus(`写入剪贴板失败：${err.message}`, "error");
    }
  });

  document.getElementById("btn-test-deny").addEventListener("click", async () => {
    try {
      await callGateway("shell.exec", { command: "echo", args: ["unauthorized"] });
      setStatus("意外成功（不应发生）", "error");
    } catch (err) {
      setStatus(`网关已成功拦截越权调用：${err.message}`, "ok");
    }
  });
})();
"#;

const CALC_MANIFEST_JSON: &str = r#"{
  "id": "calculator",
  "name": "快速计算器",
  "version": "1.0.0",
  "description": "输入四则运算表达式自动正则匹配并实时计算结果",
  "author": "Lukit",
  "entry": "index.html",
  "styles": "styles.css",
  "permissions": [
    "clipboard.write"
  ],
  "features": [
    {
      "code": "calc",
      "explain": "快速计算器",
      "cmds": ["calc", "calculator", "计算器", "算术"],
      "regexCmds": [
        "^\\s*[\\d(][\\d\\s.+\\-*/%^()]*[+\\-*/%^][\\d\\s.+\\-*/%^()]*\\d\\)?\\s*$"
      ]
    }
  ]
}
"#;

const CALC_INDEX_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>快速计算器</title>
    <link rel="stylesheet" href="styles.css" />
  </head>
  <body>
    <div class="calc-root">
      <div class="calc-card">
        <div class="calc-label">当前表达式</div>
        <div id="calc-expr" class="calc-expr">在顶部输入框输入表达式，如 (128 + 32) * 1.5</div>
        <div class="calc-divider"></div>
        <div class="calc-result-row">
          <div>
            <div class="calc-label">计算结果</div>
            <div id="calc-result" class="calc-result">—</div>
          </div>
          <button id="btn-copy-result" class="calc-btn">复制结果</button>
        </div>
      </div>
      <div id="calc-status" class="calc-status">支持 + - * / % ^ 与括号嵌套 · 实时响应顶部输入</div>
    </div>
    <script src="main.js"></script>
  </body>
</html>
"#;

const CALC_STYLES_CSS: &str = r#":root {
  --c-text: rgba(255, 255, 255, 0.92);
  --c-muted: rgba(255, 255, 255, 0.56);
  --c-card: rgba(255, 255, 255, 0.045);
  --c-stroke: rgba(255, 255, 255, 0.09);
  --c-accent: #68c6f8;
  --c-accent-soft: rgba(104, 198, 248, 0.14);
  --c-accent-border: rgba(104, 198, 248, 0.34);
  --c-ok: #78e09e;
  --c-err: #f87171;
}

:root[data-theme="light"] {
  --c-text: rgba(24, 25, 28, 0.92);
  --c-muted: rgba(24, 25, 28, 0.56);
  --c-card: rgba(255, 255, 255, 0.8);
  --c-stroke: rgba(0, 0, 0, 0.09);
  --c-accent: #0b66c3;
  --c-accent-soft: rgba(11, 102, 195, 0.1);
  --c-accent-border: rgba(11, 102, 195, 0.3);
  --c-ok: #15803d;
  --c-err: #dc2626;
}

* { box-sizing: border-box; margin: 0; padding: 0; }
html, body {
  width: 100%; height: 100%; background: transparent; color: var(--c-text);
  font-family: "Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", sans-serif;
}
.calc-root { display: flex; flex-direction: column; gap: 12px; padding: 18px 20px; height: 100%; }
.calc-card {
  border-radius: 12px; border: 1px solid var(--c-stroke); background: var(--c-card);
  padding: 18px 20px; display: flex; flex-direction: column; gap: 12px;
}
.calc-label { font-size: 11.5px; color: var(--c-muted); }
.calc-expr {
  font-family: "Cascadia Code", Consolas, monospace; font-size: 16px; color: var(--c-text);
  word-break: break-all;
}
.calc-divider { height: 1px; background: var(--c-stroke); }
.calc-result-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.calc-result {
  margin-top: 4px; font-family: "Cascadia Code", Consolas, monospace;
  font-size: 32px; font-weight: 600; color: var(--c-accent);
}
.calc-btn {
  padding: 8px 16px; border-radius: 9px; border: 1px solid var(--c-accent-border);
  background: var(--c-accent-soft); color: var(--c-accent); font-size: 13px;
  font-weight: 600; cursor: pointer;
}
.calc-status { font-size: 12px; color: var(--c-muted); }
.calc-status.ok { color: var(--c-ok); }
.calc-status.err { color: var(--c-err); }
"#;

const CALC_MAIN_JS: &str = r#"(function () {
  let reqSeq = 0;
  const pending = new Map();
  let lastResult = "";

  const exprEl = document.getElementById("calc-expr");
  const resultEl = document.getElementById("calc-result");
  const statusEl = document.getElementById("calc-status");

  function callGateway(action, payload = {}) {
    return new Promise((resolve, reject) => {
      const reqId = ++reqSeq;
      pending.set(reqId, { resolve, reject });
      window.parent.postMessage({ type: "lukit:invoke", reqId, action, payload }, "*");
    });
  }

  // 安全递归下降四则运算求值器（不使用 eval）
  function evalExpression(raw) {
    const tokens = [];
    let i = 0;
    while (i < raw.length) {
      const ch = raw[i];
      if (/\s/.test(ch)) { i++; continue; }
      if ("+-*/%^()".includes(ch)) { tokens.push(ch); i++; continue; }
      if (/[\d.]/.test(ch)) {
        let num = "";
        while (i < raw.length && /[\d.]/.test(raw[i])) num += raw[i++];
        const parsed = Number(num);
        if (!Number.isFinite(parsed)) throw new Error("无效数字");
        tokens.push(parsed);
        continue;
      }
      throw new Error("不支持的字符: " + ch);
    }
    let pos = 0;
    function parseExpr() {
      let left = parseTerm();
      while (tokens[pos] === "+" || tokens[pos] === "-") {
        const op = tokens[pos++];
        const right = parseTerm();
        left = op === "+" ? left + right : left - right;
      }
      return left;
    }
    function parseTerm() {
      let left = parsePow();
      while (tokens[pos] === "*" || tokens[pos] === "/" || tokens[pos] === "%") {
        const op = tokens[pos++];
        const right = parsePow();
        if (op === "*") left *= right;
        else if (op === "/") {
          if (right === 0) throw new Error("除数不能为 0");
          left /= right;
        } else left %= right;
      }
      return left;
    }
    function parsePow() {
      let base = parseUnary();
      if (tokens[pos] === "^") {
        pos++;
        base = Math.pow(base, parsePow());
      }
      return base;
    }
    function parseUnary() {
      if (tokens[pos] === "+") { pos++; return parseUnary(); }
      if (tokens[pos] === "-") { pos++; return -parseUnary(); }
      if (tokens[pos] === "(") {
        pos++;
        const val = parseExpr();
        if (tokens[pos] !== ")") throw new Error("缺少右括号");
        pos++;
        return val;
      }
      const val = tokens[pos++];
      if (typeof val !== "number") throw new Error("表达式语法不完整");
      return val;
    }
    if (tokens.length === 0) return null;
    const val = parseExpr();
    if (pos < tokens.length) throw new Error("多余符号");
    return Math.round(val * 1e12) / 1e12;
  }

  function updateInput(text) {
    const trimmed = (text || "").trim();
    if (!trimmed) {
      exprEl.textContent = "在顶部输入框输入表达式，如 (128 + 32) * 1.5";
      resultEl.textContent = "—";
      lastResult = "";
      statusEl.textContent = "支持 + - * / % ^ 与括号嵌套 · 实时响应顶部输入";
      statusEl.className = "calc-status";
      return;
    }
    exprEl.textContent = trimmed;
    try {
      const val = evalExpression(trimmed);
      lastResult = String(val);
      resultEl.textContent = lastResult;
      statusEl.textContent = "计算完成 · 点击右侧按钮可一键复制";
      statusEl.className = "calc-status ok";
    } catch (err) {
      lastResult = "";
      resultEl.textContent = "—";
      statusEl.textContent = err.message;
      statusEl.className = "calc-status err";
    }
  }

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (!msg || typeof msg !== "object") return;
    if (msg.type === "lukit:theme") {
      document.documentElement.setAttribute("data-theme", msg.theme === "light" ? "light" : "dark");
      return;
    }
    if (msg.type === "lukit:input") {
      updateInput(msg.value);
      return;
    }
    if (msg.type === "lukit:response") {
      const h = pending.get(msg.reqId);
      if (!h) return;
      pending.delete(msg.reqId);
      if (msg.ok) h.resolve(msg.data);
      else h.reject(new Error(msg.error || "Gateway error"));
    }
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      window.parent.postMessage({ type: "lukit:escape" }, "*");
    }
  });

  document.getElementById("btn-copy-result").addEventListener("click", async () => {
    if (!lastResult) return;
    try {
      await callGateway("clipboard.write", { text: lastResult });
      statusEl.textContent = `已复制结果 ${lastResult} 到剪贴板`;
      statusEl.className = "calc-status ok";
    } catch (err) {
      statusEl.textContent = `复制失败：${err.message}`;
      statusEl.className = "calc-status err";
    }
  });
})();
"#;

fn install_or_upgrade_plugin(
    paths: &LukitPaths,
    id: &str,
    version: &str,
    manifest: &str,
    html: &str,
    css: &str,
    js: &str,
    default_data: Option<&str>,
) -> LukitResult<()> {
    let dir = paths.plugin_dir(id);
    let manifest_path = dir.join("manifest.json");
    let needs_install = if manifest_path.exists() {
        fs::read_to_string(&manifest_path)
            .map(|raw| !raw.contains(&format!("\"version\": \"{version}\"")))
            .unwrap_or(true)
    } else {
        true
    };

    if needs_install {
        fs::create_dir_all(&dir)?;
        fs::write(&manifest_path, manifest)?;
        fs::write(dir.join("index.html"), html)?;
        fs::write(dir.join("styles.css"), css)?;
        fs::write(dir.join("main.js"), js)?;
        if let Some(data) = default_data {
            if !dir.join("data.json").exists() {
                fs::write(dir.join("data.json"), data)?;
            }
        }
    }

    let mut enabled = load_enabled_plugins(paths)?;
    if !enabled.iter().any(|existing| existing == id) {
        enabled.push(id.to_string());
        save_enabled_plugins(paths, &enabled)?;
    }

    Ok(())
}

/// 确保内置示例插件（JSON 格式化、快速计算器）落盘并启用
pub fn ensure_builtin_plugins(paths: &LukitPaths) -> LukitResult<()> {
    install_or_upgrade_plugin(
        paths,
        BUILTIN_JSON_FORMATTER_ID,
        JSON_FORMATTER_VERSION,
        JSON_MANIFEST_JSON,
        JSON_INDEX_HTML,
        JSON_STYLES_CSS,
        JSON_MAIN_JS,
        Some(DEFAULT_DATA_JSON),
    )?;
    install_or_upgrade_plugin(
        paths,
        BUILTIN_CALCULATOR_ID,
        CALCULATOR_VERSION,
        CALC_MANIFEST_JSON,
        CALC_INDEX_HTML,
        CALC_STYLES_CSS,
        CALC_MAIN_JS,
        None,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ensure_default_files;

    #[test]
    fn test_ensure_builtin_json_formatter() {
        let tmp = std::env::temp_dir().join(format!("lukit_builtin_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let paths = LukitPaths::from_root(tmp.clone());

        ensure_default_files(&paths).expect("defaults");
        ensure_builtin_plugins(&paths).expect("builtin");

        let plugin_dir = paths.plugin_dir(BUILTIN_JSON_FORMATTER_ID);
        assert!(plugin_dir.join("manifest.json").exists());
        assert!(plugin_dir.join("index.html").exists());
        assert!(plugin_dir.join("main.js").exists());
        assert!(plugin_dir.join("styles.css").exists());
        assert!(plugin_dir.join("data.json").exists());

        let calc_dir = paths.plugin_dir(BUILTIN_CALCULATOR_ID);
        assert!(calc_dir.join("manifest.json").exists());

        let enabled = load_enabled_plugins(&paths).expect("enabled");
        assert!(enabled.contains(&BUILTIN_JSON_FORMATTER_ID.to_string()));
        assert!(enabled.contains(&BUILTIN_CALCULATOR_ID.to_string()));

        let _ = fs::remove_dir_all(&tmp);
    }
}
