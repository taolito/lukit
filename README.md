# Lukit

<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="Lukit Logo" width="96" height="96" />
</p>

<p align="center">
  <strong>本地优先（Local-First）的跨平台桌面效率启动器与可扩展插件工具箱</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?style=flat-square&logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-1.78+-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/React-18%20%2B%20TypeScript-61DAFB?style=flat-square&logo=react&logoColor=black" alt="React + TypeScript" />
  <img src="https://img.shields.io/badge/Design-Fluent%202%20(WinUI%203)-0078D4?style=flat-square" alt="Fluent Design 2" />
  <img src="https://img.shields.io/badge/SDK-%40taolito%2Flukit--plugin--sdk-CB3837?style=flat-square&logo=npm&logoColor=white" alt="npm SDK" />
  <img src="https://img.shields.io/badge/License-MIT-22C55E?style=flat-square" alt="MIT License" />
</p>

Lukit 基于 **Rust + Tauri v2 + React + TypeScript** 构建，遵循 Windows 11 **Fluent Design 2（WinUI 3）** 视觉与交互规范。它将**毫秒级本地应用检索**、**智能剪贴板胶囊**、**安全隔离的插件沙箱与官方插件商店**、**页面级全局快捷键**以及**端到端加密的 WebDAV 三方合并同步**融为一体，所有数据明文或加密存放于 `~/.lukit/`，无需账号即可完整使用。

<p align="center">
  <img src="docs/images/lukit-launcher-overview.webp" alt="Lukit 主搜索框与 7 列应用插件网格" width="100%" />
</p>

## 界面与核心特性

### 1. 极速本地检索与无阻塞启动

- **多维模糊匹配**：基于 `nucleo-matcher`，同时支持应用名、英文缩写、中文全拼/首字母拼音、自定义正则表达式以及 Frecency 频次排序，并支持手动导入任意 `.lnk` / `.exe` / 脚本快捷方式。
- **纯键盘导航与提权启动**：`Alt+Space` 随时唤起，方向键在 7 列正方形磁贴网格中快速移动，`Enter` 立即启动，`Ctrl+Enter`（或 `Ctrl+单击`）直接以管理员身份运行。
- **零阻塞后台拉起**：执行应用或内置插件时主窗口瞬时隐藏，进程启动与历史写入全部在后台线程异步完成，杜绝界面卡顿。
- **智能剪贴板胶囊**：唤起 Lukit 时自动检测新复制内容（基于序列号与 SHA-256 哈希去重，同一内容仅触发一次），以整体「胶囊」形式填入搜索框并自动置顶匹配的正则/文本插件；支持 `Backspace` 一键清除、点击拆分为普通文本，或在胶囊后追加关键词过滤插件。

### 2. 官方插件商店、声明式页面与沙箱安全

<p align="center">
  <img src="docs/images/lukit-plugin-store.webp" alt="Lukit 官方插件商店、沙箱权限与页面级全局快捷键" width="100%" />
</p>

- **官方社区插件商店**：内置 `taolito/lukit-store` 官方源与本地 ZIP 导入，全链路校验 **SHA-256** 完整性并防御 Zip Slip 路径穿越，支持静默自动更新。
- **声明式页面规范（`manifest.json` `pages`）**：插件须显式声明所有可直达页面——包括主界面、主界面子 Tab/路由页（`kind: "main"` + `route` / `params`）与独立窗口（`kind: "window"` + `windowMode`）。未声明独立窗口页面或未申请对应权限的调用将被 Rust 网关直接拒绝。
- **页面级全局快捷键**：在 **插件详情** 或 **设置 → 快捷键** 中按插件声明的具体页面独立绑定全局热键——按下主界面子页热键可直接跳转到指定 Tab/路由，按下独立窗口热键则直接弹出或切换该独立窗口。
- **最小权限沙箱网关**：插件运行在隔离环境与 `plugin://` 协议下，剪贴板、文件对话框、受控网络请求、加密凭证库（`secrets`）及原生 Sidecar 扩展均统一经由 Rust 权限网关鉴权。

### 3. 自定义独立窗口与 WebDAV 端到端加密同步

<p align="center">
  <img src="docs/images/lukit-settings-sync.webp" alt="Lukit Fluent 2 软件设置、主题材质与 WebDAV AES-256-GCM 端到端加密同步" width="100%" />
</p>

- **灵活的独立窗口几何引擎**：支持 `custom`（贴边抽屉、居中面板、鼠标随行小窗）、`fullscreen-overlay`（全屏透明取色/截图遮罩）与 `floating`（常驻悬浮窗）三种模式；可声明屏幕百分比宽高（`widthPercent` / `heightPercent`）、九宫格或 `cursor` 锚点以及 `reusable: true` 实例复用，实现零延迟秒开。
- **本地优先配置与透明存储**：全部配置、已安装插件、凭证保险库与缓存集中存放在 `~/.lukit/`，便于手动审阅或 Git 备份。
- **WebDAV 智能双向三方合并同步**：基于 `sync-base.json` 基线实现**字段级三方合并**与 `If-None-Match` 304 快速通道；新设备拉取配置时自动从官方商店补装缺失插件；支持可选的 **AES-256-GCM** 端到端加密（主密钥 `sync.key` 仅存本机，云端无法窥探明文）。

## 插件开发与上架速览

借助官方脚手架 `@taolito/lukit-plugin-sdk`，3 分钟即可完成从创建、本地热重载调试到自动发布商店的完整闭环：

```bash
# 1. 创建插件项目（支持 vanilla / vite-ts / react-ts 三套模板）
npx @taolito/lukit-plugin-sdk create my-plugin

# 2. 进入目录启动本地自动注册与热重载（修改代码后 Lukit ~1.5 秒自动重载）
cd my-plugin
npm run dev

# 3. 推送语义化版本标签，触发 GitHub Actions 自动打包 Release 并幂等注册到官方商店
git tag v0.1.0 && git push origin v0.1.0
```

## 文档导航

| 文档 | 内容说明 |
| --- | --- |
| **[插件开发指南](docs/plugin-development.md)** | CLI 脚手架与本地热重载、`manifest.json` 声明式 `pages` 规范、`@taolito/lukit-plugin-sdk` API 与 `onRouteChange`、独立窗口几何布局与权限清单 |
| **[插件商店发布指引](docs/store-publishing.md)** | 官方商店 `taolito/lukit-store` 收录机制、GitHub Actions 自动发布与 `LUKIT_STORE_TOKEN` 配置、防重复 PR 机制、手动提 PR 流程与审核检查清单 |
| **[系统架构与核心机制](docs/architecture.md)** | `~/.lukit/` 数据目录、前后端模块分层、无阻塞启动、智能剪贴板胶囊、WebDAV 三方合并同步与安全模型 |
| **[SDK 与 CLI 说明](sdk/README.md)** | `@taolito/lukit-plugin-sdk` 安装命令、`dev` / `link` / `unlink` 参数及最小代码示例 |

## 目录结构

```text
lukit/
├── src/                        # React + TypeScript 前端（Fluent Design 2 UI）
│   ├── components/             # 主搜索框、结果网格、设置页、插件商店、插件宿主
│   ├── hooks/                  # 窗口状态、剪贴板胶囊与快捷键交互 Hooks
│   ├── styles/                 # Fluent Design 2 主题变量与 Mica/Acrylic 样式
│   ├── types/                  # 配置、搜索、商店与插件页面类型定义
│   └── utils/                  # 快捷键录制/解析与窗口模式格式化工具
├── src-tauri/                  # Rust + Tauri v2 后端
│   └── src/
│       ├── commands.rs         # Tauri IPC 命令与运行时热重载
│       ├── config.rs           # ~/.lukit/config.json 读写与校验
│       ├── sync.rs             # WebDAV 三方合并同步、304 缓存与缺失插件自动补装
│       ├── crypto.rs           # AES-256-GCM 端到端加密与本机主密钥管理
│       ├── window.rs           # 主窗口控制与插件独立窗口布局引擎
│       ├── hotkey.rs           # 全局快捷键解析与冲突检测
│       ├── clipboard.rs        # 剪贴板历史监听与一次性胶囊内容消费
│       ├── search/             # 应用扫描、拼音/正则模糊检索引擎与图标缓存
│       ├── plugin/             # Manifest 页面声明解析、权限网关、热重载监听、凭证库与 Sidecar
│       └── store/              # 官方社区源拉取与 SHA-256 安全解压安装
├── sdk/                        # @taolito/lukit-plugin-sdk（零依赖 TS/JS SDK 与 CLI 脚手架）
└── docs/                       # 架构文档、插件开发指南、商店发布指引与展示图集
```

## 宿主本地开发与构建

### 环境要求

- Node.js 20+
- Rust 1.78+（stable 工具链）
- 平台原生依赖：参考 [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/)

### 启动开发模式

```bash
npm install
npm run tauri dev
```

### 前端类型检查与后端测试

```bash
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

### 打包生产安装包

```bash
npm run tauri build
```

Windows 平台将生成 Release 版 NSIS 安装包（`src-tauri/target/release/bundle/nsis/`），macOS / Linux 平台生成对应原生安装包。
