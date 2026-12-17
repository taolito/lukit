# Lukit

Lukit（Luck + Kit）是一款基于 **Rust + Tauri v2 + React + TypeScript** 的本地优先跨平台桌面启动器与效率工具箱。

## 核心特性

- **Fluent 2 柔和悬浮体验**：760px 逻辑宽度无边框悬浮窗，支持 Mica / Acrylic 材质与深浅色自适应，`Alt + Space` 全局呼出与失焦自动隐藏。
- **极速本地搜索与应用启动**：基于 `nucleo-matcher` + `pinyin` 的内存模糊与拼音首字母检索；支持跨平台本地应用扫描（Windows `.lnk` + UWP/Store 应用、macOS `.app`、Linux `.desktop`）、`bincode` 原子索引缓存与插件正则自动匹配。
- **去中心化插件商店**：Fluent 2 双栏商店界面，支持多自定义静态源聚合、强制 `SHA-256` 完整性校验、防 Zip Slip / 解压炸弹安全解压，以及插件升级时自动保留用户数据（`data.json`、`sync-data.json`、`blobs/`）。
- **沙箱化插件运行时（P0 / P1 / P2-P3）**：基于 `plugin://` 自定义协议与 CSP 沙箱隔离，所有能力经 Rust 权限网关强校验：
  - **P0 基础能力**：文本与图片剪贴板、原生文件打开/保存对话框、外链/资源管理器定位、域名白名单 `http.fetch`、宿主通知与主题同步。
  - **P1 高频与后台能力**：失焦一键粘贴（`window.hideAndPaste`）、宿主后台常驻剪贴板历史（文本 + 图片，支持搜索/置顶/直接粘贴）、沙箱二进制 Blob 存储（50 MB 配额）、跨平台截屏（`screen.capture`）。
  - **P2/P3 安全凭证与原生扩展**：DBX 风格宿主隔离加密凭证库（`~/.lukit/secrets.vault.json` + 宿主原生密码录入弹窗 + `http.fetch` `{{secret:<key>}}` 边界注入）、`manifest.json` 声明式 `settingsSchema` 自动表单渲染，以及 `plugins/<id>/bin/` 隔离目录内的 Sidecar JSON-RPC 2.0 协议。
- **本地优先配置与加密云同步**：全部配置与数据集中于 `~/.lukit/`，内置 WebDAV 云同步与基于本机密钥的 AES-256-GCM 自动字段加密。

## 插件开发与 SDK

仓库已内置零依赖插件客户端 SDK 与完整开发文档，可直接用于开发二维码、剪贴板管理、图片压缩、AI 快捷工具等插件：

- **插件开发完整指南**：[`docs/plugin-development.md`](docs/plugin-development.md)（包含 `manifest.json` 规范、权限矩阵、DBX 风格凭证注入、Sidecar JSON-RPC 2.0 协议与商店发布流程）
- **TypeScript 插件 SDK**：[`sdk/lukit-sdk.ts`](sdk/lukit-sdk.ts)（完整强类型客户端，类型协议同步维护于 [`src/types/plugin-sdk.ts`](src/types/plugin-sdk.ts)）
- **零构建浏览器版 JS SDK**：[`sdk/lukit-sdk.js`](sdk/lukit-sdk.js)（无需打包器，直接在插件 `index.html` 中 `<script src="lukit-sdk.js"></script>` 即可使用）

### 最小插件示例

1. 在 `~/.lukit/plugins/hello-lukit/manifest.json` 声明元数据、触发词与最小权限：

```json
{
  "id": "hello-lukit",
  "name": "Hello Lukit",
  "version": "1.0.0",
  "entry": "index.html",
  "permissions": ["clipboard.read", "clipboard.write"],
  "features": [
    {
      "code": "main",
      "explain": "快速读取并转换剪贴板",
      "cmds": ["hello", "示例"]
    }
  ]
}
```

2. 拷贝 `sdk/lukit-sdk.js` 到插件目录并在 `index.html` 调用宿主能力：

```html
<!doctype html>
<html lang="zh-CN">
  <body>
    <button id="btn">读取剪贴板并通知</button>
    <script src="lukit-sdk.js"></script>
    <script>
      const lukit = window.LukitSDK.createClient();
      document.getElementById("btn").onclick = async () => {
        const { text } = await lukit.clipboard.read();
        await lukit.ui.notify(`剪贴板长度：${text.length}`);
      };
    </script>
  </body>
</html>
```

## 目录概览

```text
lukit/
├── src/                  # React + TypeScript 前端界面与插件宿主视图
│   └── types/            # 前端与插件宿主协议 TypeScript 类型定义
├── src-tauri/            # Rust + Tauri v2 后端（搜索、商店、权限网关、凭证库、WebDAV 同步）
├── sdk/                  # @lukit/plugin-sdk（TypeScript & 零构建 JS 客户端）
└── docs/                 # 开发者文档（插件开发指南等）
```

## 本地运行、测试与构建

```bash
# 安装前端依赖并启动开发模式
npm install
npm run tauri dev

# 前端类型检查与生产构建
npm run build

# 运行 Rust 单元测试
cargo test --manifest-path src-tauri/Cargo.toml

# Linux 下交叉编译 Windows x64 Debug 安装包（需安装 cargo-xwin / llvm-rc / makensis）
npx tauri build --debug --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
```
