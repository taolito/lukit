# Lukit 插件开发指南

Lukit 插件是运行在安全隔离沙箱中的轻量化前端/原生扩展模块，遵循 **Local-First（本地优先）**、**声明式页面规范** 与 **最小权限原则**：所有插件文件、配置、加密凭证与同步数据都位于 `~/.lukit/plugins/<plugin_id>/`，宿主能力统一经由 Rust 权限网关鉴权调用。

## 1. 快速开始（官方 CLI 脚手架与本地热重载）

推荐直接使用官方 CLI `@taolito/lukit-plugin-sdk` 初始化项目，无需手工配置打包脚本或调试环境。

### 1.1 创建插件项目

```bash
# 交互式创建（推荐）
npx @taolito/lukit-plugin-sdk create my-tool

# 或一键非交互创建
npx @taolito/lukit-plugin-sdk create my-tool \
  -t react-ts \
  -n "我的效率工具" \
  -c tool,my \
  --category dev \
  -w custom \
  -y
```

内置 3 套工程模板（`-t` / `--template`）：

| 模板 | 技术栈 | 适用场景 |
| --- | --- | --- |
| `vanilla`（默认） | 零构建原生 HTML / CSS / JS | 轻量工具、快速原型，无需打包即可运行 |
| `vite-ts` | Vite + TypeScript | 中小型工具，具备完整 SDK 类型提示 |
| `react-ts` | Vite + React + TypeScript | 复杂交互界面、多 Tab/子页面或独立工具窗口 |

### 1.2 本地运行自动注册与热重载

在插件项目根目录运行：

```bash
npm run dev
# 或使用全局命令
lukit-plugin dev
```

`dev` 命令会自动完成以下流程：
1. 将插件源码（或构建产物 `dist/`）同步至 `~/.lukit/plugins/<plugin_id>/`，并自动保留 `data.json`、`sync-data.json`、`secrets.vault.json`、`blobs/` 等运行时数据。
2. 自动把 `<plugin_id>` 注册并启用写入 `~/.lukit/community-plugins.json`。
3. 持续监听源码变动；运行中的 Lukit 宿主内置了文件监听器，约 **1.5 秒内** 自动热重载插件清单、刷新插件商店「已安装」列表与搜索索引，无需重启 Lukit。

其他常用本地管理命令：

```bash
# 仅执行一次同步注册（不开启监听）
lukit-plugin link

# 取消本地注册并清理插件目录
lukit-plugin unlink

# 取消本地注册但保留 data.json / secrets 等用户数据
lukit-plugin unlink --keep-data
```

## 2. 插件目录结构

每个插件独立存放在 `~/.lukit/plugins/<plugin_id>/` 下：

```text
~/.lukit/plugins/my-clipboard/
├── manifest.json          # 必填：插件元数据、pages 页面声明、功能入口、权限与设置
├── index.html             # 默认主页面入口 HTML
├── settings.html          # 可选：自定义独立设置页（manifest.settingsEntry）
├── icon.svg               # 推荐：插件图标（SVG / PNG）
├── lukit-sdk.js           # 可选：零构建模板直接引入的浏览器版 SDK
├── assets/                # 可选：脚本、样式与静态资源
├── bin/                   # 可选：Sidecar 原生可执行文件（仅允许置于 bin/ 内）
├── data.json              # 运行时生成：插件本地私有持久化数据
├── sync-data.json         # 运行时生成：参与 WebDAV 同步的配置数据
└── secrets.vault.json     # 运行时生成：宿主加密隔离凭证库
```

> 插件 ID 必须以小写字母或数字开头，仅允许小写字母、数字、`-` 与 `_`（例如 `clipboard-bar`、`timestamp-converter`），不可包含路径分隔符。

## 3. `manifest.json` 规范与声明式 `pages` 标准

### 3.1 完整示例

```json
{
  "id": "clipboard-notes",
  "name": "剪贴板与灵感笔记",
  "version": "1.0.0",
  "description": "剪贴板历史管理与贴边快捷粘贴抽屉",
  "author": "your-name",
  "icon": "icon.svg",
  "entry": "index.html",
  "settingsEntry": "settings.html",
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
    "theme.get"
  ],
  "pages": [
    {
      "id": "main",
      "title": "主界面",
      "kind": "main",
      "default": true,
      "route": "/",
      "shortcut": {
        "allow": true
      }
    },
    {
      "id": "favorites",
      "title": "收藏夹",
      "kind": "main",
      "route": "/favorites",
      "params": {
        "tab": "favorites"
      },
      "shortcut": {
        "allow": true
      }
    },
    {
      "id": "drawer",
      "title": "快捷抽屉窗口",
      "kind": "window",
      "entry": "index.html",
      "windowMode": {
        "mode": "custom",
        "entry": "index.html",
        "width": 420,
        "heightPercent": 96,
        "anchor": "right",
        "margin": 12,
        "transparent": true,
        "alwaysOnTop": true,
        "hideOnBlur": true,
        "hideMainWindow": true,
        "decorations": false,
        "skipTaskbar": true,
        "reusable": true
      },
      "shortcut": {
        "allow": true,
        "suggested": "Alt+Shift+V"
      }
    }
  ],
  "features": [
    {
      "code": "clipboard-notes",
      "explain": "剪贴板历史",
      "cmds": ["clip", "剪贴板", "history"],
      "regexCmds": []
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

### 3.2 声明式 `pages` 标准与严格权限校验

Lukit 强制要求插件通过 `pages` 数组显式声明全部可直达页面，宿主据此统一渲染 **插件详情页快捷键**、**设置 → 快捷键下拉选项** 以及执行 **运行时窗口鉴权**：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | `string` | 是 | 页面唯一标识（仅允许字母、数字、`-`、`_`），用于快捷键目标键 `<plugin_id>:<page_id>` 与 `window.open({ pageId })`。 |
| `title` | `string` | 是 | 页面展示名称（如 `"主界面"`、`"收藏夹"`、`"快捷抽屉窗口"`）。 |
| `kind` | `"main" \| "window"` | 是 | `"main"` 表示在 Lukit 主搜索框内嵌打开；`"window"` 表示弹出独立原生窗口。 |
| `default` | `boolean` | 否 | 标记为默认入口页。 |
| `entry` | `string` | 否 | 可选独立 HTML 入口（相对插件根目录，覆盖顶层 `entry`）。 |
| `route` | `string` | 否 | 主界面子页面或 Tab 路由标识（如 `"/favorites"`），触发快捷键时通过 `lukit:route` 下发给插件。 |
| `params` | `object` | 否 | 跳转该页面时透传给插件的参数对象，宿主会自动注入 `pageId`。 |
| `windowMode` | `PluginWindowSpec` | `kind: "window"` 时必填 | 独立窗口尺寸、锚点与行为规格。 |
| `shortcut` | `{ allow?: boolean, suggested?: string }` | 否 | `allow` 默认 `true`；设为 `false` 则不出现在快捷键绑定列表中；`suggested` 为推荐组合键。 |

**严格安全规则（零隐式兼容）**：
1. 若 `manifest.json` 未声明 `pages`（或为空数组），宿主仅为其生成 1 个隐式默认主界面 `{ id: "main", title: "主界面", kind: "main", default: true }`，且**严格禁止**该插件创建任何独立窗口。
2. 任何 `kind: "window"` 页面必须同时满足：在 `pages` 中显式声明 `windowMode` + 在 `permissions` 中声明 `"window.create"`（若使用 `fullscreen-overlay` 须同时声明 `"window.overlay"`）。
3. 运行时调用 `lukit.window.open({ pageId: "drawer", ... })` 时，Rust 权限网关会核验 `pageId` 是否为 `manifest.pages` 中已声明的 `kind: "window"` 页面；未声明的页面将被直接拒绝。
4. 仅有 1 个可绑定页面的插件在「设置 → 快捷键」中不会显示多余的页面下拉框；声明了多个页面（含主界面子 Tab 页或独立窗口页）的插件，宿主会自动展示每个页面并标注 `主界面` 或 `独立窗口`。

### 3.3 其他顶层字段说明

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` / `name` / `version` | `string` | 必填。插件唯一标识、展示名称与语义化版本号。 |
| `description` / `detailDescription` | `string` | 简短简介与插件详情页长介绍（支持基础 Markdown）。 |
| `highlights` / `screenshots` | `string[]` | 插件详情页核心亮点列表与预览截图路径/URL（商店展示推荐配置）。 |
| `entry` | `string` | 插件默认入口 HTML（推荐 `index.html`）。 |
| `settingsEntry` | `string` | 可选独立设置页入口 HTML（如 `settings.html`）。 |
| `permissions` | `string[]` | 声明所需宿主权限，未声明的 API 调用将被 Rust 网关拒绝。 |
| `features` | `PluginFeature[]` | 搜索触发入口列表，每个入口支持独立配置 `cmds`、`regexCmds`、`over`、`fileCmds`、`imageCmd` 与 `matchPluginName`。 |
| `settingsSchema` | `PluginSettingField[]` | 声明式快速配置项（`text` / `password` / `boolean` / `number` / `select`，可标记 `secret: true` 或 `sync: true`）。 |
| `sidecar` | `{ entry, timeoutMs? }` | 可选原生扩展进程声明，二进制必须位于 `bin/` 目录内，通过 stdin/stdout JSON-RPC 通信。 |

### 3.4 多入口与独立匹配规则（`features`）

插件可以在 `features` 中声明多个搜索入口（如主入口与子入口），每个入口独立拥有自己的触发规则（`cmds`、`regexCmds`、`over`、`fileCmds`、`imageCmd`），**子入口默认不跟随主插件名匹配**：

- **主入口（`features[0]`）**：`matchPluginName` 默认为 `true`，会自动将 `manifest.name` 与 `manifest.id` 加入匹配别名（如输入“计算器”可命中主入口）。
- **子入口（`features[1..]`）**：`matchPluginName` 默认为 `false`，仅按自身 `explain` 与配置的规则匹配（如输入“计算器”不会误命中“求和”子入口；输入“求和”或匹配求和正则才会命中）。若希望某个子入口同时跟随插件名触发，可显式设置 `"matchPluginName": true`。
- 插件详情页会按入口逐一展示主入口、子入口及其对应的匹配规则。

```json
"features": [
  {
    "code": "calc",
    "explain": "计算器",
    "cmds": ["calc", "="],
    "regexCmds": ["^\s*[\d(].*[+\-*/^].*"]
  },
  {
    "code": "sum",
    "explain": "求和",
    "cmds": ["sum"],
    "regexCmds": ["^\s*-?\d+(?:\.\d+)?(?:\s*[,，\s]+\s*-?\d+(?:\.\d+)?)+\s*$"]
  }
]
```

## 4. `@taolito/lukit-plugin-sdk` 接入与页面路由监听

### 4.1 引入方式

- **TypeScript / Vite / React 项目**：
  ```bash
  npm install @taolito/lukit-plugin-sdk
  ```
  ```ts
  import { createLukitClient } from "@taolito/lukit-plugin-sdk";
  const lukit = createLukitClient();
  ```
- **零构建纯 HTML 插件**：引入模板自带的 `lukit-sdk.js`：
  ```html
  <script src="lukit-sdk.js"></script>
  <script>
    const lukit = window.LukitSDK.createClient();
  </script>
  ```

SDK 自动适配当前运行环境：在主窗口停靠 `iframe` 中走 `postMessage`，在独立窗口中自动切换为原生桥接 `window.__lukitNativeInvoke`，业务代码无需区分。

### 4.2 生命周期、主题与子页面路由事件

```ts
// 1. 判断当前是否在独立窗口中运行
const ctx = lukit.getWindowContext();
// { standalone: true, pluginId: "clipboard-notes", featureCode: "drawer", label: "...", mode: "custom" }

// 2. 订阅主搜索框透传的输入（包含智能剪贴板胶囊的完整内容）
const offInput = lukit.onInput((value) => {
  renderSearch(value);
});

// 3. 订阅宿主明暗主题、Mica/Acrylic 材质与强调色变化
const offTheme = lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

// 4. 订阅宿主通过快捷键或深链下发的页面路由切换（对应 manifest.pages 中 kind: "main" 的 route & params）
const offRoute = lukit.onRouteChange(({ pageId, route, params }) => {
  if (pageId === "favorites" || route === "/favorites") {
    switchActiveTab(String(params.tab || "favorites"));
  }
});

// 5. 双向控制宿主顶部输入框（导入/消费内容后自动清空、设置文本、聚焦或动态修改占位符）
lukit.input.clear({ silent: true }); // Protocol v2：发送 lukit:input-control (action: "clear")，详见 docs/plugin-protocol-v2.md
lukit.input.set("预设内容", { focus: true, select: true });
lukit.input.setPlaceholder("输入或粘贴内容，回车立即处理...");
lukit.input.focus();

// 6. 主动退出（停靠态返回搜索框；独立窗口态关闭/隐藏当前窗口）
lukit.escape();
```

## 5. 独立设置页与快捷键管理 API

### 5.1 独立设置页（`settingsEntry`）

声明 `"settingsEntry": "settings.html"` 后，用户在 **插件商店 → 插件详情** 顶部即可看到 **「插件设置」** 按钮，点击后宿主在主面板内加载该设置页。

### 5.2 快捷键 API（`shortcuts.manage`）

权限要求：`"shortcuts.manage"`（或分别声明 `"shortcuts.read"` / `"shortcuts.write"`）。插件仅可读写自身声明的页面快捷键：

```ts
// 查询当前插件已绑定的全部页面快捷键
const { items } = await lukit.shortcuts.list();

// 为已声明的页面（pageId）绑定快捷键
await lukit.shortcuts.bind({
  shortcut: "Alt+Shift+V",
  featureCode: "drawer", // 对应 manifest.pages[].id
  openMode: "window",
});

// 解绑指定页面快捷键
await lukit.shortcuts.unbind({
  featureCode: "drawer",
});
```

## 6. 自定义独立窗口与屏幕几何布局

### 6.1 窗口模式

| `mode` | 适用场景 | 所需权限 | 默认特性 |
| --- | --- | --- | --- |
| `custom`（默认） | 贴边抽屉、居中工具面板、鼠标随行小窗 | `window.create`（透明/置顶建议加 `window.overlay`） | 无边框、置顶、隐藏任务栏图标，支持屏幕百分比与九宫格/`cursor` 锚点 |
| `tray.menu` | 在 Lukit 系统托盘右键菜单中挂载本插件的专属快捷子菜单（最多 16 项，退出或停用时自动清理） |
| `fullscreen-overlay` | 全屏截图、屏幕取色、录屏选区 | `window.create` + `window.overlay` | 覆盖光标所在显示器全屏、透明、置顶、内置 `Esc` 关闭 |
| `floating` | 常驻悬浮笔记、监控面板 | `window.create` | 带系统标题栏、可调整大小、失焦不自动隐藏 |

### 6.2 几何布局字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `widthPercent` / `heightPercent` | `number` (`5..=100`) | 占据当前显示器工作区宽/高的百分比（优先于 `width`/`height`）。 |
| `width` / `height` | `number` | 逻辑像素宽/高。 |
| `anchor` | `string` | 九宫格（`center`、`top`、`bottom`、`left`、`right`、`top-left`、`top-right`、`bottom-left`、`bottom-right`）或 `cursor`（鼠标位置，自动防溢出夹紧）。 |
| `xPercent` / `yPercent` | `number` (`0..=100`) | 相对可用空间的百分比坐标（优先于 `anchor`）。 |
| `x` / `y` / `offsetX` / `offsetY` | `number` | 绝对逻辑像素坐标或在锚点/百分比基础上的微调偏移。 |
| `margin` | `number` (`0..=200`) | 贴边锚点距离屏幕边缘的内边距。 |
| `reusable` | `boolean` | 为 `true` 时失焦或再次按热键仅隐藏不销毁 WebView，下次呼出实现零延迟秒开。 |
| `skipTaskbar` | `boolean` | 默认 `true`（用完即走，不进任务栏）。**仅当在 `manifest.json` 的 `windowMode` 中显式声明 `"skipTaskbar": false` 时**，插件窗口才会进入系统任务栏（未在 manifest 声明时，运行时传 `skipTaskbar: false` 会被宿主忽略）。 |
| `taskbarGroup` | `string` | 任务栏分组策略（仅在显式声明 `skipTaskbar: false` 时生效）：省略或 `"plugin"` 按插件独立分组（与 Lukit 宿主及其他插件分离）；`"window"` 按单个窗口实例独立显示不合并；`"host"` 并入 Lukit 宿主分组；任意非空自定义字符串（如 `"viewer"`）按插件内自定义分组聚合。 |
| `taskbarIcon` | `string` | 进入系统任务栏时使用的插件包内自定义图标相对路径（支持 `.png` / `.ico`）；省略时自动回退至 `manifest.icon` 或插件目录常见 `.png`/`.ico` 图标。 |

### 6.3 代码中打开已声明的独立窗口（含多屏定向与全虚拟桌面覆盖）

```ts
// pageId 必须在 manifest.json 的 pages 数组中声明且 kind 为 "window"
await lukit.window.open({
  pageId: "drawer",
  anchor: "right",
  width: 420,
  heightPercent: 96,
  margin: 12,
  // 可选：指定目标显示器（"cursor" 默认 | "primary" | "virtual" 全虚拟桌面 | 具体 displayId）
  display: "cursor",
});
```

### 6.4 多显示器快照与精准屏幕截图（`screen.listDisplays` / `screen.capture`）

- `screen.listDisplays`（无需额外高危权限）：返回当前光标坐标 `cursor`、`cursorDisplayId`、跨屏合并边界 `virtualBounds` 以及每个显示器的 `id`、`bounds`、`workArea`、`scaleFactor`、`isPrimary`、`isCursor`。
- `screen.capture`（需 `screen.capture` 权限）：
  - 支持 `target`: `"cursor"`（默认，自动对齐光标所在屏）、`"primary"`、`"virtual"`（全虚拟桌面多屏拼接）或 `"display"` 配合 `displayId`；同时支持虚拟桌面物理坐标 `region: { x, y, width, height }`（兼容负坐标副屏）。
  - **高性能 PNG 编码（`compression`）**：默认 `"fast"`（`Fast` + `NoFilter`，4K/多屏编码快 5–10×），也可按需指定 `"balanced"` 或 `"high"`。
  - **按需编码与零 IPC 往返落盘（`encoding` / `saveToBlob`）**：默认 `encoding: "dataUrl"`（相比同时返回 `base64` + `dataUrl` 体积减半；兼容 `"base64"` / `"both"` / `"none"`）。传入 `saveToBlob: "<key>"`（需 `storage.write` 权限）时宿主直接将原始 PNG 写入插件私有 Blob 存储，且未显式传 `encoding` 时自动降为 `"none"`（零大体积 Base64 IPC 往返），同时返回 `blobKey`、`sizeBytes` 与 `blobTotalBytes`。（`clipboard.readImage` 与 `clipboardHistory.getImage` 亦同步支持 `encoding` 与 `saveToBlob`。）
  - **智能窗口隐藏等待（`hideDelayMs`）**：`hideWindow: true` 时若主窗口原本已隐藏则 0ms 直接截屏；仅在实际隐藏可见窗口时短轮询隐藏态并等待 `hideDelayMs`（默认 `40ms`，可配 `0..1000`），且截屏与编码在后台阻塞线程池执行，不阻塞异步运行时。
  - 返回值附带 `width`、`height`、`mime`、`sizeBytes`、`target`、`displayId`、`scaleFactor`、`bounds` 与 `displays` 列表，可直接与 `window.open({ pageId, display: res.displayId || "virtual" })` 1:1 像素对齐。

### 6.5 受控会话附件文件读取（`attachment.*`）

当用户复制/拖入本地文件触发 `fileCmds`（或携带原图路径的图片附件）进入插件时，宿主主窗口会自动将该会话的文件路径写入当前插件的受控白名单（退出插件时自动清空，且独立插件窗口无法越权修改）：

- `attachment.listFiles`：返回当前会话已授权的文件元信息列表（`index`、`path`、`name`、`ext`、`mime`、`size`、`isDir`、`modifiedAtMs`）。
- `attachment.stat`：按 `{ path }` 或 `{ index }` 查询单个已授权附件的元信息。
- `attachment.readFile`：按 `{ path?, index?, readAs?: "base64" | "dataUrl" | "text", maxBytes?, offset?, length? }` 受控读取原文件（默认上限 20 MB，硬上限 50 MB；支持 `offset`/`length` 分片读取与 `eof` 标记，拒绝目录及白名单外任意路径）。

## 7. 权限与核心 API 清单

| 权限标识 | SDK 方法 | 说明 |
| --- | --- | --- |
| `clipboard.read` / `clipboard.write` | `lukit.clipboard.read / write / readImage / writeImage / readFiles / writeFiles` | 读写系统文本、图片与文件剪贴板 |
| `clipboardHistory.read` / `clipboardHistory.write` | `lukit.clipboardHistory.list / search / getImage / pin / delete / clear / copy / paste` | 访问与管理 Lukit 剪贴板历史 |
| `window.create` / `window.overlay` | `lukit.window.open / close / setBounds / list / hide / setIgnoreCursorEvents / startDragging / setAlwaysOnTop / setExcludeFromCapture / setOpacity / postMessage` | 创建与控制独立窗口（普通上限 2 个；拥有 `window.overlay` 时支持 `instanceId` 多开最多 16 个、无焦点弹出、鼠标穿透与截屏排除） |
| `window.hideAndPaste` | `lukit.window.hideAndPaste` | 隐藏窗口并向之前的前台应用模拟粘贴 |
| `shortcuts.manage` | `lukit.shortcuts.list / bind / unbind` | 管理当前插件自身的页面全局快捷键 |
| `screen.capture` | `lukit.screen.capture / releaseFrame / listDisplays / listWindows / inspectElementAt` | 多屏/虚拟桌面/局部截图（支持 `raw_rgba` 与 `encoding: "frame"` 零拷贝内存帧通道）、Z-order 桌面窗口枚举与坐标元素探测 |
| *(会话隐式授权)* | `attachment.listFiles / stat / readFile` | 仅限读取当前 `lukit:enter` 会话附件白名单内的原文件（支持 `base64`/`dataUrl`/`text` 及分片读取） |
| `dialog.openFile` / `dialog.saveFile` | `lukit.dialog.openFile / saveFile` | 调用系统原生打开/保存文件对话框 |
| `shell.openExternal` / `shell.revealInExplorer` | `lukit.shell.openExternal / revealInExplorer` | 打开外部链接或在文件管理器中定位文件 |
| `http.fetch:<domain>` | `lukit.http.fetch` | 经由宿主向白名单域名发起受控 HTTP 请求（绕过 CORS） |
| `fs.read` / `fs.write` | `lukit.fs.read / write / pickDirectory / listAuthorizedDirs / revokeDirectory / writeAuthorizedFile` | 读写本插件 `data.json`，以及向用户一次性授权的本地目录静默原子写入文件（支持 `frameId` 直落盘） |
| `ocr.read` | `lukit.ocr.recognize` | 调用系统原生离线 OCR 引擎（Windows 10/11 `Windows.Media.Ocr`），支持 `frameId` 零拷贝输入并返回行/词级像素坐标框 |
| `input.simulate` | `lukit.mouse.sendWheel` | 向指定物理坐标注入受控鼠标滚轮事件（单次上限 ±2400，供长截图自动滚动使用） |
| `storage.read` / `storage.write` | `lukit.storage.writeBlob / readBlob / deleteBlob / listBlobs` | 存取本插件二进制 Blob（限 50 MB） |
| `sync.read` / `sync.write` | `lukit.sync.read / write / delete / quota` | 读写参与 WebDAV 三方合并同步的 `sync-data.json` |
| `secrets.use` / `secrets.manage` / `secrets.read` | `lukit.secrets.requestInput / list / get / delete` | 使用宿主隔离加密凭证库保存 API Key 等敏感信息 |
| `crypto.encrypt` / `crypto.decrypt` | `lukit.crypto.encrypt / decrypt` | 使用用户主密钥执行 AES-256-GCM 加解密 |
| `sidecar.exec` | `lukit.sidecar.invoke / spawn / send / kill / list` + `lukit.onSidecarEvent` | 单次 JSON-RPC 调用或长驻流式双向 JSON-Lines 会话（单插件最多 2 个活跃进程，插件卸载/停用自动终止） |
| `notification.send` | `lukit.notification.send` | 向操作系统通知中心推送原生系统通知（支持 `title` / `body` / `subtitle` / `silent` / `tag` / `group` / `level`，内置防刷屏限流） |
| `theme.get` / `ui.notify` | `lukit.theme.get` / `lukit.ui.notify` | 获取当前主题与材质信息；`ui.notify` 作为兼容别名自动转发至操作系统原生通知 |

## 8. 数据持久化与 WebDAV 云同步配额

- **本地私有数据（`fs.read` / `fs.write`）**：写入 `~/.lukit/plugins/<id>/data.json`，不参与云同步，适合存放高频缓存或设备相关路径。
- **云端同步数据（`sync.read` / `sync.write`）**：写入 `~/.lukit/plugins/<id>/sync-data.json`，自动纳入 WebDAV 字段级三方合并同步。
  - 单个插件同步数据上限可由用户在设置中调整，范围为 **16 KB ～ 512 KB**（默认 **64 KB**）。
  - 可通过 `lukit.sync.quota()` 实时查询已用字节数；调用 `lukit.sync.write(data, ["apiToken"])` 时可指定 `secretFields`，用户开启云端加密后宿主会自动对其执行 AES-256-GCM 加密。

## 9. 使用 Rust + WebAssembly (WASM) 开发插件

Lukit 插件自定义协议（`plugin://` / `http://plugin.localhost/`）原生支持 WebAssembly：

- `.wasm` 文件自动以 `Content-Type: application/wasm` 返回，兼容 `WebAssembly.instantiateStreaming`。
- 统一 CSP 已放行 `'wasm-unsafe-eval'`、本地/`data:`/`blob:` `connect-src` 及 `worker-src`（允许在 Web Worker 中运行 WASM），同时继续拦截未授权的外部网络请求。
- 跨平台通用、无需为 Windows/macOS/Linux 分别编译二进制，也无需申请额外高危权限。

### 9.1 使用 `wasm-pack` 构建并接入

推荐使用 `wasm-pack` 编译为标准 ES Module（`--target web`），再在 `index.html` 中加载：

```bash
wasm-pack build --target web --out-dir dist/pkg
```

在 `dist/index.html` 中初始化 WASM 模块，并照常通过 `@taolito/lukit-plugin-sdk`（或 `lukit-sdk.js`）调用宿主能力：

```html
<script type="module">
  import init, { process_text } from "./pkg/my_plugin.js";
  await init();

  const lukit = window.LukitSDK.createClient();
  lukit.onInput((value) => {
    document.getElementById("out").textContent = process_text(value);
  });
</script>
```

> 若使用 Leptos、Dioxus、Yew 等纯 Rust 前端框架，通过 Trunk 构建为静态产物（`index.html` + `.js` + `.wasm`）放入插件包根目录即可直接运行；如需调用宿主 SDK，可通过 `wasm-bindgen` 绑定 `window.LukitSDK`。

### 9.2 高性能截图、贴图、离线 OCR 与录屏完整接入示例

> **性能与内存档位（v0.2.20+）**：独立窗口在 `manifest.json` 的 `windowMode` 或 `window.open()` / `window.setLayout()` 中支持可选字段 `performanceProfile`（`"balanced"` | `"high"` | `"low-memory"`）。省略时 `fullscreen-overlay` 自动使用 `"high"`（常驻 Normal 内存目标等级，防止 4K 遮罩/WASM/画布交互中途被 GC 或工作集裁剪打断），其余模式默认 `"balanced"`（显示时 Normal、隐藏空闲 15s 后自动降级 Low）；轻量桌面挂件可显式声明 `"low-memory"`。旧版插件无需改动即可直接受益。

> **极速窗口预热与内存直传（v0.2.23+）**：
> - `lukit.window.prewarm({ pageId, ... })`：在后台静默创建可复用独立窗口（`visible: false`，不隐藏主窗、不抢焦点、不提前触发 `lukit:enter`），消除 `fullscreen-overlay` 等高频窗口的 WebView2 冷启动耗时。
> - `lukit.window.open({ pageId, ..., params })`：冷启动与热复用均支持通过 `params` 将任意 JSON 对象随 `lukit:enter` 事件（`event.params`）直接注入目标窗口内存，省去 `storage.writeBlob` / `storage.readBlob` 落盘中转。
> - **DXGI Desktop Duplication 抓屏**：Windows 平台 `screen.capture` 优先使用持久化的 DXGI Desktop Duplication 后端（通常 5–15ms），在旋转屏、HDR、RDP 或 UAC 场景下自动无缝回退至 GDI `BitBlt`。
- **独立运行期数据目录隔离（v0.2.24+）**：Sidecar 环境变量 `LUKIT_PLUGIN_DATA_DIR` 已与代码目录 `LUKIT_PLUGIN_DIR` 物理分离（独立指向 `~/.lukit/plugin-data/<pluginId>/`），且本地热重载监听器仅追踪插件代码、清单与可执行产物，彻底杜绝插件运行期写状态/日志/临时文件触发宿主误杀重启。

结合 Lukit v0.2.14 提供的三阶段宿主原语，Rust + WASM（可选 Sidecar）插件可完整实现 PixPin 级工作流（支持 Windows UI Automation 元素级吸附、`24×24` 至 `16384×8192` 贴图/跨屏尺寸与 `window.setBounds({ unit: "physical" })` 异构 DPI 物理像素精准定位、`window.hide({ label })` 热复用隐藏、`manifest.json` `windowMode` 静态声明 `display` / `focus` / `excludeFromCapture` / `ignoreCursorEvents` / `opacity`，`fullscreen-overlay` 热复用与 `Esc` 标注防误关（双击 Esc 强制兜底），以及 `clipboard.writeImage` / `dialog.saveFile` / `window.hideAndPaste` 的 `frameId` 零拷贝直写）：

```ts
// 1. 零拷贝多屏截图 + 智能窗口/元素吸附
const [cap, winList] = await Promise.all([
  lukit.screen.capture({ target: "virtual", format: "raw_rgba", encoding: "frame" }),
  lukit.screen.listWindows(),
]);
// WASM 直接 fetch(cap.frameUrl) 获取原始 RGBA 像素上屏，0 Base64 往返
const rawBuf = await (await fetch(cap.frameUrl!)).arrayBuffer();
const elem = await lukit.screen.inspectElementAt(cursorX, cursorY); // elem.source === "uia" | "win32"
// 若未编辑直接复制原图或另存为，也可直接传 frameId 零拷贝直写：
// await lukit.clipboard.writeImage({ frameId: cap.frameId });
// await lukit.dialog.saveFile({ defaultName: "capture.png", frameId: cap.frameId });
// 截图完成后原地隐藏可复用遮罩窗，保留 WebView2 热态供下次秒开：
// await lukit.window.hide({ label: "overlay" });

// 2. 多开无焦点贴图窗（最多 16 个，截屏自动排除，支持原生拖拽与鼠标穿透）
const pinWin = await lukit.window.open({
  pageId: "pin",
  instanceId: `pin-${Date.now()}`,
  mode: "custom",
  transparent: true,
  decorations: false,
  alwaysOnTop: true,
  focus: false,
  excludeFromCapture: true,
  x: 200,
  y: 160,
  width: 480,
  height: 320,
});
await lukit.window.postMessage(pinWin.label, { frameId: cap.frameId, frameUrl: cap.frameUrl });

// 3. 离线 OCR（直接复用 frameId，返回带词级坐标框的结构化结果供贴图划词）
const ocr = await lukit.ocr.recognize({ frameId: cap.frameId });

// 4. 授权目录一键静默保存（用户只需选一次目录，后续免弹窗直接落盘）
const picked = await lukit.fs.pickDirectory("选择截图默认保存目录");
if (!picked.canceled && picked.dirId) {
  await lukit.fs.writeAuthorizedFile({
    dirId: picked.dirId,
    fileName: `Lukit_${Date.now()}.png`,
    frameId: cap.frameId,
  });
}

// 5. 长驻流式 Sidecar（用于 MP4/GIF/WebP 区域录屏等长生命周期任务）
const off = lukit.onSidecarEvent((ev) => {
  if (ev.event === "stdout" && ev.json) {
    console.log("recorder status:", ev.json);
  }
});
const { sessionId } = await lukit.sidecar.spawn({ args: ["--mode", "record"] });
await lukit.sidecar.send(sessionId, { cmd: "start", fps: 30, region: { x: 0, y: 0, width: 1280, height: 720 } });
// 停止录制并回收资源
await lukit.sidecar.send(sessionId, { cmd: "stop" });
await lukit.screen.releaseFrame({ frameId: cap.frameId });
off();
```


### 9.3 系统监控 / 常驻悬浮窗插件能力（对标 TrafficMonitor）

从 `v0.2.15` 起，Lukit 为常驻悬浮窗与 Rust Sidecar 系统监控类插件提供了完整的生命周期、进程治理、全屏避让、任务栏贴合与托盘子菜单支持：

1. **声明自启动能力（`manifest.json`）**：
   插件需在 `manifest.json` 中显式声明 `autostart` 字段，用户可在 **任务管理器**（托盘右键 → `任务管理器`，或主搜索框输入 `tm` / `任务管理器`）中按需开启自启动或一键强制关闭运行中的插件：
   ```json
   {
     "permissions": ["window.create", "window.overlay", "sidecar.exec", "tray.menu"],
     "autostart": {
       "allow": true,
       "mode": "window",
       "pageId": "overlay",
       "delayMs": 2000
     }
   }
   ```
   - `mode`: `"window"`（默认，静默无焦点拉起指定独立悬浮窗，不弹出主搜索框）或 `"sidecar"`（仅后台拉起常驻 Sidecar，配合 `args` 传参）。
   - 插件可通过 `lukit.autostart.getStatus()` 查询用户授权状态，通过 `lukit.autostart.openSettings()` 引导打开任务管理器。

2. **悬浮窗位置记忆、任务栏区域探测与全屏自动隐藏**：
   ```ts
   // 1. 探测任务栏与托盘通知区坐标（自动适配 100%~200% DPI 缩放）
   const tb = await lukit.screen.getTaskbarRect();
   if (tb.found && tb.suggestedOverlayBounds) {
     await lukit.window.setBounds(tb.suggestedOverlayBounds);
   }

   // 2. 记忆拖拽后的窗口位置（支持防抖持久化到 storage）
   const bounds = await lukit.window.getBounds();
   const offBounds = lukit.onBoundsChange((ev) => {
     if (ev.reason === "moved") {
       lukit.storage.set("overlayPos", { x: ev.x, y: ev.y });
     }
   });

   // 3. 全屏游戏 / 视频 / PPT 自动隐藏悬浮窗
   const fsState = await lukit.system.getFullscreenState();
   const offFs = lukit.onFullscreenChange((ev) => {
     if (ev.fullscreen) {
       lukit.window.hide();
     } else {
       lukit.window.open({ focus: false });
     }
   });

   // 4. 挂载插件专属托盘快捷子菜单（需声明 tray.menu 权限，每级最多 16 项，支持 3 级嵌套 submenu；v0.2.22 起主线程合并刷新，且支持 lukit.tray.updateMenuItem 局部更新勾选态/文案）
   await lukit.tray.setMenu([
     { id: "toggle-float", label: "显示悬浮窗", checked: true },
     { id: "lock-pos", label: "锁定位置", checked: false },
     { id: "sep-1", separator: true },
     { id: "open-settings", label: "打开监控设置" },
   ]);
   const offTray = lukit.onTrayMenuClick((ev) => {
     if (ev.itemId === "lock-pos") {
       // 切换鼠标穿透或锁定位置
     }
   });
   ```

3. **显示器/主题/休眠联动与 Sidecar 失败自动重启（`v0.2.16`）**：
   - `lukit.system.getTaskbarAppearance()`：读取 Windows 任务栏独立深浅色（`taskbarTheme`）、应用主题（`appsTheme`）、透明开关（`transparencyEnabled`）与系统强调色（`accentColor`），适配 Win11 混合主题。
   - `lukit.onDisplayChange((ev) => ...)`：监听显示器热插拔、分辨率/DPI 或系统主题切换，及时重算任务栏贴合坐标并夹紧越界窗口。
   - `lukit.onPowerEvent((ev) => ...)`：监听 `suspend` / `resume` / `power-status-change`，系统唤醒时重置网速差分基线以防假峰值。
   - **Sidecar 自愈**：在 `lukit.sidecar.spawn({ args, restartPolicy: "on-failure" })` 或 `manifest.autostart.restartPolicy` 中开启 `"on-failure"`，Sidecar 异常崩溃时自动按 `1s / 2s / 4s` 指数退避重启（5 分钟内最多 3 次，超限熔断），并推送 `restarting` / `restarted` 事件；任务管理器会在插件内存 ≥ 300MB 或 CPU ≥ 25% 时给出琥珀色软告警。

4. **原生系统右键菜单与任务栏置顶保活（`v0.2.17`）**：
   - `lukit.window.showContextMenu(items, { label?, x?, y? })`：调用操作系统原生 `TrackPopupMenu` 在光标处（或指定逻辑坐标）弹出右键菜单，**彻底突破 `180×32` 等迷你悬浮窗的边界裁切限制**，支持勾选态、分隔线与二级子菜单，直接 `await` 返回 `{ selectedId: string | null }`。
   - `aboveTaskbar: true`：在 `lukit.window.open({ aboveTaskbar: true })` 或 `lukit.window.setAlwaysOnTop(true, { aboveTaskbar: true })` 中开启，宿主会以非抢焦点的 `SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE)` 轻量保活，防止按 `Win+D` 或点击任务栏时悬浮条被任务栏盖住。

### 9.4 截图、贴图与文件剪贴板增强（`v0.2.19`）

- **多贴图与热键配额修复**：全局快捷键唤起独立窗口（`toggle_plugin_window_for_manifest`）现已正确继承 `window.overlay` 的 16 窗口配额，桌面上贴有多张图时按热键截图不再触发 2 窗口上限报错。
- **透明窗口不透明度兼容**：对 `transparent: true` 的独立窗口调用 `lukit.window.setOpacity()` 时不再强行叠加 `WS_EX_LAYERED + LWA_ALPHA`，改由根层 CSS 与 `lukit:window-opacity` 事件同步，避免 DirectComposition 圆角/阴影黑边。
- **零拷贝帧裁剪与光标查询**：新增 `lukit.screen.cropFrame({ frameId, x, y, width, height })` 与 `lukit.screen.getCursor()`，可在 Rust 侧直接裁剪 `raw_rgba` 内存帧生成新 `frameId`。
- **免授权复制为文件**：新增 `lukit.clipboard.writeImageFile({ frameId?, dataUrl?, base64?, fileName? })`，自动落盘至插件临时目录（自动轮转保留最近 20 份）并以系统文件对象写入剪贴板。
- **多平台 Sidecar 自动解析**：`manifest.sidecar` 新增可选 `entries` 映射（如 `{ "windows-x86_64": "recorder-win.exe", "macos-aarch64": "recorder-mac" }`），按 `{os}-{arch}` → `{os}` → `entry` 顺序自动选择。

## 10. 打包与发布到官方插件商店

完成本地开发与验证后，请参考 **[插件商店发布指引](store-publishing.md)**，了解如何通过 GitHub Actions 一键发布并自动注册到 `taolito/lukit-store`，或如何手动提交注册 PR。

### 9.3 无头常驻 Sidecar 原生渲染与双向协议（v0.2.21+）

面向性能监视器、桌面歌词、番茄钟、状态栏监控等需要**极致低内存（0 WebView 常驻）**的插件，Lukit `v0.2.21` 提供完整的通用 Sidecar 生命周期与双向通信原语：

1. **单实例幂等复用（`singleton` / `lukit.sidecar.ensure()`）**：在 `manifest.json` 的 `sidecar` 中声明 `"singleton": true`，或在主面板打开时调用 `await lukit.sidecar.ensure()`，宿主通过串行锁原子复用已运行的活跃会话（返回 `reused: true`），彻底避免自启动与手动打开竞态双开。
2. **优雅退出与防孤儿进程**：宿主退出（托盘退出 / `RunEvent::Exit`）或停用插件时，会并行向所有活跃 Sidecar 的 `stdin` 发送 `{"protocolVersion":2,"type":"lukit:shutdown","reason":"..."}` 并关闭 `stdin` 触发 EOF，等待最多 `300ms` 供 Sidecar 落盘/清理托盘图标后再兜底强杀；Windows 上同时绑定进程级 `Job Object (KILL_ON_JOB_CLOSE)`，即使宿主异常崩溃也不会残留孤儿进程。
3. **标准上下文环境变量注入**：每次拉起或自动重启 Sidecar 时，宿主自动注入 `LUKIT_PLUGIN_ID`、`LUKIT_PLUGIN_DIR`、`LUKIT_PLUGIN_DATA_DIR`、`LUKIT_THEME`、`LUKIT_MATERIAL`、`LUKIT_ACCENT`、`LUKIT_ELEVATED`（`0`/`1`）及 `LUKIT_SIDECAR_PROTOCOL=2`。
4. **宿主事件直推（`stdin`）**：在 `manifest.sidecar.events`（或 `sidecar.spawn/ensure` 的 `events`）中声明 `["*"]` 或按需订阅 `["theme-changed", "power-event", "display-changed", "fullscreen-changed", "tray-menu-click"]` 后，宿主会将系统事件以 `{"protocolVersion":2,"type":"lukit:host-event","event":"...","payload":{...}}` 推送到 Sidecar `stdin`（未声明时不写入任何额外数据，100% 兼容旧版 Sidecar）。
5. **Sidecar → 宿主反向控制帧（`stdout`）**：即使处于 0-WebView 无头态，Sidecar 也可向 `stdout` 写入 `{"type":"lukit:host-call","requestId":"1","action":"host.openPlugin","payload":{"route":"/details"}}` 或 `action: "host.openSettings"`，以及任何已授权的标准网关动作（如 `notification.send`、`tray.setMenu`、`system.getPrivilegeStatus`），宿主鉴权执行后通过 `stdin` 回写 `lukit:host-reply`。
6. **权限状态查询**：前端可调用 `await lukit.system.getPrivilegeStatus()`（返回 `{ elevated, platform, canReadHardwareSensors }`），Sidecar 可直接读取 `LUKIT_ELEVATED`。
