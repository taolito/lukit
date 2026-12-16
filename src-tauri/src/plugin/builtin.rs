use std::fs;

use crate::config::{load_enabled_plugins, save_enabled_plugins};
use crate::error::LukitResult;
use crate::paths::LukitPaths;

pub const BUILTIN_JSON_FORMATTER_ID: &str = "json-formatter";

const MANIFEST_JSON: &str = r#"{
  "id": "json-formatter",
  "name": "JSON 格式化工具",
  "version": "1.0.0",
  "description": "内置示例插件：格式化、压缩、校验 JSON，并演示 Lukit 权限网关",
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
      "explain": "JSON 格式化与校验",
      "cmds": ["json", "format", "格式化", "压缩", "校验"]
    }
  ]
}
"#;

const DEFAULT_DATA_JSON: &str = r#"{
  "indent": 2
}
"#;

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>JSON 格式化工具</title>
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
            测试越权拦截
          </button>
        </div>
      </div>

      <textarea
        id="json-input"
        class="jf-editor"
        spellcheck="false"
        placeholder='在此粘贴或输入 JSON，例如：{"name":"Lukit","fast":true}'
      ></textarea>

      <div id="jf-status" class="jf-status">就绪 · 运行于 plugin://json-formatter/ 沙箱协议</div>
    </div>
    <script src="main.js"></script>
  </body>
</html>
"#;

const STYLES_CSS: &str = r#"* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

html,
body {
  width: 100%;
  height: 100%;
  background: transparent;
  color: rgba(245, 247, 252, 0.94);
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI",
    "PingFang SC", sans-serif;
}

.jf-root {
  display: flex;
  flex-direction: column;
  height: 100%;
  padding: 12px 14px;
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
  padding: 5px 11px;
  border-radius: 9999px;
  border: 1px solid rgba(255, 255, 255, 0.16);
  background: rgba(255, 255, 255, 0.06);
  color: inherit;
  font-size: 12px;
  cursor: pointer;
  outline: none;
}

.jf-btn:hover {
  background: rgba(168, 199, 250, 0.18);
  border-color: rgba(168, 199, 250, 0.36);
}

.jf-btn.primary {
  background: rgba(168, 199, 250, 0.22);
  border-color: rgba(168, 199, 250, 0.45);
  color: #a8c7fa;
  font-weight: 600;
}

.jf-btn.warn {
  border-color: rgba(245, 185, 113, 0.35);
  color: #f5b971;
}

.jf-editor {
  flex: 1;
  width: 100%;
  resize: none;
  padding: 12px;
  border-radius: 16px;
  border: 1px solid rgba(255, 255, 255, 0.12);
  background: rgba(12, 14, 20, 0.45);
  color: rgba(245, 247, 252, 0.95);
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 13px;
  line-height: 1.55;
  outline: none;
}

.jf-editor:focus {
  border-color: rgba(168, 199, 250, 0.45);
}

.jf-status {
  font-size: 12px;
  color: rgba(210, 216, 228, 0.72);
  padding: 2px 4px;
}

.jf-status.error {
  color: #f87171;
}

.jf-status.ok {
  color: #86efac;
}
"#;

const MAIN_JS: &str = r#"(function () {
  // 轻量级 Lukit Plugin SDK（通过 postMessage 经由宿主转发至 Rust 权限网关）
  let reqSeq = 0;
  const pending = new Map();

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (!msg || msg.type !== "lukit:response") return;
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

  // Esc 透传给宿主返回搜索框
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      window.parent.postMessage({ type: "lukit:escape" }, "*");
    }
  });

  const editor = document.getElementById("json-input");
  const statusEl = document.getElementById("jf-status");
  const indentSelect = document.getElementById("indent-select");

  function setStatus(text, kind) {
    statusEl.textContent = text;
    statusEl.className = "jf-status" + (kind ? " " + kind : "");
  }

  // 启动时读取插件私有 data.json（校验 fs.read 权限）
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

/// 确保内置示例插件 `json-formatter` 落盘到 `~/.lukit/plugins/json-formatter/`
pub fn ensure_builtin_plugins(paths: &LukitPaths) -> LukitResult<()> {
    let dir = paths.plugin_dir(BUILTIN_JSON_FORMATTER_ID);
    let manifest_path = dir.join("manifest.json");
    if manifest_path.exists() {
        return Ok(());
    }

    fs::create_dir_all(&dir)?;
    fs::write(&manifest_path, MANIFEST_JSON)?;
    fs::write(dir.join("index.html"), INDEX_HTML)?;
    fs::write(dir.join("styles.css"), STYLES_CSS)?;
    fs::write(dir.join("main.js"), MAIN_JS)?;
    fs::write(dir.join("data.json"), DEFAULT_DATA_JSON)?;

    let mut enabled = load_enabled_plugins(paths)?;
    if !enabled.iter().any(|id| id == BUILTIN_JSON_FORMATTER_ID) {
        enabled.push(BUILTIN_JSON_FORMATTER_ID.to_string());
        save_enabled_plugins(paths, &enabled)?;
    }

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

        let enabled = load_enabled_plugins(&paths).expect("enabled");
        assert!(enabled.contains(&BUILTIN_JSON_FORMATTER_ID.to_string()));

        let _ = fs::remove_dir_all(&tmp);
    }
}
