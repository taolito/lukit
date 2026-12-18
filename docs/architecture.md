# Lukit 系统架构与核心机制

本文档说明 Lukit 的本地优先数据布局、前后端模块职责、无阻塞启动与智能剪贴板交互流程、WebDAV 三方合并同步策略以及插件安全模型。

---

## 1. 本地优先数据目录（`~/.lukit/`）

Lukit 的全部状态集中存放在用户主目录下的 `~/.lukit/`，不依赖黑盒数据库或云端账号即可完整运行与备份：

```text
~/.lukit/
├── config.json              # 主配置（外观、搜索策略、主快捷键、插件快捷键、WebDAV 同步配置）
├── sync-base.json           # WebDAV 三方合并基线快照（上次成功同步的规范化状态）
├── sync.key                 # 本地端到端加密主密钥（64 位 Hex / 256-bit，绝不上传云端）
├── app-index.json           # 本机已安装应用索引缓存（30 分钟内冷启动免全量重扫）
├── icon-cache/              # 应用图标 PNG 磁盘缓存
├── clipboard-history/       # 剪贴板历史元数据与图片存储
└── plugins/
    ├── registry.json        # 已安装插件启用状态与元数据注册表
    └── <plugin_id>/         # 插件代码与数据隔离目录
        ├── manifest.json
        ├── data.json
        ├── sync-data.json
        └── secrets.vault.json
```

---

## 2. 前后端模块分层

### 2.1 Rust 后端（`src-tauri/src/`）

| 模块 | 职责 |
| --- | --- |
| `lib.rs` | Tauri 应用初始化、托盘菜单、`plugin://` 协议注册、全局快捷键分发、后台剪贴板监听与启动后延迟自动同步 |
| `commands.rs` | 对前端暴露的 Tauri IPC 命令、热重载协调（`apply_synced_runtime_changes`）与后台定时同步调度 |
| `config.rs` | `LukitConfig` 数据结构、默认值填充、配置校验与原子写入 |
| `window.rs` | 主搜索框定位/显隐、多显示器光标所在屏识别、插件独立窗口生命周期与 `WindowLayoutSpec` 几何计算引擎 |
| `hotkey.rs` | 跨平台快捷键规范化解析、系统注册与主热键/插件热键冲突校验 |
| `clipboard.rs` | 剪贴板变化监听（序列号 + SHA-256 哈希去重）、一次性新剪贴板文本消费、历史记录与模拟粘贴 |
| `search/` | Windows/macOS/Linux 应用扫描器、拼音与正则模糊检索引擎、Frecency 排序与异步图标提取 |
| `plugin/` | `manifest.rs` 清单与快捷键目标键解析、`gateway.rs` 权限网关、`secrets.rs` 隔离凭证库、`sidecar.rs` 原生扩展通信 |
| `sync.rs` | WebDAV 连接测试、字段级三方合并（`merge_sync_bundles`）、`If-None-Match` 304 跳过、缺失插件自动补装与同步推送 |
| `crypto.rs` | AES-256-GCM 加密/解密与本地 `sync.key` 生成管理 |
| `store/` | 固定官方社区插件源拉取、SHA-256 校验与防 Zip Slip 安全解压安装 |

### 2.2 React 前端（`src/`）

| 目录 / 文件 | 职责 |
| --- | --- |
| `App.tsx` | 主搜索框、智能剪贴板胶囊状态、视图切换（搜索 / 插件宿主 / 独立插件设置 / 插件商店 / 设置） |
| `components/SettingsView.tsx` | 外观、搜索行为、WebDAV 智能双向同步（高级手动拉取/推送折叠）、配置预览与集中式插件快捷键管理 |
| `components/PluginStoreView.tsx` | 官方商店浏览、本地 ZIP 导入、插件详情、独立设置页入口、单插件快捷键绑定与声明式配置表单 |
| `components/PluginHostView.tsx` | 沙箱 `iframe` 宿主、`postMessage` 桥接、主题实时推送与隔离凭证安全弹窗 |
| `utils/shortcuts.ts` | 统一的快捷键键盘录制格式化、目标键解析（`<plugin>[:<feature>][@window|@main]`）与窗口模式标签生成 |
| `types/` | 前后端对齐的 TypeScript 数据契约（`config.ts`、`search.ts`、`store.ts`、`plugin-sdk.ts`） |

---

## 3. 无阻塞启动与智能剪贴板胶囊

### 3.1 无阻塞应用与插件启动

用户按下 `Enter` 或点击条目执行本地应用/命令时：
1. 后端在收到 `execute_item` 后**立即隐藏主窗口**，避免等待目标进程初始化造成视觉卡顿。
2. 进程拉起（`spawn_app_detached`）与 `recentIds` 配置写入全部移交独立后台线程执行，主线程与 WebView UI 线程零阻塞。

### 3.2 智能剪贴板胶囊（一次性触发）

1. 后台 `ClipboardHistoryStore` 持续追踪系统剪贴板的序列号与内容 SHA-256 哈希。
2. 主窗口由隐藏变为显示时，前端调用 `consume_new_clipboard_text`：
   - 仅当当前剪贴板文本与上次已消费内容不同时才返回，随后立即标记为已消费，确保重复唤起不会反复回填。
3. 前端将返回文本渲染为搜索框前端的**整体胶囊**：
   - 自动参与正则与插件匹配；
   - 按 `Backspace` 或点击 `×` 整体删除；
   - 点击胶囊文字可将其拆分为普通可编辑输入；
   - 在胶囊后继续输入关键词时，搜索结果自动将**插件排在应用之前**，执行插件时向插件透传胶囊内的完整剪贴板内容。

---

## 4. WebDAV 智能双向同步策略

Lukit 同步的核心目标是**多设备无感合并、减少误覆盖、低流量开销**：

1. **三方合并基线（`sync-base.json`）**
   - 每次成功同步后，本地保存一份规范化的 `SyncBundle` 快照作为共同祖先 `base`。
   - 下次同步时，将 `base`、`local`、`remote` 传入 `merge_sync_bundles` 执行**字段级三方合并**：
     - 仅一端改动的字段自动采纳改动方（包括删除传播）；
     - 嵌套 JSON 对象（如 `pluginSyncData` 与插件内各配置项）递归按字段合并，互不覆盖彼此修改的独立键；
     - 同一字段两端同时改为不同值时，按云端时间戳较新者胜出（Last-Write-Wins）。
2. **`If-None-Match` 304 快速通道**
   - 发起 `GET` 时携带上次记录的 `ETag`。若云端返回 `304 Not Modified` 且本地内容哈希相对基线未变化，直接跳过下载与写入；若本地有新改动则直接 `PUT` 推送。
3. **启动自动检查与定时同步**
   - 开启自动同步后，应用启动 2 秒在后台执行一次静默智能合并，随后按用户设定的间隔（默认 30 分钟）周期性检查。
4. **缺失插件自动补装**
   - 合并后若发现云端已启用的插件在本机尚未安装，后端自动查询官方社区商店并校验 SHA-256 完成安装，同时向前端发送通知并热重载搜索索引。
5. **端到端加密（可选）**
   - 开启加密后，WebDAV 凭据、插件标记的 `secretFields` 与敏感配置使用本地 `sync.key`（256-bit）通过 **AES-256-GCM** 加密为 `enc:v1:...` 密文后再上传，云端服务器无法窥探明文。

---

## 5. 插件安全与快捷键路由模型

- **权限最小化**：所有插件调用必须经 `plugin/gateway.rs` 校验 `manifest.permissions`；越权调用、跨插件窗口操作与目录穿越路径均直接拒绝。
- **快捷键目标键规范**：统一存储在 `config.pluginShortcuts` 中，格式为：
  - `<plugin_id>`：插件级默认行为
  - `<plugin_id>:<feature_code>`：功能级默认行为
  - `<plugin_id>[:<feature_code>]@window`：强制以独立窗口切换打开
  - `<plugin_id>[:<feature_code>]@main`：强制在 Lukit 主页面中打开
- **独立窗口复用**：高频工具窗（`bottom-dock`、`fullscreen-overlay`、`custom` 默认开启 `reusable: true`）在失焦或再次按下快捷键时优先隐藏而非销毁 WebView 实例，下次呼出时重新定位到当前光标所在显示器并瞬时呈现。
