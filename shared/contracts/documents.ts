/**
 * Contract #9: Template-Driven Document Generation & Versioning Schemas
 * (FR-4.3, FR-4.4, FR-12.1..12.6)
 */

import type { SupportedLanguage } from './llm';

export type DocumentCategory = 'REPORT' | 'LETTER' | 'EMAIL_DRAFT';
export type DocumentFormat = 'DOCX' | 'PDF' | 'TXT';

export interface DocumentTemplateItem {
  id: string;
  name: string;
  category: DocumentCategory;
  targetOrg: string | null;
  language: SupportedLanguage;
  templateBody: string;
  placeholders: string[];
  createdAt: string;
}

export interface SaveTemplateInput {
  name: string;
  category: DocumentCategory;
  targetOrg?: string | null;
  language: SupportedLanguage;
  templateBody: string;
}

export interface SourceFileHashEntry {
  evidenceFileId: string;
  fileName: string;
  sha256Hash: string;
}

export interface GenerateDocumentInput {
  caseId: string;
  templateId?: string | null;
  adHocTemplateName?: string | null;
  adHocTemplateBody?: string | null;
  category: DocumentCategory;
  formats: DocumentFormat[]; // REPORT/LETTER -> ['DOCX','PDF'], EMAIL_DRAFT -> ['TXT']
  title: string;
  fieldOverrides: Record<string, string>;
  sourceFileIds?: string[];
}

export interface MissingFieldsResponse {
  status: 'MISSING_FIELDS';
  missingFields: string[];
  promptMessage: string;
  promptMessageTa: string;
}

export interface GeneratedDocumentItem {
  id: string;
  caseId: string;
  templateId: string | null;
  docType: DocumentCategory;
  format: DocumentFormat;
  title: string;
  version: number;
  filePath: string;
  sha256Hash: string;
  sourceFileHashes: SourceFileHashEntry[];
  disclaimerIncluded: boolean;
  generatedByUsername: string;
  modelName: string;
  modelVersion: string;
  previewText: string;
  createdAt: string;
}

export interface GenerateDocumentSuccess {
  status: 'GENERATED';
  documents: GeneratedDocumentItem[];
}

export type GenerateDocumentResult = GenerateDocumentSuccess | MissingFieldsResponse;
