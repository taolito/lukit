# Lukit 插件开发指南

Lukit 插件是运行在安全隔离沙箱中的轻量化前端/原生扩展模块，遵循 **Local-First（本地优先）** 与 **最小权限原则**：所有插件文件、配置、加密凭证与同步数据都位于 `~/.lukit/plugins/<plugin_id>/`，宿主能力统一经由 Rust 权限网关鉴权调用。

---

## 1. 插件目录结构

每个插件独立存放在 `~/.lukit/plugins/<plugin_id>/` 下，典型结构如下：

```text
~/.lukit/plugins/my-clipboard-bar/
├── manifest.json          # 必填：插件元数据、功能入口、权限、窗口与设置声明
├── index.html             # 独立窗口或主页面入口 HTML
├── settings.html          # 可选：自定义独立设置页（manifest.settingsEntry）
├── lukit-sdk.js           # 可选：直接引入零构建浏览器版 SDK（sdk/lukit-sdk.js）
├── assets/                # 可选：脚本、样式与静态资源
├── bin/                   # 可选：Sidecar 原生可执行文件（仅允许置于 bin/ 内）
├── data.json              # 运行时生成：插件本地私有持久化数据
├── sync-data.json         # 运行时生成：参与 WebDAV 同步的配置数据
└── secrets.vault.json     # 运行时生成：宿主加密隔离凭证库
```

> 插件 ID 仅允许小写字母、数字、`-` 与 `_`（例如 `clipboard-bar`、`json_tools`），且不可包含路径分隔符。

---

## 2. `manifest.json` 完整规范

```json
{
  "id": "clipboard-bar",
  "name": "屏幕底部剪贴板",
  "version": "1.2.0",
  "description": "快捷呼出屏幕底部横向剪贴板历史条，支持一键粘贴与置顶",
  "author": "your-name",
  "entry": "index.html",
  "settingsEntry": "settings.html",
  "suggestedShortcut": "Ctrl+Shift+V",
  "permissions": [
    "window.create",
    "window.overlay",
    "window.hideAndPaste",
    "clipboardHistory.read",
    "clipboardHistory.write",
    "shortcuts.manage",
    "fs.read",
    "fs.write",
    "sync.read",
    "sync.write",
    "ui.notify"
  ],
  "windowMode": {
    "mode": "custom",
    "entry": "index.html",
    "widthPercent": 92,
    "height": 236,
    "anchor": "bottom",
    "margin": 14,
    "transparent": true,
    "alwaysOnTop": true,
    "hideOnBlur": true,
    "hideMainWindow": true,
    "decorations": false,
    "skipTaskbar": true,
    "reusable": true
  },
  "features": [
    {
      "code": "clipboard-bar",
      "explain": "呼出底部剪贴板条",
      "cmds": ["clip", "剪贴板", "history"],
      "regexCmds": [],
      "suggestedShortcut": "Ctrl+Shift+V",
      "windowMode": {
        "mode": "custom",
        "entry": "index.html",
        "widthPercent": 92,
        "height": 236,
        "anchor": "bottom",
        "margin": 14,
        "transparent": true,
        "alwaysOnTop": true,
        "hideOnBlur": true,
        "hideMainWindow": true
      }
    }
  ],
  "settingsSchema": [
    {
      "key": "maxItems",
      "label": "最大展示条数",
      "type": "number",
      "defaultValue": 50,
      "sync": true
    }
  ]
}
```

### 顶层关键字段说明

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` / `name` / `version` | `string` | 必填。插件唯一标识、展示名称与语义化版本号。 |
| `entry` | `string` | 插件主页面入口 HTML（默认 `main.js` / 推荐 `index.html`）。 |
| `settingsEntry` | `string` | 可选。独立设置页入口 HTML（如 `settings.html`）。声明后，插件详情页会显示「插件设置」按钮，点击即可在宿主内打开该页面。 |
| `permissions` | `string[]` | 声明所需宿主权限，未声明的 API 调用将被 Rust 网关直接拒绝。 |
| `features` | `PluginFeature[]` | 功能入口列表，支持关键词 `cmds`、正则自动匹配 `regexCmds`（命中剪贴板或用户输入时透传内容）、功能级 `windowMode` 与 `suggestedShortcut`。 |
| `windowMode` | `PluginWindowSpec` | 插件级默认独立窗口规格。 |
| `suggestedShortcut` | `string` | 插件级推荐全局快捷键（如 `Ctrl+Shift+V`），供用户在插件详情或设置中一键采用。 |
| `settingsSchema` | `PluginSettingField[]` | 声明式快速配置项（支持 `text` / `password` / `boolean` / `number` / `select`，可标记 `secret: true` 或 `sync: true`）。 |
| `sidecar` | `{ entry, timeoutMs? }` | 可选原生扩展进程声明，二进制必须位于 `bin/` 目录内，通过 stdin/stdout JSON-RPC 通信。 |

---

## 3. `@taolito/lukit-plugin-sdk` 接入方式

项目在 `sdk/` 目录下提供零外部依赖的 TypeScript 与浏览器 JS 客户端：

- **TypeScript / 打包项目**：引入 `sdk/lukit-sdk.ts`：
  ```ts
  import { createLukitClient } from "./lukit-sdk";
  const lukit = createLukitClient();
  ```
- **零构建纯 HTML 插件**：直接拷贝 `sdk/lukit-sdk.js` 到插件目录：
  ```html
  <script src="lukit-sdk.js"></script>
  <script>
    const lukit = window.LukitSDK.createClient();
  </script>
  ```

SDK 会自动识别当前运行环境（主搜索框内停靠的 `iframe` 还是独立的插件原生窗口）：
- 在停靠 `iframe` 中通过 `postMessage` 与宿主通信；
- 在独立窗口中自动切换为原生桥接 `window.__lukitNativeInvoke`，业务代码无需任何分支判断。

### 生命周期与上下文事件

```ts
// 判断当前是否在独立窗口中运行
const ctx = lukit.getWindowContext();
// { standalone: true, pluginId: "clipboard-bar", featureCode: "clipboard-bar", label: "...", mode: "custom" }

// 订阅主搜索框透传的输入（包含智能剪贴板胶囊的完整内容）
const offInput = lukit.onInput((value) => {
  renderPreview(value);
});

// 订阅宿主明暗主题、Mica/Acrylic 材质与强调色变化
const offTheme = lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

// 主动退出（停靠态返回搜索框；独立窗口态关闭当前窗口）
lukit.escape();
```

---

## 4. 独立设置页面（`settingsEntry`）与快捷键管理 API

### 4.1 独立设置页面

当插件参数较多或需要自定义交互界面（如快捷键绑定面板、模板管理、规则测试器）时，可在 `manifest.json` 中声明：

```json
{
  "settingsEntry": "settings.html"
}
```

用户打开 **插件商店 → 插件详情** 时，界面顶部会自动出现 **「插件设置」** 按钮。点击后宿主将在主面板内加载 `plugin://localhost/<plugin_id>/settings.html`，按 `Esc` 或点击返回按钮即可回到插件详情页。

### 4.2 快捷键绑定 / 解绑 API

权限要求：在 `manifest.json` 的 `permissions` 中声明 `"shortcuts.manage"`（或分别声明 `"shortcuts.read"` / `"shortcuts.write"`）。

插件只能查询和修改**属于自身**的快捷键，无法读写其他插件或主唤起热键；宿主会自动检测热键冲突、持久化到 `~/.lukit/config.json` 的 `pluginShortcuts`，并实时向操作系统重新注册全局快捷键。

```ts
// 1. 查询当前插件已绑定的全部快捷键
const { items } = await lukit.shortcuts.list();
// items: [{ target: "clipboard-bar:bar@window", pluginId: "clipboard-bar", featureCode: "bar", openMode: "window", shortcut: "Ctrl+Shift+V" }]

// 2. 绑定快捷键以独立窗口打开指定功能（如屏幕底部剪贴板条）
await lukit.shortcuts.bind({
  shortcut: "Ctrl+Shift+V",
  featureCode: "clipboard-bar", // 可选，不传则为插件级快捷键
  openMode: "window",           // "window"（独立窗口）| "main"（主页面）| 省略（按默认策略）
});

// 3. 绑定另一个快捷键直接在主页面中打开插件
await lukit.shortcuts.bind({
  shortcut: "Alt+Shift+V",
  openMode: "main",
});

// 4. 解绑指定快捷键
await lukit.shortcuts.unbind({
  featureCode: "clipboard-bar",
  openMode: "window",
});
```

> 所有通过插件 API 或插件详情页绑定的快捷键，都会统一汇总在 **Lukit 设置 → 快捷键** 中，用户随时可以集中查看、重新录制、切换打开方式或一键解绑。

---

## 5. 自定义独立窗口与屏幕几何布局

独立窗口支持 **`custom` 自定义几何模式**（默认）与 2 种高频场景预设（`fullscreen-overlay` / `floating`），允许插件精确声明窗口占据屏幕工作区的比例、九宫格或鼠标位置（`cursor`）锚点、百分比坐标与像素微调。

权限要求：
- 打开普通/自定义独立窗口：`"window.create"`
- 透明无边框或置顶遮罩（`fullscreen-overlay` / `transparent: true` / `alwaysOnTop: true`）：同时声明 `"window.overlay"`

### 5.1 模式一览

| `mode` | 适用场景 | 默认特性 |
| --- | --- | --- |
| `custom`（默认） | 任意自定义大小与相对位置的独立工具窗（如底部条、侧边栏、鼠标随行小窗） | 无边框、置顶、隐藏任务栏图标、支持屏幕百分比、九宫格与 `cursor` 鼠标锚点 |
| `fullscreen-overlay` | 全屏截图、屏幕取色、录屏选区 | 覆盖当前鼠标所在显示器全屏、透明、置顶、内置 `Esc` 关闭 |
| `floating` | 常驻悬浮笔记、实时监控面板 | 带标题栏、可调整大小、失焦不自动隐藏 |

### 5.2 屏幕占比与相对位置字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `widthPercent` / `heightPercent` | `number` (`5..=100`) | 占据当前显示器工作区宽/高的百分比，优先级高于 `width` / `height`。 |
| `width` / `height` | `number` | 逻辑像素宽/高（未指定百分比时生效）。 |
| `anchor` | `string` | 相对锚点：九宫格（`center`、`top`、`bottom`、`left`、`right`、`top-left`、`top-right`、`bottom-left`、`bottom-right`）或 `cursor`（鼠标当前位置，自动防溢出夹紧）。 |
| `xPercent` / `yPercent` | `number` (`0..=100`) | 相对可用水平/垂直空间的百分比位置（`0` 贴左/顶、`50` 居中、`100` 贴右/底），优先级高于 `anchor`。 |
| `x` / `y` | `number` | 相对工作区左上角的绝对逻辑像素坐标。 |
| `offsetX` / `offsetY` | `number` | 在锚点或百分比坐标基础上的逻辑像素微调偏移。 |
| `margin` | `number` (`0..=200`) | 贴边锚点距离屏幕边缘的内边距（逻辑像素）。 |
| `reusable` | `boolean` | 为 `true` 时失焦或再次按快捷键仅隐藏不销毁 WebView，下次呼出实现零延迟秒开。 |
| `skipTaskbar` | `boolean` | 是否在系统任务栏中隐藏该独立窗口图标。 |

### 5.3 典型示例：右侧 32% 宽度悬浮工具面板

```ts
await lukit.window.open({
  mode: "custom",
  entry: "panel.html",
  widthPercent: 32,
  heightPercent: 86,
  anchor: "right",
  margin: 16,
  transparent: true,
  alwaysOnTop: true,
  hideOnBlur: true,
  hideMainWindow: true,
  reusable: true,
});
```

---

## 6. 权限与核心 API 清单

| 权限标识 | SDK 方法 | 说明 |
| --- | --- | --- |
| `clipboard.read` / `clipboard.write` | `lukit.clipboard.read / write / readImage / writeImage` | 读写系统文本与图片剪贴板 |
| `clipboardHistory.read` / `clipboardHistory.write` | `lukit.clipboardHistory.list / search / getImage / pin / delete / clear / paste` | 访问与管理 Lukit 剪贴板历史 |
| `window.create` / `window.overlay` | `lukit.window.open / close / setBounds / list / hide` | 创建、调整和关闭插件独立窗口（单插件最多 2 个） |
| `window.hideAndPaste` | `lukit.window.hideAndPaste` | 隐藏窗口并向之前的前台应用模拟粘贴 |
| `shortcuts.manage` | `lukit.shortcuts.list / bind / unbind` | 管理当前插件自身的全局快捷键绑定 |
| `screen.capture` | `lukit.screen.capture` | 全屏、选区或指定坐标截图 |
| `dialog.openFile` / `dialog.saveFile` | `lukit.dialog.openFile / saveFile` | 调用系统原生打开/保存文件对话框 |
| `shell.openExternal` / `shell.revealInExplorer` | `lukit.shell.openExternal / revealInExplorer` | 打开外部链接或在文件管理器中定位文件 |
| `http.fetch` | `lukit.http.fetch` | 经由宿主发出的受控 HTTP 请求（绕过 CORS） |
| `fs.read` / `fs.write` | `lukit.fs.read / write` | 读写本插件目录内 `data.json` |
| `storage.blob` | `lukit.storage.writeBlob / readBlob / deleteBlob / listBlobs` | 存取本插件二进制 Blob（图片、缓存等） |
| `sync.read` / `sync.write` | `lukit.sync.read / write / delete / quota` | 读写参与 WebDAV 三方合并同步的 `sync-data.json` |
| `secrets.read` / `secrets.write` | `lukit.secrets.requestInput / list / get / delete` | 使用宿主隔离加密凭证库保存 API Key 等敏感信息 |
| `crypto.encrypt` / `crypto.decrypt` | `lukit.crypto.encrypt / decrypt` | 使用用户主密钥执行 AES-256-GCM 加解密 |
| `sidecar.invoke` | `lukit.sidecar.invoke` | 调用 `bin/` 下声明的原生 Sidecar 扩展 |
| `ui.notify` / `theme.get` | `lukit.ui.notify` / `lukit.theme.get` | 发送宿主 Toast 提示、获取当前主题与材质信息 |

---

## 7. 数据持久化与 WebDAV 云同步配额

- **本地私有数据（`fs.read` / `fs.write`）**：写入 `~/.lukit/plugins/<id>/data.json`，不参与云同步，适合存放高频缓存或设备相关路径。
- **云端同步数据（`sync.read` / `sync.write`）**：写入 `~/.lukit/plugins/<id>/sync-data.json`，自动纳入 WebDAV 字段级三方合并同步。
  - 单个插件同步数据上限可由用户在设置中调整，范围为 **16 KB ～ 512 KB**（默认 **64 KB**）。
  - 可通过 `lukit.sync.quota()` 实时查询当前已用字节数与上限；调用 `lukit.sync.write(data, ["apiToken"])` 时可指定 `secretFields`，当用户开启云端加密时宿主会自动对敏感字段执行 AES-256-GCM 加密后再落盘上传。

---

## 8. 本地测试、打包与分发

1. **本地热开发**：直接将插件目录放置于 `~/.lukit/plugins/<plugin_id>/`，在 Lukit 插件商店中切换启用状态或重启即可立即生效。
2. **打包为 ZIP 分发包**：确保 `manifest.json` 位于 ZIP 根目录（或单层顶层目录内），计算压缩包的 SHA-256：
   ```bash
   zip -r my-plugin-1.0.0.zip manifest.json index.html settings.html lukit-sdk.js assets/
   sha256sum my-plugin-1.0.0.zip
   ```
3. **本地导入与官方上架**：
   - 本地测试或团队内部分发：打开 **插件商店 → 导入本地 ZIP** 即可自动校验并安装。
   - 公开分发：向 Lukit 官方社区插件源仓库提交插件元数据（含 `id`、`version`、`downloadUrl`、`sha256`、`permissions` 等字段），审核合并后所有用户即可在官方插件商店中一键安装，并在多设备同步配置时自动补装。
