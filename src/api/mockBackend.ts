import type {
  AnonymisedExportResult,
  AuditEventRecord,
  AuditEventType,
  AuditExportResult,
} from '@contracts/audit';
import type {
  CaseSummary,
  EvidenceFileItem,
  EvidenceRecordType,
  FolderScanResult,
  IntegrityVerificationItem,
} from '@contracts/cases';
import type {
  DocumentCategory,
  DocumentFormat,
  DocumentTemplateItem,
  GenerateDocumentResult,
  GeneratedDocumentItem,
  SourceFileHashEntry,
} from '@contracts/documents';
import {
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
  MANDATORY_REPORT_DISCLAIMER,
  VALIDATION_RULES,
  type AppError,
  type ErrorCode,
} from '@contracts/errors';
import type { IpcCommandName, IpcCommandSpec } from '@contracts/ipc';
import type {
  ChatMessageItem,
  LlmProviderKind,
  LlmRuntimeConfigView,
  ModelReleaseInfo,
  OllamaModelInfo,
  SupportedLanguage,
} from '@contracts/llm';
import type { SessionInfo, UserAccount, UserRole } from '@contracts/rbac';
import type {
  BankTransactionRecord,
  BatchParseResult,
  CrossCaseMatch,
  FileParseSummary,
  PatternIndicator,
  RejectedRowInfo,
  SourceCitation,
  SourceInspectionPayload,
  SuspectNumberProfile,
  TopContactStat,
} from '@contracts/records';
import {
  FILE_45_READY_ID,
  WORKSTATION_NAME,
  computeAuditHash,
  createInitialMockSeed,
  type MockSeedState,
  type MockUserRecord,
} from './mockSeed';
import { sha256Hex } from './sha256';

interface ActiveSession {
  token: string;
  userId: string;
  isLocked: boolean;
  inactivityTimeoutMins: number;
  lastActivityMs: number;
  expiresAtMs: number;
}

type MockHandlerMap = {
  [K in IpcCommandName]: (args: IpcCommandSpec[K]['req']) => IpcCommandSpec[K]['res'];
};

const COMMAND_ROLES: Record<IpcCommandName, readonly UserRole[]> = {
  auth_login: ['IO', 'ADMIN'],
  auth_logout: ['IO', 'ADMIN'],
  auth_get_session: ['IO', 'ADMIN'],
  auth_touch_activity: ['IO', 'ADMIN'],
  auth_lock_session: ['IO', 'ADMIN'],
  auth_unlock_session: ['IO', 'ADMIN'],
  case_list: ['IO'],
  case_create: ['IO'],
  case_get: ['IO'],
  case_update_status: ['IO'],
  case_assign_folder: ['IO'],
  evidence_scan_folder: ['IO'],
  evidence_list: ['IO'],
  evidence_reclassify: ['IO'],
  evidence_verify_integrity: ['IO'],
  evidence_parse_selected: ['IO'],
  records_query_cdr: ['IO'],
  records_query_ipdr: ['IO'],
  records_query_caf: ['IO'],
  records_query_bank: ['IO'],
  analysis_suspect_profile: ['IO'],
  analysis_detect_patterns: ['IO'],
  analysis_cross_case_links: ['IO'],
  evidence_inspect_source: ['IO'],
  chat_get_history: ['IO'],
  chat_send_message: ['IO'],
  doc_list_templates: ['IO'],
  doc_save_template: ['IO'],
  doc_generate: ['IO'],
  doc_list_generated: ['IO'],
  admin_list_users: ['ADMIN'],
  admin_create_user: ['ADMIN'],
  admin_update_user_status: ['ADMIN'],
  admin_query_audit_logs: ['ADMIN'],
  admin_export_audit_logs: ['ADMIN'],
  admin_export_anonymised_data: ['ADMIN'],
  admin_list_models: ['ADMIN', 'IO'],
  admin_register_model: ['ADMIN'],
  llm_get_config: ['IO', 'ADMIN'],
  llm_update_config: ['IO', 'ADMIN'],
  llm_ollama_status: ['IO', 'ADMIN'],
  llm_ollama_start: ['IO', 'ADMIN'],
  llm_ollama_pull: ['IO', 'ADMIN'],
  llm_test_connection: ['IO', 'ADMIN'],
  app_check_update: ['IO', 'ADMIN'],
  app_download_and_install_update: ['IO', 'ADMIN'],
  app_install_offline_update: ['IO', 'ADMIN'],
  app_open_external_url: ['IO', 'ADMIN'],
  app_open_local_path: ['IO', 'ADMIN'],
};

function makeError(code: ErrorCode, message: string, messageTa?: string, field?: string): AppError {
  return { code, message, messageTa, field };
}

function stripPassword(user: MockUserRecord): UserAccount {
  const { passwordPlain: _pw, ...account } = user;
  void _pw;
  return { ...account };
}

function extractLocalHour(iso: string): number {
  const match = /T(\d{2}):/.exec(iso);
  if (match) {
    return Number(match[1]);
  }
  return new Date(iso).getHours();
}

function extractPlaceholders(body: string): string[] {
  const found = new Set<string>();
  const regex = /\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g;
  let match: RegExpExecArray | null = regex.exec(body);
  while (match !== null) {
    found.add(match[1]);
    match = regex.exec(body);
  }
  return Array.from(found);
}

function detectLanguage(text: string): SupportedLanguage {
  const hasTamil = /[\u0B80-\u0BFF]/.test(text);
  const hasLatin = /[A-Za-z]/.test(text);
  if (hasTamil && hasLatin) return 'ta-en';
  if (hasTamil) return 'ta';
  return 'en';
}

export class MockThadayamBackend {
  private state: MockSeedState;
  private sessions = new Map<string, ActiveSession>();
  private clockOffsetMs = 0;
  private idSeq = 1000;
  private clockListeners = new Set<() => void>();
  private llmRuntime: {
    provider: LlmProviderKind;
    ollamaEndpointUrl: string;
    ollamaModel: string;
    ollamaModelsDir: string;
    defaultOllamaModelsDir: string;
    ollamaBinaryPath: string | null;
    ollamaAutoStart: boolean;
    ollamaNumCtx: number;
    ollamaDisableThinking: boolean;
    ollamaServerRunning: boolean;
    installedOllamaModels: OllamaModelInfo[];
    geminiModel: string;
    geminiCloudOptIn: boolean;
    geminiApiKey: string | null;
  };

  private createDefaultLlmRuntime() {
    return {
      provider: 'MOCK' as LlmProviderKind,
      ollamaEndpointUrl: 'http://127.0.0.1:11434',
      ollamaModel: 'qwen3.5:4b',
      ollamaModelsDir: 'D:\\OLLAMA\\models',
      defaultOllamaModelsDir: 'D:\\ThadayamDesk\\runtime-data\\desktop\\ollama-models',
      ollamaBinaryPath: 'C:\\Users\\jinsu\\AppData\\Local\\Programs\\Ollama\\ollama.exe',
      ollamaAutoStart: true,
      ollamaNumCtx: 8192,
      ollamaDisableThinking: true,
      ollamaServerRunning: true,
      installedOllamaModels: [
        {
          name: 'qwen3.5:4b',
          sizeBytes: 3_389_971_840,
          digest: '81fb60c7daa80fc1123380b98970b320ae233409f0f71a72ed7b9b0d62f40490',
          modifiedAt: '2026-12-01T10:00:00Z',
          parameterSize: '4B',
          quantizationLevel: 'Q4_K_M',
        },
        {
          name: 'qwen3.5:9b',
          sizeBytes: 6_594_462_816,
          digest: 'dec52a44569a2a25341c4e4d3fee25846eed4f6f0b936278e3a3c900bb99d37c',
          modifiedAt: '2026-12-01T10:05:00Z',
          parameterSize: '9B',
          quantizationLevel: 'Q4_K_M',
        },
        {
          name: 'gemma4:e2b',
          sizeBytes: 7_162_394_016,
          digest: '4e30e2665218745ef463f722c0bf86be0cab6ee676320f1cfadf91e989107448',
          modifiedAt: '2026-12-01T10:10:00Z',
          parameterSize: 'E2B',
          quantizationLevel: 'Q4_K_M',
        },
      ],
      geminiModel: 'gemini-3.8-flash',
      geminiCloudOptIn: false,
      geminiApiKey: null,
    };
  }

  private toLlmRuntimeView(): LlmRuntimeConfigView {
    const r = this.llmRuntime;
    const configured = Boolean(r.geminiApiKey && r.geminiApiKey.trim().length > 0);
    const hint =
      configured && r.geminiApiKey
        ? r.geminiApiKey.length > 8
          ? `${r.geminiApiKey.slice(0, 4)}••••${r.geminiApiKey.slice(-4)}`
          : '••••••••'
        : null;
    const activeModelLabel =
      r.provider === 'OLLAMA'
        ? `${r.ollamaModel} (local)`
        : r.provider === 'GEMINI'
          ? `${r.geminiModel} (cloud)`
          : 'mock-deterministic v1.0.0';
    return {
      provider: r.provider,
      ollamaEndpointUrl: r.ollamaEndpointUrl,
      ollamaModel: r.ollamaModel,
      ollamaModelsDir: r.ollamaModelsDir,
      defaultOllamaModelsDir: r.defaultOllamaModelsDir,
      ollamaBinaryPath: r.ollamaBinaryPath,
      ollamaAutoStart: r.ollamaAutoStart,
      ollamaNumCtx: r.ollamaNumCtx,
      ollamaDisableThinking: r.ollamaDisableThinking,
      geminiModel: r.geminiModel,
      geminiCloudOptIn: r.geminiCloudOptIn,
      geminiApiKeyConfigured: configured,
      geminiApiKeyHint: hint,
      activeModelLabel,
      isOfflineMode: r.provider !== 'GEMINI',
    };
  }

  constructor() {
    this.state = createInitialMockSeed();
    this.llmRuntime = this.createDefaultLlmRuntime();
  }

  reset(): void {
    this.state = createInitialMockSeed();
    this.llmRuntime = this.createDefaultLlmRuntime();
    this.sessions.clear();
    this.clockOffsetMs = 0;
    this.idSeq = 1000;
    this.notifyClockListeners();
  }

  getClockOffsetMs(): number {
    return this.clockOffsetMs;
  }

  nowMs(): number {
    return Date.now() + this.clockOffsetMs;
  }

  nowIso(): string {
    return new Date(this.nowMs()).toISOString();
  }

  advanceInactivityMs(ms: number): void {
    this.clockOffsetMs += ms;
    for (const session of this.sessions.values()) {
      const elapsedMs = this.nowMs() - session.lastActivityMs;
      if (!session.isLocked && elapsedMs >= session.inactivityTimeoutMins * 60_000) {
        session.isLocked = true;
        const user = this.state.users.find((u) => u.id === session.userId);
        this.appendAudit('LOCK', user ?? null, null, null, null, {
          reason: 'inactivity_timeout',
          timeoutMins: session.inactivityTimeoutMins,
        });
      }
    }
    this.notifyClockListeners();
  }

  subscribeClock(listener: () => void): () => void {
    this.clockListeners.add(listener);
    return () => {
      this.clockListeners.delete(listener);
    };
  }

  private notifyClockListeners(): void {
    for (const listener of this.clockListeners) {
      listener();
    }
  }

  private nextId(prefix: string): string {
    this.idSeq += 1;
    return `${prefix}-${this.idSeq}`;
  }

  private appendAudit(
    eventType: AuditEventType,
    user: MockUserRecord | null,
    caseId: string | null,
    sourceFileRef: string | null,
    modelVersion: string | null,
    details: Record<string, unknown>,
  ): AuditEventRecord {
    const prev = this.state.auditLogs[this.state.auditLogs.length - 1];
    const prevHash = prev ? prev.entryHash : '0'.repeat(64);
    const id = prev ? prev.id + 1 : 1;
    const eventId = this.nextId('aud');
    const createdAt = this.nowIso();
    const username = user ? user.username : 'anonymous';
    const entryHash = computeAuditHash(
      prevHash,
      eventId,
      eventType,
      username,
      WORKSTATION_NAME,
      caseId,
      sourceFileRef,
      modelVersion,
      details,
      createdAt,
    );
    const record: AuditEventRecord = {
      id,
      eventId,
      eventType,
      userId: user ? user.id : null,
      username,
      userRole: user ? user.role : null,
      computerName: WORKSTATION_NAME,
      caseId,
      sourceFileRef,
      modelVersion,
      details,
      prevEntryHash: prevHash,
      entryHash,
      createdAt,
    };
    this.state.auditLogs.push(record);
    return record;
  }

  private verifyAuditChain(): boolean {
    let expectedPrev = '0'.repeat(64);
    for (const entry of this.state.auditLogs) {
      if (entry.prevEntryHash !== expectedPrev) return false;
      const recomputed = computeAuditHash(
        entry.prevEntryHash,
        entry.eventId,
        entry.eventType,
        entry.username,
        entry.computerName,
        entry.caseId,
        entry.sourceFileRef,
        entry.modelVersion,
        entry.details,
        entry.createdAt,
      );
      if (recomputed !== entry.entryHash) return false;
      expectedPrev = entry.entryHash;
    }
    return true;
  }

  private toSessionInfo(session: ActiveSession, user: MockUserRecord): SessionInfo {
    return {
      sessionToken: session.token,
      user: stripPassword(user),
      isLocked: session.isLocked,
      inactivityTimeoutMins: session.inactivityTimeoutMins,
      lastActivityAt: new Date(session.lastActivityMs).toISOString(),
      expiresAt: new Date(session.expiresAtMs).toISOString(),
    };
  }

  private requireAuth(
    sessionToken: string,
    command: IpcCommandName,
    options?: { allowLocked?: boolean; caseId?: string | null },
  ): { session: ActiveSession; user: MockUserRecord } {
    const session = this.sessions.get(sessionToken);
    if (!session) {
      throw makeError(
        'AUTH_UNAUTHENTICATED',
        'Session is invalid or signed out. Please sign in again.',
        'அமர்வு செல்லுபடியாகவில்லை. மீண்டும் உள்நுழையவும்.',
      );
    }
    const user = this.state.users.find((u) => u.id === session.userId);
    if (!user || !user.isActive) {
      this.sessions.delete(sessionToken);
      throw makeError(
        'AUTH_UNAUTHENTICATED',
        'User account is disabled or no longer exists.',
        'பயனர் கணக்கு முடக்கப்பட்டுள்ளது.',
      );
    }

    const now = this.nowMs();
    if (now >= session.expiresAtMs) {
      this.sessions.delete(sessionToken);
      throw makeError(
        'AUTH_SESSION_EXPIRED',
        'Session expired. Please authenticate again.',
        'அமர்வு காலாவதியானது. மீண்டும் உள்நுழையவும்.',
      );
    }

    const elapsedMs = now - session.lastActivityMs;
    if (!session.isLocked && elapsedMs >= session.inactivityTimeoutMins * 60_000) {
      session.isLocked = true;
      this.appendAudit('LOCK', user, options?.caseId ?? null, null, null, {
        reason: 'inactivity_timeout',
        timeoutMins: session.inactivityTimeoutMins,
      });
    }

    if (session.isLocked && !options?.allowLocked) {
      throw makeError(
        'AUTH_SESSION_LOCKED',
        'Session is locked due to inactivity. Re-enter password to unlock.',
        'செயலற்ற நிலை காரணமாக அமர்வு பூட்டப்பட்டுள்ளது. திறக்க கடவுச்சொல்லை உள்ளிடவும்.',
      );
    }

    const allowedRoles = COMMAND_ROLES[command];
    if (!allowedRoles.includes(user.role)) {
      this.appendAudit('AUTH_DENIED', user, options?.caseId ?? null, null, null, {
        command,
        userRole: user.role,
        requiredRoles: allowedRoles,
        reason: 'Backend RBAC denied access (FR-1.3)',
      });
      throw makeError(
        'AUTH_FORBIDDEN_ROLE',
        `Access denied: role ${user.role} is prohibited from invoking ${command} (FR-1.3).`,
        `அணுகல் மறுக்கப்பட்டது: ${user.role} பங்கு ${command} செயலை இயக்க அனுமதியில்லை (FR-1.3).`,
      );
    }

    if (!session.isLocked) {
      session.lastActivityMs = now;
    }

    return { session, user };
  }

  private getActiveModel(): ModelReleaseInfo {
    return this.state.models.find((m) => m.isActive) ?? this.state.models[0];
  }

  private findCaseOrThrow(caseId: string): CaseSummary {
    const found = this.state.cases.find((c) => c.id === caseId);
    if (!found) {
      throw makeError('NOT_FOUND', `Case ${caseId} not found.`, `வழக்கு ${caseId} காணப்படவில்லை.`);
    }
    return found;
  }

  private buildCitationForCdr(
    rec: (typeof this.state.cdrRecords)[number],
    isCrossCase = false,
  ): SourceCitation {
    const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
    const caseObj = this.state.cases.find((c) => c.id === rec.caseId);
    return {
      citationId: `cit-cdr-${rec.id}`,
      caseId: rec.caseId,
      crimeNumber: caseObj?.crimeNumber ?? rec.caseId,
      evidenceFileId: rec.evidenceFileId,
      fileName: rec.fileName,
      sha256Hash: file?.sha256Hash ?? sha256Hex(rec.fileName),
      recordType: 'CDR',
      recordTable: 'cdr_records',
      recordId: rec.id,
      location: `Row ${rec.sourceRowNumber}`,
      snippet: `${rec.callingNumber} → ${rec.calledNumber} | ${rec.callTimestamp.slice(11, 19)} | ${rec.callType} | ${rec.durationSeconds}s`,
      isCrossCase,
    };
  }

  private buildCitationForIpdr(
    rec: (typeof this.state.ipdrRecords)[number],
    isCrossCase = false,
  ): SourceCitation {
    const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
    const caseObj = this.state.cases.find((c) => c.id === rec.caseId);
    return {
      citationId: `cit-ipdr-${rec.id}`,
      caseId: rec.caseId,
      crimeNumber: caseObj?.crimeNumber ?? rec.caseId,
      evidenceFileId: rec.evidenceFileId,
      fileName: rec.fileName,
      sha256Hash: file?.sha256Hash ?? sha256Hex(rec.fileName),
      recordType: 'IPDR',
      recordTable: 'ipdr_records',
      recordId: rec.id,
      location: `Row ${rec.sourceRowNumber}`,
      snippet: `${rec.subscriberNumber ?? 'Unknown'} | Public IP ${rec.publicIp ?? rec.sourceIp}:${rec.publicPort ?? rec.sourcePort ?? 0} (${rec.natType ?? 'NAT'})`,
      isCrossCase,
    };
  }

  private buildCitationForCaf(
    rec: (typeof this.state.cafRecords)[number],
    isCrossCase = false,
  ): SourceCitation {
    const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
    const caseObj = this.state.cases.find((c) => c.id === rec.caseId);
    return {
      citationId: `cit-caf-${rec.id}`,
      caseId: rec.caseId,
      crimeNumber: caseObj?.crimeNumber ?? rec.caseId,
      evidenceFileId: rec.evidenceFileId,
      fileName: rec.fileName,
      sha256Hash: file?.sha256Hash ?? sha256Hex(rec.fileName),
      recordType: 'CAF',
      recordTable: 'caf_records',
      recordId: rec.id,
      location: rec.sourceRowOrPage,
      snippet: `${rec.phoneNumber} | ${rec.subscriberName ?? 'Unknown'} | ${rec.operator ?? 'Telecom'}`,
      isCrossCase,
    };
  }

  private buildCitationForBank(rec: BankTransactionRecord, isCrossCase = false): SourceCitation {
    const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
    const caseObj = this.state.cases.find((c) => c.id === rec.caseId);
    const amt =
      rec.creditAmount !== null
        ? `CR ₹${rec.creditAmount.toLocaleString('en-IN')}`
        : `DR ₹${(rec.debitAmount ?? 0).toLocaleString('en-IN')}`;
    return {
      citationId: `cit-bank-${rec.id}`,
      caseId: rec.caseId,
      crimeNumber: caseObj?.crimeNumber ?? rec.caseId,
      evidenceFileId: rec.evidenceFileId,
      fileName: rec.fileName,
      sha256Hash: file?.sha256Hash ?? sha256Hex(rec.fileName),
      recordType: 'BANK_STATEMENT',
      recordTable: 'bank_transactions',
      recordId: rec.id,
      location: rec.sourceRowOrPage,
      snippet: `${rec.mode ?? 'TXN'} ${amt} | A/C ${rec.accountNumber ?? 'N/A'} | ${rec.txnDate.slice(0, 16).replace('T', ' ')}`,
      isCrossCase,
    };
  }

  private computeCrossCaseLinks(caseId: string): CrossCaseMatch[] {
    const activeCase = this.findCaseOrThrow(caseId);
    const matches: CrossCaseMatch[] = [];
    const seen = new Set<string>();

    const activeCdrs = this.state.cdrRecords.filter((r) => r.caseId === caseId);
    const otherCdrs = this.state.cdrRecords.filter((r) => r.caseId !== caseId);
    for (const src of activeCdrs) {
      for (const dst of otherCdrs) {
        const dstCase = this.state.cases.find((c) => c.id === dst.caseId);
        if (!dstCase) continue;
        if (src.callingNumber === dst.callingNumber) {
          const key = `PHONE:${src.callingNumber}:${dst.caseId}`;
          if (!seen.has(key)) {
            seen.add(key);
            matches.push({
              indicatorType: 'PHONE',
              normalizedValue: src.callingNumber,
              sourceCaseId: caseId,
              sourceCrimeNumber: activeCase.crimeNumber,
              sourceCitation: this.buildCitationForCdr(src, false),
              matchedCaseId: dst.caseId,
              matchedCrimeNumber: dstCase.crimeNumber,
              matchedCitation: this.buildCitationForCdr(dst, true),
            });
          }
        }
        if (src.imei && dst.imei && src.imei === dst.imei) {
          const key = `IMEI:${src.imei}:${dst.caseId}`;
          if (!seen.has(key)) {
            seen.add(key);
            matches.push({
              indicatorType: 'IMEI',
              normalizedValue: src.imei,
              sourceCaseId: caseId,
              sourceCrimeNumber: activeCase.crimeNumber,
              sourceCitation: this.buildCitationForCdr(src, false),
              matchedCaseId: dst.caseId,
              matchedCrimeNumber: dstCase.crimeNumber,
              matchedCitation: this.buildCitationForCdr(dst, true),
            });
          }
        }
      }
    }

    const activeIpdrs = this.state.ipdrRecords.filter((r) => r.caseId === caseId);
    const otherIpdrs = this.state.ipdrRecords.filter((r) => r.caseId !== caseId);
    for (const src of activeIpdrs) {
      for (const dst of otherIpdrs) {
        const dstCase = this.state.cases.find((c) => c.id === dst.caseId);
        if (!dstCase) continue;
        if (src.publicIp && dst.publicIp && src.publicIp === dst.publicIp) {
          const key = `IP:${src.publicIp}:${dst.caseId}`;
          if (!seen.has(key)) {
            seen.add(key);
            matches.push({
              indicatorType: 'IP',
              normalizedValue: src.publicIp,
              sourceCaseId: caseId,
              sourceCrimeNumber: activeCase.crimeNumber,
              sourceCitation: this.buildCitationForIpdr(src, false),
              matchedCaseId: dst.caseId,
              matchedCrimeNumber: dstCase.crimeNumber,
              matchedCitation: this.buildCitationForIpdr(dst, true),
            });
          }
        }
      }
    }

    const activeBanks = this.state.bankRecords.filter((r) => r.caseId === caseId);
    const otherBanks = this.state.bankRecords.filter((r) => r.caseId !== caseId);
    for (const src of activeBanks) {
      for (const dst of otherBanks) {
        const dstCase = this.state.cases.find((c) => c.id === dst.caseId);
        if (!dstCase) continue;
        if (src.accountNumber && dst.accountNumber && src.accountNumber === dst.accountNumber) {
          const key = `BANK:${src.accountNumber}:${dst.caseId}`;
          if (!seen.has(key)) {
            seen.add(key);
            matches.push({
              indicatorType: 'BANK_ACCOUNT',
              normalizedValue: src.accountNumber,
              sourceCaseId: caseId,
              sourceCrimeNumber: activeCase.crimeNumber,
              sourceCitation: this.buildCitationForBank(src, false),
              matchedCaseId: dst.caseId,
              matchedCrimeNumber: dstCase.crimeNumber,
              matchedCitation: this.buildCitationForBank(dst, true),
            });
          }
        }
      }
    }

    const activeCafs = this.state.cafRecords.filter((r) => r.caseId === caseId);
    const otherCafs = this.state.cafRecords.filter((r) => r.caseId !== caseId);
    for (const src of activeCafs) {
      for (const dst of otherCafs) {
        const dstCase = this.state.cases.find((c) => c.id === dst.caseId);
        if (!dstCase) continue;
        if (
          src.subscriberName &&
          dst.subscriberName &&
          src.subscriberName.toLowerCase() === dst.subscriberName.toLowerCase()
        ) {
          const key = `NAME:${src.subscriberName.toLowerCase()}:${dst.caseId}`;
          if (!seen.has(key)) {
            seen.add(key);
            matches.push({
              indicatorType: 'NAME',
              normalizedValue: src.subscriberName,
              sourceCaseId: caseId,
              sourceCrimeNumber: activeCase.crimeNumber,
              sourceCitation: this.buildCitationForCaf(src, false),
              matchedCaseId: dst.caseId,
              matchedCrimeNumber: dstCase.crimeNumber,
              matchedCitation: this.buildCitationForCaf(dst, true),
            });
          }
        }
      }
    }

    return matches;
  }

  private computePatterns(caseId: string, windowMins = 30): PatternIndicator[] {
    const cdrs = this.state.cdrRecords.filter((r) => r.caseId === caseId);
    const ipdrs = this.state.ipdrRecords.filter((r) => r.caseId === caseId);
    const banks = this.state.bankRecords.filter((r) => r.caseId === caseId);
    const disclaimer = 'Indicator for IO verification — not a conclusion of guilt.';
    const indicators: PatternIndicator[] = [];

    const nightCalls = cdrs.filter((r) => {
      const hr = extractLocalHour(r.callTimestamp);
      return hr >= 2 && hr < 4;
    });
    if (nightCalls.length > 0) {
      indicators.push({
        id: `pat-night-${caseId}`,
        category: 'NIGHT_ACTIVITY',
        severity: 'HIGH',
        title: `Late-Night Call Cluster (${nightCalls.length} events, 02:00–04:00 IST)`,
        titleTa: `இரவு நேர அழைப்பு தொகுப்பு (${nightCalls.length} அழைப்புகள், 02:00–04:00)`,
        description: `${nightCalls.length} telecom events involving ${nightCalls[0].callingNumber} occurred between 02:00 and 04:00 IST.`,
        descriptionTa: `${nightCalls[0].callingNumber} எண்ணில் 02:00 முதல் 04:00 மணிக்குள் ${nightCalls.length} அழைப்புகள் பதிவாகியுள்ளன.`,
        disclaimer,
        citations: nightCalls.slice(0, 3).map((r) => this.buildCitationForCdr(r)),
      });
    }

    const cfCalls = cdrs.filter((r) => r.callType === 'CF');
    if (cfCalls.length > 0) {
      indicators.push({
        id: `pat-cf-${caseId}`,
        category: 'CALL_FORWARDING',
        severity: 'MEDIUM',
        title: `Call Forwarding Activity (${cfCalls.length} CF hops)`,
        titleTa: `அழைப்பு திசைதிருப்பல் செயல்பாடு (${cfCalls.length} CF பதிவுகள்)`,
        description: `Call-forwarding events routed from ${cfCalls[0].callingNumber} to ${cfCalls[0].calledNumber}.`,
        descriptionTa: `${cfCalls[0].callingNumber} இலிருந்து ${cfCalls[0].calledNumber} க்கு அழைப்பு திசைதிருப்பல்கள் கண்டறியப்பட்டன.`,
        disclaimer,
        citations: cfCalls.map((r) => this.buildCitationForCdr(r)),
      });
    }

    // Activity spike on a single calendar day
    const byDate = new Map<string, typeof cdrs>();
    for (const r of cdrs) {
      const day = r.callTimestamp.slice(0, 10);
      const list = byDate.get(day) ?? [];
      list.push(r);
      byDate.set(day, list);
    }
    for (const [day, rows] of byDate.entries()) {
      if (rows.length >= 5) {
        indicators.push({
          id: `pat-spike-${caseId}-${day}`,
          category: 'ACTIVITY_SPIKE',
          severity: 'MEDIUM',
          title: `Single-Day Call Activity Spike (${rows.length} events on ${day})`,
          titleTa: `ஒரே நாள் அழைப்பு உயர்வு (${day} அன்று ${rows.length} நிகழ்வுகள்)`,
          description: `Concentrated burst of ${rows.length} calls on ${day}, exceeding baseline daily volume.`,
          descriptionTa: `${day} அன்று ${rows.length} அழைப்புகள் வழக்கத்தை விட அதிகமாகப் பதிவாகியுள்ளன.`,
          disclaimer,
          citations: rows.slice(0, 2).map((r) => this.buildCitationForCdr(r)),
        });
      }
    }

    // Call-bank temporal correlation
    const correlatedPairs: Array<{
      cdr: (typeof cdrs)[number];
      bank: BankTransactionRecord;
      diffMins: number;
    }> = [];
    for (const cdr of cdrs) {
      const cdrMs = new Date(cdr.callTimestamp).getTime();
      for (const bank of banks) {
        const bankMs = new Date(bank.txnDate).getTime();
        const diffMins = Math.round((bankMs - cdrMs) / 60_000);
        if (diffMins >= 0 && diffMins <= windowMins) {
          correlatedPairs.push({ cdr, bank, diffMins });
        }
      }
    }
    if (correlatedPairs.length > 0) {
      const first = correlatedPairs[0];
      indicators.push({
        id: `pat-call-bank-${caseId}`,
        category: 'CALL_BANK_CORRELATION',
        severity: 'HIGH',
        title: `Call-to-Bank Window Match (${correlatedPairs.length} pairs within ${windowMins}m)`,
        titleTa: `அழைப்பு–வங்கி நேர ஒத்திசைவு (${windowMins} நிமிடத்திற்குள் ${correlatedPairs.length} இணைப்புகள்)`,
        description: `Bank transaction (${first.bank.mode ?? 'TXN'}) followed call on ${first.cdr.callingNumber} within ${first.diffMins} minutes.`,
        descriptionTa: `${first.cdr.callingNumber} அழைப்பைத் தொடர்ந்து ${first.diffMins} நிமிடங்களில் வங்கிப் பரிவர்த்தனை நடைபெற்றுள்ளது.`,
        disclaimer,
        citations: [this.buildCitationForCdr(first.cdr), this.buildCitationForBank(first.bank)],
      });
    }

    // Rapid credit-then-debit
    for (let i = 0; i < banks.length; i += 1) {
      const cr = banks[i];
      if (!cr.creditAmount) continue;
      for (let j = 0; j < banks.length; j += 1) {
        const dr = banks[j];
        if (!dr.debitAmount) continue;
        const diffMins = Math.round(
          (new Date(dr.txnDate).getTime() - new Date(cr.txnDate).getTime()) / 60_000,
        );
        if (diffMins > 0 && diffMins <= 20 && dr.debitAmount >= cr.creditAmount * 0.85) {
          indicators.push({
            id: `pat-rapid-${cr.id}-${dr.id}`,
            category: 'RAPID_CREDIT_DEBIT',
            severity: 'HIGH',
            title: `Rapid Credit-Then-Debit Sequence (${diffMins}m gap, ₹${cr.creditAmount.toLocaleString('en-IN')} → ₹${dr.debitAmount.toLocaleString('en-IN')})`,
            titleTa: `விரைவு வரவு–செலவு பரிவர்த்தனை (${diffMins} நிமிட இடைவெளி)`,
            description: `Credit of ₹${cr.creditAmount.toLocaleString('en-IN')} was immediately layered out via ₹${dr.debitAmount.toLocaleString('en-IN')} debit in ${diffMins} minutes.`,
            descriptionTa: `₹${cr.creditAmount.toLocaleString('en-IN')} வரவு வைக்கப்பட்ட ${diffMins} நிமிடங்களில் ₹${dr.debitAmount.toLocaleString('en-IN')} வெளியேற்றப்பட்டது.`,
            disclaimer,
            citations: [this.buildCitationForBank(cr), this.buildCitationForBank(dr)],
          });
          break;
        }
      }
    }

    // Round amount transfer
    const roundTxns = banks.filter((b) => {
      const amt = b.creditAmount ?? b.debitAmount ?? 0;
      return amt >= 50_000 && amt % 50_000 === 0;
    });
    if (roundTxns.length > 0) {
      indicators.push({
        id: `pat-round-${caseId}`,
        category: 'ROUND_AMOUNT_TRANSFER',
        severity: 'INFO',
        title: `Round-Amount High-Value Transfers (${roundTxns.length} × ₹50,000+ multiples)`,
        titleTa: `முழுத் தொகை பரிவர்த்தனைகள் (${roundTxns.length} × ₹50,000+ மடங்குகள்)`,
        description: `${roundTxns.length} exact round-amount transfers (₹50,000 / ₹1,00,000) flagged for mule-layering review.`,
        descriptionTa: `${roundTxns.length} முழுத் தொகை பரிவர்த்தனைகள் (₹50,000 / ₹1,00,000) ஆய்வுக்கு குறிக்கப்பட்டுள்ளன.`,
        disclaimer,
        citations: roundTxns.slice(0, 2).map((b) => this.buildCitationForBank(b)),
      });
    }

    // IPDR cross-match
    if (ipdrs.length > 0 && cdrs.length > 0) {
      const matchedIpdr = ipdrs.find((ip) =>
        cdrs.some((c) => c.callingNumber === ip.subscriberNumber && c.imei === ip.imei),
      );
      if (matchedIpdr) {
        indicators.push({
          id: `pat-ipdr-${caseId}`,
          category: 'IPDR_CROSS_MATCH',
          severity: 'MEDIUM',
          title: `CDR–IPDR CGNAT Session Match (${matchedIpdr.publicIp ?? matchedIpdr.sourceIp})`,
          titleTa: `CDR–IPDR CGNAT அமர்வு பொருத்தம் (${matchedIpdr.publicIp ?? matchedIpdr.sourceIp})`,
          description: `Active CGNAT data session on IMEI ${matchedIpdr.imei ?? 'N/A'} overlapped with late-night voice activity.`,
          descriptionTa: `IMEI ${matchedIpdr.imei ?? 'N/A'} சாதனத்தின் CGNAT தரவு அமர்வு இரவு அழைப்பு நேரத்துடன் ஒத்துப்போகிறது.`,
          disclaimer,
          citations: [this.buildCitationForIpdr(matchedIpdr)],
        });
      }
    }

    return indicators;
  }

  private buildSuspectProfile(caseId: string, phoneNumberRaw: string): SuspectNumberProfile {
    const phone = phoneNumberRaw.replace(/\D/g, '').slice(-10) || phoneNumberRaw.trim();
    const cdrs = this.state.cdrRecords.filter(
      (r) => r.caseId === caseId && (r.callingNumber === phone || r.calledNumber === phone),
    );
    const ipdrs = this.state.ipdrRecords.filter(
      (r) => r.caseId === caseId && r.subscriberNumber === phone,
    );
    const cafs = this.state.cafRecords.filter(
      (r) => r.caseId === caseId && r.phoneNumber === phone,
    );
    const banks = this.state.bankRecords.filter(
      (r) => r.caseId === caseId && r.narration.includes(phone),
    );

    const contactMap = new Map<
      string,
      {
        totalCalls: number;
        incomingCalls: number;
        outgoingCalls: number;
        totalDurationSeconds: number;
        firstContactAt: string;
        lastContactAt: string;
        citations: SourceCitation[];
      }
    >();

    let totalDurationSeconds = 0;
    for (const r of cdrs) {
      totalDurationSeconds += r.durationSeconds;
      const other = r.callingNumber === phone ? r.calledNumber : r.callingNumber;
      const existing = contactMap.get(other) ?? {
        totalCalls: 0,
        incomingCalls: 0,
        outgoingCalls: 0,
        totalDurationSeconds: 0,
        firstContactAt: r.callTimestamp,
        lastContactAt: r.callTimestamp,
        citations: [],
      };
      existing.totalCalls += 1;
      if (r.calledNumber === phone) existing.incomingCalls += 1;
      else existing.outgoingCalls += 1;
      existing.totalDurationSeconds += r.durationSeconds;
      if (r.callTimestamp < existing.firstContactAt) existing.firstContactAt = r.callTimestamp;
      if (r.callTimestamp > existing.lastContactAt) existing.lastContactAt = r.callTimestamp;
      if (existing.citations.length < 3) existing.citations.push(this.buildCitationForCdr(r));
      contactMap.set(other, existing);
    }

    const topContacts: TopContactStat[] = Array.from(contactMap.entries())
      .map(([phoneNumber, stat]) => ({ phoneNumber, ...stat }))
      .sort((a, b) => b.totalCalls - a.totalCalls);

    const repeatContacts = topContacts.filter((c) => c.totalCalls > 1).length;
    const crossCaseMatches = this.computeCrossCaseLinks(caseId).filter(
      (m) => m.normalizedValue === phone || m.indicatorType === 'IMEI' || m.indicatorType === 'IP',
    );
    const indicators = this.computePatterns(caseId);

    return {
      phoneNumber: phone,
      totalCdrCount: cdrs.length,
      totalIpdrCount: ipdrs.length,
      totalDurationSeconds,
      uniqueContacts: topContacts.length,
      repeatContacts,
      cafRecords: cafs,
      topContacts,
      linkedBankTransactions: banks,
      indicators,
      crossCaseMatches,
    };
  }

  private generateChatReply(
    caseObj: CaseSummary,
    userMessage: string,
    preferredLanguage?: SupportedLanguage,
  ): ChatMessageItem {
    const detectedLang = detectLanguage(userMessage);
    const lang: SupportedLanguage =
      detectedLang !== 'en' ? detectedLang : (preferredLanguage ?? 'en');
    const isTamil = lang === 'ta' || lang === 'ta-en';
    const lower = userMessage.toLowerCase();
    const activeModel = this.getActiveModel();
    const cdrs = this.state.cdrRecords.filter((r) => r.caseId === caseObj.id);
    const ipdrs = this.state.ipdrRecords.filter((r) => r.caseId === caseObj.id);
    const cafs = this.state.cafRecords.filter((r) => r.caseId === caseObj.id);
    const banks = this.state.bankRecords.filter((r) => r.caseId === caseObj.id);
    const files = this.state.evidenceFiles.filter((f) => f.caseId === caseObj.id);
    const crossLinks = this.computeCrossCaseLinks(caseObj.id);
    const history = this.state.chatByCase[caseObj.id] ?? [];

    const makeReply = (partial: {
      content: string;
      citations: SourceCitation[];
      toolCalls: ChatMessageItem['toolCalls'];
      isLegalAdvisory?: boolean;
      isRefusal?: boolean;
    }): ChatMessageItem => ({
      id: this.nextId('chat'),
      caseId: caseObj.id,
      role: 'ASSISTANT',
      language: lang,
      content: partial.content,
      citations: partial.citations,
      toolCalls: partial.toolCalls,
      isLegalAdvisory: partial.isLegalAdvisory ?? false,
      isRefusal: partial.isRefusal ?? false,
      isOcrSourced: false,
      ocrConfidence: null,
      modelName: activeModel.modelName,
      modelVersion: activeModel.version,
      createdAt: this.nowIso(),
    });

    // Empty case refusal (strictly never fabricates!)
    if (cdrs.length === 0 && ipdrs.length === 0 && cafs.length === 0 && banks.length === 0) {
      return makeReply({
        content: isTamil
          ? `${caseObj.crimeNumber} வழக்கில் பகுப்பாய்வு செய்யப்பட்ட ஆதாரப் பதிவுகள் இன்னும் இல்லை. முதலில் ஆதாரக் கோப்புகளைத் தேர்ந்தெடுத்து பாகுபடுத்தவும் (Parse).`
          : `No parsed evidence records exist yet for ${caseObj.crimeNumber}. ThadayamDesk cannot answer without verified case records — please parse files in Evidence Intake first.`,
        citations: [],
        toolCalls: [
          {
            toolName: 'get_case_summary',
            arguments: { caseId: caseObj.id },
            resultRowCount: 0,
            executionMs: 4,
          },
        ],
        isRefusal: true,
      });
    }

    // 1. Check explicit legal provisions request (FR-10.1 / FR-10.2 — ONLY when explicitly asked!)
    const asksLegal =
      /\b(legal|ipc|bns|bnss|it act|section|sections|statute|provision|provisions|law)\b|சட்ட|பிரிவு/i.test(
        userMessage,
      );
    if (asksLegal) {
      const topCdr = cdrs[0];
      const topBank = banks[0];
      const cites: SourceCitation[] = [];
      if (topCdr) cites.push(this.buildCitationForCdr(topCdr));
      if (topBank) cites.push(this.buildCitationForBank(topBank));
      const content = isTamil
        ? `${MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA}\n(${MANDATORY_LEGAL_ADVISORY_DISCLAIMER})\n\n${caseObj.crimeNumber} ஆதாரங்களின் அடிப்படையில் பரிசீலிக்கக்கூடிய சட்டப் பிரிவுகள்:\n• தகவல் தொழில்நுட்பச் சட்டம் பிரிவு 66C & 66D — கணினி மூலம் ஆள்மாறாட்டம் மற்றும் மோசடி (UPI/IMPS பரிவர்த்தனைகள் மற்றும் CGNAT IPDR ஆதாரங்கள்).\n• BNS பிரிவு 318(4) — ஏமாற்றுதல் மற்றும் சொத்து ஒப்படைப்பு (ரூ. 50,000 & ரூ. 1,00,000 வரவுகள்).\n• BNSS பிரிவு 94 — தொலைத்தொடர்பு மற்றும் வங்கி நிறுவனங்களிடம் சான்றளிக்கப்பட்ட பதிவுகள் கோரும் நோட்டீஸ்.`
        : `${MANDATORY_LEGAL_ADVISORY_DISCLAIMER}\n\nCase-Grounded Legal Provisions for Legal Cell Verification (${caseObj.crimeNumber}):\n• Information Technology Act, 2000 — Sections 66C & 66D (cheating by personation using computer resource, grounded in CGNAT IPDR & UPI mule layering records).\n• Bharatiya Nyaya Sanhita (BNS), 2023 — Section 318(4) (cheating and dishonestly inducing delivery of property, grounded in ₹50,000 & ₹1,00,000 complainant credits).\n• Bharatiya Nagarik Suraksha Sanhita (BNSS), 2023 — Section 94 (statutory requisition for certified telecom CDR/IPDR/CAF and bank KYC extracts).`;
      return makeReply({
        content,
        citations: cites,
        toolCalls: [
          {
            toolName: 'get_case_summary',
            arguments: { caseId: caseObj.id, includeLegalContext: true },
            resultRowCount: cites.length,
            executionMs: 16,
          },
        ],
        isLegalAdvisory: true,
      });
    }

    // 2. Check for explicit 10-digit phone query that doesn't exist -> Refusal (FR-7.4)
    const phoneMatches = userMessage.match(/\b[6-9]\d{9}\b/g) ?? [];
    const firstPhoneMatch = phoneMatches[0];
    if (firstPhoneMatch) {
      const target = firstPhoneMatch;
      const hasAny =
        cdrs.some((r) => r.callingNumber === target || r.calledNumber === target) ||
        ipdrs.some((r) => r.subscriberNumber === target) ||
        cafs.some((r) => r.phoneNumber === target) ||
        banks.some((r) => r.narration.includes(target));
      if (!hasAny) {
        return makeReply({
          content: isTamil
            ? `மறுப்பு (தரவு இல்லை): ${target} என்ற எண் ${caseObj.crimeNumber} வழக்கின் எந்தப் பாகுபடுத்தப்பட்ட CDR, IPDR, CAF அல்லது வங்கி அறிக்கையிலும் காணப்படவில்லை. ஆதாரமற்ற தகவல் எதுவும் உருவாக்கப்படவில்லை.`
            : `Not found in case data: Phone number ${target} does not appear in any parsed CDR, IPDR, CAF, or Bank Statement record for ${caseObj.crimeNumber}. No facts have been extrapolated.`,
          citations: [],
          toolCalls: [
            {
              toolName: 'get_suspect_profile',
              arguments: { phoneNumber: target },
              resultRowCount: 0,
              executionMs: 9,
            },
          ],
          isRefusal: true,
        });
      }
    }

    // Check explicit absent-entity keywords (crypto/bitcoin/foreign passport/etc.)
    if (/\b(bitcoin|crypto|wallet|passport|flight|whatsapp backup|telegram chat)\b/i.test(lower)) {
      return makeReply({
        content: isTamil
          ? `மறுப்பு (தரவு இல்லை): நீங்கள் கேட்ட விவரம் ${caseObj.crimeNumber} வழக்கின் பாகுபடுத்தப்பட்ட ஆதாரங்களில் இல்லை.`
          : `Not found in case data: The requested records (cryptocurrency wallets, travel/passport logs, or messaging backups) are not present in ${caseObj.crimeNumber}'s ingested evidence files.`,
        citations: [],
        toolCalls: [
          {
            toolName: 'get_case_summary',
            arguments: { caseId: caseObj.id },
            resultRowCount: 0,
            executionMs: 6,
          },
        ],
        isRefusal: true,
      });
    }

    // 3. Follow-up context ("last month" / "same number" / "கடந்த மாதம்") — strictly within active case memory
    if (/\b(last month|previous month|same number|august)\b|கடந்த மாதம்|அதே எண்/i.test(userMessage)) {
      const priorPhones = history
        .map((m) => m.content.match(/\b[6-9]\d{9}\b/)?.[0])
        .filter((p): p is string => Boolean(p));
      const resolvedPhone =
        priorPhones[priorPhones.length - 1] ?? cdrs[0]?.callingNumber ?? '9840144210';
      const augCdrs = cdrs.filter(
        (r) =>
          (r.callingNumber === resolvedPhone || r.calledNumber === resolvedPhone) &&
          r.callTimestamp.startsWith('2026-08'),
      );
      const augBanks = banks.filter(
        (b) => b.txnDate.startsWith('2026-08') && b.narration.includes(resolvedPhone),
      );
      if (augCdrs.length === 0 && augBanks.length === 0) {
        return makeReply({
          content: isTamil
            ? `${caseObj.crimeNumber} வழக்கில் ${resolvedPhone} எண்ணிற்கு முந்தைய மாத (ஆகஸ்ட் 2026) பதிவுகள் எதுவும் காணப்படவில்லை.`
            : `No prior-month (August 2026) records were found for ${resolvedPhone} inside ${caseObj.crimeNumber}.`,
          citations: [],
          toolCalls: [
            {
              toolName: 'query_cdr',
              arguments: { phoneNumber: resolvedPhone, month: '2026-08' },
              resultRowCount: 0,
              executionMs: 8,
            },
          ],
          isRefusal: true,
        });
      }
      const cites: SourceCitation[] = [
        ...augCdrs.map((r) => this.buildCitationForCdr(r)),
        ...augBanks.map((b) => this.buildCitationForBank(b)),
      ];
      return makeReply({
        content: isTamil
          ? `தொடர் ஆய்வு (${resolvedPhone} — ஆகஸ்ட் 2026, ${caseObj.crimeNumber}):\n• ஆகஸ்ட் 2026-இல் ${augCdrs.length} அழைப்புப் பதிவுகளும் ${augBanks.length} வங்கிப் பரிவர்த்தனைகளும் கண்டறியப்பட்டன.\n• 2026-08-21 அன்று 02:22 IST இரவு அழைப்பிற்குப் பிறகு ரூ. 50,000 UPI வரவு பதிவாகியுள்ளது.\n• விசாரணை அதிகாரி சரிபார்ப்புக்கான குறியீடு (Indicator for IO verification).`
          : `Follow-up Context (${resolvedPhone} — Previous Month August 2026 in ${caseObj.crimeNumber}):\n• Found ${augCdrs.length} CDR record(s) and ${augBanks.length} bank transaction(s) in August 2026 for ${resolvedPhone}.\n• Notably, an 02:22:18 IST night call to 9443211890 on 2026-08-21 (194s, Tambaram tower) preceded a ₹50,000 UPI credit by 18 minutes.\n• Indicator for IO verification: recurring night-call + ₹50,000 UPI deposit pattern across consecutive months.`,
        citations: cites,
        toolCalls: [
          {
            toolName: 'query_cdr',
            arguments: { phoneNumber: resolvedPhone, month: '2026-08' },
            resultRowCount: augCdrs.length,
            executionMs: 11,
          },
          {
            toolName: 'query_bank',
            arguments: { query: resolvedPhone, month: '2026-08' },
            resultRowCount: augBanks.length,
            executionMs: 7,
          },
        ],
      });
    }

    // 4. "What next?" investigative leads (FR-9.1)
    if (
      /\b(what next|next step|leads|suggest|recommend)\b|அடுத்த கட்டம்|பரிந்துரை/i.test(userMessage)
    ) {
      const cites: SourceCitation[] = [];
      if (ipdrs[0]) cites.push(this.buildCitationForIpdr(ipdrs[0]));
      if (banks[1]) cites.push(this.buildCitationForBank(banks[1]));
      if (cdrs[0]) cites.push(this.buildCitationForCdr(cdrs[0]));
      return makeReply({
        content: isTamil
          ? `${caseObj.crimeNumber} — அடுத்த கட்ட விசாரணைப் பரிந்துரைகள் (Indicator for IO verification):\n1. CGNAT பொது IP (${ipdrs[0]?.publicIp ?? '103.48.198.42'}) மற்றும் போர்ட் விவரங்களை உறுதிப்படுத்த Airtel நோடல் அதிகாரிக்கு நோட்டீஸ் அனுப்பவும்.\n2. ₹48,500 IMPS பெறுநர் (M. Vigneshwaran — HDFC) கணக்கின் KYC மற்றும் பரிவர்த்தனை அறிக்கை கோரவும்.\n3. Scanned_CAF_Form.pdf கோப்பிற்கு ஆஃப்லைன் OCR இயக்கி சந்தாதாரர் அடையாளத்தைச் சரிபார்க்கவும்.\n4. இணைக்கப்பட்ட வழக்கு (${crossLinks[0]?.matchedCrimeNumber ?? 'Cr.No. 19/2026'}) அதிகாரியுடன் பகிரப்பட்ட IMEI/MSISDN குறித்து ஒருங்கிணைக்கவும்.`
          : `Investigative Next Steps for ${caseObj.crimeNumber} (Indicators for IO verification):\n1. Issue Section 94 requisition to Bharti Airtel Nodal Officer for subscriber mapping on CGNAT Public IP ${ipdrs[0]?.publicIp ?? '103.48.198.42'} (Port 41208).\n2. Request HDFC Bank beneficiary KYC and debit freeze for M. Vigneshwaran receiving ₹48,500 IMPS within 9 minutes of victim credit.\n3. Run offline OCR review on Scanned_CAF_Form.pdf (currently marked NEEDS_OCR) to verify physical activation ID.\n4. Coordinate with ${crossLinks[0]?.matchedCrimeNumber ?? 'linked case'} IO on ${crossLinks.length} shared cross-case indicators (MSISDN, IMEI, IP, Bank Account).`,
        citations: cites,
        toolCalls: [
          {
            toolName: 'suggest_next_steps',
            arguments: { caseId: caseObj.id },
            resultRowCount: 4,
            executionMs: 18,
          },
        ],
      });
    }

    // 5. Chat-driven document drafting request (FR-12.1)
    if (/\b(generate|draft|notice|letter|freeze email)\b|நோட்டீஸ்|கடிதம்/i.test(userMessage)) {
      const isBank = /\b(bank|freeze|sbi|hdfc|email)\b/i.test(lower);
      const cites: SourceCitation[] = [];
      if (isBank && banks[0]) cites.push(this.buildCitationForBank(banks[0]));
      else if (cdrs[0]) cites.push(this.buildCitationForCdr(cdrs[0]));
      return makeReply({
        content: isTamil
          ? isBank
            ? `ஆவண வரைவு தயார்: "${caseObj.crimeNumber}" வழக்கின் SBI கணக்கு ${banks[0]?.accountNumber ?? '389104420198'} முடக்க மின்னஞ்சல் வரைவு (Bank Account Freeze Request Email Draft) ஆவணங்கள் (Documents) தாவலில் தேர்ந்தெடுக்கத் தயாராக உள்ளது. (மின்னஞ்சல் தானாக அனுப்பப்படாது — FR-12.5).`
            : `ஆவண வரைவு தயார்: Airtel நோடல் அதிகாரி நோட்டீஸ் (MSISDN ${cdrs[0]?.callingNumber ?? '9840144210'}) ஆவணங்கள் (Documents) தாவலில் DOCX/PDF வடிவத்தில் உருவாக்கத் தயாராக உள்ளது.`
          : isBank
            ? `Document Request Prepared: Use the "Bank Account Freeze Request Email Draft" template in the Documents tab for ${caseObj.crimeNumber} (A/C ${banks[0]?.accountNumber ?? '389104420198'}, ₹50,000 credit / ₹48,500 rapid debit). Output exports as plain-text .txt only — ThadayamDesk never sends email automatically (FR-12.5).`
            : `Document Request Prepared: Use the "Section 94 BNSS Telecom Notice — Airtel Nodal Officer" template in the Documents tab for ${caseObj.crimeNumber} targeting MSISDN ${cdrs[0]?.callingNumber ?? '9840144210'} (IMEI ${cdrs[0]?.imei ?? '358920114509231'}). Letter outputs omit forensic source hashes and report disclaimers per FR-4.3.`,
        citations: cites,
        toolCalls: [
          {
            toolName: 'prepare_document_request',
            arguments: { caseId: caseObj.id, category: isBank ? 'EMAIL_DRAFT' : 'LETTER' },
            resultRowCount: 1,
            executionMs: 12,
          },
        ],
      });
    }

    // 6. Night calls query (English, Tamil, or Tanglish e.g. "night calls 2-4 am காட்டு")
    if (/\b(night|02:00|2-4|2–4|late)\b|இரவு/i.test(userMessage)) {
      const nightCdrs = cdrs.filter((r) => {
        const hr = extractLocalHour(r.callTimestamp);
        return hr >= 2 && hr < 4;
      });
      const cites = nightCdrs.slice(0, 4).map((r) => this.buildCitationForCdr(r));
      return makeReply({
        content: isTamil
          ? `இரவு நேர அழைப்புகள் (02:00–04:00 IST) — ${caseObj.crimeNumber}:\n• மொத்தம் ${nightCdrs.length} இரவு அழைப்புகள் கண்டறியப்பட்டுள்ளன (முதன்மை எண்: ${nightCdrs[0]?.callingNumber ?? '9840144210'}).\n• முக்கிய அழைப்பு: ${nightCdrs[0]?.callingNumber} → ${nightCdrs[0]?.calledNumber} (${nightCdrs[0]?.callTimestamp.slice(11, 19)} IST, ${nightCdrs[0]?.durationSeconds} வினாடிகள், ${nightCdrs[0]?.towerLocation ?? 'Chennai'}).\n• குறிப்பு: இது விசாரணை அதிகாரி சரிபார்ப்புக்கான குறியீடு மட்டுமே (Indicator for IO verification).`
          : `Night Activity Analysis (02:00–04:00 IST) — ${caseObj.crimeNumber}:\n• Detected ${nightCdrs.length} telecom event(s) between 02:00 and 04:00 IST involving ${nightCdrs[0]?.callingNumber ?? '9840144210'}.\n• Key entries include 02:14:11 IST (185s, T. Nagar), 02:28:44 IST Call Forwarding (Velachery), and 02:41:15 IST (252s, Guindy) followed closely by SBI UPI/IMPS movement.\n• Indicator for IO verification — not a conclusion of guilt.`,
        citations: cites,
        toolCalls: [
          {
            toolName: 'query_cdr',
            arguments: { caseId: caseObj.id, nightOnly: true },
            resultRowCount: nightCdrs.length,
            executionMs: 10,
          },
        ],
      });
    }

    // 7. Summarize case evidence (FR-9.2)
    if (/\b(summary|summarize|overview|brief)\b|சுருக்கம்/i.test(userMessage)) {
      const cites: SourceCitation[] = [];
      if (cdrs[0]) cites.push(this.buildCitationForCdr(cdrs[0]));
      if (ipdrs[0]) cites.push(this.buildCitationForIpdr(ipdrs[0]));
      if (banks[0]) cites.push(this.buildCitationForBank(banks[0]));
      if (cafs[0]) cites.push(this.buildCitationForCaf(cafs[0]));
      const parsedCount = files.filter((f) => f.status === 'PARSED').length;
      return makeReply({
        content: isTamil
          ? `${caseObj.crimeNumber} ஆதாரச் சுருக்கம்:\n• மொத்த கோப்புகள்: ${files.length} (பாகுபடுத்தப்பட்டவை: ${parsedCount}).\n• பதிவுகள்: ${cdrs.length} CDR, ${ipdrs.length} IPDR, ${cafs.length} CAF, ${banks.length} வங்கிப் பரிவர்த்தனைகள்.\n• பிற வழக்கு இணைப்புகள்: ${crossLinks.length} பகிரப்பட்ட குறியீடுகள்.\n• விசாரணை அதிகாரி சரிபார்ப்புக்கான சுருக்கம்.`
          : `Case Evidence Summary — ${caseObj.crimeNumber} (${caseObj.policeStation}):\n• Inventory: ${files.length} files (${parsedCount} parsed, read-only SHA-256 verified).\n• Parsed Records: ${cdrs.length} CDR, ${ipdrs.length} IPDR, ${cafs.length} CAF, ${banks.length} Bank Transactions.\n• Key Subject: ${cafs[0]?.subscriberName ?? 'Unknown'} (${cafs[0]?.phoneNumber ?? 'N/A'}), with ${crossLinks.length} cross-case indicator match(es) detected.\n• All findings remain indicators for IO verification.`,
        citations: cites,
        toolCalls: [
          {
            toolName: 'get_case_summary',
            arguments: { caseId: caseObj.id },
            resultRowCount: cdrs.length + ipdrs.length + cafs.length + banks.length,
            executionMs: 13,
          },
        ],
      });
    }

    // 8. Suspect profile or general grounded response
    const targetPhone = phoneMatches[0] ?? cdrs[0]?.callingNumber ?? '9840144210';
    const profile = this.buildSuspectProfile(caseObj.id, targetPhone);
    const cites: SourceCitation[] = [];
    if (profile.cafRecords[0]) cites.push(this.buildCitationForCaf(profile.cafRecords[0]));
    if (profile.topContacts[0]?.citations[0]) cites.push(profile.topContacts[0].citations[0]);
    if (profile.linkedBankTransactions[0]) {
      cites.push(this.buildCitationForBank(profile.linkedBankTransactions[0]));
    }
    return makeReply({
      content: isTamil
        ? `சந்தேக எண் விவரம் (${profile.phoneNumber}) — ${caseObj.crimeNumber}:\n• சந்தாதாரர்: ${profile.cafRecords[0]?.subscriberName ?? 'அடையாளம் இல்லை'} (${profile.cafRecords[0]?.operator ?? 'Telecom'}).\n• அழைப்புகள்: ${profile.totalCdrCount} CDR, ${profile.totalIpdrCount} IPDR, தனிப்பட்ட தொடர்புகள்: ${profile.uniqueContacts}.\n• முதன்மைத் தொடர்பு: ${profile.topContacts[0]?.phoneNumber ?? 'N/A'} (${profile.topContacts[0]?.totalCalls ?? 0} அழைப்புகள்).\n• இணைக்கப்பட்ட வங்கிப் பரிவர்த்தனைகள்: ${profile.linkedBankTransactions.length}.\n• விசாரணை அதிகாரி சரிபார்ப்புக்கான குறியீடு.`
        : `Grounded Profile for ${profile.phoneNumber} (${caseObj.crimeNumber}):\n• CAF Subscriber: ${profile.cafRecords[0]?.subscriberName ?? 'Unmatched'} (${profile.cafRecords[0]?.operator ?? 'N/A'}).\n• Telecom Volume: ${profile.totalCdrCount} CDR rows, ${profile.totalIpdrCount} IPDR sessions, ${profile.uniqueContacts} unique contact(s).\n• Top Contact: ${profile.topContacts[0]?.phoneNumber ?? 'N/A'} (${profile.topContacts[0]?.totalCalls ?? 0} calls, ${profile.topContacts[0]?.totalDurationSeconds ?? 0}s total).\n• Linked Bank Transactions: ${profile.linkedBankTransactions.length} | Cross-Case Matches: ${profile.crossCaseMatches.length}.\n• Indicator for IO verification — click any citation chip below to inspect raw source bytes and SHA-256.`,
      citations: cites,
      toolCalls: [
        {
          toolName: 'get_suspect_profile',
          arguments: { phoneNumber: profile.phoneNumber },
          resultRowCount: profile.totalCdrCount + profile.totalIpdrCount,
          executionMs: 15,
        },
      ],
    });
  }

  private readonly handlers: MockHandlerMap = {
    auth_login: ({ username, password }) => {
      const normalized = username.trim().toLowerCase();
      const user = this.state.users.find((u) => u.username.toLowerCase() === normalized);
      if (!user || !user.isActive || user.passwordPlain !== password) {
        this.appendAudit('LOGIN_FAILED', user ?? null, null, null, null, {
          attemptedUsername: username,
          reason: !user ? 'user_not_found' : !user.isActive ? 'user_inactive' : 'invalid_password',
        });
        throw makeError(
          'AUTH_INVALID_CREDENTIALS',
          'Invalid username or password. Access denied.',
          'தவறான பயனர்பெயர் அல்லது கடவுச்சொல். அணுகல் மறுக்கப்பட்டது.',
        );
      }
      const now = this.nowMs();
      user.lastLoginAt = new Date(now).toISOString();
      const token = `tok-${sha256Hex(`${user.id}:${now}:${this.idSeq++}`).slice(0, 32)}`;
      const session: ActiveSession = {
        token,
        userId: user.id,
        isLocked: false,
        inactivityTimeoutMins: user.inactivityTimeoutMins,
        lastActivityMs: now,
        expiresAtMs: now + 8 * 60 * 60_000,
      };
      this.sessions.set(token, session);
      this.appendAudit('LOGIN', user, null, null, null, {
        role: user.role,
        offlineLoopback: true,
      });
      return this.toSessionInfo(session, user);
    },

    auth_logout: ({ sessionToken }) => {
      const session = this.sessions.get(sessionToken);
      if (session) {
        const user = this.state.users.find((u) => u.id === session.userId) ?? null;
        this.appendAudit('LOGOUT', user, null, null, null, {});
        this.sessions.delete(sessionToken);
      }
      return { ok: true };
    },

    auth_get_session: ({ sessionToken }) => {
      const { session, user } = this.requireAuth(sessionToken, 'auth_get_session', {
        allowLocked: true,
      });
      return this.toSessionInfo(session, user);
    },

    auth_touch_activity: ({ sessionToken }) => {
      const { session } = this.requireAuth(sessionToken, 'auth_touch_activity', {
        allowLocked: true,
      });
      if (!session.isLocked) {
        session.lastActivityMs = this.nowMs();
      }
      return {
        isLocked: session.isLocked,
        lastActivityAt: new Date(session.lastActivityMs).toISOString(),
      };
    },

    auth_lock_session: ({ sessionToken }) => {
      const { session, user } = this.requireAuth(sessionToken, 'auth_lock_session', {
        allowLocked: true,
      });
      if (!session.isLocked) {
        session.isLocked = true;
        this.appendAudit('LOCK', user, null, null, null, { reason: 'manual_lock' });
      }
      return { isLocked: true };
    },

    auth_unlock_session: ({ sessionToken, password }) => {
      const { session, user } = this.requireAuth(sessionToken, 'auth_unlock_session', {
        allowLocked: true,
      });
      if (user.passwordPlain !== password) {
        this.appendAudit('LOGIN_FAILED', user, null, null, null, {
          reason: 'unlock_wrong_password',
        });
        throw makeError(
          'AUTH_INVALID_CREDENTIALS',
          'Incorrect password. Session remains locked.',
          'தவறான கடவுச்சொல். அமர்வு பூட்டப்பட்ட நிலையில் உள்ளது.',
        );
      }
      session.isLocked = false;
      session.lastActivityMs = this.nowMs();
      this.appendAudit('UNLOCK', user, null, null, null, { reason: 'password_verified' });
      return this.toSessionInfo(session, user);
    },

    case_list: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'case_list');
      return this.state.cases.map((c) => {
        const files = this.state.evidenceFiles.filter((f) => f.caseId === c.id);
        return {
          ...c,
          evidenceCount: files.length,
          parsedCount: files.filter((f) => f.status === 'PARSED').length,
          crossCaseLinkCount: this.computeCrossCaseLinks(c.id).length,
        };
      });
    },

    case_create: ({ sessionToken, input }) => {
      const { user } = this.requireAuth(sessionToken, 'case_create');
      const crimeNumber = input.crimeNumber.trim();
      if (!new RegExp(VALIDATION_RULES.crimeNumberRegex).test(crimeNumber)) {
        throw makeError(
          'VALIDATION_ERROR',
          'Crime number must be 3–80 alphanumeric, slash, hyphen, or dot characters.',
          'குற்ற எண் 3–80 எழுத்துகளுக்குள் சரியான வடிவத்தில் இருக்க வேண்டும்.',
          'crimeNumber',
        );
      }
      if (!input.policeStation.trim() || !input.district.trim()) {
        throw makeError(
          'VALIDATION_ERROR',
          'Police Station and District are mandatory.',
          'காவல் நிலையம் மற்றும் மாவட்டம் அவசியம்.',
        );
      }
      const id = this.nextId('case');
      const now = this.nowIso();
      const safeFolder = crimeNumber.replace(/[^A-Za-z0-9_-]/g, '_');
      const created: CaseSummary = {
        id,
        ownerUserId: user.id,
        crimeNumber,
        incidentDate: input.incidentDate,
        policeStation: input.policeStation.trim(),
        district: input.district.trim(),
        description: input.description.trim(),
        status: 'OPEN',
        evidenceFolderPath: null,
        outputFolderPath: `D:\\ThadayamDesk\\Outputs\\${safeFolder}`,
        evidenceCount: 0,
        parsedCount: 0,
        crossCaseLinkCount: 0,
        lastActivityAt: now,
        createdAt: now,
      };
      this.state.cases.unshift(created);
      this.state.chatByCase[id] = [];
      this.appendAudit('CASE_CREATE', user, id, null, null, {
        crimeNumber,
        policeStation: created.policeStation,
      });
      return { ...created };
    },

    case_get: ({ sessionToken, caseId }) => {
      const { user } = this.requireAuth(sessionToken, 'case_get', { caseId });
      const found = this.findCaseOrThrow(caseId);
      const files = this.state.evidenceFiles.filter((f) => f.caseId === caseId);
      this.appendAudit('CASE_ACCESS', user, caseId, null, null, {
        crimeNumber: found.crimeNumber,
      });
      return {
        ...found,
        evidenceCount: files.length,
        parsedCount: files.filter((f) => f.status === 'PARSED').length,
        crossCaseLinkCount: this.computeCrossCaseLinks(caseId).length,
      };
    },

    case_update_status: ({ sessionToken, caseId, status }) => {
      const { user } = this.requireAuth(sessionToken, 'case_update_status', { caseId });
      const found = this.findCaseOrThrow(caseId);
      found.status = status;
      found.lastActivityAt = this.nowIso();
      this.appendAudit('CASE_ACCESS', user, caseId, null, null, {
        action: 'status_updated',
        status,
      });
      return { ...found };
    },

    case_assign_folder: ({ sessionToken, caseId, folderPath }) => {
      const { user } = this.requireAuth(sessionToken, 'case_assign_folder', { caseId });
      const found = this.findCaseOrThrow(caseId);
      const trimmed = folderPath.trim();
      if (!trimmed) {
        throw makeError(
          'EVIDENCE_FOLDER_INVALID',
          'Evidence folder path cannot be empty.',
          'ஆதாரக் கோப்புறைப் பாதை காலியாக இருக்க முடியாது.',
        );
      }
      if (trimmed.toLowerCase() === found.outputFolderPath.toLowerCase()) {
        throw makeError(
          'EVIDENCE_READ_ONLY_VIOLATION',
          'Evidence folder cannot be the same as the generated output folder.',
          'ஆதாரக் கோப்புறையும் வெளியீட்டுக் கோப்புறையும் ஒன்றாக இருக்க முடியாது.',
        );
      }
      found.evidenceFolderPath = trimmed;
      found.lastActivityAt = this.nowIso();

      // If this case has no files yet, discover realistic synthetic read-only files from the assigned folder
      const existing = this.state.evidenceFiles.filter((f) => f.caseId === caseId);
      if (existing.length === 0) {
        const now = this.nowIso();
        const f1: EvidenceFileItem = {
          id: this.nextId('ev'),
          caseId,
          fileName: 'Carrier_CDR_Extract.csv',
          relativePath: 'Carrier_CDR_Extract.csv',
          absolutePath: `${trimmed}\\Carrier_CDR_Extract.csv`,
          fileSizeBytes: 512_400,
          sha256Hash: sha256Hex(`${caseId}::Carrier_CDR_Extract.csv::${trimmed}`),
          fileFormat: 'CSV',
          detectedRecordType: 'CDR',
          confirmedRecordType: 'CDR',
          status: 'READY',
          skipReason: null,
          rowsRead: 0,
          rowsImported: 0,
          rowsRejected: 0,
          warnings: [],
          firstReadAt: now,
          lastParsedAt: null,
        };
        const f2: EvidenceFileItem = {
          id: this.nextId('ev'),
          caseId,
          fileName: 'Raw_Hex_Capture.bin',
          relativePath: 'Raw_Hex_Capture.bin',
          absolutePath: `${trimmed}\\Raw_Hex_Capture.bin`,
          fileSizeBytes: 1_048_576,
          sha256Hash: sha256Hex(`${caseId}::Raw_Hex_Capture.bin::${trimmed}`),
          fileFormat: 'UNSUPPORTED',
          detectedRecordType: 'OTHER',
          confirmedRecordType: 'OTHER',
          status: 'UNSUPPORTED',
          skipReason: 'Unsupported binary format (.bin) — excluded from parsing.',
          rowsRead: 0,
          rowsImported: 0,
          rowsRejected: 0,
          warnings: [],
          firstReadAt: now,
          lastParsedAt: null,
        };
        this.state.evidenceFiles.push(f1, f2);
      }

      const files = this.state.evidenceFiles.filter((f) => f.caseId === caseId);
      found.evidenceCount = files.length;
      this.appendAudit('FOLDER_ASSIGN', user, caseId, trimmed, null, {
        totalFiles: files.length,
        readOnlyEnforced: true,
      });

      const scanResult: FolderScanResult = {
        caseId,
        folderPath: trimmed,
        scannedAt: this.nowIso(),
        totalFiles: files.length,
        readyCount: files.filter((f) => f.status === 'READY' || f.status === 'PARSED').length,
        needsOcrCount: files.filter((f) => f.status === 'NEEDS_OCR').length,
        unsupportedCount: files.filter((f) => f.status === 'UNSUPPORTED').length,
        excludedOutputFolderSkipped: true,
        files: files.map((f) => ({ ...f })),
      };
      return scanResult;
    },

    evidence_scan_folder: ({ sessionToken, caseId }) => {
      const { user } = this.requireAuth(sessionToken, 'evidence_scan_folder', { caseId });
      const found = this.findCaseOrThrow(caseId);
      if (!found.evidenceFolderPath) {
        throw makeError(
          'EVIDENCE_FOLDER_INVALID',
          'Assign a read-only evidence folder before scanning.',
          'ஸ்கேன் செய்வதற்கு முன் படிக்க-மட்டும் ஆதாரக் கோப்புறையை ஒதுக்கவும்.',
        );
      }
      const files = this.state.evidenceFiles.filter((f) => f.caseId === caseId);
      this.appendAudit('FILE_SCAN', user, caseId, found.evidenceFolderPath, null, {
        totalFiles: files.length,
      });
      return {
        caseId,
        folderPath: found.evidenceFolderPath,
        scannedAt: this.nowIso(),
        totalFiles: files.length,
        readyCount: files.filter((f) => f.status === 'READY' || f.status === 'PARSED').length,
        needsOcrCount: files.filter((f) => f.status === 'NEEDS_OCR').length,
        unsupportedCount: files.filter((f) => f.status === 'UNSUPPORTED').length,
        excludedOutputFolderSkipped: true,
        files: files.map((f) => ({ ...f })),
      };
    },

    evidence_list: ({ sessionToken, caseId }) => {
      this.requireAuth(sessionToken, 'evidence_list', { caseId });
      this.findCaseOrThrow(caseId);
      return this.state.evidenceFiles.filter((f) => f.caseId === caseId).map((f) => ({ ...f }));
    },

    evidence_reclassify: ({ sessionToken, caseId, evidenceFileId, recordType }) => {
      const { user } = this.requireAuth(sessionToken, 'evidence_reclassify', { caseId });
      const file = this.state.evidenceFiles.find(
        (f) => f.id === evidenceFileId && f.caseId === caseId,
      );
      if (!file) {
        throw makeError('NOT_FOUND', 'Evidence file not found.', 'ஆதாரக் கோப்பு காணப்படவில்லை.');
      }
      if (file.status === 'UNSUPPORTED') {
        throw makeError(
          'UNSUPPORTED_FILE',
          'Unsupported files cannot be reclassified or parsed.',
          'ஆதரிக்கப்படாத கோப்புகளை வகைப்படுத்தவோ பாகுபடுத்தவோ முடியாது.',
        );
      }
      file.confirmedRecordType = recordType as EvidenceRecordType;
      this.appendAudit('FILE_SCAN', user, caseId, file.fileName, null, {
        action: 'reclassify',
        recordType,
      });
      return { ...file };
    },

    evidence_verify_integrity: ({ sessionToken, caseId }) => {
      const { user } = this.requireAuth(sessionToken, 'evidence_verify_integrity', { caseId });
      this.findCaseOrThrow(caseId);
      const files = this.state.evidenceFiles.filter((f) => f.caseId === caseId);
      const items: IntegrityVerificationItem[] = files.map((f) => ({
        evidenceFileId: f.id,
        fileName: f.fileName,
        expectedSha256: f.sha256Hash,
        actualSha256: f.sha256Hash,
        verified: true,
        message: 'SHA-256 matches recorded read-only digest — file unaltered.',
      }));
      this.appendAudit('FILE_SCAN', user, caseId, null, null, {
        action: 'verify_sha256_integrity',
        verifiedCount: items.length,
      });
      return items;
    },

    evidence_parse_selected: ({ sessionToken, caseId, evidenceFileIds }) => {
      const { user } = this.requireAuth(sessionToken, 'evidence_parse_selected', { caseId });
      const caseObj = this.findCaseOrThrow(caseId);
      if (evidenceFileIds.length === 0) {
        throw makeError(
          'VALIDATION_ERROR',
          'Select at least one supported file to parse.',
          'பாகுபடுத்த குறைந்தது ஒரு ஆதரிக்கப்படும் கோப்பைத் தேர்ந்தெடுக்கவும்.',
        );
      }

      const summaries: FileParseSummary[] = [];
      let totalRowsRead = 0;
      let totalRowsImported = 0;
      let totalRowsRejected = 0;

      for (const fileId of evidenceFileIds) {
        const file = this.state.evidenceFiles.find((f) => f.id === fileId && f.caseId === caseId);
        if (!file) continue;
        if (file.status === 'UNSUPPORTED' || file.status === 'NEEDS_OCR') {
          continue;
        }

        const now = this.nowIso();
        let rejectedRows: RejectedRowInfo[] = this.state.rejectedRowsByFile[file.id] ?? [];
        let rowsRead = file.rowsRead || 14;
        let rowsImported = file.rowsImported || 11;
        let rowsDuplicate = 1;
        let rowsRejected = rejectedRows.length;

        if (file.id === FILE_45_READY_ID && file.status === 'READY') {
          rowsRead = 5;
          rowsImported = 2;
          rowsDuplicate = 1;
          rejectedRows = [
            {
              rowNumber: 4,
              rawExcerpt: '2026-09-18,IMPS/DR/INVALID,abc_amt,,3910',
              reason: 'Invalid currency amount ("abc_amt") — row preserved in rejection log',
            },
            {
              rowNumber: 5,
              rawExcerpt: ',MISSING_DATE_TXN,12000,,15910',
              reason: 'Missing mandatory transaction timestamp',
            },
          ];
          rowsRejected = rejectedRows.length;
          this.state.rejectedRowsByFile[file.id] = rejectedRows;

          const nextBankId = Math.max(500, ...this.state.bankRecords.map((b) => b.id)) + 1;
          this.state.bankRecords.push(
            {
              id: nextBankId,
              caseId,
              evidenceFileId: file.id,
              fileName: file.fileName,
              sourceRowOrPage: 'Row 2',
              accountNumber: '50100492188210',
              bankName: 'HDFC Bank (Velachery)',
              txnDate: '2026-09-18T02:58:55+05:30',
              narration: 'IMPS/CR/626109499812/FROM-SBI-389104420198/9443211890',
              debitAmount: null,
              creditAmount: 48500,
              balanceAmount: 49210,
              mode: 'IMPS',
              counterparty: 'R. Karthik Sundar (SBI)',
              referenceNumber: 'IMPS626109499812',
              isDuplicate: false,
            },
            {
              id: nextBankId + 1,
              caseId,
              evidenceFileId: file.id,
              fileName: file.fileName,
              sourceRowOrPage: 'Row 3',
              accountNumber: '50100492188210',
              bankName: 'HDFC Bank (Velachery)',
              txnDate: '2026-09-18T03:07:10+05:30',
              narration: 'UPI/DR/626109512900/CRYPTO-P2P-AGENT/OKHDFC',
              debitAmount: 47000,
              creditAmount: null,
              balanceAmount: 2210,
              mode: 'UPI',
              counterparty: 'Layer-3 P2P Merchant',
              referenceNumber: 'UTR626109512900',
              isDuplicate: false,
            },
          );
        } else if (file.status === 'READY') {
          rowsRead = 6;
          rowsImported = 4;
          rowsDuplicate = 1;
          rejectedRows = [
            {
              rowNumber: 6,
              rawExcerpt: 'INVALID_MSISDN,9443211890,,0,OUT',
              reason: 'Invalid MSISDN and missing call timestamp',
            },
          ];
          rowsRejected = rejectedRows.length;
          this.state.rejectedRowsByFile[file.id] = rejectedRows;
        }

        file.status = 'PARSED';
        file.rowsRead = rowsRead;
        file.rowsImported = rowsImported;
        file.rowsRejected = rowsRejected;
        file.lastParsedAt = now;
        if (rowsDuplicate > 0 && !file.warnings.some((w) => w.includes('duplicate'))) {
          file.warnings = [...file.warnings, `${rowsDuplicate} duplicate row(s) flagged`];
        }

        totalRowsRead += rowsRead;
        totalRowsImported += rowsImported;
        totalRowsRejected += rowsRejected;

        summaries.push({
          evidenceFileId: file.id,
          fileName: file.fileName,
          recordType: file.confirmedRecordType,
          sha256Hash: file.sha256Hash,
          rowsRead,
          rowsImported,
          rowsDuplicate,
          rowsRejected,
          warnings: [...file.warnings],
          rejectedRows,
          durationMs: 42,
        });

        this.appendAudit('FILE_PARSE', user, caseId, file.fileName, null, {
          recordType: file.confirmedRecordType,
          rowsRead,
          rowsImported,
          rowsRejected,
        });
      }

      caseObj.lastActivityAt = this.nowIso();
      const result: BatchParseResult = {
        jobId: this.nextId('parse'),
        caseId,
        status: summaries.length > 0 ? 'COMPLETED' : 'FAILED',
        summaries,
        totalRowsRead,
        totalRowsImported,
        totalRowsRejected,
      };
      return result;
    },

    records_query_cdr: ({
      sessionToken,
      caseId,
      phoneFilter,
      callType,
      nightOnly,
      limit = 200,
      offset = 0,
    }) => {
      this.requireAuth(sessionToken, 'records_query_cdr', { caseId });
      let rows = this.state.cdrRecords.filter((r) => r.caseId === caseId);
      if (phoneFilter && phoneFilter.trim()) {
        const needle = phoneFilter.trim().toLowerCase();
        rows = rows.filter(
          (r) =>
            r.callingNumber.toLowerCase().includes(needle) ||
            r.calledNumber.toLowerCase().includes(needle) ||
            (r.imei ?? '').toLowerCase().includes(needle) ||
            (r.towerLocation ?? '').toLowerCase().includes(needle),
        );
      }
      if (callType && callType !== 'ALL') {
        rows = rows.filter((r) => r.callType === callType);
      }
      if (nightOnly) {
        rows = rows.filter((r) => {
          const hr = extractLocalHour(r.callTimestamp);
          return hr >= 2 && hr < 4;
        });
      }
      const total = rows.length;
      return { rows: rows.slice(offset, offset + limit), total };
    },

    records_query_ipdr: ({ sessionToken, caseId, ipFilter, limit = 200, offset = 0 }) => {
      this.requireAuth(sessionToken, 'records_query_ipdr', { caseId });
      let rows = this.state.ipdrRecords.filter((r) => r.caseId === caseId);
      if (ipFilter && ipFilter.trim()) {
        const needle = ipFilter.trim().toLowerCase();
        rows = rows.filter(
          (r) =>
            r.sourceIp.toLowerCase().includes(needle) ||
            r.destinationIp.toLowerCase().includes(needle) ||
            (r.publicIp ?? '').toLowerCase().includes(needle) ||
            (r.subscriberNumber ?? '').toLowerCase().includes(needle),
        );
      }
      return { rows: rows.slice(offset, offset + limit), total: rows.length };
    },

    records_query_caf: ({ sessionToken, caseId, query, limit = 200, offset = 0 }) => {
      this.requireAuth(sessionToken, 'records_query_caf', { caseId });
      let rows = this.state.cafRecords.filter((r) => r.caseId === caseId);
      if (query && query.trim()) {
        const needle = query.trim().toLowerCase();
        rows = rows.filter(
          (r) =>
            r.phoneNumber.toLowerCase().includes(needle) ||
            (r.subscriberName ?? '').toLowerCase().includes(needle) ||
            (r.address ?? '').toLowerCase().includes(needle) ||
            (r.imeiAtActivation ?? '').toLowerCase().includes(needle),
        );
      }
      return { rows: rows.slice(offset, offset + limit), total: rows.length };
    },

    records_query_bank: ({ sessionToken, caseId, query, mode, limit = 200, offset = 0 }) => {
      this.requireAuth(sessionToken, 'records_query_bank', { caseId });
      let rows = this.state.bankRecords.filter((r) => r.caseId === caseId);
      if (query && query.trim()) {
        const needle = query.trim().toLowerCase();
        rows = rows.filter(
          (r) =>
            r.narration.toLowerCase().includes(needle) ||
            (r.accountNumber ?? '').toLowerCase().includes(needle) ||
            (r.counterparty ?? '').toLowerCase().includes(needle) ||
            (r.referenceNumber ?? '').toLowerCase().includes(needle),
        );
      }
      if (mode && mode !== 'ALL') {
        rows = rows.filter((r) => r.mode === mode);
      }
      return { rows: rows.slice(offset, offset + limit), total: rows.length };
    },

    analysis_suspect_profile: ({ sessionToken, caseId, phoneNumber }) => {
      const { user } = this.requireAuth(sessionToken, 'analysis_suspect_profile', { caseId });
      this.findCaseOrThrow(caseId);
      this.appendAudit('ANALYSIS_QUERY', user, caseId, null, null, {
        analysis: 'suspect_profile',
        phoneNumber,
      });
      return this.buildSuspectProfile(caseId, phoneNumber);
    },

    analysis_detect_patterns: ({ sessionToken, caseId, callBankWindowMinutes }) => {
      const { user } = this.requireAuth(sessionToken, 'analysis_detect_patterns', { caseId });
      this.findCaseOrThrow(caseId);
      this.appendAudit('ANALYSIS_QUERY', user, caseId, null, null, {
        analysis: 'detect_patterns',
        callBankWindowMinutes: callBankWindowMinutes ?? 30,
      });
      return this.computePatterns(caseId, callBankWindowMinutes ?? 30);
    },

    analysis_cross_case_links: ({ sessionToken, caseId }) => {
      this.requireAuth(sessionToken, 'analysis_cross_case_links', { caseId });
      return this.computeCrossCaseLinks(caseId);
    },

    evidence_inspect_source: ({ sessionToken, caseId, recordTable, recordId }) => {
      this.requireAuth(sessionToken, 'evidence_inspect_source', { caseId });
      if (recordTable === 'cdr_records') {
        const rec = this.state.cdrRecords.find((r) => r.id === recordId);
        if (!rec) throw makeError('NOT_FOUND', 'CDR record not found.');
        const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
        const payload: SourceInspectionPayload = {
          citation: this.buildCitationForCdr(rec, rec.caseId !== caseId),
          rawFields: {
            sourceRowNumber: rec.sourceRowNumber,
            callingNumber: rec.callingNumber,
            rawCallingNumber: rec.rawCallingNumber,
            calledNumber: rec.calledNumber,
            rawCalledNumber: rec.rawCalledNumber,
            callTimestamp: rec.callTimestamp,
            durationSeconds: rec.durationSeconds,
            callType: rec.callType,
            imei: rec.imei,
            imsi: rec.imsi,
            cellId: rec.cellId,
            towerLocation: rec.towerLocation,
            operator: rec.operator,
          },
          neighboringRowSummary: `Preceded by Row ${Math.max(1, rec.sourceRowNumber - 1)} and followed by Row ${rec.sourceRowNumber + 1} in ${rec.fileName} (Read-only verified).`,
          fileSizeBytes: file?.fileSizeBytes ?? 0,
          firstReadAt: file?.firstReadAt ?? this.nowIso(),
        };
        return payload;
      }

      if (recordTable === 'ipdr_records') {
        const rec = this.state.ipdrRecords.find((r) => r.id === recordId);
        if (!rec) throw makeError('NOT_FOUND', 'IPDR record not found.');
        const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
        return {
          citation: this.buildCitationForIpdr(rec, rec.caseId !== caseId),
          rawFields: {
            sourceRowNumber: rec.sourceRowNumber,
            subscriberNumber: rec.subscriberNumber,
            sourceIp: rec.sourceIp,
            sourcePort: rec.sourcePort,
            publicIp: rec.publicIp,
            publicPort: rec.publicPort,
            destinationIp: rec.destinationIp,
            destinationPort: rec.destinationPort,
            natType: rec.natType,
            sessionStart: rec.sessionStart,
            sessionEnd: rec.sessionEnd,
            dataVolumeBytes: rec.dataVolumeBytes,
            imei: rec.imei,
            cellId: rec.cellId,
          },
          neighboringRowSummary: `CGNAT session block around Row ${rec.sourceRowNumber} in ${rec.fileName}.`,
          fileSizeBytes: file?.fileSizeBytes ?? 0,
          firstReadAt: file?.firstReadAt ?? this.nowIso(),
        };
      }

      if (recordTable === 'caf_records') {
        const rec = this.state.cafRecords.find((r) => r.id === recordId);
        if (!rec) throw makeError('NOT_FOUND', 'CAF record not found.');
        const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
        return {
          citation: this.buildCitationForCaf(rec, rec.caseId !== caseId),
          rawFields: {
            sourceRowOrPage: rec.sourceRowOrPage,
            phoneNumber: rec.phoneNumber,
            subscriberName: rec.subscriberName,
            fatherOrSpouseName: rec.fatherOrSpouseName,
            dateOfBirth: rec.dateOfBirth,
            address: rec.address,
            idType: rec.idType,
            idNumber: rec.idNumber,
            simIccid: rec.simIccid,
            imeiAtActivation: rec.imeiAtActivation,
            activationDate: rec.activationDate,
            operator: rec.operator,
            circle: rec.circle,
          },
          neighboringRowSummary: `Subscriber identity entry at ${rec.sourceRowOrPage} of ${rec.fileName}.`,
          fileSizeBytes: file?.fileSizeBytes ?? 0,
          firstReadAt: file?.firstReadAt ?? this.nowIso(),
        };
      }

      if (recordTable === 'bank_transactions') {
        const rec = this.state.bankRecords.find((r) => r.id === recordId);
        if (!rec) throw makeError('NOT_FOUND', 'Bank transaction record not found.');
        const file = this.state.evidenceFiles.find((f) => f.id === rec.evidenceFileId);
        return {
          citation: this.buildCitationForBank(rec, rec.caseId !== caseId),
          rawFields: {
            sourceRowOrPage: rec.sourceRowOrPage,
            accountNumber: rec.accountNumber,
            bankName: rec.bankName,
            txnDate: rec.txnDate,
            mode: rec.mode,
            debitAmount: rec.debitAmount,
            creditAmount: rec.creditAmount,
            balanceAmount: rec.balanceAmount,
            counterparty: rec.counterparty,
            referenceNumber: rec.referenceNumber,
            narration: rec.narration,
          },
          neighboringRowSummary: `Ledger extract around ${rec.sourceRowOrPage} in ${rec.fileName} (running balance verified).`,
          fileSizeBytes: file?.fileSizeBytes ?? 0,
          firstReadAt: file?.firstReadAt ?? this.nowIso(),
        };
      }

      throw makeError('NOT_FOUND', `Unsupported record table: ${recordTable}`);
    },

    chat_get_history: ({ sessionToken, caseId }) => {
      this.requireAuth(sessionToken, 'chat_get_history', { caseId });
      this.findCaseOrThrow(caseId);
      return [...(this.state.chatByCase[caseId] ?? [])];
    },

    chat_send_message: ({ sessionToken, input }) => {
      const { user } = this.requireAuth(sessionToken, 'chat_send_message', {
        caseId: input.caseId,
      });
      const caseObj = this.findCaseOrThrow(input.caseId);
      const trimmed = input.message.trim();
      if (!trimmed) {
        throw makeError(
          'VALIDATION_ERROR',
          'Chat message cannot be empty.',
          'அரட்டை செய்தி காலியாக இருக்க முடியாது.',
        );
      }
      const userMsg: ChatMessageItem = {
        id: this.nextId('chat'),
        caseId: input.caseId,
        role: 'USER',
        language: detectLanguage(trimmed),
        content: trimmed,
        citations: [],
        toolCalls: [],
        isLegalAdvisory: false,
        isRefusal: false,
        isOcrSourced: false,
        ocrConfidence: null,
        modelName: null,
        modelVersion: null,
        createdAt: this.nowIso(),
      };
      const existing = this.state.chatByCase[input.caseId] ?? [];
      existing.push(userMsg);
      const reply = this.generateChatReply(caseObj, trimmed, input.preferredLanguage);
      existing.push(reply);
      this.state.chatByCase[input.caseId] = existing;
      caseObj.lastActivityAt = this.nowIso();

      this.appendAudit(
        'CHAT_QUERY',
        user,
        input.caseId,
        reply.citations[0]?.fileName ?? null,
        `${reply.modelName ?? 'mock'}@${reply.modelVersion ?? 'v1'}`,
        {
          citationCount: reply.citations.length,
          isLegalAdvisory: reply.isLegalAdvisory,
          isRefusal: reply.isRefusal,
        },
      );
      return reply;
    },

    doc_list_templates: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'doc_list_templates');
      return this.state.templates.map((t) => ({ ...t }));
    },

    doc_save_template: ({ sessionToken, input }) => {
      const { user } = this.requireAuth(sessionToken, 'doc_save_template');
      if (!input.name.trim() || !input.templateBody.trim()) {
        throw makeError(
          'VALIDATION_ERROR',
          'Template name and body are required.',
          'மாதிரிப் பெயர் மற்றும் உள்ளடக்கம் அவசியம்.',
        );
      }
      const created: DocumentTemplateItem = {
        id: this.nextId('tpl'),
        name: input.name.trim(),
        category: input.category,
        targetOrg: input.targetOrg?.trim() || null,
        language: input.language,
        templateBody: input.templateBody,
        placeholders: extractPlaceholders(input.templateBody),
        createdAt: this.nowIso(),
      };
      this.state.templates.unshift(created);
      this.appendAudit('DOC_GENERATE', user, null, created.name, null, {
        action: 'save_template',
        category: created.category,
      });
      return { ...created };
    },

    doc_generate: ({ sessionToken, input }) => {
      const { user } = this.requireAuth(sessionToken, 'doc_generate', { caseId: input.caseId });
      const caseObj = this.findCaseOrThrow(input.caseId);
      const template = input.templateId
        ? this.state.templates.find((t) => t.id === input.templateId)
        : null;
      const bodyTemplate = input.adHocTemplateBody ?? template?.templateBody ?? '';
      if (!bodyTemplate.trim()) {
        throw makeError(
          'VALIDATION_ERROR',
          'Select a saved template or provide template body text.',
          'சேமித்த மாதிரியைத் தேர்ந்தெடுக்கவும் அல்லது உரையை உள்ளிடவும்.',
        );
      }
      const title = input.title.trim();
      if (!title) {
        throw makeError(
          'VALIDATION_ERROR',
          'Document title is required.',
          'ஆவணத் தலைப்பு அவசியம்.',
          'title',
        );
      }

      const defaults: Record<string, string> = {
        crime_number: caseObj.crimeNumber,
        police_station: caseObj.policeStation,
        district: caseObj.district,
        incident_date: caseObj.incidentDate,
        io_name: user.fullName,
      };
      const mergedFields: Record<string, string> = { ...defaults };
      for (const [k, v] of Object.entries(input.fieldOverrides)) {
        if (v.trim()) mergedFields[k] = v.trim();
      }

      const placeholders = extractPlaceholders(bodyTemplate);
      const missingFields = placeholders.filter((p) => !mergedFields[p] || !mergedFields[p].trim());
      if (missingFields.length > 0) {
        const missingResp: GenerateDocumentResult = {
          status: 'MISSING_FIELDS',
          missingFields,
          promptMessage: `Please supply the missing mandatory fields before generating: ${missingFields.join(', ')}`,
          promptMessageTa: `ஆவணத்தை உருவாக்கும் முன் விடுபட்ட கட்டாய புலங்களை நிரப்பவும்: ${missingFields.join(', ')}`,
        };
        return missingResp;
      }

      const renderedBody = bodyTemplate.replace(
        /\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g,
        (_, key: string) => {
          return mergedFields[key] ?? '';
        },
      );

      const category: DocumentCategory = input.category;
      const requestedFormats: DocumentFormat[] =
        category === 'EMAIL_DRAFT'
          ? ['TXT']
          : input.formats.length > 0
            ? input.formats
            : ['DOCX', 'PDF'];

      const caseFiles = this.state.evidenceFiles.filter(
        (f) => f.caseId === input.caseId && (f.status === 'PARSED' || f.status === 'READY'),
      );
      const selectedFiles =
        input.sourceFileIds && input.sourceFileIds.length > 0
          ? caseFiles.filter((f) => input.sourceFileIds?.includes(f.id))
          : caseFiles;

      // FR-4.3 STRICT ENFORCEMENT:
      // REPORT includes source file names, SHA-256 hashes, AND verbatim report disclaimer.
      // LETTER & EMAIL_DRAFT include case number, user, timestamp and OMIT source hashes & report disclaimer!
      const isReport = category === 'REPORT';
      const sourceFileHashes: SourceFileHashEntry[] = isReport
        ? selectedFiles.map((f) => ({
            evidenceFileId: f.id,
            fileName: f.fileName,
            sha256Hash: f.sha256Hash,
          }))
        : [];
      const timestamp = this.nowIso();
      const activeModel = this.getActiveModel();

      const headerMeta = `Crime No.: ${caseObj.crimeNumber} | Generated By: ${user.username} (${user.fullName}) | Timestamp: ${timestamp}`;
      const reportFooter = isReport
        ? [
            '',
            'Source Evidence Integrity (SHA-256):',
            ...sourceFileHashes.map((s) => `- ${s.fileName}: ${s.sha256Hash}`),
            '',
            MANDATORY_REPORT_DISCLAIMER,
          ].join('\n')
        : '';

      const previewText = `${headerMeta}\n\n${renderedBody}${reportFooter}`;
      const createdDocs: GeneratedDocumentItem[] = [];

      for (const fmt of requestedFormats) {
        const existingVersions = this.state.generatedDocs
          .filter(
            (d) =>
              d.caseId === input.caseId &&
              d.title.toLowerCase() === title.toLowerCase() &&
              d.format === fmt,
          )
          .map((d) => d.version);
        const version = existingVersions.length > 0 ? Math.max(...existingVersions) + 1 : 1;
        const safeName = title.replace(/[^A-Za-z0-9_-]/g, '_');
        const ext = fmt.toLowerCase();
        const filePath = `${caseObj.outputFolderPath}\\${safeName}_v${version}.${ext}`;
        const docItem: GeneratedDocumentItem = {
          id: this.nextId('doc'),
          caseId: input.caseId,
          templateId: input.templateId ?? null,
          docType: category,
          format: fmt,
          title,
          version,
          filePath,
          sha256Hash: sha256Hex(`${previewText}::${fmt}::v${version}`),
          sourceFileHashes,
          disclaimerIncluded: isReport,
          generatedByUsername: user.username,
          modelName: activeModel.modelName,
          modelVersion: activeModel.version,
          previewText,
          createdAt: timestamp,
        };
        this.state.generatedDocs.unshift(docItem);
        createdDocs.push(docItem);
        this.appendAudit(
          'DOC_GENERATE',
          user,
          input.caseId,
          `${safeName}_v${version}.${ext}`,
          `${activeModel.modelName}@${activeModel.version}`,
          {
            docType: category,
            format: fmt,
            version,
            disclaimerIncluded: isReport,
            sourceFileCount: sourceFileHashes.length,
          },
        );
      }

      return { status: 'GENERATED', documents: createdDocs };
    },

    doc_list_generated: ({ sessionToken, caseId }) => {
      this.requireAuth(sessionToken, 'doc_list_generated', { caseId });
      this.findCaseOrThrow(caseId);
      return this.state.generatedDocs.filter((d) => d.caseId === caseId).map((d) => ({ ...d }));
    },

    admin_list_users: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'admin_list_users');
      return this.state.users.map(stripPassword);
    },

    admin_create_user: ({
      sessionToken,
      username,
      fullName,
      badgeNumber,
      role,
      password,
      inactivityTimeoutMins,
    }) => {
      const { user: actor } = this.requireAuth(sessionToken, 'admin_create_user');
      const uname = username.trim();
      if (
        uname.length < VALIDATION_RULES.usernameMinLen ||
        uname.length > VALIDATION_RULES.usernameMaxLen
      ) {
        throw makeError(
          'VALIDATION_ERROR',
          `Username must be ${VALIDATION_RULES.usernameMinLen}–${VALIDATION_RULES.usernameMaxLen} characters.`,
          'பயனர்பெயர் 3 முதல் 64 எழுத்துகள் வரை இருக்க வேண்டும்.',
          'username',
        );
      }
      if (password.length < VALIDATION_RULES.passwordMinLen) {
        throw makeError(
          'VALIDATION_ERROR',
          `Password must be at least ${VALIDATION_RULES.passwordMinLen} characters.`,
          'கடவுச்சொல் குறைந்தது 8 எழுத்துகள் இருக்க வேண்டும்.',
          'password',
        );
      }
      if (role !== 'IO' && role !== 'ADMIN') {
        throw makeError(
          'VALIDATION_ERROR',
          'Only IO and ADMIN roles are permitted (FR-1.2).',
          'IO மற்றும் ADMIN பங்குகள் மட்டுமே அனுமதிக்கப்படும்.',
          'role',
        );
      }
      if (this.state.users.some((u) => u.username.toLowerCase() === uname.toLowerCase())) {
        throw makeError(
          'CONFLICT',
          `Username "${uname}" already exists.`,
          `"${uname}" பயனர்பெயர் ஏற்கனவே உள்ளது.`,
          'username',
        );
      }
      const timeout = inactivityTimeoutMins ?? VALIDATION_RULES.defaultInactivityTimeoutMins;
      const newUser: MockUserRecord = {
        id: this.nextId('user'),
        username: uname,
        fullName: fullName.trim(),
        badgeNumber: badgeNumber?.trim() || null,
        role,
        isActive: true,
        inactivityTimeoutMins: timeout,
        createdAt: this.nowIso(),
        lastLoginAt: null,
        passwordPlain: password,
      };
      this.state.users.push(newUser);
      this.appendAudit('USER_MANAGE', actor, null, null, null, {
        action: 'create_user',
        targetUsername: uname,
        role,
      });
      return stripPassword(newUser);
    },

    admin_update_user_status: ({ sessionToken, userId, isActive, inactivityTimeoutMins }) => {
      const { user: actor } = this.requireAuth(sessionToken, 'admin_update_user_status');
      const target = this.state.users.find((u) => u.id === userId);
      if (!target) {
        throw makeError('NOT_FOUND', 'User not found.', 'பயனர் காணப்படவில்லை.');
      }
      if (target.id === actor.id && !isActive) {
        throw makeError(
          'VALIDATION_ERROR',
          'You cannot deactivate your own active Administrator account.',
          'உங்கள் சொந்த நிர்வாகக் கணக்கை முடக்க முடியாது.',
        );
      }
      target.isActive = isActive;
      if (typeof inactivityTimeoutMins === 'number') {
        target.inactivityTimeoutMins = Math.min(
          VALIDATION_RULES.maxInactivityTimeoutMins,
          Math.max(VALIDATION_RULES.minInactivityTimeoutMins, inactivityTimeoutMins),
        );
        for (const s of this.sessions.values()) {
          if (s.userId === target.id) {
            s.inactivityTimeoutMins = target.inactivityTimeoutMins;
          }
        }
      }
      this.appendAudit('USER_MANAGE', actor, null, null, null, {
        action: 'update_user_status',
        targetUsername: target.username,
        isActive: target.isActive,
        inactivityTimeoutMins: target.inactivityTimeoutMins,
      });
      return stripPassword(target);
    },

    admin_query_audit_logs: ({ sessionToken, filter }) => {
      this.requireAuth(sessionToken, 'admin_query_audit_logs');
      let rows = [...this.state.auditLogs].reverse(); // newest first for UI
      if (filter.eventType) {
        rows = rows.filter((r) => r.eventType === filter.eventType);
      }
      if (filter.username && filter.username.trim()) {
        const needle = filter.username.trim().toLowerCase();
        rows = rows.filter((r) => r.username.toLowerCase().includes(needle));
      }
      if (filter.caseId) {
        rows = rows.filter((r) => r.caseId === filter.caseId);
      }
      if (filter.fromIso) {
        rows = rows.filter((r) => r.createdAt >= filter.fromIso!);
      }
      if (filter.toIso) {
        rows = rows.filter((r) => r.createdAt <= filter.toIso!);
      }
      const total = rows.length;
      const offset = filter.offset ?? 0;
      const limit = filter.limit ?? 200;
      return {
        rows: rows.slice(offset, offset + limit),
        total,
        chainVerified: this.verifyAuditChain(),
      };
    },

    admin_export_audit_logs: ({ sessionToken, filter, format }) => {
      const { user } = this.requireAuth(sessionToken, 'admin_export_audit_logs');
      const { rows, chainVerified } = this.handlers.admin_query_audit_logs({
        sessionToken,
        filter,
      });
      const exportedAt = this.nowIso();
      const stamp = exportedAt.replace(/[:.]/g, '-');
      const ext = format.toLowerCase();
      const exportPath = `D:\\ThadayamDesk\\Exports\\audit_trail_${stamp}.${ext}`;
      const sha256Hash = sha256Hex(JSON.stringify({ format, rows, exportedAt }));
      this.appendAudit('AUDIT_EXPORT', user, null, exportPath, null, {
        format,
        recordCount: rows.length,
        chainVerified,
      });
      const result: AuditExportResult = {
        exportPath,
        format,
        recordCount: rows.length,
        sha256Hash,
        chainVerified,
        exportedAt,
      };
      return result;
    },

    admin_export_anonymised_data: ({ sessionToken, caseIds }) => {
      const { user } = this.requireAuth(sessionToken, 'admin_export_anonymised_data');
      const targetCases =
        caseIds && caseIds.length > 0
          ? this.state.cases.filter((c) => caseIds.includes(c.id))
          : this.state.cases;
      const targetIds = new Set(targetCases.map((c) => c.id));
      const cdrCount = this.state.cdrRecords.filter((r) => targetIds.has(r.caseId)).length;
      const cafCount = this.state.cafRecords.filter((r) => targetIds.has(r.caseId)).length;
      const bankCount = this.state.bankRecords.filter((r) => targetIds.has(r.caseId)).length;
      const redactedFieldCount = cdrCount * 3 + cafCount * 5 + bankCount * 4;
      const exportedAt = this.nowIso();
      const stamp = exportedAt.replace(/[:.]/g, '-');
      const exportPath = `D:\\ThadayamDesk\\Exports\\anonymised_dataset_${stamp}.json`;
      const sha256Hash = sha256Hex(
        JSON.stringify({ caseIds: Array.from(targetIds), redactedFieldCount, exportedAt }),
      );
      this.appendAudit('ANONYMISED_EXPORT', user, null, exportPath, null, {
        caseCount: targetCases.length,
        redactedFieldCount,
      });
      const result: AnonymisedExportResult = {
        exportPath,
        caseCount: targetCases.length,
        redactedFieldCount,
        sha256Hash,
        exportedAt,
      };
      return result;
    },

    admin_list_models: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'admin_list_models');
      return this.state.models.map((m) => ({ ...m }));
    },

    admin_register_model: ({
      sessionToken,
      modelName,
      version,
      provider,
      license,
      sha256Hash,
      activate,
    }) => {
      const { user } = this.requireAuth(sessionToken, 'admin_register_model');
      if (!modelName.trim() || !version.trim() || !license.trim()) {
        throw makeError(
          'VALIDATION_ERROR',
          'Model name, version, and license are required.',
          'மாதிரிப் பெயர், பதிப்பு மற்றும் உரிமம் அவசியம்.',
        );
      }
      const cleanHash = sha256Hash.trim().toLowerCase();
      if (!/^[a-f0-9]{64}$/.test(cleanHash)) {
        throw makeError(
          'VALIDATION_ERROR',
          'SHA-256 checksum must be exactly 64 hexadecimal characters.',
          'SHA-256 மதிப்பு சரியாக 64 ஹெக்ஸாடெசிமல் எழுத்துகளாக இருக்க வேண்டும்.',
          'sha256Hash',
        );
      }
      if (activate) {
        for (const m of this.state.models) {
          m.isActive = false;
        }
      }
      const created: ModelReleaseInfo = {
        id: this.nextId('mdl'),
        modelName: modelName.trim(),
        version: version.trim(),
        provider,
        license: license.trim(),
        sha256Hash: cleanHash,
        isActive: activate,
        endpointUrl:
          provider === 'OLLAMA' ? 'http://127.0.0.1:11434' : 'http://127.0.0.1:0/mock-local',
        numCtx: 8192,
        supportsTools: true,
        supportsThinkDisable: true,
        installedAt: this.nowIso(),
      };
      this.state.models.unshift(created);
      this.appendAudit(
        'MODEL_UPDATE',
        user,
        null,
        null,
        `${created.modelName}@${created.version}`,
        {
          provider: created.provider,
          activate: created.isActive,
          sha256Prefix: cleanHash.slice(0, 12),
        },
      );
      return { ...created };
    },

    llm_get_config: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'llm_get_config');
      return this.toLlmRuntimeView();
    },

    llm_update_config: ({ sessionToken, input }) => {
      const { user } = this.requireAuth(sessionToken, 'llm_update_config');
      const r = this.llmRuntime;
      if (input.ollamaEndpointUrl?.trim()) r.ollamaEndpointUrl = input.ollamaEndpointUrl.trim();
      if (input.ollamaModel?.trim()) r.ollamaModel = input.ollamaModel.trim();
      if (input.ollamaModelsDir?.trim()) r.ollamaModelsDir = input.ollamaModelsDir.trim();
      if (input.ollamaBinaryPath !== undefined) {
        r.ollamaBinaryPath = input.ollamaBinaryPath?.trim() || null;
      }
      if (input.ollamaAutoStart !== undefined) r.ollamaAutoStart = input.ollamaAutoStart;
      if (input.ollamaNumCtx !== undefined) r.ollamaNumCtx = input.ollamaNumCtx;
      if (input.ollamaDisableThinking !== undefined) {
        r.ollamaDisableThinking = input.ollamaDisableThinking;
      }
      if (input.geminiModel?.trim()) r.geminiModel = input.geminiModel.trim();
      if (input.geminiCloudOptIn !== undefined) r.geminiCloudOptIn = input.geminiCloudOptIn;
      if (input.clearGeminiApiKey) {
        r.geminiApiKey = null;
      } else if (input.geminiApiKey?.trim()) {
        r.geminiApiKey = input.geminiApiKey.trim();
      }

      if (input.provider === 'GEMINI') {
        if (!r.geminiCloudOptIn) {
          throw makeError(
            'VALIDATION_ERROR',
            'Please confirm the Cloud API opt-in notice before activating Google AI Studio.',
          );
        }
        if (!r.geminiApiKey) {
          throw makeError(
            'VALIDATION_ERROR',
            'Please enter a Google AI Studio API key before activating Gemini mode.',
          );
        }
      }

      r.provider = input.provider;
      const view = this.toLlmRuntimeView();
      this.appendAudit('MODEL_UPDATE', user, null, null, view.activeModelLabel, {
        provider: view.provider,
        ollamaModel: view.ollamaModel,
        ollamaModelsDir: view.ollamaModelsDir,
        geminiModel: view.geminiModel,
        isOfflineMode: view.isOfflineMode,
      });
      return view;
    },

    llm_ollama_status: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'llm_ollama_status');
      const r = this.llmRuntime;
      return {
        binaryFound: Boolean(r.ollamaBinaryPath),
        binaryPath: r.ollamaBinaryPath,
        serverRunning: r.ollamaServerRunning,
        managedByApp: true,
        endpointUrl: r.ollamaEndpointUrl,
        modelsDir: r.ollamaModelsDir,
        defaultModelsDir: r.defaultOllamaModelsDir,
        installedModels: r.installedOllamaModels.map((m) => ({ ...m })),
        errorMessage: null,
      };
    },

    llm_ollama_start: ({ sessionToken, modelsDir, binaryPath }) => {
      this.requireAuth(sessionToken, 'llm_ollama_start');
      const r = this.llmRuntime;
      if (modelsDir?.trim()) r.ollamaModelsDir = modelsDir.trim();
      if (binaryPath !== undefined) r.ollamaBinaryPath = binaryPath?.trim() || null;
      r.ollamaServerRunning = true;
      return {
        binaryFound: Boolean(r.ollamaBinaryPath),
        binaryPath: r.ollamaBinaryPath,
        serverRunning: true,
        managedByApp: true,
        endpointUrl: r.ollamaEndpointUrl,
        modelsDir: r.ollamaModelsDir,
        defaultModelsDir: r.defaultOllamaModelsDir,
        installedModels: r.installedOllamaModels.map((m) => ({ ...m })),
        errorMessage: null,
      };
    },

    llm_ollama_pull: ({ sessionToken, model }) => {
      const { user } = this.requireAuth(sessionToken, 'llm_ollama_pull');
      const name = model.trim();
      if (!name) {
        throw makeError('VALIDATION_ERROR', 'Model name is required.');
      }
      if (!this.llmRuntime.installedOllamaModels.some((m) => m.name === name)) {
        this.llmRuntime.installedOllamaModels.push({
          name,
          sizeBytes: 3_200_000_000,
          digest: sha256Hex(name),
          modifiedAt: this.nowIso(),
          parameterSize: '4B',
          quantizationLevel: 'Q4_K_M',
        });
      }
      this.appendAudit('MODEL_UPDATE', user, null, null, name, {
        action: 'ollama_pull',
        model: name,
        modelsDir: this.llmRuntime.ollamaModelsDir,
      });
      return { ok: true, model: name, status: 'success' };
    },

    llm_test_connection: ({ sessionToken, provider, ollamaModel, geminiApiKey, geminiModel }) => {
      this.requireAuth(sessionToken, 'llm_test_connection');
      const r = this.llmRuntime;
      const target = provider ?? r.provider;
      if (target === 'OLLAMA') {
        const names = r.installedOllamaModels.map((m) => m.name);
        const sel = ollamaModel?.trim() || r.ollamaModel;
        return {
          ok: true,
          provider: 'OLLAMA',
          message: `Connected to local Ollama (${r.ollamaEndpointUrl}). Model '${sel}' is ready (${names.length} installed).`,
          latencyMs: 12,
          availableModels: names,
        };
      }
      if (target === 'GEMINI') {
        const key = geminiApiKey?.trim() || r.geminiApiKey;
        if (!key) {
          return {
            ok: false,
            provider: 'GEMINI',
            message: 'Google AI Studio API key is required.',
            latencyMs: 5,
            availableModels: [],
          };
        }
        const sel = geminiModel?.trim() || r.geminiModel;
        return {
          ok: true,
          provider: 'GEMINI',
          message: `Google AI Studio key verified (3 Gemini models available; selected '${sel}').`,
          latencyMs: 140,
          availableModels: ['gemini-3.8-flash', 'gemini-3.6-flash', 'gemini-3.5-flash-lite'],
        };
      }
      return {
        ok: true,
        provider: 'MOCK',
        message: 'Deterministic local mock provider ready (offline).',
        latencyMs: 1,
        availableModels: ['mock-deterministic'],
      };
    },

    app_check_update: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'app_check_update');
      return {
        currentVersion: '0.1.0',
        latestVersion: '0.1.0',
        updateAvailable: false,
        releaseName: 'ThadayamDesk v0.1.0',
        releaseNotes: 'You are running the latest commercial release from GitHub.',
        releaseUrl: 'https://github.com/jinsu-2005/ThadayamDesk/releases',
        publishedAt: this.nowIso(),
        installerAssetName: 'ThadayamDesk_0.1.0_x64-setup.exe',
        installerDownloadUrl:
          'https://github.com/jinsu-2005/ThadayamDesk/releases/download/v0.1.0/ThadayamDesk_0.1.0_x64-setup.exe',
        installerSizeBytes: 9_800_000,
        checksumAssetUrl:
          'https://github.com/jinsu-2005/ThadayamDesk/releases/download/v0.1.0/SHA256SUMS.txt',
        repoUrl: 'https://github.com/jinsu-2005/ThadayamDesk',
      };
    },

    app_download_and_install_update: ({ sessionToken, assetName }) => {
      this.requireAuth(sessionToken, 'app_download_and_install_update');
      return {
        ok: true,
        installerPath: `D:\\ThadayamDesk\\runtime-data\\desktop\\updates\\${assetName}`,
        sha256Hash: sha256Hex(assetName),
        checksumVerified: true,
        message: 'SHA-256 verified against GitHub release checksums. Installer launched.',
      };
    },

    app_install_offline_update: ({ sessionToken, installerPath, expectedSha256 }) => {
      this.requireAuth(sessionToken, 'app_install_offline_update');
      const hash = expectedSha256?.trim() || sha256Hex(installerPath);
      return {
        ok: true,
        installerPath,
        sha256Hash: hash,
        checksumVerified: Boolean(expectedSha256?.trim()),
        message: 'Offline installer verified and launched.',
      };
    },

    app_open_external_url: () => ({ ok: true }),

    app_open_local_path: ({ sessionToken }) => {
      this.requireAuth(sessionToken, 'app_open_local_path');
      return { ok: true };
    },
  };

  async invoke<K extends IpcCommandName>(
    cmd: K,
    args: IpcCommandSpec[K]['req'],
  ): Promise<IpcCommandSpec[K]['res']> {
    const handler = this.handlers[cmd];
    if (!handler) {
      throw makeError('INTERNAL_ERROR', `Unknown IPC command: ${cmd}`);
    }
    return handler(args);
  }
}

export const mockBackend = new MockThadayamBackend();
