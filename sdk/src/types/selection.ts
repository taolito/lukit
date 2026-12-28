/** 宿主读取当前选中文本的采集策略 */
export type SelectionReadStrategy = "auto" | "accessibility" | "clipboard";

/** 宿主实际命中的选中文本采集来源 */
export type SelectionReadSource = "uia" | "ax" | "primary" | "clipboard" | "none";

/** `selection.read` 请求参数（全部可选） */
export interface SelectionReadOptions {
  /**
   * 采集策略：
   * - `"auto"`（默认）：优先走系统无障碍接口（Windows UIA / Linux Primary Selection），失败时受控回退模拟复制并恢复剪贴板
   * - `"accessibility"`：仅走无障碍/主选区接口，绝不触碰剪贴板
   * - `"clipboard"`：直接走受控模拟复制并按需恢复剪贴板
   */
  strategy?: SelectionReadStrategy;
  /** 走剪贴板回退时，是否在读取完成后恢复原剪贴板内容（默认 true） */
  restoreClipboard?: boolean;
  /** 剪贴板回退等待目标应用写入的超时毫秒数（默认 320，范围 80..=2000） */
  timeoutMs?: number;
  /** 若当前焦点在 Lukit 自身窗口，是否自动归还焦点给上一个外部前台窗口后再读取（默认 true） */
  restoreExternalFocus?: boolean;
  /** 是否附带来源前台窗口标题与进程名（默认 false） */
  includeSourceWindow?: boolean;
  /** 最大返回字符数保护（默认 100000，上限 1000000） */
  maxChars?: number;
}

/** 选中文本来源前台窗口信息 */
export interface SelectionSourceWindow {
  title?: string;
  processName?: string;
}

/** `selection.read` 返回结果 */
export interface SelectionReadResult {
  /** 选中的文本内容；未选中时为空字符串 `""` */
  text: string;
  /** 是否成功读取到非空选中文本 */
  hasSelection: boolean;
  /** 实际命中的采集来源 */
  source: SelectionReadSource;
  /** 走剪贴板回退时，原剪贴板是否已恢复 */
  clipboardRestored?: boolean;
  /** 是否因超出 `maxChars` 发生截断 */
  truncated?: boolean;
  /** 本次读取耗时（毫秒） */
  elapsedMs: number;
  /** 来源窗口信息（仅当 `includeSourceWindow: true` 时返回） */
  sourceWindow?: SelectionSourceWindow;
}
