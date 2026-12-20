# @taolito/lukit-plugin-sdk

零外部依赖的 [Lukit](https://github.com/taolito/lukit) 沙箱插件客户端 SDK 与官方插件脚手架 CLI，支持 TypeScript / ESM、零构建浏览器脚本以及一键生成插件工程模板。

## 1. 快速新建插件项目（脚手架 CLI）

### 方式 A：全局安装后运行命令

```bash
npm install -g @taolito/lukit-plugin-sdk

# 交互式创建插件项目
lukit-plugin create my-plugin
# 或使用等价命令
create-lukit-plugin my-plugin
```

### 方式 B：无需安装直接运行

```bash
npx @taolito/lukit-plugin-sdk create my-plugin
```

### 支持的模板

| 模板 | 说明 |
| --- | --- |
| `vanilla`（默认） | 零构建原生 HTML/CSS/JS，内置 `lukit-sdk.js`，直接打 `.zip` 即可导入 Lukit |
| `vite-ts` | Vite + TypeScript，完整 `@taolito/lukit-plugin-sdk` 类型提示与一键打包脚本 |
| `react-ts` | Vite + React + TypeScript，预置 Fluent 2 深浅色自适应样式与一键打包脚本 |

### 非交互式参数示例

```bash
lukit-plugin create json-tool \
  --template react-ts \
  --name "JSON 格式化" \
  --desc "快速校验、格式化与压缩 JSON" \
  --author your-name \
  --cmd json,fmt \
  --window embedded \
  --yes
```

查看全部参数：

```bash
lukit-plugin --help
```

## 2. 在插件中使用 SDK

### TypeScript / Vite / React 项目

```bash
npm install @taolito/lukit-plugin-sdk
```

```ts
import { createLukitClient } from "@taolito/lukit-plugin-sdk";

const lukit = createLukitClient();

lukit.onThemeChange((theme) => {
  document.documentElement.dataset.theme = theme.resolvedTheme;
});

lukit.onInput((value) => {
  console.log("Search bar input:", value);
});

const { text } = await lukit.clipboard.read();
await lukit.ui.notify(`已读取剪贴板（${text.length} 字）`);
```

### 零构建原生 HTML 插件

```html
<script src="./lukit-sdk.js"></script>
<script>
  const lukit = window.LukitSDK.createClient();
  lukit.clipboard.read().then(({ text }) => console.log(text));
</script>
```

## 3. 打包并在 Lukit 中调试

在生成的插件目录中运行：

```bash
npm run pack
```

会输出 `<plugin-id>-v<version>.zip` 并在终端打印其 `SHA-256` 校验值：
- 在 Lukit「插件商店 → 导入本地插件包」中直接选择 `.zip` 即可安装与热重载调试；
- 提交到 `lukit-store` 时可直接填入该 `SHA-256`。

## License

MIT
