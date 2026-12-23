import { readFileSync, writeFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const distPath = resolve(here, "../dist/lukit-sdk.js");
const outPath = resolve(here, "../lukit-sdk.js");

const esm = readFileSync(distPath, "utf8");
const body = esm
  .replace(/^export const LUKIT_PROTOCOL_VERSION\b/m, "const LUKIT_PROTOCOL_VERSION")
  .replace(/^export function createLukitClient\b/m, "function createLukitClient");

const banner = `/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（零构建浏览器版 JS，Protocol v2）
 * Auto-generated from sdk/lukit-sdk.ts by scripts/build-browser.mjs. Do not edit manually.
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
${body.trim()}

globalScope.LukitSDK = {
  LUKIT_PROTOCOL_VERSION: LUKIT_PROTOCOL_VERSION,
  createClient: createLukitClient,
  createLukitClient: createLukitClient,
};
})(typeof window !== "undefined" ? window : globalThis);
`;

writeFileSync(outPath, wrapped, "utf8");
console.log(`Generated ${outPath} (${wrapped.length} bytes)`);
