# Contract Notes — `ui-design`

## Contract Compatibility Status
- All 38 Tauri v2 IPC commands in `shared/contracts/ipc.ts` are consumed 1-to-1 by `src/api/client.ts` and fully implemented in `src/api/mockBackend.ts` with zero breaking contract changes required.

## Integration Notes for Orchestrator & QA (`qa-e2e`)
1. **Windows CRLF vs Prettier `format:check` on `shared/contracts/*.ts`:**
   - All `src/**/*.{ts,tsx,css}` files pass Prettier cleanly (`pnpm exec prettier --check "src/**/*.{ts,tsx,css}"`).
   - `shared/contracts/*.ts` were checked out with CRLF line endings on Windows, causing root `pnpm format:check` to flag those read-only contract files (which `ui-design` intentionally did not touch per scope rules). Recommending `.gitattributes` or `endOfLine: "auto"` in root `.prettierrc` on `main`.
2. **Deterministic Test Hook (`window.__THADAYAM_TEST_API__`):**
   - Installed automatically in `src/api/client.ts` for Playwright / Vitest E2E verification without weakening the production 30-minute default inactivity timeout:
     - `window.__THADAYAM_TEST_API__.advanceInactivityMs(ms)` — deterministically advances the mock backend clock and triggers the full-viewport `LockScreenOverlay` while preserving active case, tab, chat, and filter state.
     - `window.__THADAYAM_TEST_API__.invoke(cmd, payload)` — directly invokes any IPC command (e.g., testing backend RBAC `AUTH_FORBIDDEN_ROLE` denial when `ADMIN` calls `chat_send_message`, `evidence_parse_selected`, `doc_generate`, or `case_create`).
     - `window.__THADAYAM_TEST_API__.resetMockBackend()` — resets mock state cleanly between test cases.
