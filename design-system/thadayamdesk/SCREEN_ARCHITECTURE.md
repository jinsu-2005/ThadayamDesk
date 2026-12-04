# ThadayamDesk — Screen-by-Screen UI/UX Architecture Specification

**Product:** ThadayamDesk — AI Investigation Chat & CoWork System  
**Target Users:** Investigating Officers (IO) & Administrators, Tamil Nadu Police Cyber Crime Wing  
**Platforms:** Windows 11 (WebView2) & Linux Ubuntu / Debian / Kali (WebKitGTK 4.1)  
**Languages:** English (`en`) & Tamil (`ta`), with bilingual Tamil/English (`ta-en`) AI Chat  
**Themes:** Polished Light (`Forensic Ledger`) and Dark (`Night Shift Console`) synced with OS preference (`prefers-color-scheme`)  
**Fonts (100% Local Offline Bundle):** `Noto Sans`, `Noto Sans Tamil`, `JetBrains Mono`

---

## 1. Visual Design System Critique & Final Token Rationale

Per the `frontend-design` skill review, the initial automated indigo-SaaS palette (`#6366F1` / `#EEF2FF`) was rejected as generic SaaS chrome unsuited for law enforcement forensic work. It was replaced with:

- **Primary Authority Palette:** Tamil Nadu Police Deep Navy (`#15325B` Light / `#4B8BF5` Dark) for primary actions and active landmarks.
- **Forensic Evidence Accent:** Steel Teal (`#0F6B75` Light / `#2DD4BF` Dark) reserved exclusively for SHA-256 verification badges, clickable `[File, Row/Page]` citation chips, and provenance callouts.
- **Archival Surfaces:** Low-glare cool slate-white (`#F4F6F9` / `#FFFFFF`) in Light mode and deep navy-charcoal (`#0D121A` / `#141B26`) in Dark mode with crisp `1px` structural borders instead of decorative drop shadows.
- **Typography & Tamil Legibility:** `14px` body with `1.55` line-height guarantees Tamil vowel diacritics (உயிர்மெய் எழுத்துக்கள்) never clip in dense data tables, badges, or sidebars. All identifiers (Crime No., MSISDN, IMEI, IP, SHA-256, INR amounts) render in `JetBrains Mono` with `tabular-nums`.

---

## 2. Complete Screen & Modal Inventory

| # | Screen / View | Role | Layout Grid | Primary Functional Requirements |
|---|---|---|---|---|
| 1 | `LoginScreen` | Public | Split-center card (`440px`) on calm archival grid | FR-1.1, FR-1.2, FR-14.3 |
| 2 | `LockScreenOverlay` | IO & Admin | Full-viewport opaque lock curtain (`z-index: 1000`) | FR-1.4 (30-min default inactivity lock, preserves case state) |
| 3 | `InvestigatorWorkspace` | IO Only | 3-pane desktop console (`44px` topbar; `280px` left tree; flex center tabs; `360px` right inspector) | FR-2.x, FR-3.x, FR-4.x, FR-5.x, FR-7.x, FR-8.x, FR-9.x, FR-10.x, FR-11.x, FR-12.x |
| 3a | `CaseOverviewTab` | IO | 2-column Magnet AXIOM overview cards + integrity & activity ledger | FR-2.1..2.4, FR-4.1..4.2 |
| 3b | `EvidenceIntakeTab` | IO | Action bar + selectable inventory table + Import Summary & Rejected Rows drawer | FR-2.2, FR-3.1..3.5, FR-4.1, FR-5.6 |
| 3c | `InvestigationChatTab` | IO | Scrollable case-isolated transcript + prompt chips + bilingual composer + citation chips | FR-7.1..7.5, FR-9.1..9.3, FR-10.1..10.2, FR-11.1..11.3 |
| 3d | `DataExplorerTab` | IO | C5 CDR Analyzer sub-tabs (`CDR`, `IPDR`, `CAF`, `Bank`, `Patterns & Profile`) + filter strip + sortable virtualized table | FR-5.1..5.5, FR-8.1..8.6 |
| 3e | `CrossCaseLinksTab` | IO | Shared indicator filter pills + dual-case side-by-side match table | FR-2.4, FR-11.3 |
| 3f | `DocumentsTab` | IO | 2-pane Template Library + Document Generator & Versioned Output Ledger | FR-4.3, FR-4.4, FR-12.1..12.6 |
| 3g | `SourceInspectorDrawer` | IO | Collapsible `360px` right drawer displaying exact `[File, Row/Page]`, SHA-256, and raw fields | FR-4.1, FR-5.5, FR-7.3 |
| 4 | `AdminConsole` | Admin Only | `240px` left admin nav + flex content pane (`Users`, `Audit Log`, `Anonymised Export`, `Model Registry`) | FR-1.3, FR-13.1..13.3, FR-15.2, FR-15.6, FR-15.9 |
| M1 | `CreateCaseModal` | IO | `520px` modal dialog (Crime No., Incident Date, Station, District, Description) | FR-2.1 |
| M2 | `SaveTemplateModal` | IO | `600px` modal dialog (Name, Category, Org, Language, Template Body + auto-detected placeholders) | FR-12.2 |
| M3 | `MissingFieldsModal` | IO | `480px` modal prompting for unfilled required document placeholders before rendering | FR-12.3 |
| M4 | `CreateUserModal` | Admin | `480px` modal dialog (Username, Full Name, Badge, Role, Password, Inactivity Timeout) | FR-1.2, FR-1.4 |

---

## 3. Window & Desktop HIG Behavior

- **Minimum Window Size:** `1100 × 680`; primary verification viewports: `1366 × 768` and `1920 × 1080`.
- **Keyboard Shortcuts:**
  - `Ctrl+L` — Lock Application immediately
  - `Ctrl+1..6` — Switch Center Workspace tabs (Overview, Intake, Chat, Data Explorer, Cross-Case, Documents)
  - `Ctrl+B` — Toggle Left Case & Evidence Sidebar
  - `Ctrl+I` — Toggle Right Source Inspector Drawer
  - `Escape` — Close active modal or Inspector Drawer
- **No Dead Controls Rule:** Every visible button, tab, filter, dropdown, and row click executes a real IPC (or mock-IPC in standalone browser mode) action. Unsupported features (such as automated email dispatch per FR-12.5) are intentionally absent rather than mocked.
- **No Unprompted Legal Advice & No Guilt Conclusions:** Legal advisory cards render only when the IO explicitly asks for legal provisions, always prefixed with the mandatory Legal Cell verification banner. Pattern detection rows always carry the `Indicator for IO verification` tag.
