# Lukit

Lukit（Luck + Kit）是一款基于 **Rust + Tauri v2 + React + TypeScript** 的跨平台极速桌面启动器与效率工具箱。

## 已完成架构（Phase 1 – Phase 4）

- **Phase 1（MVP 骨架）**：无边框透明毛玻璃悬浮窗（Apple × MD3 融合设计）、`Alt + Space` 全局快捷键与失焦隐藏、`nucleo-matcher` + `pinyin` 内存模糊搜索。
- **Phase 2（本地应用扫描与启动）**：`#[cfg(target_os)]` 跨平台应用扫描（Linux `.desktop` / macOS `.app` `Info.plist` / Windows `.lnk`）、`bincode` 原子二进制索引缓存（`~/.lukit/.cache/app-index.bin`）与后台增量更新、独立进程启动。
- **Phase 3（自定义插件商店）**：`~/.lukit/` 本地优先明文配置（`config.json` / `stores.json` / `community-plugins.json`）、多源静态清单聚合、强制 `SHA-256` 校验与防 Zip Slip 原子解压、内存搜索索引热更新及商店管理 UI。
- **Phase 4（插件运行时与 SDK）**：`plugin://` 自定义协议与 CSP 沙箱隔离、Rust 侧权限校验网关（`clipboard.*` / `fs.*` / `shell.exec`）、声明式懒加载运行时及内置示例插件 `json-formatter`。

## 本地运行与测试

```bash
npm install
npm run tauri dev

# 运行 Rust 单元测试
cd src-tauri && cargo test
```
