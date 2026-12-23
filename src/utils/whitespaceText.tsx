import React from "react";

export const NEWLINE_GLYPH = "↵";

/**
 * 将原始文本拆分为与单行展示字符串严格 1:1 对应的 token 数组：
 * - 任意换行符（\r\n、\n、\r）对应 1 个展示字符（↵）
 * - 制表符（\t）及其他字符各自对应 1 个展示字符
 */
export function splitRawTokens(raw: string): string[] {
  const tokens: string[] = [];
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i];
    if (ch === "\r" && raw[i + 1] === "\n") {
      tokens.push("\r\n");
      i += 1;
    } else {
      tokens.push(ch);
    }
  }
  return tokens;
}

/**
 * 将原始文本转换为单行 <input> 使用的展示文本：
 * - 回车换行（\r\n、\n、\r）映射为单字符 ↵（与原字符 1:1 对齐）
 * - 制表符（\t）与其余字符原样保留（配合 CSS tab-size 展示真实宽度）
 */
export function toDisplayText(raw: string): string {
  if (!raw) return "";
  return raw.replace(/\r\n|\r|\n/g, NEWLINE_GLYPH);
}

/** 判断原始文本是否包含回车或换行符 */
export function hasLineBreak(raw: string): boolean {
  return /[\r\n]/.test(raw);
}

/**
 * 当用户在单行 <input> 中编辑展示文本时，通过最长公共前后缀把变更映射回原始文本，
 * 确保未改动位置的 \r\n、\n、\r、\t 以及字面量 ↵ 全部原样保留。
 */
export function applyDisplayEditToRaw(prevRaw: string, nextDisplay: string): string {
  const prevDisplay = toDisplayText(prevRaw);
  if (prevDisplay === nextDisplay) return prevRaw;

  const tokens = splitRawTokens(prevRaw);
  const prevLen = prevDisplay.length;
  const nextLen = nextDisplay.length;

  let prefix = 0;
  const maxPrefix = Math.min(prevLen, nextLen);
  while (prefix < maxPrefix && prevDisplay[prefix] === nextDisplay[prefix]) {
    prefix += 1;
  }

  let suffix = 0;
  const maxSuffix = Math.min(prevLen - prefix, nextLen - prefix);
  while (
    suffix < maxSuffix &&
    prevDisplay[prevLen - 1 - suffix] === nextDisplay[nextLen - 1 - suffix]
  ) {
    suffix += 1;
  }

  const rawPrefix = tokens.slice(0, prefix).join("");
  const inserted = nextDisplay.slice(prefix, nextLen - suffix);
  const rawSuffix = tokens.slice(prevLen - suffix).join("");
  return `${rawPrefix}${inserted}${rawSuffix}`;
}

/** 按展示坐标 [displayStart, displayEnd) 替换原始文本中的片段（用于粘贴 / 剪切） */
export function replaceRawRangeByDisplayOffsets(
  prevRaw: string,
  displayStart: number,
  displayEnd: number,
  insertRaw: string
): { nextRaw: string; nextDisplayCaret: number } {
  const tokens = splitRawTokens(prevRaw);
  const start = Math.max(0, Math.min(displayStart, tokens.length));
  const end = Math.max(start, Math.min(displayEnd, tokens.length));
  const nextRaw = `${tokens.slice(0, start).join("")}${insertRaw}${tokens
    .slice(end)
    .join("")}`;
  const nextDisplayCaret = start + toDisplayText(insertRaw).length;
  return { nextRaw, nextDisplayCaret };
}

/** 按展示坐标 [displayStart, displayEnd) 提取原始文本片段（用于复制 / 剪切） */
export function sliceRawByDisplayOffsets(
  raw: string,
  displayStart: number,
  displayEnd: number
): string {
  const tokens = splitRawTokens(raw);
  const start = Math.max(0, Math.min(displayStart, tokens.length));
  const end = Math.max(start, Math.min(displayEnd, tokens.length));
  return tokens.slice(start, end).join("");
}

/**
 * 统一的可视化空白符渲染器（剪贴板文本胶囊与主搜索框镜像层共用）：
 * - 回车换行（\r\n、\n、\r）渲染为淡化的 ↵ 符号
 * - 制表符（\t）与空格原样输出，依赖 white-space: pre 与 tab-size 展示真实宽度
 */
export function renderInlineWhitespace(raw: string): React.ReactNode {
  if (!raw) return null;
  const parts = raw.split(/(\r\n|\r|\n)/);
  if (parts.length === 1) return raw;
  return parts.map((part, idx) => {
    if (part === "\r\n" || part === "\n" || part === "\r") {
      return (
        <span key={idx} className="ws-newline-glyph" aria-hidden="true">
          {NEWLINE_GLYPH}
        </span>
      );
    }
    return part ? <React.Fragment key={idx}>{part}</React.Fragment> : null;
  });
}
