# @taolito/lukit-plugin-sdk

零依赖的 Lukit 插件开发 SDK（TypeScript / JavaScript）与插件脚手架 CLI，支持本地开发运行自动注册热重载与发布自动注册官方插件商店。

## 安装与创建插件模板

```bash
# 直接使用 npx 创建（无需全局安装）
npx @taolito/lukit-plugin-sdk create my-tool

# 或全局安装后使用
npm install -g @taolito/lukit-plugin-sdk
lukit-plugin create my-tool
create-lukit-plugin my-tool -t react-ts -n "我的工具" -c tool,my --category dev -y
```

内置 3 套模板：
- `vanilla`：零构建原生 HTML / JS / CSS，开箱即用；
- `vite-ts`：Vite + TypeScript，完整 SDK 类型提示；
- `react-ts`：Vite + React + TypeScript。

## 本地运行自动注册与热重载

在插件项目目录执行：

```bash
npm run dev
# 或全局命令
lukit-plugin dev
```

执行后将自动完成：
1. 将插件文件同步到 `~/.lukit/plugins/<id>/`（自动保留 `data.json`、`sync-data.json`、`secrets.vault.json`、`blobs/` 等用户数据）；
2. 自动把 `<id>` 写入 `~/.lukit/community-plugins.json`；
3. 持续监听源码/构建产物改动；运行中的 Lukit 宿主会在 ~1.5 秒内自动热重载插件并刷新商店「已安装」列表。

取消本地注册：

```bash
npm run unlink
# 或保留用户运行时数据
lukit-plugin unlink --keep-data
```

## 发布自动注册到官方插件商店（防重复 PR）

每个新建模板都内置了 `.github/workflows/release-and-register.yml`：
1. 推送 `v*` 标签后自动打包 `.zip` 并创建/更新 GitHub Release；
2. 若配置了 `LUKIT_STORE_TOKEN` Repository Secret，会自动检查 `taolito/lukit-store/registry.json`：
   - **已在商店注册**（匹配 `id` 或 `repo`）：跳过提 PR，并尝试触发商店同步；
   - **已有待合并注册 PR**：跳过提 PR，避免重复；
   - **首次发布**：自动创建分支（或外部作者自动 Fork）并向 `taolito/lukit-store` 发起单个注册 PR。

## SDK 基础用法

```ts
import { createLukitClient } from "@taolito/lukit-plugin-sdk";

const lukit = createLukitClient();
lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});
lukit.onRouteChange(({ route, params, pageId }) => {
  console.log("宿主快捷键跳转至子页面：", pageId, route, params);
});
// 双向控制宿主顶部输入框（如导入文本后自动清空、动态设置占位提示）
lukit.input.setPlaceholder("粘贴 JSON 或输入筛选词...");
lukit.input.clear({ silent: true });

const { text } = await lukit.clipboard.read();
await lukit.ui.notify(`已读取：${text}`);
```

## 插件页面声明规范（`manifest.json` `pages`）

插件所有可直达页面（主界面、主界面子 Tab/路由页、独立窗口、全屏覆盖层）均需在 `manifest.json` 的 `pages` 数组中声明；未声明 `kind: "window"` 页面的插件将被严格禁止调用 `window.open` 创建独立窗口：

```json
"pages": [
  { "id": "main", "title": "主界面", "kind": "main", "default": true },
  { "id": "favorites", "title": "收藏夹", "kind": "main", "route": "/favorites", "params": { "tab": "favorites" } },
  {
    "id": "drawer",
    "title": "快捷独立窗",
    "kind": "window",
    "entry": "index.html",
    "windowMode": { "mode": "custom", "anchor": "right", "width": 420, "heightPercent": 100, "reusable": true }
  }
]
```
