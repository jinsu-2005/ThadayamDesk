/**
 * Contract #4: Case and Evidence Metadata Schemas (FR-2.1..2.4, FR-3.1..3.5, FR-4.1..4.2)
 */

export type CaseStatus = 'OPEN' | 'IN_PROGRESS' | 'UNDER_REVIEW' | 'CLOSED';

export type EvidenceFileFormat =
  'CSV' | 'XLSX' | 'XLS' | 'PDF_NATIVE' | 'PDF_SCANNED' | 'IMAGE' | 'TEXT' | 'UNSUPPORTED';

export type EvidenceRecordType = 'CDR' | 'IPDR' | 'CAF' | 'BANK_STATEMENT' | 'OTHER';

export type EvidenceFileStatus =
  'READY' | 'PARSING' | 'PARSED' | 'NEEDS_OCR' | 'OCR_DONE' | 'UNSUPPORTED' | 'ERROR';

export interface CaseSummary {
  id: string;
  ownerUserId: string;
  crimeNumber: string;
  incidentDate: string; // YYYY-MM-DD
  policeStation: string;
  district: string;
  description: string;
  status: CaseStatus;
  evidenceFolderPath: string | null;
  outputFolderPath: string;
  evidenceCount: number;
  parsedCount: number;
  crossCaseLinkCount: number;
  lastActivityAt: string;
  createdAt: string;
}

export interface CreateCaseInput {
  crimeNumber: string;
  incidentDate: string;
  policeStation: string;
  district: string;
  description: string;
}

export interface EvidenceFileItem {
  id: string;
  caseId: string;
  fileName: string;
  relativePath: string;
  absolutePath: string;
  fileSizeBytes: number;
  sha256Hash: string;
  fileFormat: EvidenceFileFormat;
  detectedRecordType: EvidenceRecordType;
  confirmedRecordType: EvidenceRecordType;
  status: EvidenceFileStatus;
  skipReason: string | null;
  rowsRead: number;
  rowsImported: number;
  rowsRejected: number;
  warnings: string[];
  firstReadAt: string;
  lastParsedAt: string | null;
}

export interface FolderScanResult {
  caseId: string;
  folderPath: string;
  scannedAt: string;
  totalFiles: number;
  readyCount: number;
  needsOcrCount: number;
  unsupportedCount: number;
  excludedOutputFolderSkipped: boolean;
  files: EvidenceFileItem[];
}

export interface IntegrityVerificationItem {
  evidenceFileId: string;
  fileName: string;
  expectedSha256: string;
  actualSha256: string | null;
  verified: boolean;
  message: string;
}
