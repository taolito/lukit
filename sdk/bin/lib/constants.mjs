import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
export const SDK_ROOT = path.resolve(__dirname, "..", "..");
export const SDK_PKG = JSON.parse(
  fs.readFileSync(path.join(SDK_ROOT, "package.json"), "utf8")
);

export const VALID_TEMPLATES = ["vanilla", "vite-ts", "react-ts"];
export const VALID_WINDOWS = ["embedded", "custom"];
export const VALID_CATEGORIES = ["dev", "productivity", "design"];
export const VALID_LIFECYCLES = new Set(["warm", "ephemeral", "oneshot", "disposable"]);
export const VALID_ENTRY_MODES = new Set(["inline", "window", "headless"]);
export const VALID_PAGE_KINDS = new Set(["main", "window"]);
export const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
export const PLUGIN_ID_RE = /^[a-z0-9][a-z0-9_-]{0,63}$/;
export const PRESERVED_RUNTIME_ENTRIES = new Set([
  "data.json",
  "sync-data.json",
  "secrets.vault.json",
  "blobs",
]);
export const VANILLA_EXCLUDE_NAMES = new Set([
  "node_modules",
  ".git",
  ".github",
  ".vscode",
  ".idea",
  "release",
  "dist",
  "scripts",
  "src",
  "package.json",
  "package-lock.json",
  "pnpm-lock.yaml",
  "yarn.lock",
  "tsconfig.json",
  "README.md",
  ".gitignore",
  ".DS_Store",
  "Thumbs.db",
]);
