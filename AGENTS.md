# AGENTS.md — Lukit Engineering & Modularization Guidelines

This document defines the architecture, modularization standards, safety invariants, and verification gates for developing and maintaining **Lukit** (Rust + Tauri v2 + React + TypeScript + `@taolito/lukit-plugin-sdk`).

## 1. Repository Layout

- `src/` — React + TypeScript launcher frontend (Fluent 2 UI), hooks (`src/hooks/`), and views (`src/components/`).
- `src-tauri/src/` — Rust Tauri v2 host backend:
  - `plugin/gateway/` — Plugin action gateway (`dispatch_async/`, `dispatch_sync.rs`, `system_io/`, `ocr.rs`, `notification.rs`, `http.rs`, `attachment.rs`).
  - `plugin/` — Plugin manifest (`manifest/`), Sidecar lifecycle (`sidecar_sessions.rs`), system tray & native context menus (`plugin_tray.rs`), task manager (`task_manager.rs`).
  - `window/` — Main launcher chrome (`chrome.rs`), focus management (`focus.rs`), display layout (`layout.rs`), and plugin independent windows (`plugin_windows/`).
- `sdk/` — `@taolito/lukit-plugin-sdk` package (`sdk/src/types/` for domain types, `sdk/lukit-sdk.ts` for runtime client & type re-exports, `sdk/lukit-sdk.js` auto-generated browser IIFE).
- `docs/` — Developer & plugin protocol documentation (`docs/plugin-development.md`).

## 2. File Size & Modularization Standards

### Thresholds
- **Target sweet spot**: **300–600 lines** (~10–25 KB) per source file.
- **Split trigger**: Any source file approaching or exceeding **1,000 lines** or combining **3+ unrelated domains/responsibilities** should be decomposed into cohesive submodules.
- **No mechanical splitting**: Split by **domain responsibility and change frequency**, never by arbitrary line slices. A cohesive single-purpose engine (e.g., search scoring or SQLite store) may exceed 1,000 lines if its internal helpers are tightly coupled; apply the **Boy Scout Rule** (refactor incrementally when modifying that domain).

### Structural Rules
1. **Rust directory modules (`foo/mod.rs`)**:
   - When splitting `foo.rs` into `foo/`, keep `foo/mod.rs` as a thin facade that declares submodules and re-exports the exact public surface (`pub use ...`) so callers outside `foo` require zero path changes.
   - Keep `gateway/dispatch_async/` organized by capability domain (`window.rs`, `clipboard.rs`, `screen_ocr.rs`, `fs.rs`, `sidecar.rs`, `system.rs`), with `mod.rs` acting purely as the action router.
   - Keep `gateway/system_io/` organized by OS capability (`image_codec.rs`, `capture.rs`, `file_dialog.rs`, `window_inspect.rs`, `authorized_fs.rs`, `watchers.rs`).
2. **SDK (`sdk/`)**:
   - Split TypeScript interfaces and gateway action maps into domain files under `sdk/src/types/`.
   - Keep `sdk/lukit-sdk.ts` importing/re-exporting types via `import type` / `export type` so compiled `dist/lukit-sdk.js` remains a zero-import ESM module compatible with `sdk/scripts/build-browser.mjs` (browser IIFE `sdk/lukit-sdk.js`).
   - Never hand-edit `sdk/lukit-sdk.js` or `sdk/dist/*`; always regenerate via `cd sdk && npm run build`.
3. **React frontend (`src/`)**:
   - Keep `src/App.tsx` as a thin orchestration shell (target <= 600 lines).
   - Extract Tauri event listeners, keyboard/global shortcut wiring, and plugin navigation/state machines into dedicated hooks under `src/hooks/`.

## 3. Host Safety & Concurrency Invariants

- **UI Main-Thread Affinity**: All native menu / tray mutations (`Menu::new`, `Submenu::new`, `MenuItem::with_id`, `CheckMenuItem::with_id`, `tray.set_menu`, `popup_menu`) MUST execute on the UI main thread via `app.run_on_main_thread(...)`. Never create or replace Win32 `HMENU` / tray menus directly from Tokio worker threads.
- **Lock Discipline**: Never hold a `std::sync::Mutex` guard across `.await`, across `app.run_on_main_thread(...)`, or across blocking Win32/OS calls. Clone snapshots under lock, drop the guard, then execute side effects.
- **Coalesced UI Updates**: High-frequency host UI mutations (tray menu rebuilds, window bounds events) should coalesce or deduplicate redundant updates to avoid flooding the OS message loop.
- **Permission Gate**: Every plugin gateway action (whether called from WebView IPC or Sidecar `lukit:host-call`) must verify manifest enablement and declared permissions before accessing OS resources.
- **Sidecar Hygiene**: All Sidecar spawns must attach to the host process lifecycle (Windows Job Object `KILL_ON_JOB_CLOSE` + graceful `lukit:shutdown` on host exit) and block recursive `sidecar.*` host-calls.

## 4. Versioning & Release Sync

- On every functional feature or bugfix release, keep versions strictly synchronized across:
  - `package.json`
  - `src-tauri/Cargo.toml`
  - `src-tauri/tauri.conf.json`
  - `sdk/package.json`
- Pure internal refactors with zero API/behavior changes do not require a version bump unless packaged as a release.

## 5. Verification Gates

Before committing changes, run the applicable checks:
1. **SDK**: `cd sdk && npm run build`
2. **Frontend**: `npm run build` (`tsc && vite build`)
3. **Rust (Windows x64 target)**: `cargo xwin check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc --features tauri/custom-protocol` (or `cargo xwin build --release` for release deliverables).
4. Keep commits atomic and scoped by module (e.g., `refactor(gateway): ...`, `refactor(sdk): ...`, `fix(tray): ...`).
