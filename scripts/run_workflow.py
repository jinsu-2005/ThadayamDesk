#!/usr/bin/env python3
"""
ThadayamDesk Multi-Agent Worktree Orchestrator Workflow (`scripts/run_workflow.py`)
All worktrees, caches, databases, and logs stay strictly inside d:/ThadayamDesk.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
WORKTREES_ROOT = REPO_ROOT / ".worktrees"
STATUS_ROOT = REPO_ROOT / "runtime-data" / "status"
TOOLS_ROOT = REPO_ROOT / ".tools"

WORKTREE_SPECS: list[dict[str, Any]] = [
    {
        "id": "core-backend",
        "dir": "wt-core-backend",
        "branch": "feat/core-db-auth-audit",
        "vite_port": 5174,
        "db_name": "app_wt_core",
        "allowed_prefixes": [
            "src-tauri/src/db/",
            "src-tauri/src/auth/",
            "src-tauri/src/audit/",
            "src-tauri/src/integrity/",
            "src-tauri/src/evidence/",
            "src-tauri/tests/core_",
            "AGENT_SCOPE.md",
            "CONTRACT_NOTES.md",
        ],
        "summary": "Core Backend: PostgreSQL migrations/pool, bcrypt auth, IO/Admin RBAC, inactivity lock, case/folder management, read-only SHA-256 integrity, append-only audit trail.",
    },
    {
        "id": "parsers-intel",
        "dir": "wt-parsers-intel",
        "branch": "feat/parsers-correlation",
        "vite_port": 5175,
        "db_name": "app_wt_parsers",
        "allowed_prefixes": [
            "src-tauri/src/parsers/",
            "src-tauri/src/analysis/",
            "src-tauri/src/fixtures/",
            "src-tauri/tests/parsers_",
            "benchmarks/",
            "AGENT_SCOPE.md",
            "CONTRACT_NOTES.md",
        ],
        "summary": "Parsers & Intelligence: Synthetic telecom/bank fixtures (Jio/Airtel/Vi/BSNL + multi-bank), CDR/IPDR/CAF/Bank parsers with row provenance & rejections, cross-case matching, deterministic pattern detection, 100k-row CDR release benchmark.",
    },
    {
        "id": "ui-design",
        "dir": "wt-ui-design",
        "branch": "feat/ui-screens-themes",
        "vite_port": 5176,
        "db_name": "app_wt_ui",
        "allowed_prefixes": [
            "src/",
            "design-previews/",
            "e2e/",
            "AGENT_SCOPE.md",
            "CONTRACT_NOTES.md",
        ],
        "summary": "UI & Design: Three-pane investigator workbench + Admin console, Light/Dark OS-synced themes, English & Tamil i18n, Source Inspector drawer, tables/filters/dialogs/document preview, mock IPC mode for standalone testing.",
    },
    {
        "id": "llm-docs",
        "dir": "wt-llm-docs",
        "branch": "feat/llm-adapter-docs",
        "vite_port": 5177,
        "db_name": "app_wt_llm",
        "allowed_prefixes": [
            "src-tauri/src/llm/",
            "src-tauri/src/documents/",
            "src-tauri/src/templates/",
            "src-tauri/tests/llm_",
            "docs/model-",
            "AGENT_SCOPE.md",
            "CONTRACT_NOTES.md",
        ],
        "summary": "LLM Adapter & Documents: Modular LlmService trait, deterministic Mock provider + loopback Ollama adapter (bonsai-2:9b ready), bilingual prompting, citation & refusal guardrails, on-demand legal advisory, DOCX/PDF/TXT versioned document generation.",
    },
]


def run_cmd(cmd: list[str], cwd: Path = REPO_ROOT, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=str(cwd), text=True, capture_output=True, check=check)


def write_status(agent_id: str, payload: dict[str, Any]) -> None:
    STATUS_ROOT.mkdir(parents=True, exist_ok=True)
    path = STATUS_ROOT / f"{agent_id}.json"
    payload["updated_at"] = datetime.now(timezone.utc).isoformat()
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def cmd_preflight() -> int:
    print("=== ThadayamDesk Pre-flight Checks ===")
    checks: list[tuple[str, bool, str]] = []

    # 1. Git main branch
    res = run_cmd(["git", "rev-parse", "--abbrev-ref", "HEAD"], check=False)
    branch = res.stdout.strip()
    checks.append(("git-main", branch == "main", f"HEAD={branch}"))

    # 2. Local tools strictly inside .tools
    pnpm_exe = TOOLS_ROOT / "pnpm" / "node_modules" / ".bin" / "pnpm.cmd"
    psql_exe = TOOLS_ROOT / "postgres" / "postgresql-17.12.0-x86_64-pc-windows-msvc" / "bin" / "psql.exe"
    xwin_crt = TOOLS_ROOT / "xwin" / "splat" / "crt" / "lib" / "x64"
    checks.append(("local-pnpm", pnpm_exe.exists(), str(pnpm_exe)))
    checks.append(("local-postgres", psql_exe.exists(), str(psql_exe)))
    checks.append(("local-xwin-sdk", xwin_crt.exists(), str(xwin_crt)))

    # 3. Shared contracts
    contracts = REPO_ROOT / "shared" / "contracts" / "ipc.ts"
    checks.append(("shared-contracts", contracts.exists(), str(contracts)))

    # 4. PostgreSQL loopback health
    env = os.environ.copy()
    env["PGPASSWORD"] = "thadayam_local_dev"
    pg_res = subprocess.run(
        [str(psql_exe), "-h", "127.0.0.1", "-p", "5432", "-U", "postgres", "-d", "thadayam_main", "-tAc", "SELECT 1"],
        env=env,
        text=True,
        capture_output=True,
        check=False,
    )
    checks.append(("postgres-loopback", pg_res.returncode == 0 and pg_res.stdout.strip() == "1", pg_res.stderr.strip() or "127.0.0.1:5432 OK"))

    all_ok = True
    for name, ok, detail in checks:
        flag = "PASS" if ok else "FAIL"
        print(f"  [{flag}] {name}: {detail}")
        if not ok:
            all_ok = False
    return 0 if all_ok else 1


def cmd_provision() -> int:
    print("=== Provisioning 4 Isolated Git Worktrees inside .worktrees/ ===")
    WORKTREES_ROOT.mkdir(parents=True, exist_ok=True)
    STATUS_ROOT.mkdir(parents=True, exist_ok=True)
    psql_exe = TOOLS_ROOT / "postgres" / "postgresql-17.12.0-x86_64-pc-windows-msvc" / "bin" / "psql.exe"
    schema_sql = REPO_ROOT / "src-tauri" / "migrations" / "0001_initial_schema.sql"

    env = os.environ.copy()
    env["PGPASSWORD"] = "thadayam_local_dev"

    for spec in WORKTREE_SPECS:
        wt_path = WORKTREES_ROOT / spec["dir"]
        branch = spec["branch"]
        if not wt_path.exists():
            # Create branch if it does not exist
            b_check = run_cmd(["git", "rev-parse", "--verify", branch], check=False)
            if b_check.returncode == 0:
                run_cmd(["git", "worktree", "add", str(wt_path), branch])
            else:
                run_cmd(["git", "worktree", "add", "-b", branch, str(wt_path), "main"])
            print(f"  Created worktree: {wt_path} ({branch})")
        else:
            print(f"  Exists: {wt_path} ({branch})")

        # Apply schema to worktree isolated database
        db_name = spec["db_name"]
        mig = subprocess.run(
            [str(psql_exe), "-h", "127.0.0.1", "-p", "5432", "-U", "postgres", "-d", db_name, "-v", "ON_ERROR_STOP=1", "-f", str(schema_sql)],
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )
        if mig.returncode != 0:
            print(f"  [ERROR] Failed applying schema to {db_name}: {mig.stderr}")
            return 1

        # Write isolated .env (gitignored)
        env_file = wt_path / ".env"
        env_file.write_text(
            f"VITE_PORT={spec['vite_port']}\n"
            f"DATABASE_URL=postgres://postgres:thadayam_local_dev@127.0.0.1:5432/{db_name}\n"
            f"THADAYAM_LLM_PROVIDER=mock\n"
            f"THADAYAM_WORKTREE={spec['dir']}\n",
            encoding="utf-8",
        )

        # Write AGENT_SCOPE.md & CONTRACT_NOTES.md if missing
        scope_file = wt_path / "AGENT_SCOPE.md"
        if not scope_file.exists():
            allowed_md = "\n".join(f"- `{p}`" for p in spec["allowed_prefixes"])
            scope_file.write_text(
                f"# Agent Scope — `{spec['id']}`\n\n"
                f"- **Worktree:** `{wt_path}`\n"
                f"- **Branch:** `{branch}`\n"
                f"- **Vite Port:** `{spec['vite_port']}`\n"
                f"- **Test Database:** `{db_name}` (`127.0.0.1:5432`)\n\n"
                f"## Responsibility\n\n{spec['summary']}\n\n"
                f"## Allowed Write Paths\n\n{allowed_md}\n\n"
                f"## Prohibitions\n\n"
                f"- NEVER edit `shared/contracts/`, root manifests (`package.json`, `src-tauri/Cargo.toml`), `src-tauri/src/lib.rs`, or `src-tauri/capabilities/`.\n"
                f"- NEVER write files outside `d:\\ThadayamDesk`.\n"
                f"- NEVER merge directly into `main`.\n"
                f"- Record any contract change proposals in `CONTRACT_NOTES.md`.\n",
                encoding="utf-8",
            )

        notes_file = wt_path / "CONTRACT_NOTES.md"
        if not notes_file.exists():
            notes_file.write_text(
                f"# Contract Notes — `{spec['id']}`\n\n"
                f"No contract change requests recorded yet.\n",
                encoding="utf-8",
            )

        write_status(
            spec["id"],
            {
                "agent": spec["id"],
                "branch": branch,
                "worktree": str(wt_path),
                "database": db_name,
                "vite_port": spec["vite_port"],
                "status": "provisioned",
                "files_changed": [],
                "tests_passed": 0,
                "tests_failed": 0,
                "blockers": [],
                "contract_change_requests": [],
                "preview_url": f"http://127.0.0.1:{spec['vite_port']}" if spec["id"] == "ui-design" else None,
            },
        )
    print("All 4 worktrees provisioned and isolated databases initialized.")
    return 0


def check_scope_for_spec(spec: dict[str, Any]) -> tuple[list[str], list[str]]:
    res = run_cmd(["git", "diff", "--name-only", f"main...{spec['branch']}"], check=False)
    changed = [line.strip().replace("\\", "/") for line in res.stdout.splitlines() if line.strip()]
    violations = [
        f for f in changed
        if not any(f == pref or f.startswith(pref) for pref in spec["allowed_prefixes"])
    ]
    return changed, violations


def cmd_status() -> int:
    print("=== Multi-Agent Worktree Status ===")
    has_violations = False
    for spec in WORKTREE_SPECS:
        changed, violations = check_scope_for_spec(spec)
        status_path = STATUS_ROOT / f"{spec['id']}.json"
        data = json.loads(status_path.read_text(encoding="utf-8")) if status_path.exists() else {}
        print(f"- {spec['id']} ({spec['branch']}): status={data.get('status', 'unknown')}, files_changed={len(changed)}, scope_violations={len(violations)}")
        if violations:
            has_violations = True
            for v in violations:
                print(f"    [SCOPE VIOLATION] {v}")
    return 1 if has_violations else 0


def main() -> int:
    parser = argparse.ArgumentParser(description="ThadayamDesk Multi-Agent Orchestrator Workflow")
    parser.add_argument("action", choices=["preflight", "provision", "status"])
    args = parser.parse_args()
    if args.action == "preflight":
        return cmd_preflight()
    if args.action == "provision":
        return cmd_provision()
    if args.action == "status":
        return cmd_status()
    return 1


if __name__ == "__main__":
    sys.exit(main())
