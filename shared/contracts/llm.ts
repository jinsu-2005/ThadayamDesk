/**
 * Contract #8: Local LLM Provider, Tool-Calling, Streaming, and Model Release Schemas
 * (FR-7.1..7.5, FR-9.1..9.3, FR-10.1..10.2, FR-11.1..11.3, FR-15.1..15.12)
 */

import type { SourceCitation } from './records';

export type SupportedLanguage = 'en' | 'ta' | 'ta-en';
export type LlmProviderKind = 'MOCK' | 'OLLAMA';

export interface LlmToolDefinition {
  name:
    | 'query_cdr'
    | 'query_ipdr'
    | 'query_caf'
    | 'query_bank'
    | 'get_suspect_profile'
    | 'get_top_contacts'
    | 'detect_patterns'
    | 'get_cross_case_links'
    | 'get_case_summary'
    | 'suggest_next_steps'
    | 'prepare_document_request';
  description: string;
  parametersSchema: Record<string, unknown>;
}

export interface LlmToolCallRecord {
  toolName: LlmToolDefinition['name'];
  arguments: Record<string, unknown>;
  resultRowCount: number;
  executionMs: number;
}

export interface ChatMessageItem {
  id: string;
  caseId: string;
  role: 'USER' | 'ASSISTANT' | 'SYSTEM';
  language: SupportedLanguage;
  content: string;
  citations: SourceCitation[];
  toolCalls: LlmToolCallRecord[];
  isLegalAdvisory: boolean;
  isRefusal: boolean;
  isOcrSourced: boolean;
  ocrConfidence: number | null;
  modelName: string | null;
  modelVersion: string | null;
  createdAt: string;
}

export interface SendChatRequest {
  caseId: string;
  message: string;
  preferredLanguage?: SupportedLanguage;
  requestId?: string;
}

export interface ChatStreamChunkEvent {
  requestId: string;
  caseId: string;
  delta: string;
  done: boolean;
}

export interface ModelReleaseInfo {
  id: string;
  modelName: string;
  version: string;
  provider: LlmProviderKind;
  license: string;
  sha256Hash: string;
  isActive: boolean;
  endpointUrl: string;
  numCtx: number;
  supportsTools: boolean;
  supportsThinkDisable: boolean;
  installedAt: string;
}
