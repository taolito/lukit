# Lukit 官方插件商店发布指引

Lukit 官方插件商店采用 **去中心化托管 + 中心化聚合索引** 模式：
- 每个插件的源码与版本压缩包（`.zip`）托管在开发者自己的 GitHub 仓库与 **GitHub Releases** 中；
- 官方聚合仓库 **[taolito/lukit-store](https://github.com/taolito/lukit-store)** 通过 `registry.json` 收录插件列表，并自动同步各插件最新 Release 的 `manifest.json`、预览图、下载链接与 **SHA-256** 校验值，生成可供 Lukit 客户端直接拉取的商店目录。

合并收录后，所有 Lukit 用户即可在内置「插件商店」中一键搜索、安装与静默自动更新你的插件。

## 1. 发布前检查清单

在打标签发布或提交 PR 前，请确认你的插件满足以下要求：

- **合法的插件 ID**：`manifest.json` 中的 `id` 仅包含小写字母、数字、`-` 与 `_`（且以字母或数字开头），与商店中已有插件不重名。
- **完整的元数据与展示素材**：
  - 必填：`id`、`name`、`version`（遵循 SemVer，如 `1.0.0`）、`description`、`author`、`entry`、`permissions`。
  - 推荐补充：`icon`（建议 `icon.svg` 或 128×128 PNG）、`detailDescription`、`highlights`（3～5 条核心亮点）以及 `screenshots`（1～4 张 16:9 清晰功能截图），让用户在商店详情页直观了解插件能力。
- **符合声明式 `pages` 规范**：
  - 若插件包含**独立窗口**（`kind: "window"`）或**主界面子页面/Tab 快捷跳转**（`kind: "main"` + `route` / `params`），必须显式声明在 `manifest.json` 的 `pages` 数组中，并声明对应的 `window.create` / `window.overlay` 权限。
- **规范的 ZIP 包结构**：
  - `manifest.json` 必须位于 ZIP 根目录（或单层顶层目录内），不得包含 `..` 等非法路径。
  - 禁止将 `node_modules/`、`data.json`、`secrets.vault.json` 或个人测试凭证打入发布包。
  - 使用脚手架创建的项目可直接运行 `npm run pack` 自动生成规范 ZIP 包与 SHA-256。

## 2. 方式一：GitHub Actions 自动发布并注册商店（推荐）

使用 `@taolito/lukit-plugin-sdk` 创建的插件项目已内置 `.github/workflows/release-and-register.yml`，支持 **一次配置、后续推送标签自动发版**，并具备完整的防重复 PR 幂等机制。

### 2.1 创建并配置 `LUKIT_STORE_TOKEN`

为了让你的插件仓库在首次发布时能自动向 `taolito/lukit-store` 创建分支并发起 PR，需要配置一个 GitHub Fine-grained Personal Access Token（PAT）：

1. 打开 GitHub **Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate new token**。
2. **Repository access**：
   - 如果你是 `taolito/lukit-store` 的维护者：选择 `Only select repositories` → 勾选 `taolito/lukit-store`。
   - 如果你是社区外部开发者（无主仓库直写权限）：工作流会自动 Fork `taolito/lukit-store` 到你的账号下再提 PR，因此建议先手动 Fork 一份 `lukit-store` 或允许对 `All repositories` 授权，并授予以下权限：
3. **Permissions（Repository permissions）**：
   - **Contents**：`Read and write`（用于创建分支并提交 `registry.json` 变更；缺少此项会导致创建分支报 **HTTP 403**）
   - **Pull requests**：`Read and write`（用于向 `taolito/lukit-store` 发起注册 PR）
   - **Actions**（可选）：`Read and write`（已注册插件发新版本时，可立即触发商店 `sync-store.yml` 同步最新 Release，不配置也会等待商店定时同步）
4. 复制生成的 Token，进入你的**插件 GitHub 仓库 → Settings → Secrets and variables → Actions → New repository secret**：
   - Name：`LUKIT_STORE_TOKEN`
   - Secret：粘贴刚才生成的 Token

### 2.2 推送版本标签触发发布

确认 `manifest.json` 中的 `version` 与即将推送的标签一致，然后推送 `v*` 标签：

```bash
git add .
git commit -m "chore: release v0.1.0"
git tag v0.1.0
git push origin main --tags
```

工作流将自动执行：
1. 构建插件并打包为 `<plugin-id>-<version>.zip`，计算 SHA-256 并创建/更新 GitHub Release。
2. 检查 `taolito/lukit-store/registry.json` 与待合并 PR 列表（**幂等防重复**）：
   - **首次发布**：自动创建 `register-plugin/<plugin-id>` 分支，向 `registry.json` 追加条目并发起单个注册 PR。
   - **已存在待合并 PR**：直接跳过，不重复提 PR。
   - **已收录于商店**：跳过提 PR，并尝试触发 `sync-store.yml` 立即同步你的新版本 Release。

## 3. 方式二：手动向 `taolito/lukit-store` 提交 PR

如果不希望配置跨仓库 Token，也可以完全手动提交收录申请：

1. **打包并发布 GitHub Release**：
   - 本地执行打包（脚手架项目运行 `npm run pack`，或手动压缩为 `<plugin-id>-<version>.zip`）。
   - 在你的插件 GitHub 仓库创建 Release（Tag 如 `v1.0.0`），将 `.zip` 文件上传为 Release Asset。
2. **Fork 并编辑 `taolito/lukit-store`**：
   - Fork [taolito/lukit-store](https://github.com/taolito/lukit-store)，打开根目录的 `registry.json`，追加一条记录：
     ```json
     {
       "id": "my-plugin",
       "repo": "your-github-username/lukit-plugin-my-plugin",
       "category": "productivity"
     }
     ```
   - `category` 可选值：
     - `dev`：开发效率（格式化、编码、时间转换、正则、网络调试等）
     - `productivity`：效率工具（剪贴板、笔记、翻译、计算、日程等）
     - `design`：视觉设计（取色、截图、图片处理、配色等）
3. **发起 Pull Request**：
   - 向 `taolito/lukit-store` 的 `main` 分支提交 PR，标题建议为 `feat(registry): register plugin <plugin-id>`。
   - PR 合并后，商店同步工作流会自动拉取你仓库的最新 Release、提取 `manifest.json`、生成 SHA-256 并上线。

## 4. 版本迭代与用户静默更新

插件被 `taolito/lukit-store` 收录后，后续发版**无需再提 PR**：
1. 递增 `manifest.json` 中的 `version`（例如从 `1.0.0` 升至 `1.1.0`）。
2. 推送新标签 `v1.1.0` 发布新的 GitHub Release 与 `.zip` 附件。
3. 商店同步完成后，已开启「插件自动更新」的 Lukit 用户将在下次刷新时自动校验 SHA-256 并静默升级到最新版本。

## 5. 常见问题排查

| 问题现象 | 原因与解决方法 |
| --- | --- |
| 自动注册步骤报 `创建分支 ... 失败: HTTP 403` | `LUKIT_STORE_TOKEN` 权限不足。请检查 Fine-grained PAT 是否已勾选 **Contents: Read and write** 与 **Pull requests: Read and write**，且 Repository access 已覆盖目标仓库（或使用 Classic PAT 的 `public_repo` 权限）。 |
| 未配置 `LUKIT_STORE_TOKEN` 会导致 Release 失败吗？ | 不会。工作流会正常完成打包与 GitHub Release 发布，并在最后一步打印提示后安全跳过自动注册。 |
| 已在商店上架的插件再次发版会重复提 PR 吗？ | 不会。脚本会先按 `id` 和 `repo` 检查 `registry.json` 以及所有未关闭的 PR，已存在时自动跳过提 PR，仅触发新版本同步。 |
| 客户端提示 `SHA-256 校验失败` 或安装被拒绝 | 请确认 Release 附件上传的是最终未篡改的 `.zip` 包，且压缩包内没有路径穿越条目（`../`）；重新触发商店同步后即可更新校验值。 |
