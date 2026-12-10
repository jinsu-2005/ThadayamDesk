/**
 * Contract #8: Local LLM Provider, Tool-Calling, Streaming, and Model Release Schemas
 * (FR-7.1..7.5, FR-9.1..9.3, FR-10.1..10.2, FR-11.1..11.3, FR-15.1..15.12)
 */

import type { SourceCitation } from './records';

export type SupportedLanguage = 'en' | 'ta' | 'ta-en';
export type LlmProviderKind = 'MOCK' | 'OLLAMA' | 'GEMINI';

export interface OllamaModelInfo {
  name: string;
  sizeBytes: number;
  digest: string;
  modifiedAt: string;
  parameterSize?: string | null;
  quantizationLevel?: string | null;
}

export interface OllamaRuntimeStatus {
  binaryFound: boolean;
  binaryPath: string | null;
  serverRunning: boolean;
  managedByApp: boolean;
  endpointUrl: string;
  modelsDir: string;
  defaultModelsDir: string;
  installedModels: OllamaModelInfo[];
  errorMessage?: string | null;
}

export interface LlmRuntimeConfigView {
  provider: LlmProviderKind;
  ollamaEndpointUrl: string;
  ollamaModel: string;
  ollamaModelsDir: string;
  defaultOllamaModelsDir: string;
  ollamaBinaryPath: string | null;
  ollamaAutoStart: boolean;
  ollamaNumCtx: number;
  ollamaDisableThinking: boolean;
  geminiModel: string;
  geminiCloudOptIn: boolean;
  geminiApiKeyConfigured: boolean;
  geminiApiKeyHint: string | null;
  activeModelLabel: string;
  isOfflineMode: boolean;
}

export interface UpdateLlmConfigInput {
  provider: LlmProviderKind;
  ollamaEndpointUrl?: string;
  ollamaModel?: string;
  ollamaModelsDir?: string;
  ollamaBinaryPath?: string | null;
  ollamaAutoStart?: boolean;
  ollamaNumCtx?: number;
  ollamaDisableThinking?: boolean;
  geminiModel?: string;
  geminiCloudOptIn?: boolean;
  geminiApiKey?: string | null;
  clearGeminiApiKey?: boolean;
}

export interface LlmConnectionTestResult {
  ok: boolean;
  provider: LlmProviderKind;
  message: string;
  latencyMs: number;
  availableModels: string[];
}

export interface LlmPullProgressEvent {
  model: string;
  status: string;
  completedBytes: number;
  totalBytes: number;
  percent: number;
  done: boolean;
  error?: string | null;
}

export interface AppUpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseName: string;
  releaseNotes: string;
  releaseUrl: string;
  publishedAt: string | null;
  installerAssetName: string | null;
  installerDownloadUrl: string | null;
  installerSizeBytes: number | null;
  checksumAssetUrl: string | null;
  repoUrl: string;
}

export interface AppUpdateProgressEvent {
  assetName: string;
  status: string;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  done: boolean;
}

export interface AppUpdateInstallResult {
  ok: boolean;
  installerPath: string;
  sha256Hash: string;
  checksumVerified: boolean;
  message: string;
}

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
