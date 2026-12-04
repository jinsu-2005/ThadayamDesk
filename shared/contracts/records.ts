/**
 * Contracts #5 & #6: CDR, IPDR, CAF, Bank Transactions, Source Citations,
 * Deterministic Analysis Findings, and Cross-Case Correlation Schemas.
 */

import type { EvidenceRecordType } from './cases';

export type CallType = 'IN' | 'OUT' | 'SMS_IN' | 'SMS_OUT' | 'CF' | 'OTHER';
export type NatType = 'IPV4_NO_NAT' | 'IPV4_CGNAT' | 'IPV6_NO_NAT' | 'IPV6_NAT';
export type BankMode =
  'UPI' | 'IMPS' | 'NEFT' | 'RTGS' | 'ATM' | 'POS' | 'CHEQUE' | 'CASH' | 'OTHER';

export type IndicatorType = 'PHONE' | 'IMEI' | 'BANK_ACCOUNT' | 'NAME' | 'IP';

/** Contract #6: Row/Page-level Source Provenance & Citation Format */
export interface SourceCitation {
  citationId: string;
  caseId: string;
  crimeNumber: string;
  evidenceFileId: string;
  fileName: string;
  sha256Hash: string;
  recordType: EvidenceRecordType;
  recordTable:
    'cdr_records' | 'ipdr_records' | 'caf_records' | 'bank_transactions' | 'ocr_extracts';
  recordId: number | string;
  location: string; // e.g. "Row 42" or "Page 3"
  snippet: string;
  isCrossCase: boolean;
  isOcrExtract?: boolean;
  ocrConfidence?: number;
}

export interface RejectedRowInfo {
  rowNumber: number;
  rawExcerpt: string;
  reason: string;
}

export interface FileParseSummary {
  evidenceFileId: string;
  fileName: string;
  recordType: EvidenceRecordType;
  sha256Hash: string;
  rowsRead: number;
  rowsImported: number;
  rowsDuplicate: number;
  rowsRejected: number;
  warnings: string[];
  rejectedRows: RejectedRowInfo[];
  durationMs: number;
}

export interface BatchParseResult {
  jobId: string;
  caseId: string;
  status: 'COMPLETED' | 'PARTIAL' | 'FAILED';
  summaries: FileParseSummary[];
  totalRowsRead: number;
  totalRowsImported: number;
  totalRowsRejected: number;
}

export interface CdrRecord {
  id: number;
  caseId: string;
  evidenceFileId: string;
  fileName: string;
  sourceRowNumber: number;
  callingNumber: string;
  calledNumber: string;
  callTimestamp: string;
  durationSeconds: number;
  callType: CallType;
  imei: string | null;
  imsi: string | null;
  cellId: string | null;
  towerLocation: string | null;
  operator: string | null;
  rawCallingNumber: string;
  rawCalledNumber: string;
  isDuplicate: boolean;
}

export interface IpdrRecord {
  id: number;
  caseId: string;
  evidenceFileId: string;
  fileName: string;
  sourceRowNumber: number;
  subscriberNumber: string | null;
  sourceIp: string;
  sourcePort: number | null;
  destinationIp: string;
  destinationPort: number | null;
  publicIp: string | null;
  publicPort: number | null;
  natType: NatType | null;
  sessionStart: string;
  sessionEnd: string | null;
  dataVolumeBytes: number | null;
  imei: string | null;
  cellId: string | null;
  isDuplicate: boolean;
}

export interface CafRecord {
  id: number;
  caseId: string;
  evidenceFileId: string;
  fileName: string;
  sourceRowOrPage: string;
  phoneNumber: string;
  subscriberName: string | null;
  fatherOrSpouseName: string | null;
  dateOfBirth: string | null;
  address: string | null;
  idType: string | null;
  idNumber: string | null;
  simIccid: string | null;
  imeiAtActivation: string | null;
  activationDate: string | null;
  operator: string | null;
  circle: string | null;
}

export interface BankTransactionRecord {
  id: number;
  caseId: string;
  evidenceFileId: string;
  fileName: string;
  sourceRowOrPage: string;
  accountNumber: string | null;
  bankName: string | null;
  txnDate: string;
  narration: string;
  debitAmount: number | null;
  creditAmount: number | null;
  balanceAmount: number | null;
  mode: BankMode | null;
  counterparty: string | null;
  referenceNumber: string | null;
  isDuplicate: boolean;
}

export interface CrossCaseMatch {
  indicatorType: IndicatorType;
  normalizedValue: string;
  sourceCaseId: string;
  sourceCrimeNumber: string;
  sourceCitation: SourceCitation;
  matchedCaseId: string;
  matchedCrimeNumber: string;
  matchedCitation: SourceCitation;
}

export interface TopContactStat {
  phoneNumber: string;
  totalCalls: number;
  incomingCalls: number;
  outgoingCalls: number;
  totalDurationSeconds: number;
  firstContactAt: string;
  lastContactAt: string;
  citations: SourceCitation[];
}

export interface PatternIndicator {
  id: string;
  category:
    | 'CALL_FORWARDING'
    | 'NIGHT_ACTIVITY'
    | 'ACTIVITY_SPIKE'
    | 'CALL_BANK_CORRELATION'
    | 'IPDR_CROSS_MATCH'
    | 'RAPID_CREDIT_DEBIT'
    | 'ROUND_AMOUNT_TRANSFER';
  severity: 'INFO' | 'MEDIUM' | 'HIGH';
  title: string;
  titleTa: string;
  description: string;
  descriptionTa: string;
  disclaimer: string; // Always indicator for IO verification, never conclusion of guilt (FR-8.6)
  citations: SourceCitation[];
}

export interface SuspectNumberProfile {
  phoneNumber: string;
  totalCdrCount: number;
  totalIpdrCount: number;
  totalDurationSeconds: number;
  uniqueContacts: number;
  repeatContacts: number;
  cafRecords: CafRecord[];
  topContacts: TopContactStat[];
  linkedBankTransactions: BankTransactionRecord[];
  indicators: PatternIndicator[];
  crossCaseMatches: CrossCaseMatch[];
}

export interface SourceInspectionPayload {
  citation: SourceCitation;
  rawFields: Record<string, string | number | boolean | null>;
  neighboringRowSummary: string;
  fileSizeBytes: number;
  firstReadAt: string;
}
