# Lukit

Lukit 是一款基于 **Rust + Tauri v2 + React + TypeScript** 打造的跨平台、本地优先（Local-First）桌面效率启动器与可扩展插件工具箱，界面遵循 Windows 11 **Fluent Design 2（WinUI 3）** 设计规范，提供原生级启动速度、无阻塞唤起体验与安全的插件沙箱。

## 核心特性

- **极速本地搜索与无阻塞启动**
  - 支持应用名称、英文缩写、中文拼音全拼/首字母模糊匹配、正则规则匹配及 Frecency 频次排序。
  - 启动大型软件或内置插件时立即隐藏主窗口，在后台独立线程中完成进程拉起与最近使用记录持久化，绝不阻塞主线程或 UI 渲染。
- **智能剪贴板胶囊填充**
  - 每次唤起 Lukit 时自动检测系统剪贴板是否有新复制内容（基于序列号与 SHA-256 哈希去重，同一份复制内容仅触发一次）。
  - 新内容会以整体「胶囊」形式自动填入搜索框并匹配支持对应格式的插件；支持 `Backspace` / `×` 一键整体清除、点击拆分为普通文本，或在胶囊后继续追加关键词搜索（此时插件优先于应用），执行插件时自动将完整剪贴板内容透传给插件。
- **官方插件商店与沙箱架构**
  - 内置固定官方社区插件源与本地 ZIP 导入，下载安装全链路校验 **SHA-256** 完整性并防御 Zip Slip 路径穿越。
  - 插件运行在隔离沙箱与 `plugin://` 协议下，所有宿主能力统一经由 Rust 权限网关鉴权。
  - 支持声明式配置表单（`settingsSchema`）与**独立插件设置页面**（`settingsEntry`），可在插件详情中直接打开配置高级参数。
- **灵活的全局快捷键与自定义独立窗口**
  - 在 **设置 → 快捷键** 中集中管理所有插件/功能的全局快捷键，支持一键录制、修改、解绑及新增绑定，并自由选择快捷键触发后打开**独立窗口**或**主页面**。
  - 插件可通过 `shortcuts.list / bind / unbind` API 在自身设置页中直接绑定或解绑快捷键。
  - 独立窗口支持 `fullscreen-overlay`、`bottom-dock`、`floating` 与 `custom` 模式，插件可自由声明屏幕宽高占比（`widthPercent` / `heightPercent`）、九宫格相对锚点（`anchor`）、百分比坐标（`xPercent` / `yPercent`）、像素偏移与边距。
- **本地优先配置与 WebDAV 智能双向同步**
  - 所有配置、插件、凭证与缓存均明文或加密存放于 `~/.lukit/`，完全透明可控。
  - 基于本地三方合并基线（`sync-base.json`）实现**字段级三方合并**与 `If-None-Match` 304 快速跳过，支持启动时自动检查拉取、缺失插件自动从官方商店补装，以及可选的 **AES-256-GCM** 端到端加密。

## 文档导航

- **[系统架构与核心机制](docs/architecture.md)**：前后端模块划分、`~/.lukit/` 目录结构、无阻塞启动、智能剪贴板胶囊及 WebDAV 三方合并同步设计。
- **[插件开发指南](docs/plugin-development.md)**：`manifest.json` 完整字段、`@taolito/lukit-plugin-sdk` 权限与 API、独立设置页、快捷键绑定 API 与自定义独立窗口几何声明。

## 目录结构

```text
lukit/
├── src/                        # React + TypeScript 前端（Fluent 2 UI）
│   ├── components/             # 主搜索框、结果列表、设置页、插件商店、插件宿主
│   ├── hooks/                  # 窗口状态与快捷键交互 Hooks
│   ├── styles/                 # Fluent Design 2 主题变量与样式表
│   ├── types/                  # 配置、搜索、商店与插件 SDK 类型定义
│   └── utils/                  # 快捷键录制/解析与窗口模式格式化公共工具
├── src-tauri/                  # Rust + Tauri v2 后端
│   └── src/
│       ├── commands.rs         # Tauri IPC 命令与运行时热重载
│       ├── config.rs           # ~/.lukit/config.json 读写与校验
│       ├── sync.rs             # WebDAV 三方合并同步、304 缓存与自动补装
│       ├── crypto.rs           # AES-256-GCM 端到端加密与主密钥管理
│       ├── window.rs           # 主窗口控制与插件独立窗口布局引擎
│       ├── hotkey.rs           # 全局快捷键解析与冲突检测
│       ├── clipboard.rs        # 剪贴板历史监听与一次性新内容消费
│       ├── search/             # 应用扫描、拼音/正则模糊检索引擎与图标缓存
│       ├── plugin/             # Manifest 解析、权限网关、凭证库与 Sidecar
│       └── store/              # 官方社区源拉取与 SHA-256 安全解压安装
├── sdk/                        # @taolito/lukit-plugin-sdk（零依赖 TS / JS 客户端）
└── docs/                       # 架构文档与插件开发手册
```

## 本地开发与构建

### 环境要求

- Node.js 20+
- Rust 1.78+（stable 工具链）
- 平台依赖：参考 [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/)

### 开发调试

```bash
npm install
npm run tauri dev
```

### 运行测试与前端类型检查

```bash
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

### 打包生产版本

```bash
npm run tauri build
```

Windows 平台会生成 Release 版 NSIS 安装包（`src-tauri/target/release/bundle/nsis/`），macOS / Linux 平台生成对应原生安装包。
