use serde_json::json;

pub(super) fn build_standalone_init_script(
    plugin_id: &str,
    label: &str,
    mode: &str,
    feature_code: Option<&str>,
    theme: &str,
    material: &str,
    reusable: bool,
    in_taskbar: bool,
    params: Option<&serde_json::Value>,
    prewarmed: bool,
) -> String {
    let ctx = json!({
        "pluginId": plugin_id,
        "label": label,
        "mode": mode,
        "featureCode": feature_code,
        "reusable": reusable,
        "inTaskbar": in_taskbar,
        "params": params.cloned().unwrap_or(serde_json::Value::Null),
        "prewarmed": prewarmed,
    });
    let initial_theme = json!({
        "theme": theme,
        "material": material,
    });
    let esc_guard = if mode == "fullscreen-overlay" {
        r#"
  var lastEscAt = 0;
  window.addEventListener("keydown", function(e) {
    if (e.key !== "Escape") return;
    var now = Date.now();
    // 若插件已调用 preventDefault()（例如退出当前标注工具/文本框），放行一次；
    // 但若 600ms 内连续双击 Esc，则强制执行防卡死退出兜底。
    if (e.defaultPrevented && now - lastEscAt > 600) {
      lastEscAt = now;
      return;
    }
    lastEscAt = 0;
    try {
      if (ctx.reusable) {
        window.__lukitNativeInvoke("window.hide", { label: ctx.label, target: "plugin" });
      } else {
        window.__lukitNativeInvoke("window.close", { label: ctx.label });
      }
    } catch (_) {}
  }, false);
"#
    } else if in_taskbar {
        r#"
  window.addEventListener("keydown", function(e) {
    if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
    try {
      if (ctx.reusable) {
        window.__lukitNativeInvoke("window.hide", { label: ctx.label, target: "plugin" });
      } else {
        window.__lukitNativeInvoke("window.close", { label: ctx.label });
      }
    } catch (_) {}
  }, false);
"#
    } else {
        ""
    };

    format!(
        r##"(function() {{
  var ctx = {ctx};
  var themeState = {initial_theme};
  function resolveTheme(mode) {{
    if (mode === "light" || mode === "dark") return mode;
    return window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }}
  function buildThemeMsg() {{
    var resolved = resolveTheme(themeState.theme);
    var accent = typeof themeState.accent === "string" && themeState.accent
      ? themeState.accent
      : (resolved === "light" ? "#0b66c3" : "#68c6f8");
    return {{
      protocolVersion: 2,
      type: "lukit:theme",
      theme: resolved,
      resolvedTheme: resolved,
      rawTheme: themeState.theme || "dark",
      material: themeState.material || "mica",
      accent: accent
    }};
  }}
  function resolveSelfOrigin() {{
    try {{
      var origin = window.location && window.location.origin;
      return origin && origin !== "null" ? origin : "*";
    }} catch (_) {{
      return "*";
    }}
  }}
  function publishTheme() {{
    var msg = buildThemeMsg();
    window.__LUKIT_THEME__ = msg;
    if (document.documentElement) {{
      document.documentElement.setAttribute("data-resolved-theme", msg.resolvedTheme);
      document.documentElement.setAttribute("data-material", msg.material);
    }}
    try {{ window.postMessage(msg, resolveSelfOrigin()); }} catch (_) {{}}
  }}
  window.__lukitDispatchHostMessage = function(msg) {{
    if (!msg || typeof msg !== "object") return;
    try {{ window.postMessage(msg, resolveSelfOrigin()); }} catch (_) {{}}
  }};
  window.__lukitApplyTheme = function(next) {{
    if (next && typeof next === "object") {{
      if (typeof next.theme === "string") themeState.theme = next.theme;
      if (typeof next.material === "string") themeState.material = next.material;
    }}
    publishTheme();
  }};
  if (window.matchMedia) {{
    try {{
      window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", function() {{
        if (themeState.theme === "system") publishTheme();
      }});
    }} catch (_) {{}}
  }}
  var standaloneEnterSeq = 0;
  function publishFeature(forceEmit) {{
    if (!forceEmit && !ctx.featureCode && (ctx.params === undefined || ctx.params === null)) return;
    try {{
      var resolved = themeState.theme === "system"
        ? (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark")
        : themeState.theme;
      window.postMessage({{
        protocolVersion: 2,
        type: "lukit:enter",
        enterSeq: ++standaloneEnterSeq,
        pluginId: ctx.pluginId,
        featureCode: ctx.featureCode || "",
        name: "",
        version: "",
        route: null,
        params: ctx.params !== undefined ? ctx.params : null,
        attachment: null,
        attachmentSeq: null,
        input: {{ value: "", rev: 0, source: "enter" }},
        theme: {{
          theme: resolved,
          resolvedTheme: resolved,
          material: themeState.material || "mica",
          accent: (typeof themeState.accent === "string" && themeState.accent)
            ? themeState.accent
            : (resolved === "light" ? "#0b66c3" : "#68c6f8")
        }},
        visible: true,
        pinned: false,
        standalone: true
      }}, resolveSelfOrigin());
    }} catch (_) {{}}
  }}
  window.__lukitApplyFeature = function(nextFeatureCode, nextParams) {{
    ctx.prewarmed = false;
    var hasFeature = typeof nextFeatureCode === "string" && nextFeatureCode.trim().length > 0;
    if (hasFeature) {{
      ctx.featureCode = nextFeatureCode.trim();
    }}
    if (arguments.length >= 2) {{
      ctx.params = nextParams === undefined ? null : nextParams;
    }}
    if (ctx.featureCode || arguments.length >= 2) {{
      publishFeature(true);
    }}
  }};
  publishTheme();
  window.addEventListener("DOMContentLoaded", function() {{
    publishTheme();
    if (!ctx.prewarmed) {{
      publishFeature();
    }}
  }}, {{ once: true }});
  window.__LUKIT_STANDALONE__ = ctx;
  window.__lukitNativeInvoke = function(action, payload) {{
    if (action === "context.get") {{
      return Promise.resolve({{
        standalone: true,
        pluginId: ctx.pluginId,
        featureCode: ctx.featureCode || null,
        label: ctx.label,
        mode: ctx.mode,
        params: ctx.params !== undefined ? ctx.params : null
      }});
    }}
    if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {{
      return Promise.reject(new Error("Lukit standalone IPC bridge unavailable"));
    }}
    return window.__TAURI_INTERNALS__.invoke("plugin_invoke", {{
      pluginId: ctx.pluginId,
      action: action,
      payload: payload || {{}}
    }});
  }};{esc_guard}
}})();"##,
    )
}

