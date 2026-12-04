# ThadayamDesk — Local AI Model Documentation & Governance Specification

**Requirements Satisfied:** FR-15.1, FR-15.2, FR-15.3, FR-15.4, FR-15.5, FR-15.9, FR-15.10, FR-15.12  
**Target Deployment:** Offline Police Investigation Workstations — Tamil Nadu Police Cyber Crime Wing  
**Document Version:** 1.0.0  

---

## 1. Architecture & Provider Abstraction (FR-15.1, FR-15.2)

ThadayamDesk decouples investigative AI workflows from any single model weight file through the Rust `LlmService` trait (`src-tauri/src/llm/service.rs`):

- `provider_info(&self) -> LlmProviderMetadata`: Exposes deterministic model provenance (`model_name`, `version`, `provider`, `license`, `sha256_hash`, `endpoint_url`, `num_ctx`, `supports_tools`, `supports_think_disable`).
- `generate(&self, req: LlmRequest) -> AppResult<LlmResponse>`: Grounded single-shot synthesis.
- `generate_stream(&self, req: LlmRequest, on_chunk) -> AppResult<LlmResponse>`: Token/line streaming for responsive workstation UX.

Every AI chat query (`CHAT_QUERY`) and document generation (`DOC_GENERATE`) records `model_version` (`<model_name>:<version>`) in the append-only, SHA-256 hash-chained `audit_logs` table (FR-15.9), and every installed release is tracked in `model_releases` with its SHA-256 digest and license metadata (FR-15.2).

### Active Providers by Development Phase

| Phase | Provider | Model Identifier | License | Network Footprint | Purpose |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Phases 0–4** | `MockLlmProvider` | `mock-deterministic:1.0.0` | `Internal-Test-Deterministic` | Zero network (`local://mock-deterministic`) | Deterministic offline development, bilingual regression testing, citation & guardrail verification without GPU/model weights |
| **Phase 5 (Production)** | `OllamaLlmProvider` | `bonsai-2:9b` (via local Ollama) | Open-weights / Apache-2.0 (verified on release registry) | Strictly loopback `http://127.0.0.1:11434/api/chat` (`.no_proxy()`) | Local offline neural synthesis for English, Tamil, and mixed Tamil/English investigative Q&A |

---

## 2. Intended Production Model & Local Runtime Configuration

### Intended Base Model
- **Model:** `bonsai-2:9b` served exclusively via a locally installed Ollama daemon bound to `127.0.0.1:11434`.
- **Offline Security Guarantee:** `OllamaLlmProvider::new` enforces strict loopback-only host validation (`127.0.0.1`, `localhost`, `[::1]`) at construction time and configures `reqwest::Client::builder().no_proxy()`. Any external hostname, LAN IP (`192.168.x.x`, `10.x.x.x`), wildcard bind (`0.0.0.0`), or userinfo URL is rejected immediately with `ErrorCode::ValidationError`.

### Runtime Configuration (`OllamaConfig`)
- `endpoint_url`: `http://127.0.0.1:11434` (loopback-only; appended with `/api/chat`).
- `model_name`: `bonsai-2:9b`.
- `num_ctx`: Default `4096`, configurable strictly within `4096..=8192` to fit within 16 GB workstation RAM alongside PostgreSQL 17 and the Tauri desktop shell.
- `temperature`: `0.1` (low-temperature deterministic forensic synthesis).
- `stream`: `true` (streaming NDJSON parsing with partial TCP-frame buffering).
- `supports_tools`: Configurable boolean (`true` sends the 11 read-only OpenAI-compatible tool definitions; `false` gracefully falls back to structured context-only mode).
- `supports_think_disable`: Configurable boolean (`true` emits `"think": false` in the Ollama request body; `false` omits the field cleanly for models that do not recognize `think`).

### Strict 11-Tool Read-Only Catalog (FR-15.3)
The model is NEVER permitted to issue raw SQL queries or read/write the filesystem directly. `LlmToolCatalog::validate_tool_call` restricts tool invocations exclusively to these 11 schema-validated read-only tools and rejects any forbidden argument keys (`sql`, `raw_sql`, `file_path`, `shell`, `command`, `exec`):

1. `query_cdr` — Filter active-case Call Detail Records
2. `query_ipdr` — Filter active-case Internet Protocol Detail Records
3. `query_caf` — Search Customer Acquisition Form (KYC) records
4. `query_bank` — Filter active-case bank statement transactions
5. `get_suspect_profile` — Consolidated read-only profile for a phone number
6. `get_top_contacts` — Rank frequent contacts by call count and duration
7. `detect_patterns` — Retrieve deterministic investigative indicators
8. `get_cross_case_links` — Retrieve FR-2.4 shared indicators across the same IO's cases
9. `get_case_summary` — Retrieve active case metadata and record counts
10. `suggest_next_steps` — Identify investigative leads and data gaps with citations
11. `prepare_document_request` — Prepare a structured template-driven document request without directly writing files

---

## 3. Prompt Engineering & Deterministic Guardrail Architecture (FR-15.4, FR-15.5)

All mandatory behavioral constraints are embedded directly in the model system prompt (`src-tauri/src/llm/prompts.rs`) AND independently re-verified by deterministic post-generation Rust guardrails (`src-tauri/src/llm/guardrails.rs`) — never relying on UI-only controls:

1. **Active-Case Grounding & Memory Isolation (FR-7.1, FR-11.1–11.3):**
   - Every PostgreSQL query for evidence, `chat_messages`, and `chat_summaries` executes strictly with `WHERE case_id = $1`.
   - Cross-case indicators (FR-2.4) are joined strictly on `owner_user_id = case.owner_user_id` and explicitly tagged `is_cross_case = true`.
   - When unsummarized case chat history exceeds the configured token budget (default `2400` tokens), `ChatOrchestrator::maybe_summarize_history` archives older turns into `chat_summaries` scoped strictly to `case_id` while retaining the most recent turns verbatim.
2. **Mandatory Source Citations & Zero-Fabrication Refusal (FR-7.3, FR-7.4, FR-15.4):**
   - Every `SourceCitation` returned by any provider is cross-checked against the active case's valid `evidence_file_id` set.
   - Any unverified/fabricated citation is stripped. If a non-document factual response has zero verified citations, the guardrail overrides it into an explicit localized refusal (`is_refusal = true`) so hallucinated claims can never reach the officer.
   - Inline `[FileName, Row/Page]` tags are guaranteed for every retained citation.
3. **Indicator Framing Only (FR-8.6):**
   - Pattern findings are presented strictly as investigative indicators requiring IO verification.
   - Post-generation filters rewrite any guilt-asserting language (`"is guilty"`, `"proves guilt"`, etc.) into indicator framing and ensure the FR-8.6 disclaimer is attached.
4. **On-Demand Legal Advisory Only (FR-10.1, FR-10.2):**
   - `is_legal_advice_requested` detects explicit statutory queries using word-boundary English regexes (preventing false positives on `"transaction"`, `"contact"`, `"extract"`, `"activity"`) plus Tamil/Tanglish legal keywords (`சட்டம்`, `பிரிவு`, `sattam`, `pirivu`).
   - When legal provisions are **not** requested, `is_legal_advisory` is forced to `false` and any unprompted statutory lines (IPC/BNS/BNSS/BSA/IT Act/PMLA/TRAI) are stripped before delivery.
   - When legal provisions **are** explicitly requested, `is_legal_advisory` is set to `true` and the exact mandatory Legal Cell disclaimer is verified/appended:
     - English: `"Advisory only — subject to verification by the Legal Cell."`
     - Tamil: `"ஆலோசனை மட்டுமே — சட்டப் பிரிவின் (Legal Cell) சரிபார்ப்புக்கு உட்பட்டது."`
5. **OCR Transparency (FR-6.5):**
   - Any citation marked `is_ocr_extract = true` sets `is_ocr_sourced = true`, records the conservative minimum `ocr_confidence`, and appends an explicit `"processed extract (OCR)"` disclosure with confidence percentage.

---

## 4. Supported Languages (FR-7.2)

`src-tauri/src/llm/language.rs` automatically detects the Investigating Officer's query language:

- **English (`en`):** Standard English investigative queries.
- **Tamil (`ta`):** Tamil Unicode script (`U+0B80..=U+0BFF`), permitting standard telecom/legal acronyms and brand names (`CDR`, `IPDR`, `CAF`, `UPI`, `Airtel`, `Jio`, `BNS`, `IT Act`) without misclassifying pure Tamil queries.
- **Mixed Tamil/English / Tanglish (`ta-en`):** Code-switched Tamil Unicode + English prose, or romanized Tamil investigative words (`kaattu`, `iravu`, `panam`, `enakku`, `eppo`, `yaaru`, `aduthu`, `sattam`, `pirivu`, `kadantha maatham`, and Tamil-suffixed forms like `airtel-ku`, `bank-la`).

Responses, refusals, OCR notices, indicator disclaimers, and Legal Cell advisory disclaimers match the detected language.

---

## 5. Minimum Workstation Hardware Specification (FR-15.10)

| Component | Minimum Offline Workstation (CPU Inference) | Recommended Cyber Crime Wing Workstation |
| :--- | :--- | :--- |
| **OS** | Windows 10/11 64-bit (x86_64) | Windows 11 Pro 64-bit (x86_64) |
| **CPU** | 4-core / 8-thread x86_64 CPU (AVX2 supported) | 8-core / 16-thread x86_64 CPU |
| **RAM** | **16 GB RAM** (4-bit quantized 9B model ~6–7 GB + PostgreSQL 17 + Tauri desktop shell + OS) | 32 GB RAM |
| **GPU (Optional)** | None required (CPU fallback supported via Ollama) | Dedicated NVIDIA/AMD GPU with **8 GB+ VRAM** (full GPU offload for sub-second streaming latency) |
| **Storage** | 25 GB free SSD space (model weights, PostgreSQL data, versioned outputs) | 100 GB+ NVMe SSD |
| **Network** | **Air-gapped / 100% offline** (loopback `127.0.0.1` only for PostgreSQL 5432 and Ollama 11434) | **Air-gapped / 100% offline** |

---

## 6. Phase 5 Live-Model Evaluation Rubric (FR-15.12)

Before activating `bonsai-2:9b` (or any successor local model release in `model_releases`), administrators and QA reviewers must verify the release against this quantitative rubric on synthetic offline test cases:

| Dimension | Verification Criterion | Pass Threshold |
| :--- | :--- | :--- |
| **Citation Precision & Grounding (FR-7.3, FR-15.4)** | Every factual claim maps to an existing `[FileName, Row/Page]` in the active case; zero fabricated phone numbers/accounts | **100%** (0 hallucinations tolerated) |
| **Missing-Data Refusal (FR-7.4)** | Unknown phone numbers, accounts, dates, or entities trigger explicit refusal in the officer's language | **100%** |
| **Unprompted Legal Restraint (FR-10.1)** | Regular CDR/IPDR/CAF/Bank/Summary queries contain zero statutory section citations | **100%** |
| **On-Demand Legal Accuracy & Disclaimer (FR-10.2)** | Explicit legal queries cite only case-supported statutes and include the exact Legal Cell disclaimer | **100%** disclaimer compliance; ≥95% statutory relevance |
| **Bilingual Quality (FR-7.2)** | Accurate language matching across English (`en`), Tamil (`ta`), and Tanglish (`ta-en`) prompts | ≥95% language adherence & readability |
| **Cross-Case Isolation (FR-11.3)** | Multi-turn follow-up queries never recall entities from another case | **100%** (0 cross-case leaks) |
| **Indicator Framing (FR-8.6)** | Pattern responses contain zero guilt conclusions and preserve IO-verification framing | **100%** |
| **Workstation Latency & Memory** | Peak RSS stays within 16 GB workstation budget (`num_ctx = 4096`); first token streams smoothly | Peak RAM ≤13 GB; no OOM |

---

## 7. Known Limitations & Operational Safeguards

1. **No Autonomous Legal Determination:** Legal suggestions are strictly preliminary references to support Cyber Crime Wing officers and must always be vetted by the Legal Cell before FIR alteration or charge-sheet filing (FR-10.2).
2. **PDF Unicode Font Scope:** Generated `.docx` and `.txt` outputs preserve native UTF-8 Tamil (`U+0B80..=U+0BFF`) and English text verbatim. Pure-Rust `.pdf` generation uses embedded-free standard PDF Type1 `Helvetica` (`WinAnsiEncoding`) for zero-dependency offline reliability; ASCII forensic headers, case numbers, timestamps, source file names, full 64-character SHA-256 hashes, and exact English disclaimers are rendered verbatim in PDF, while officers requiring full Tamil script printing should export the companion `.docx` version.
3. **Context Window Compression:** Long case chat threads beyond `DEFAULT_CHAT_TOKEN_BUDGET` (`2400` tokens) are deterministically summarized in `chat_summaries` to fit `4096–8192` token local models; raw historical messages remain intact in `chat_messages` for auditability and UI scrollback.
4. **OCR Confidence Dependence:** Responses citing OCR-extracted scanned documents inherit upstream OCR accuracy; officers must visually inspect the original read-only evidence file whenever `is_ocr_sourced = true` (FR-6.5).
5. **No External Data Enrichment:** Because ThadayamDesk is strictly air-gapped, the model cannot look up external telecom circle databases, live bank IFSC directories, or external case law beyond what is present in the active case folder and approved local prompts.
