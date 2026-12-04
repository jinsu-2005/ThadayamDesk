/**
 * Contract #7: Append-Only Tamper-Evident Audit Trail Schemas (FR-13.1..13.3, FR-15.9)
 */

import type { UserRole } from './rbac';

export type AuditEventType =
  | 'LOGIN'
  | 'LOGIN_FAILED'
  | 'LOGOUT'
  | 'LOCK'
  | 'UNLOCK'
  | 'CASE_CREATE'
  | 'CASE_ACCESS'
  | 'FOLDER_ASSIGN'
  | 'FILE_SCAN'
  | 'FILE_PARSE'
  | 'OCR_RUN'
  | 'ANALYSIS_QUERY'
  | 'CHAT_QUERY'
  | 'DOC_GENERATE'
  | 'AUDIT_EXPORT'
  | 'ANONYMISED_EXPORT'
  | 'USER_MANAGE'
  | 'MODEL_UPDATE'
  | 'AUTH_DENIED';

export interface AuditEventRecord {
  id: number;
  eventId: string;
  eventType: AuditEventType;
  userId: string | null;
  username: string;
  userRole: UserRole | null;
  computerName: string;
  caseId: string | null;
  sourceFileRef: string | null;
  modelVersion: string | null;
  details: Record<string, unknown>;
  prevEntryHash: string;
  entryHash: string;
  createdAt: string;
}

export interface AuditQueryFilter {
  eventType?: AuditEventType;
  username?: string;
  caseId?: string;
  fromIso?: string;
  toIso?: string;
  limit?: number;
  offset?: number;
}

export interface AuditExportResult {
  exportPath: string;
  format: 'JSON' | 'CSV';
  recordCount: number;
  sha256Hash: string;
  chainVerified: boolean;
  exportedAt: string;
}

export interface AnonymisedExportResult {
  exportPath: string;
  caseCount: number;
  redactedFieldCount: number;
  sha256Hash: string;
  exportedAt: string;
}
