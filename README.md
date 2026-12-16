# Lukit

Lukit（Luck + Kit）是一款基于 **Rust + Tauri v2 + React + TypeScript** 的跨平台极速桌面启动器与效率工具箱。

## 当前进度：Phase 1（MVP 骨架）

- 无边框毛玻璃透明悬浮窗（Apple × MD3 融合设计语言）
- 全局快捷键 `Alt + Space`（macOS 为 `Option + Space`）呼出/隐藏并自动聚焦，失焦自动隐藏
- 基于 `nucleo-matcher` + `pinyin` 的内存模糊检索（支持中文全拼、拼音首字母、英文缩写、Frecency 加权）
- 全键盘优先交互（`↑` / `↓` 切换、`Enter` 执行、`Esc` 逐级清空/隐藏）

## 本地运行

```bash
npm install
npm run tauri dev
```
