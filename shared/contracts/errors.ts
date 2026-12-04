/**
 * Contract #10: Standard Error Formats and Validation Rules
 * Owned exclusively by the Orchestrator.
 */

export type ErrorCode =
  | 'AUTH_INVALID_CREDENTIALS'
  | 'AUTH_UNAUTHENTICATED'
  | 'AUTH_SESSION_LOCKED'
  | 'AUTH_SESSION_EXPIRED'
  | 'AUTH_FORBIDDEN_ROLE'
  | 'VALIDATION_ERROR'
  | 'NOT_FOUND'
  | 'CONFLICT'
  | 'EVIDENCE_READ_ONLY_VIOLATION'
  | 'EVIDENCE_FOLDER_INVALID'
  | 'EVIDENCE_HASH_MISMATCH'
  | 'PARSE_ERROR'
  | 'UNSUPPORTED_FILE'
  | 'AUDIT_APPEND_ONLY_VIOLATION'
  | 'LLM_PROVIDER_ERROR'
  | 'LLM_CITATION_VALIDATION_FAILED'
  | 'DOCUMENT_MISSING_FIELDS'
  | 'DOCUMENT_GENERATION_FAILED'
  | 'DATABASE_ERROR'
  | 'INTERNAL_ERROR';

export interface AppError {
  code: ErrorCode;
  message: string;
  messageTa?: string;
  field?: string;
  details?: Record<string, unknown>;
}

export const MANDATORY_REPORT_DISCLAIMER =
  'This document is a processed extract. Original files are preserved unaltered.' as const;

export const MANDATORY_LEGAL_ADVISORY_DISCLAIMER =
  'Advisory only — subject to verification by the Legal Cell.' as const;

export const MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA =
  'ஆலோசனை மட்டுமே — சட்டப் பிரிவின் (Legal Cell) சரிபார்ப்புக்கு உட்பட்டது.' as const;

export const VALIDATION_RULES = {
  usernameMinLen: 3,
  usernameMaxLen: 64,
  passwordMinLen: 8,
  defaultInactivityTimeoutMins: 30,
  minInactivityTimeoutMins: 1,
  maxInactivityTimeoutMins: 480,
  sha256HexLength: 64,
  crimeNumberRegex: '^[A-Za-z0-9/\\-\\.\\s]{3,80}$',
  indianMsisdnNormalizedRegex: '^[6-9]\\d{9}$',
  imeiRegex: '^\\d{14,15}$',
  imsiRegex: '^\\d{15}$',
  iccidRegex: '^\\d{18,22}$',
} as const;
