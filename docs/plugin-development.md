# Lukit 插件开发指南

Lukit 插件运行在受限的 `iframe` 沙箱（`plugin://<plugin-id>/`）中，所有系统级能力均通过宿主 `PluginHostView` 转发至 Rust 权限网关（`plugin::gateway`）进行强校验后执行。启动时仅解析 `manifest.json` 建索引，点击触发时才懒加载插件代码。

## 1. 目录结构

每个插件位于 `~/.lukit/plugins/<plugin-id>/`，典型目录如下：

```text
~/.lukit/plugins/my-plugin/
├── manifest.json       # 插件清单（必需）
├── index.html          # 插件入口页面（与 manifest.entry 对应）
├── main.js             # 插件逻辑脚本
├── styles.css          # 插件样式
├── lukit-sdk.js        # 可选：直接拷贝仓库 sdk/lukit-sdk.js 零构建使用
├── data.json           # 运行时由 fs.write 自动创建（插件升级时自动保留）
├── sync-data.json      # 运行时由 sync.write 自动创建（参与 WebDAV 同步，升级保留）
├── blobs/              # 运行时由 storage.writeBlob 创建（升级保留）
└── bin/                # 可选：Sidecar 原生可执行文件（仅声明 sidecar 时需要）
```

> 插件 `id` 仅允许 ASCII 字母、数字、`-`、`_`、`.`，长度不超过 64，且不能以 `.` 开头或包含 `..`。

## 2. `manifest.json` 完整规范

```json
{
  "id": "qr-toolkit",
  "name": "二维码工具箱",
  "version": "1.0.0",
  "description": "支持截图/剪贴板识别二维码、生成自定义二维码并一键保存或粘贴",
  "author": "YourName",
  "entry": "index.html",
  "styles": "styles.css",
  "permissions": [
    "clipboard.read",
    "clipboard.write",
    "clipboard.readImage",
    "clipboard.writeImage",
    "dialog.openFile",
    "dialog.saveFile",
    "screen.capture",
    "window.hideAndPaste",
    "http.fetch:api.example.com",
    "secrets.manage",
    "secrets.use"
  ],
  "features": [
    {
      "code": "qr",
      "explain": "二维码生成与识别",
      "cmds": ["qr", "qrcode", "二维码"],
      "regexCmds": ["^https?://\\S+$"]
    }
  ],
  "settingsSchema": [
    {
      "key": "defaultSize",
      "label": "默认二维码尺寸 (px)",
      "type": "number",
      "defaultValue": 320,
      "sync": true
    },
    {
      "key": "apiToken",
      "label": "外部服务 Token",
      "type": "password",
      "description": "由宿主 AES-256-GCM 隔离加密托管，插件无法读取明文",
      "secret": true
    }
  ],
  "sidecar": {
    "entry": "qr-worker.exe",
    "timeoutMs": 10000
  }
}
```

### 关键字段说明

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `id` / `name` / `version` | 是 | 插件唯一标识、显示名称与语义化版本号 |
| `entry` | 否 | 入口文件相对路径，默认 `main.js`，Web UI 插件通常设为 `index.html` |
| `permissions` | 否 | 权限声明列表，未声明的宿主调用会被 Rust 网关拒绝 |
| `features` | 否 | 触发入口：`cmds` 支持中英文及拼音模糊搜索，`regexCmds` 支持正则自动命中并透传主输入框文本 |
| `settingsSchema` | 否 | 声明式设置表单，支持 `text` / `password` / `boolean` / `number` / `select`；在插件详情页自动渲染。`secret: true` 写入宿主隔离加密保险库，`sync: true` 写入 `sync-data.json` 参与 WebDAV 同步 |
| `sidecar` | 否 | 声明位于 `bin/` 目录内的本地辅助二进制程序，通过 JSON-RPC 2.0 通信 |

## 3. 使用插件 SDK

仓库 `sdk/` 目录提供零依赖客户端 SDK，支持两种接入方式：

- **TypeScript / 打包器项目（Vite / esbuild / Rollup）**：直接引入 `sdk/lukit-sdk.ts`（完整类型定义同步维护在 `src/types/plugin-sdk.ts`）：

```ts
import { createLukitClient } from "../../sdk/lukit-sdk";

const lukit = createLukitClient();

// 监听宿主主搜索框透传的实时输入与主题变化
lukit.onInput((value) => console.log("输入:", value));
lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

// 读取剪贴板图片并弹出宿主通知
const img = await lukit.clipboard.readImage();
await lukit.ui.notify(`已读取剪贴板图片 ${img.width}x${img.height}`);
```

- **纯 HTML / JS 零构建插件**：将 `sdk/lukit-sdk.js` 拷贝到插件目录并在 `index.html` 引入：

```html
<script src="lukit-sdk.js"></script>
<script>
  const lukit = window.LukitSDK.createClient();
  lukit.clipboard.read().then(({ text }) => {
    document.getElementById("out").textContent = text;
  });
</script>
```

### 底层 `postMessage` 协议

如果不使用 SDK，也可以直接与宿主通信：

- **插件 → 宿主调用**：`window.parent.postMessage({ type: "lukit:invoke", reqId, action, payload }, "*")`
- **宿主 → 插件响应**：`{ type: "lukit:response", reqId, ok: true, data }` 或 `{ type: "lukit:response", reqId, ok: false, error }`
- **插件 → 宿主返回主搜索框**：`window.parent.postMessage({ type: "lukit:escape" }, "*")`
- **宿主 → 插件事件推送**：`{ type: "lukit:input", value }`、`{ type: "lukit:theme", theme, resolvedTheme, material, accent }`

## 4. 宿主能力与权限清单

### P0 基础能力

| Action | 所需权限 | 说明 |
| --- | --- | --- |
| `clipboard.read` / `clipboard.write` | 同名权限 | 读写系统剪贴板文本 |
| `clipboard.readImage` / `clipboard.writeImage` | 同名权限 | 读写系统剪贴板图片（PNG Base64 / DataURL） |
| `dialog.openFile` / `dialog.saveFile` | 同名权限 | 原生文件打开与保存对话框（宿主原子读写，插件无任意路径权限） |
| `shell.openExternal` | `shell.openExternal` | 使用系统默认浏览器打开 `http/https` 链接 |
| `shell.revealInExplorer` | `shell.revealInExplorer` | 在文件管理器中定位指定路径 |
| `http.fetch` | `http.fetch:<domain>` | 域名白名单网络请求（支持 `*.example.com` 通配符；单次响应上限 5 MB，默认超时 15s） |
| `ui.notify` / `theme.get` | 无需额外权限 | 触发宿主 Toast 通知；获取当前主题与材质信息 |

### P1 启动器高频与后台能力

| Action | 所需权限 | 说明 |
| --- | --- | --- |
| `window.hide` | 无需额外权限 | 隐藏 Lukit 主窗口 |
| `window.hideAndPaste` | `window.hideAndPaste` | 写入文本或图片到剪贴板，隐藏窗口并向原前台应用发送粘贴快捷键 |
| `clipboardHistory.list` / `search` / `getImage` | `clipboardHistory.read` | 查询宿主后台常驻监听记录的剪贴板历史（文本 + 图片） |
| `clipboardHistory.pin` / `delete` / `clear` | `clipboardHistory.write` | 置顶、删除或清空剪贴板历史条目 |
| `clipboardHistory.paste` | `clipboardHistory.read` + `window.hideAndPaste` | 直接将指定历史条目上屏粘贴到前台应用 |
| `storage.writeBlob` / `deleteBlob` | `storage.write` | 沙箱内二进制块存储（单文件上限 10 MB，单插件总配额 50 MB） |
| `storage.readBlob` / `listBlobs` | `storage.read` | 读取或列出插件二进制块 |
| `screen.capture` | `screen.capture` | 跨平台截屏（支持自动隐藏/恢复主窗口、区域截图及 macOS 交互选区） |

### P2/P3 宿主隔离凭证、原生 Sidecar 与数据同步

| Action | 所需权限 | 说明 |
| --- | --- | --- |
| `secrets.requestInput` | `secrets.manage` 或 `secrets.use` | 呼起宿主原生密码弹窗录入凭证，插件全程不接触明文 |
| `secrets.list` | `secrets.use` 或 `secrets.manage` | 获取已托管凭证的脱敏元数据（不含明文） |
| `secrets.delete` | `secrets.manage` | 删除已托管凭证 |
| `secrets.get` | `secrets.read` | 高危权限：仅在必须读取明文时申请 |
| `sidecar.invoke` | `sidecar.exec` | 调用 `plugins/<id>/bin/` 内的原生辅助程序（JSON-RPC 2.0） |
| `fs.read` / `fs.write` | 同名权限 | 读写插件本地私有配置 `data.json` |
| `sync.read` / `sync.write` / `sync.delete` / `sync.quota` | `sync.read` / `sync.write` | 读写 WebDAV 同步数据 `sync-data.json`（上限 100 KB，支持 `secretFields` 自动加密） |
| `crypto.encrypt` / `crypto.decrypt` | `crypto.encrypt` / `crypto.decrypt`（或 `sync.write` / `sync.read`） | 使用宿主 AES-256-GCM 密钥加解密字符串 |
| `shell.exec` | `shell.exec` | 高危权限：执行受控外部命令 |

## 5. DBX 风格凭证安全最佳实践

为避免插件代码或第三方依赖泄露用户的 API Key，推荐采用**零明文占位符注入**模式：

1. 在 `manifest.json` 中声明 `secrets.manage`、`secrets.use` 与目标域名 `http.fetch:api.openai.com`（或在 `settingsSchema` 中声明 `secret: true` 字段）。
2. 插件调用 `lukit.secrets.requestInput({ key: "openai_key", label: "OpenAI API Key" })`，由 Lukit 宿主弹出独立密码输入框，加密写入 `~/.lukit/secrets.vault.json`（不参与 WebDAV 明文同步）。
3. 插件发起请求时，在 Header 或 Body 中使用 `{{secret:openai_key}}` 占位符，Rust 网关在网络出口边界完成解密替换：

```ts
const res = await lukit.http.fetch({
  url: "https://api.openai.com/v1/models",
  method: "GET",
  headers: {
    Authorization: "Bearer {{secret:openai_key}}",
  },
});
```

## 6. Sidecar JSON-RPC 2.0 协议

需要调用本地原生能力（如 Rust/Go/Python 编译的 OCR、视频处理、图像压缩二进制）时，可在 `manifest.json` 声明 `sidecar` 并将可执行文件放入 `plugins/<id>/bin/`：

- 宿主通过 `stdin` 发送单行 JSON-RPC 2.0 请求：
  ```json
  {"jsonrpc":"2.0","id":1,"method":"compress","params":{"quality":80}}
  ```
- Sidecar 从 `stdout` 返回单行 JSON-RPC 2.0 响应：
  ```json
  {"jsonrpc":"2.0","id":1,"result":{"savedBytes":42100}}
  ```
- 宿主会强制校验可执行文件路径必须位于 `plugins/<id>/bin/` 内，并在超时后自动终止进程。

## 7. 本地调试与商店发布

### 本地调试

1. 将插件文件夹放入 `~/.lukit/plugins/<plugin-id>/`。
2. 在 `~/.lukit/community-plugins.json` 中加入 `<plugin-id>`，或在 Lukit 插件商店的「已安装」中启用。
3. 重启 Lukit 或在插件商店刷新索引即可通过关键词 / 正则触发。

### 打包与去中心化商店源

1. 将插件目录内容（`manifest.json` 位于压缩包根目录）打包为 `.zip`，计算 `SHA-256`：
   ```bash
   sha256sum my-plugin-1.0.0.zip
   ```
2. 在自定义静态商店清单 `index.json` 中登记插件条目（包含 `id`、`name`、`version`、`description`、`author`、`downloadUrl`、`sha256` 以及可选的 `category`、`tags`、`icon`、`permissions`、`changelog`）。
3. 用户在 Lukit「插件商店 → 商店源管理」添加该清单 URL 即可一键安装；升级插件时宿主会自动校验 `SHA-256`、拦截 Zip Slip 与解压炸弹，并自动保留 `data.json`、`sync-data.json` 与 `blobs/` 用户数据。

## 8. 独立插件窗口与专属全局快捷键

除默认的「主搜索框下方停靠」形态外，Lukit 支持插件打开**独立窗口**（`fullscreen-overlay` / `bottom-dock` / `floating`），并允许用户为插件绑定**专属全局快捷键**直达触发（无需先呼出主搜索框）。

### 8.1 权限声明

- `window.create`：允许创建独立悬浮窗（`floating`）或底部横条停靠窗（`bottom-dock`），单插件最多同时打开 2 个独立窗口。
- `window.overlay`：与 `window.create` 配合使用，允许创建覆盖当前鼠标所在显示器的无边框透明置顶遮罩（`fullscreen-overlay`），宿主会在捕获阶段强制绑定 `Esc` 一键关闭，防止遮罩卡死屏幕。

### 8.2 在 `manifest.json` 中声明独立窗口与推荐快捷键

```json
{
  "id": "quick-snap",
  "name": "屏幕截图与取色",
  "version": "1.0.0",
  "entry": "index.html",
  "permissions": ["window.create", "window.overlay", "screen.capture", "clipboard.write", "clipboard.writeImage"],
  "suggestedShortcut": "Ctrl+Shift+A",
  "windowMode": {
    "mode": "fullscreen-overlay",
    "entry": "overlay.html",
    "transparent": true,
    "alwaysOnTop": true,
    "hideMainWindow": true
  }
}
```

对于底部横向剪贴板条等场景，可使用 `bottom-dock`：

```json
{
  "suggestedShortcut": "Ctrl+Shift+V",
  "windowMode": {
    "mode": "bottom-dock",
    "entry": "dock.html",
    "height": 240,
    "transparent": true,
    "alwaysOnTop": true,
    "hideOnBlur": true,
    "hideMainWindow": true
  }
}
```

> 说明：`suggestedShortcut` 仅作为推荐值展示在插件详情页的「全局快捷键与独立窗口」卡片中，用户可一键采用或自行录制任意组合键（持久化于 `~/.lukit/config.json` 的 `pluginShortcuts` 字段，并自动做冲突检测）。

### 8.3 SDK 独立窗口透明桥接与窗口 API

`@lukit/plugin-sdk` 会自动识别运行环境（停靠 `iframe` 或独立插件窗口），同一份插件业务代码无需修改即可直接调用 `lukit.screen.capture()`、`lukit.clipboardHistory.list()`、`lukit.window.hideAndPaste()` 等全部能力：

```ts
import { createLukitClient } from "@lukit/plugin-sdk";

const lukit = createLukitClient();
const ctx = lukit.getWindowContext(); // { standalone: true, pluginId, label, mode }

// 也可由停靠态按需主动拉起独立窗口
await lukit.window.open({
  mode: "fullscreen-overlay",
  entry: "overlay.html",
  hideMainWindow: true,
});

// 调整窗口尺寸或关闭当前独立窗口
await lukit.window.setBounds({ width: 960, height: 260 });
await lukit.window.close();
```

### 8.4 为单个功能（Feature）声明独立窗口与专属快捷键

多功能插件 可在 `features[]` 中为**每个具体功能**单独声明 `windowMode` 与 `suggestedShortcut`，用户可在插件详情页按功能独立绑定全局快捷键（配置键格式为 `"<plugin_id>:<feature_code>"`）：

```json
{
  "id": "lukit-toolbox",
  "name": "效率工具箱",
  "version": "1.0.0",
  "permissions": ["window.create", "window.overlay", "clipboardHistory.read", "window.hideAndPaste", "screen.capture"],
  "features": [
    {
      "code": "clipboard-bar",
      "explain": "底部横向剪贴板条",
      "cmds": ["clip", "剪贴板"],
      "suggestedShortcut": "Ctrl+Shift+V",
      "windowMode": {
        "mode": "bottom-dock",
        "entry": "clipboard-bar.html",
        "height": 240,
        "transparent": true,
        "alwaysOnTop": true,
        "hideOnBlur": true,
        "hideMainWindow": true
      }
    },
    {
      "code": "snap-color",
      "explain": "全屏截图与取色",
      "cmds": ["snap", "截图"],
      "suggestedShortcut": "Ctrl+Shift+A",
      "windowMode": {
        "mode": "fullscreen-overlay",
        "entry": "snap.html",
        "transparent": true,
        "alwaysOnTop": true,
        "hideMainWindow": true
      }
    }
  ]
}
```

当用户按下 `Ctrl+Shift+V` 时，宿主会直接切换 `clipboard-bar` 对应的屏幕底部横条独立窗口（已开则收起，未开则弹出），并通过 `lukit.getWindowContext()` 注入 `{ standalone: true, pluginId: "lukit-toolbox", featureCode: "clipboard-bar", mode: "bottom-dock" }`。
