# ThadayamDesk — Visual Preview Review & Refinement Directives

All four representative desktop UI previews were generated and visually audited prior to React component implementation:

1. `01-investigator-workbench-light.jpg` — Three-pane Investigator Workbench (Light Theme — Forensic Ledger)
2. `02-cdr-explorer-dark.jpg` — Telecom & Bank Data Explorer (Dark Theme — Night Shift Console)
3. `03-evidence-intake-and-docs-light.jpg` — Evidence Intake, Rejected Rows Summary & Versioned Document Ledger (Light Theme)
4. `04-admin-audit-dark.jpg` — Administrator Console, Append-Only Audit Trail & Inactivity Lock Preview (Dark Theme)

## Critical Usability, Accessibility & Spec Refinements Enforced in React Implementation

| Preview | Issue Identified During Visual Audit | Mandatory Engineering Fix in React (`src/`) |
|---|---|---|
| `01-investigator-workbench-light` | Center 6-tab bar clipped `"Documents"` (`"Docum"`) when both 280px left and 360px right panes were open simultaneously. | Set Left Sidebar to `256px` and Right Inspector to `320px` (both collapsible via toolbar & `Ctrl+B` / `Ctrl+I`), use concise EN & தமிழ் tab labels (`Overview`, `Intake`, `AI Chat`, `Data Explorer`, `Cross-Case`, `Documents`) with `13px` font and `overflow-x: auto` so all 6 tabs fit cleanly at `1366×768` in both English and Tamil without clipping. |
| `02-cdr-explorer-dark` | Rightmost column header (`"Tower Location"`) touched/clipped the right table edge. | Wrap every dense data table in an explicit `overflow-x: auto` scroll container with sticky column headers and explicit column `min-width` values. Add visible `Indicator for IO Verification (FR-8.6)` subtext on all pattern cards. |
| `03-evidence-intake-and-docs-light` | Unsupported file (`raw_tower_dump.bin`) displayed an active checkbox and record-type selector; report disclaimer appeared globally rather than per-document type. | Disable selection checkbox and record-type dropdown for `UNSUPPORTED` files and display their explicit `skipReason` inline (FR-3.5). Display source file hashes and the exact disclaimer `"This document is a processed extract. Original files are preserved unaltered."` ONLY on `REPORT` documents, omitting them on `LETTER` and `EMAIL_DRAFT` outputs per FR-4.3. |
| `04-admin-audit-dark` | Sample audit table displayed a third `"ANALYST"` role; lock screen appeared as a small corner overlay instead of concealing case data. | Strictly enforce ONLY the two mandated roles (`IO` and `ADMIN`) per FR-1.2. Render `LockScreenOverlay` as a full-viewport (`100vw × 100vh`, `z-index: 1000`) opaque curtain that fully conceals underlying case content while preserving exact tab, chat, and filter state upon password unlock (FR-1.4). |

## Verified Design Strengths Preserved
- Calm, institutional Tamil Nadu Police Deep Navy (`#15325B` / `#4B8BF5`) and Forensic Steel Teal (`#0F6B75` / `#2DD4BF`) palette with `>= 4.5:1` WCAG AA contrast in both Light and Dark themes.
- Crisp bilingual Tamil (`Noto Sans Tamil`) and English (`Noto Sans`) typography plus `JetBrains Mono` tabular monospace for SHA-256 hashes, MSISDNs, IMEIs, IPs, and timestamps — 100% locally bundled with zero CDN calls.
- Inline clickable `[File, Row/Page]` citation chips that open exact source provenance and SHA-256 verification in the Right Inspector Drawer.
- Zero edit/delete affordances on the Append-Only Audit Log (FR-13.2) and zero case-chat/parsing controls in the Admin Console (FR-1.3).
