/**
 * Contract #2: Locked Tauri v2 IPC Command Registry
 * Maps every command name to its exact Request payload, Response type, and required RBAC role.
 * Central command registration in src-tauri/src/lib.rs is exclusively owned by the Orchestrator.
 */

import type {
  AnonymisedExportResult,
  AuditEventRecord,
  AuditExportResult,
  AuditQueryFilter,
} from './audit';
import type {
  CaseStatus,
  CaseSummary,
  CreateCaseInput,
  EvidenceFileItem,
  EvidenceRecordType,
  FolderScanResult,
  IntegrityVerificationItem,
} from './cases';
import type {
  DocumentTemplateItem,
  GenerateDocumentInput,
  GenerateDocumentResult,
  GeneratedDocumentItem,
  SaveTemplateInput,
} from './documents';
import type {
  AppUpdateCheckResult,
  AppUpdateInstallResult,
  ChatMessageItem,
  LlmConnectionTestResult,
  LlmProviderKind,
  LlmRuntimeConfigView,
  ModelReleaseInfo,
  OllamaRuntimeStatus,
  SendChatRequest,
  UpdateLlmConfigInput,
} from './llm';
import type { SessionInfo, UserAccount, UserRole } from './rbac';
import type {
  BankTransactionRecord,
  BatchParseResult,
  CafRecord,
  CdrRecord,
  CrossCaseMatch,
  IpdrRecord,
  PatternIndicator,
  SourceInspectionPayload,
  SuspectNumberProfile,
} from './records';

export interface IpcCommandSpec {
  // 1. Auth & Session (BOTH ROLES)
  auth_login: {
    roles: ['IO', 'ADMIN'];
    req: { username: string; password: string };
    res: SessionInfo;
  };
  auth_logout: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: { ok: true };
  };
  auth_get_session: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: SessionInfo;
  };
  auth_touch_activity: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: { isLocked: boolean; lastActivityAt: string };
  };
  auth_lock_session: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: { isLocked: true };
  };
  auth_unlock_session: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string; password: string };
    res: SessionInfo;
  };

  // 2. Case Management & Evidence Integrity (IO ONLY — FR-1.3 blocks ADMIN)
  case_list: {
    roles: ['IO'];
    req: { sessionToken: string };
    res: CaseSummary[];
  };
  case_create: {
    roles: ['IO'];
    req: { sessionToken: string; input: CreateCaseInput };
    res: CaseSummary;
  };
  case_get: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: CaseSummary;
  };
  case_update_status: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string; status: CaseStatus };
    res: CaseSummary;
  };
  case_assign_folder: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string; folderPath: string };
    res: FolderScanResult;
  };
  evidence_scan_folder: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: FolderScanResult;
  };
  evidence_list: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: EvidenceFileItem[];
  };
  evidence_reclassify: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      evidenceFileId: string;
      recordType: EvidenceRecordType;
    };
    res: EvidenceFileItem;
  };
  evidence_verify_integrity: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: IntegrityVerificationItem[];
  };

  // 3. Parsing & Deterministic Analysis (IO ONLY — FR-1.3 blocks ADMIN)
  evidence_parse_selected: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string; evidenceFileIds: string[] };
    res: BatchParseResult;
  };
  records_query_cdr: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      phoneFilter?: string;
      callType?: string;
      nightOnly?: boolean;
      limit?: number;
      offset?: number;
    };
    res: { rows: CdrRecord[]; total: number };
  };
  records_query_ipdr: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      ipFilter?: string;
      limit?: number;
      offset?: number;
    };
    res: { rows: IpdrRecord[]; total: number };
  };
  records_query_caf: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      query?: string;
      limit?: number;
      offset?: number;
    };
    res: { rows: CafRecord[]; total: number };
  };
  records_query_bank: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      query?: string;
      mode?: string;
      limit?: number;
      offset?: number;
    };
    res: { rows: BankTransactionRecord[]; total: number };
  };
  analysis_suspect_profile: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string; phoneNumber: string };
    res: SuspectNumberProfile;
  };
  analysis_detect_patterns: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string; callBankWindowMinutes?: number };
    res: PatternIndicator[];
  };
  analysis_cross_case_links: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: CrossCaseMatch[];
  };
  evidence_inspect_source: {
    roles: ['IO'];
    req: {
      sessionToken: string;
      caseId: string;
      recordTable: string;
      recordId: number;
    };
    res: SourceInspectionPayload;
  };

  // 4. Case-Isolated AI Chat (IO ONLY — FR-1.3 blocks ADMIN)
  chat_get_history: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: ChatMessageItem[];
  };
  chat_send_message: {
    roles: ['IO'];
    req: { sessionToken: string; input: SendChatRequest };
    res: ChatMessageItem;
  };

  // 5. Template-Driven Document Generation (IO ONLY — FR-1.3 blocks ADMIN)
  doc_list_templates: {
    roles: ['IO'];
    req: { sessionToken: string };
    res: DocumentTemplateItem[];
  };
  doc_save_template: {
    roles: ['IO'];
    req: { sessionToken: string; input: SaveTemplateInput };
    res: DocumentTemplateItem;
  };
  doc_generate: {
    roles: ['IO'];
    req: { sessionToken: string; input: GenerateDocumentInput };
    res: GenerateDocumentResult;
  };
  doc_list_generated: {
    roles: ['IO'];
    req: { sessionToken: string; caseId: string };
    res: GeneratedDocumentItem[];
  };

  // 6. Administration & Audit (ADMIN ONLY)
  admin_list_users: {
    roles: ['ADMIN'];
    req: { sessionToken: string };
    res: UserAccount[];
  };
  admin_create_user: {
    roles: ['ADMIN'];
    req: {
      sessionToken: string;
      username: string;
      fullName: string;
      badgeNumber?: string;
      role: UserRole;
      password: string;
      inactivityTimeoutMins?: number;
    };
    res: UserAccount;
  };
  admin_update_user_status: {
    roles: ['ADMIN'];
    req: {
      sessionToken: string;
      userId: string;
      isActive: boolean;
      inactivityTimeoutMins?: number;
    };
    res: UserAccount;
  };
  admin_query_audit_logs: {
    roles: ['ADMIN'];
    req: { sessionToken: string; filter: AuditQueryFilter };
    res: { rows: AuditEventRecord[]; total: number; chainVerified: boolean };
  };
  admin_export_audit_logs: {
    roles: ['ADMIN'];
    req: { sessionToken: string; filter: AuditQueryFilter; format: 'JSON' | 'CSV' };
    res: AuditExportResult;
  };
  admin_export_anonymised_data: {
    roles: ['ADMIN'];
    req: { sessionToken: string; caseIds?: string[] };
    res: AnonymisedExportResult;
  };
  admin_list_models: {
    roles: ['ADMIN', 'IO'];
    req: { sessionToken: string };
    res: ModelReleaseInfo[];
  };
  admin_register_model: {
    roles: ['ADMIN'];
    req: {
      sessionToken: string;
      modelName: string;
      version: string;
      provider: LlmProviderKind;
      license: string;
      sha256Hash: string;
      activate: boolean;
    };
    res: ModelReleaseInfo;
  };

  // 7. Live AI Provider Runtime, Local Ollama Management & Optional Google AI Studio (BOTH ROLES)
  llm_get_config: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: LlmRuntimeConfigView;
  };
  llm_update_config: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string; input: UpdateLlmConfigInput };
    res: LlmRuntimeConfigView;
  };
  llm_ollama_status: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: OllamaRuntimeStatus;
  };
  llm_ollama_start: {
    roles: ['IO', 'ADMIN'];
    req: {
      sessionToken: string;
      modelsDir?: string;
      binaryPath?: string | null;
      restart?: boolean;
    };
    res: OllamaRuntimeStatus;
  };
  llm_ollama_pull: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string; model: string };
    res: { ok: boolean; model: string; status: string };
  };
  llm_test_connection: {
    roles: ['IO', 'ADMIN'];
    req: {
      sessionToken: string;
      provider?: LlmProviderKind;
      ollamaEndpointUrl?: string;
      ollamaModel?: string;
      geminiApiKey?: string;
      geminiModel?: string;
    };
    res: LlmConnectionTestResult;
  };

  // 8. Commercial GitHub Updates & Native Desktop Openers (BOTH ROLES)
  app_check_update: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string };
    res: AppUpdateCheckResult;
  };
  app_download_and_install_update: {
    roles: ['IO', 'ADMIN'];
    req: {
      sessionToken: string;
      downloadUrl: string;
      assetName: string;
      checksumUrl?: string | null;
    };
    res: AppUpdateInstallResult;
  };
  app_install_offline_update: {
    roles: ['IO', 'ADMIN'];
    req: {
      sessionToken: string;
      installerPath: string;
      expectedSha256?: string | null;
    };
    res: AppUpdateInstallResult;
  };
  app_open_external_url: {
    roles: ['IO', 'ADMIN'];
    req: { url: string };
    res: { ok: boolean };
  };
  app_open_local_path: {
    roles: ['IO', 'ADMIN'];
    req: { sessionToken: string; path: string; revealInFolder?: boolean };
    res: { ok: boolean };
  };
}

export type IpcCommandName = keyof IpcCommandSpec;
