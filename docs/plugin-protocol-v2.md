# Lukit Plugin Protocol v2 契约定义（破坏性重构）

`protocolVersion: 2` 是 Lukit 宿主（`taolito/lukit`）与插件 SDK（`@taolito/lukit-plugin-sdk`）之间的唯一权威通信契约。本版本不向后兼容 v1，目标是彻底消除双发竞态、字符串猜测式去重、硬编码插件行为与延迟兜底策略。

## 1. 核心设计原则

1. **单一权威版本控制（`inputRev`）**：宿主顶部输入框由宿主权威维护，每次变更递增单调序号 `inputRev`。所有下行 `lukit:input` 携带 `{ value, rev, source, enterSeq }`，所有上行 `lukit:input-control`（`set` / `clear`）携带 `{ baseRev, clientOpId, silent }`。彻底移除 `suppressedInputEchoRef` 与时间窗口抑制。
2. **冷启动与热复用同路径原子进入（`lukit:enter`）**：无论是新建 iframe（`onLoad`）还是缓存复用（`mountedPlugins`），宿主都通过同一 `emitEnterSnapshot()` 出口派发单条原子 `lukit:enter` 事件，携带完整会话上下文快照。
3. **解耦 `attachment` 与 `input`**：剪贴板附件作为一次性启动载荷仅出现在 `lukit:enter.attachment` 中，默认不再自动复制到顶部搜索框。插件可通过 `manifest.json` 的 `seedInputFromAttachment`（`"none" | "text" | "all"`）显式声明是否预填。
4. **单调递增序号取代时间戳**：`enterSeq`、`attachmentSeq`、`inputRev`、`resizeSeq`、`submitSeq` 全部使用单调递增整数，禁止使用 `Date.now()` 作为幂等/排序键。
5. **禁止业务代码直连裸协议**：所有宿主事件均通过 `@taolito/lukit-plugin-sdk` 的一等 API 暴露；SDK 强制校验 `event.source === window.parent`。

## 2. 宿主 → 插件下行消息

所有消息均包含 `protocolVersion: 2`。

### `lukit:enter`（新建或复用进入插件）
```ts
{
  protocolVersion: 2;
  type: "lukit:enter";
  enterSeq: number;
  pluginId: string;
  featureCode: string;
  name: string;
  version: string;
  route: string | null;
  params: unknown;
  attachment: ClipboardAttachment | null;
  attachmentSeq: number | null;
  input: {
    value: string;
    rev: number;
    source: HostInputSource;
  };
  theme: ThemeInfo;
  visible: boolean;
  pinned: boolean;
  standalone: boolean;
}
```

> 注：首次进入仅派发 `lukit:enter`（已包含初始 `visible` 状态），不在同一拍重复派发 `lukit:lifecycle(shown)`；后续切走、切回或主窗显隐变化时才会派发 `lukit:lifecycle`。

### `lukit:input`（顶部输入框变更）
```ts
type HostInputSource =
  | "enter"
  | "user"
  | "attachment-seed"
  | "submit-flush"
  | "host-reset";

{
  protocolVersion: 2;
  type: "lukit:input";
  value: string;
  rev: number;
  source: HostInputSource;
  enterSeq: number;
  featureCode: string;
  pluginId: string;
}
```
去重规则：SDK 维护 `lastAppliedInputRev`。收到 `rev > 0 && rev <= lastAppliedInputRev` 的过期或重复消息直接丢弃；当 `lukit:enter` 携带 `input.rev` 时同步推进 `lastAppliedInputRev`。

### `lukit:input-submit` / `lukit:input-keydown`
保留现有语义，追加 `protocolVersion: 2`、`enterSeq` 与 `inputRev` 字段。

### `lukit:route` / `lukit:theme` / `lukit:lifecycle` / `lukit:pinned-changed` / `lukit:clipboard-changed` / `lukit:response`
统一追加 `protocolVersion: 2`，并在 SDK 中提供完整的一等订阅方法：
- `lukit.onEnter(cb)`
- `lukit.onInput(cb)` / `lukit.input.onChange(cb)`（签名：`(value: string, meta: HostInputMeta) => void`）
- `lukit.onLifecycle(cb)`
- `lukit.onPinnedChange(cb)`
- `lukit.onClipboardChange(cb)`
- `lukit.onRouteChange(cb)`
- `lukit.onThemeChange(cb)`

## 3. 插件 → 宿主上行消息

**废弃 `lukit:set-input`**，全部收敛至 `lukit:input-control`：

```ts
{
  protocolVersion: 2;
  type: "lukit:input-control";
  action: "set" | "clear" | "focus" | "blur" | "set-placeholder" | "configure";
  value?: string;
  baseRev?: number;
  clientOpId?: number;
  focus?: boolean;
  select?: boolean;
  silent?: boolean;
  placeholder?: string | null;
  debounceMs?: number | null;
  emitDuringComposition?: boolean | null;
  forwardKeys?: HostForwardKey[] | null;
}
```

当 `action` 为 `"set"` / `"clear"` 且 `silent: true` 时：
- 若 `baseRev > 0 && baseRev < inputRev`，说明宿主输入框已被用户或更新的会话推进，宿主直接丢弃该过期静默写回，防止覆盖用户新输入。
- 否则宿主立即递增 `inputRev`，更新输入框显示值并记录 `lastEmittedInputRef = { value: nextVal, rev: nextRev }`。
- 不向插件回发 `lukit:input`，也不会被随后抵达的旧 `useEffect` 重渲染覆盖。

其余上行消息：`lukit:resize`、`lukit:escape`、`lukit:invoke`。

## 4. `manifest.json` 扩展字段（可选）

- `placeholder?: string`：停靠态顶部搜索框默认占位文本（取代宿主硬编码）。
- `seedInputFromAttachment?: "none" | "text" | "all"`：携带剪贴板附件进入插件时是否自动预填搜索框（默认 `"none"`）。

## 5. `ui.notify` 诚实契约

自 v0.2.6 起，宿主正式对接操作系统原生通知中心（Windows WinRT Toast / macOS Notification Center / Linux `notify-send`）：新增标准权限接口 `notification.send`（`lukit.notification.send`），同时 `ui.notify` 自动转发至同一原生系统通知通道（内置单插件防刷屏限流与 Tag 覆盖去重），在主界面内嵌与独立窗口模式下均可用。

## 6. `taolito/lukit-store` 插件迁移要点

1. `json-editor`：移除 `main.js` 中对 `lukit:feature` / `lukit:session` / `lukit:input` / `lukit:route` / `lukit:lifecycle` 的裸监听，以及直发的 `lukit:set-input`、`lukit:input-control`，全部迁移至 SDK。
2. `clipboard`：更新 `sdk.js` 中手写的 `lukit:lifecycle` 分支与 `onInput`/`onRouteChange` 包装，透传 `meta`。
3. `translate`：升级 SDK，并将 `src/App.tsx` 与 `src/settings-main.tsx` 中的手写 `lukit:lifecycle` 监听改为 `lukit.onLifecycle(...)`。
4. `timestamp-converter`：运行 `scripts/sync-sdk.mjs` 同步新版 SDK，确认 `onInput` 回调与附件策略。
