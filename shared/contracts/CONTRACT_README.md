# Shared Architectural Contracts (`shared/contracts/`)

**Owner:** Lead Orchestrator Agent ONLY.

All four specialist agents MUST consume these locked contracts without modifying files in `shared/contracts/`, root manifests (`package.json`, `src-tauri/Cargo.toml`), `src-tauri/src/lib.rs`, or `src-tauri/capabilities/`.

## Contract Inventory

1. **PostgreSQL Schema & Migrations:** [01-database-schema.sql](01-database-schema.sql) (mirrored in `src-tauri/migrations/0001_initial_schema.sql`)
2. **Tauri v2 IPC Commands:** [ipc.ts](ipc.ts)
3. **IO / Admin RBAC Permission Matrix:** [rbac.ts](rbac.ts)
4. **Case & Evidence Metadata:** [cases.ts](cases.ts)
5. **CDR, IPDR, CAF & Bank Transaction Records:** [records.ts](records.ts) and [schemas/records.schema.json](schemas/records.schema.json)
6. **Source Citation & Row-Level Provenance:** `SourceCitation` & `SourceInspectionPayload` in [records.ts](records.ts)
7. **Append-Only Tamper-Evident Audit Events:** [audit.ts](audit.ts)
8. **Local LLM Provider & Tool-Calling Interfaces:** [llm.ts](llm.ts)
9. **Document Generation, Templates & Versioning:** [documents.ts](documents.ts)
10. **Standard Error Codes & Validation Rules:** [errors.ts](errors.ts)

## Requesting Contract Changes

If an agent discovers a necessary contract extension or discrepancy:
1. Do NOT edit `shared/contracts/` directly.
2. Record the proposal in your worktree's `CONTRACT_NOTES.md` with justification, exact schema delta, and impact on other modules.
3. The Orchestrator reviews and applies approved changes centrally before merging.
