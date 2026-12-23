import type { ClipboardAttachment } from "./search";

export const LUKIT_PROTOCOL_VERSION = 2 as const;

export type HostInputSource =
  | "enter"
  | "user"
  | "attachment-seed"
  | "submit-flush"
  | "host-reset";

export type SeedInputFromAttachmentPolicy = "none" | "text" | "all";

export interface HostThemePayload {
  theme: "dark" | "light";
  resolvedTheme: "dark" | "light";
  material: "mica" | "acrylic";
  accent: string;
}

export interface HostInputSnapshot {
  value: string;
  rev: number;
  source: HostInputSource;
}

export interface HostEnterMessage {
  protocolVersion: typeof LUKIT_PROTOCOL_VERSION;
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
  input: HostInputSnapshot;
  theme: HostThemePayload;
  visible: boolean;
  pinned: boolean;
  standalone: false;
}

export interface HostInputMessage {
  protocolVersion: typeof LUKIT_PROTOCOL_VERSION;
  type: "lukit:input";
  value: string;
  rev: number;
  source: HostInputSource;
  enterSeq: number;
  featureCode: string;
  pluginId: string;
}

export interface HostLifecycleMessage {
  protocolVersion: typeof LUKIT_PROTOCOL_VERSION;
  type: "lukit:lifecycle";
  state: "shown" | "hidden";
  reason: "mount" | "background-mount" | "activate" | "window-shown" | "deactivate" | "window-hidden";
  pinned: boolean;
  enterSeq: number;
  featureCode: string;
  pluginId: string;
}

export interface HostPinnedChangedMessage {
  protocolVersion: typeof LUKIT_PROTOCOL_VERSION;
  type: "lukit:pinned-changed";
  pinned: boolean;
  enterSeq: number;
  pluginId: string;
}

export interface HostClipboardChangedMessage {
  protocolVersion: typeof LUKIT_PROTOCOL_VERSION;
  type: "lukit:clipboard-changed";
  id: string | null;
  kind: string | null;
  updatedAt: number;
}
