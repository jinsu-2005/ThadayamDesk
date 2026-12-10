import { useCallback, useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Cloud,
  Cpu,
  Download,
  FolderOpen,
  HardDrive,
  Play,
  RefreshCw,
  ShieldCheck,
  WifiOff,
} from 'lucide-react';
import type {
  LlmConnectionTestResult,
  LlmProviderKind,
  LlmPullProgressEvent,
  LlmRuntimeConfigView,
  OllamaRuntimeStatus,
} from '@contracts/llm';
import {
  invokeIpc,
  normalizeAppError,
  pickDirectoryNative,
  pickExecutableNative,
  subscribeLlmPullProgress,
} from '@/api/client';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';
import { formatBytes } from '@/utils/format';

interface AiSettingsModalProps {
  open: boolean;
  sessionToken: string;
  onClose: () => void;
  onConfigUpdated: (config: LlmRuntimeConfigView) => void;
}

const CURATED_OLLAMA_MODELS = [
  { tag: 'qwen3.5:4b', note: '3.2 GB · Fast (4 GB VRAM / EN + தமிழ்)' },
  { tag: 'qwen3.5:9b', note: '6.1 GB · High accuracy (8 GB+ VRAM / 16 GB RAM)' },
  { tag: 'gemma4:e2b', note: '6.7 GB · Multilingual Google open-weights' },
];

const DEFAULT_GEMINI_MODELS = ['gemini-3.8-flash', 'gemini-3.6-flash', 'gemini-3.5-flash-lite'];

export function AiSettingsModal({
  open,
  sessionToken,
  onClose,
  onConfigUpdated,
}: AiSettingsModalProps) {
  const { lang, t } = useI18n();

  const [provider, setProvider] = useState<LlmProviderKind>('OLLAMA');
  const [ollamaEndpoint, setOllamaEndpoint] = useState('http://127.0.0.1:11434');
  const [ollamaModel, setOllamaModel] = useState('qwen3.5:4b');
  const [ollamaModelsDir, setOllamaModelsDir] = useState('');
  const [defaultModelsDir, setDefaultModelsDir] = useState('');
  const [ollamaBinaryPath, setOllamaBinaryPath] = useState('');
  const [ollamaAutoStart, setOllamaAutoStart] = useState(true);
  const [ollamaNumCtx, setOllamaNumCtx] = useState(8192);
  const [ollamaDisableThinking, setOllamaDisableThinking] = useState(true);

  const [geminiModel, setGeminiModel] = useState('gemini-3.8-flash');
  const [geminiCloudOptIn, setGeminiCloudOptIn] = useState(false);
  const [geminiApiKeyInput, setGeminiApiKeyInput] = useState('');
  const [geminiKeyConfigured, setGeminiKeyConfigured] = useState(false);
  const [geminiKeyHint, setGeminiKeyHint] = useState<string | null>(null);
  const [clearGeminiKey, setClearGeminiKey] = useState(false);
  const [geminiModelOptions, setGeminiModelOptions] = useState<string[]>(DEFAULT_GEMINI_MODELS);

  const [ollamaStatus, setOllamaStatus] = useState<OllamaRuntimeStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [startingServer, setStartingServer] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<LlmConnectionTestResult | null>(null);

  const [pullTag, setPullTag] = useState('');
  const [pulling, setPulling] = useState(false);
  const [pullProgress, setPullProgress] = useState<LlmPullProgressEvent | null>(null);

  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const loadState = useCallback(async () => {
    setLoading(true);
    setErrorMsg(null);
    try {
      const [cfg, st] = await Promise.all([
        invokeIpc('llm_get_config', { sessionToken }),
        invokeIpc('llm_ollama_status', { sessionToken }),
      ]);
      setProvider(cfg.provider);
      setOllamaEndpoint(cfg.ollamaEndpointUrl);
      setOllamaModel(cfg.ollamaModel);
      setOllamaModelsDir(cfg.ollamaModelsDir);
      setDefaultModelsDir(cfg.defaultOllamaModelsDir);
      setOllamaBinaryPath(cfg.ollamaBinaryPath ?? st.binaryPath ?? '');
      setOllamaAutoStart(cfg.ollamaAutoStart);
      setOllamaNumCtx(cfg.ollamaNumCtx);
      setOllamaDisableThinking(cfg.ollamaDisableThinking);
      setGeminiModel(cfg.geminiModel);
      setGeminiCloudOptIn(cfg.geminiCloudOptIn);
      setGeminiKeyConfigured(cfg.geminiApiKeyConfigured);
      setGeminiKeyHint(cfg.geminiApiKeyHint);
      setGeminiApiKeyInput('');
      setClearGeminiKey(false);
      setOllamaStatus(st);
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setLoading(false);
    }
  }, [lang, sessionToken]);

  useEffect(() => {
    if (open) {
      setTestResult(null);
      setPullProgress(null);
      void loadState();
    }
  }, [open, loadState]);

  useEffect(() => {
    if (!open) return undefined;
    return subscribeLlmPullProgress((ev) => {
      setPullProgress(ev);
    });
  }, [open]);

  async function handleRefreshOllama() {
    setErrorMsg(null);
    try {
      const st = await invokeIpc('llm_ollama_status', { sessionToken });
      setOllamaStatus(st);
      if (
        st.installedModels.length > 0 &&
        !st.installedModels.some((m) => m.name === ollamaModel)
      ) {
        setOllamaModel(st.installedModels[0].name);
      }
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    }
  }

  async function handleStartServer(restart: boolean) {
    setStartingServer(true);
    setErrorMsg(null);
    try {
      const st = await invokeIpc('llm_ollama_start', {
        sessionToken,
        modelsDir: ollamaModelsDir.trim() || undefined,
        binaryPath: ollamaBinaryPath.trim() || null,
        restart,
      });
      setOllamaStatus(st);
      if (
        st.installedModels.length > 0 &&
        !st.installedModels.some((m) => m.name === ollamaModel)
      ) {
        setOllamaModel(st.installedModels[0].name);
      }
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setStartingServer(false);
    }
  }

  async function handleBrowseModelsDir() {
    const picked = await pickDirectoryNative('Select Local Ollama Models Directory');
    if (picked) {
      setOllamaModelsDir(picked);
    }
  }

  async function handleBrowseBinary() {
    const picked = await pickExecutableNative('Select ollama.exe Executable');
    if (picked) {
      setOllamaBinaryPath(picked);
    }
  }

  async function handlePullModel(targetTag: string) {
    const tag = targetTag.trim();
    if (!tag || pulling) return;
    setPulling(true);
    setErrorMsg(null);
    setPullProgress({
      model: tag,
      status: 'starting...',
      completedBytes: 0,
      totalBytes: 0,
      percent: 0,
      done: false,
      error: null,
    });
    try {
      await invokeIpc('llm_ollama_pull', { sessionToken, model: tag });
      setPullTag('');
      await handleRefreshOllama();
      setOllamaModel(tag);
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setPulling(false);
    }
  }

  async function handleTestConnection() {
    setTesting(true);
    setErrorMsg(null);
    setTestResult(null);
    try {
      const res = await invokeIpc('llm_test_connection', {
        sessionToken,
        provider,
        ollamaEndpointUrl: ollamaEndpoint.trim(),
        ollamaModel: ollamaModel.trim(),
        geminiApiKey: geminiApiKeyInput.trim() || undefined,
        geminiModel: geminiModel.trim(),
      });
      setTestResult(res);
      if (res.ok && provider === 'GEMINI' && res.availableModels.length > 0) {
        const merged = Array.from(new Set([...DEFAULT_GEMINI_MODELS, ...res.availableModels]));
        setGeminiModelOptions(merged);
      }
      if (res.ok && provider === 'OLLAMA') {
        await handleRefreshOllama();
      }
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    } finally {
      setTesting(false);
    }
  }

  async function handleSave() {
    setSaving(true);
    setErrorMsg(null);
    try {
      const updated = await invokeIpc('llm_update_config', {
        sessionToken,
        input: {
          provider,
          ollamaEndpointUrl: ollamaEndpoint.trim(),
          ollamaModel: ollamaModel.trim(),
          ollamaModelsDir: ollamaModelsDir.trim(),
          ollamaBinaryPath: ollamaBinaryPath.trim() || null,
          ollamaAutoStart,
          ollamaNumCtx,
          ollamaDisableThinking,
          geminiModel: geminiModel.trim(),
          geminiCloudOptIn,
          geminiApiKey: geminiApiKeyInput.trim() || undefined,
          clearGeminiApiKey: clearGeminiKey,
        },
      });
      onConfigUpdated(updated);
      onClose();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setSaving(false);
    }
  }

  const installedNames = new Set((ollamaStatus?.installedModels ?? []).map((m) => m.name));

  return (
    <Modal
      open={open}
      title={t('aiSettingsTitle')}
      onClose={onClose}
      maxWidth={600}
      testId="ai-settings-modal"
    >
      {errorMsg && (
        <div className="callout callout-error" role="alert" data-testid="ai-settings-error">
          <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
          <span>{errorMsg}</span>
        </div>
      )}

      {/* Provider Mode Selector */}
      <div className="subtab-bar" role="tablist" aria-label="AI Engine Provider">
        <button
          type="button"
          role="tab"
          aria-selected={provider === 'OLLAMA'}
          className={`subtab-btn ${provider === 'OLLAMA' ? 'active' : ''}`}
          onClick={() => {
            setProvider('OLLAMA');
            setTestResult(null);
          }}
          data-testid="ai-mode-ollama"
        >
          <HardDrive size={12} style={{ marginRight: 4, verticalAlign: '-1px' }} />
          {t('aiModeOllama')}
        </button>

        <button
          type="button"
          role="tab"
          aria-selected={provider === 'GEMINI'}
          className={`subtab-btn ${provider === 'GEMINI' ? 'active' : ''}`}
          onClick={() => {
            setProvider('GEMINI');
            setTestResult(null);
          }}
          data-testid="ai-mode-gemini"
        >
          <Cloud size={12} style={{ marginRight: 4, verticalAlign: '-1px' }} />
          {t('aiModeGemini')}
        </button>

        <button
          type="button"
          role="tab"
          aria-selected={provider === 'MOCK'}
          className={`subtab-btn ${provider === 'MOCK' ? 'active' : ''}`}
          onClick={() => {
            setProvider('MOCK');
            setTestResult(null);
          }}
          data-testid="ai-mode-mock"
        >
          <Cpu size={12} style={{ marginRight: 4, verticalAlign: '-1px' }} />
          {t('aiModeMock')}
        </button>
      </div>

      {loading ? (
        <div style={{ fontSize: 12, color: 'var(--text-muted)', padding: '8px 0' }}>
          Loading AI configuration...
        </div>
      ) : (
        <>
          {/* LOCAL OLLAMA PANEL */}
          {provider === 'OLLAMA' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 9 }}>
              {/* Live Server Status Bar */}
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 8,
                  padding: '6px 8px',
                  borderRadius: 3,
                  background: 'var(--bg-subtle)',
                  border: '1px solid var(--border-subtle)',
                  flexWrap: 'wrap',
                }}
                data-testid="ollama-status-strip"
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12 }}>
                  <span
                    className="dot-live"
                    style={{
                      background: ollamaStatus?.serverRunning
                        ? 'var(--status-ready)'
                        : 'var(--status-warn)',
                    }}
                  />
                  <strong>
                    {ollamaStatus?.serverRunning
                      ? `Running (${ollamaStatus.installedModels.length} models)`
                      : ollamaStatus?.binaryFound
                        ? 'Ollama Stopped'
                        : 'Ollama Not Installed'}
                  </strong>
                  <span className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                    {ollamaEndpoint}
                  </span>
                </div>

                <div style={{ display: 'flex', gap: 4 }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={startingServer}
                    onClick={() => void handleStartServer(Boolean(ollamaStatus?.serverRunning))}
                    data-testid="ollama-start-btn"
                  >
                    <Play size={11} />
                    <span>
                      {startingServer
                        ? 'Starting...'
                        : ollamaStatus?.serverRunning
                          ? 'Restart'
                          : 'Start Server'}
                    </span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void handleRefreshOllama()}
                    data-testid="ollama-refresh-btn"
                  >
                    <RefreshCw size={11} />
                  </button>
                </div>
              </div>

              {ollamaStatus && !ollamaStatus.binaryFound && (
                <div className="callout callout-warn">
                  <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
                  <span>
                    Ollama runtime was not found automatically. Install Ollama for Windows (or
                    browse to a portable <code>ollama.exe</code> below), or switch to Google AI
                    Studio / Mock mode.
                  </span>
                </div>
              )}

              {/* Active Model & Endpoint */}
              <div className="grid-2">
                <div className="field-group">
                  <label htmlFor="ai-ollama-model" className="field-label">
                    Active Local Model
                  </label>
                  {ollamaStatus && ollamaStatus.installedModels.length > 0 ? (
                    <select
                      id="ai-ollama-model"
                      className="select mono"
                      value={ollamaModel}
                      onChange={(e) => setOllamaModel(e.target.value)}
                      data-testid="ollama-model-select"
                    >
                      {!installedNames.has(ollamaModel) && ollamaModel && (
                        <option value={ollamaModel}>{ollamaModel} (not pulled)</option>
                      )}
                      {ollamaStatus.installedModels.map((m) => (
                        <option key={m.name} value={m.name}>
                          {m.name} ({formatBytes(m.sizeBytes)})
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input
                      id="ai-ollama-model"
                      className="input mono"
                      value={ollamaModel}
                      onChange={(e) => setOllamaModel(e.target.value)}
                      placeholder="qwen3.5:4b"
                      data-testid="ollama-model-select"
                    />
                  )}
                </div>

                <div className="field-group">
                  <label htmlFor="ai-ollama-ctx" className="field-label">
                    Context Window (tokens)
                  </label>
                  <select
                    id="ai-ollama-ctx"
                    className="select mono"
                    value={ollamaNumCtx}
                    onChange={(e) => setOllamaNumCtx(Number(e.target.value))}
                  >
                    <option value={4096}>4096 (Low VRAM)</option>
                    <option value={8192}>8192 (Recommended)</option>
                    <option value={16384}>16384 (Large Cases)</option>
                  </select>
                </div>
              </div>

              {/* Models Storage Folder (Existing D:\OLLAMA or App Default) */}
              <div className="field-group">
                <div
                  style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}
                >
                  <label htmlFor="ai-models-dir" className="field-label">
                    Models Directory (OLLAMA_MODELS)
                  </label>
                  {defaultModelsDir && ollamaModelsDir !== defaultModelsDir && (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      style={{ fontSize: 10.5, padding: '1px 5px' }}
                      onClick={() => setOllamaModelsDir(defaultModelsDir)}
                    >
                      Use App Folder
                    </button>
                  )}
                </div>
                <div style={{ display: 'flex', gap: 5 }}>
                  <input
                    id="ai-models-dir"
                    className="input mono"
                    value={ollamaModelsDir}
                    onChange={(e) => setOllamaModelsDir(e.target.value)}
                    placeholder="D:\OLLAMA\models"
                    data-testid="ollama-models-dir-input"
                  />
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void handleBrowseModelsDir()}
                  >
                    <FolderOpen size={12} />
                    <span>Browse</span>
                  </button>
                </div>
              </div>

              {/* Endpoint & Optional Binary Path */}
              <div className="grid-2">
                <div className="field-group">
                  <label htmlFor="ai-ollama-endpoint" className="field-label">
                    Loopback Endpoint
                  </label>
                  <input
                    id="ai-ollama-endpoint"
                    className="input mono"
                    value={ollamaEndpoint}
                    onChange={(e) => setOllamaEndpoint(e.target.value)}
                  />
                </div>
                <div className="field-group">
                  <label htmlFor="ai-ollama-bin" className="field-label">
                    Ollama Executable (optional)
                  </label>
                  <div style={{ display: 'flex', gap: 4 }}>
                    <input
                      id="ai-ollama-bin"
                      className="input mono"
                      value={ollamaBinaryPath}
                      onChange={(e) => setOllamaBinaryPath(e.target.value)}
                      placeholder="Auto-detected"
                    />
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void handleBrowseBinary()}
                    >
                      ...
                    </button>
                  </div>
                </div>
              </div>

              <div style={{ display: 'flex', gap: 14, flexWrap: 'wrap', fontSize: 12 }}>
                <label style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                  <input
                    type="checkbox"
                    checked={ollamaDisableThinking}
                    onChange={(e) => setOllamaDisableThinking(e.target.checked)}
                  />
                  <span>Fast responses (disable thinking tokens)</span>
                </label>
                <label style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                  <input
                    type="checkbox"
                    checked={ollamaAutoStart}
                    onChange={(e) => setOllamaAutoStart(e.target.checked)}
                  />
                  <span>Auto-start Ollama on app launch</span>
                </label>
              </div>

              {/* In-App Model Downloader */}
              <div
                style={{
                  padding: '8px 9px',
                  borderRadius: 3,
                  background: 'var(--bg-canvas)',
                  border: '1px solid var(--border-subtle)',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 6,
                }}
              >
                <div className="sidebar-heading">Download Local Model into Folder</div>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                  {CURATED_OLLAMA_MODELS.map((preset) => {
                    const installed = installedNames.has(preset.tag);
                    return (
                      <div
                        key={preset.tag}
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'space-between',
                          gap: 8,
                          fontSize: 12,
                        }}
                      >
                        <div style={{ minWidth: 0 }}>
                          <span className="mono" style={{ fontWeight: 600 }}>
                            {preset.tag}
                          </span>{' '}
                          <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                            {preset.note}
                          </span>
                        </div>
                        {installed ? (
                          <span className="pill pill-ready">
                            <CheckCircle2 size={11} /> Installed
                          </span>
                        ) : (
                          <button
                            type="button"
                            className="btn btn-sm"
                            disabled={pulling}
                            onClick={() => void handlePullModel(preset.tag)}
                            data-testid={`pull-preset-${preset.tag}`}
                          >
                            <Download size={11} />
                            <span>Download</span>
                          </button>
                        )}
                      </div>
                    );
                  })}
                </div>

                <div style={{ display: 'flex', gap: 5, marginTop: 2 }}>
                  <input
                    className="input mono"
                    placeholder="Custom Ollama tag (e.g. llama3.2:3b, bonsai-2:9b)"
                    value={pullTag}
                    onChange={(e) => setPullTag(e.target.value)}
                    disabled={pulling}
                    data-testid="ollama-pull-input"
                  />
                  <button
                    type="button"
                    className="btn btn-sm btn-evidence"
                    disabled={pulling || !pullTag.trim()}
                    onClick={() => void handlePullModel(pullTag)}
                    data-testid="ollama-pull-btn"
                  >
                    <Download size={12} />
                    <span>{pulling ? 'Pulling...' : 'Pull'}</span>
                  </button>
                </div>

                {pullProgress && (
                  <div
                    style={{ display: 'flex', flexDirection: 'column', gap: 3 }}
                    data-testid="ollama-pull-progress"
                  >
                    <div
                      style={{
                        display: 'flex',
                        justifyContent: 'space-between',
                        fontSize: 11,
                        color: 'var(--text-secondary)',
                      }}
                    >
                      <span className="mono">
                        {pullProgress.model}: {pullProgress.status}
                      </span>
                      <span className="mono">
                        {pullProgress.percent}%
                        {pullProgress.totalBytes > 0
                          ? ` (${formatBytes(pullProgress.completedBytes)} / ${formatBytes(pullProgress.totalBytes)})`
                          : ''}
                      </span>
                    </div>
                    <div
                      style={{
                        height: 5,
                        borderRadius: 2,
                        background: 'var(--border-subtle)',
                        overflow: 'hidden',
                      }}
                    >
                      <div
                        style={{
                          height: '100%',
                          width: `${pullProgress.percent}%`,
                          background: 'var(--accent-evidence)',
                          transition: 'width 0.15s ease',
                        }}
                      />
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}

          {/* GOOGLE AI STUDIO (GEMINI) PANEL */}
          {provider === 'GEMINI' && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 9 }}>
              <div className="callout callout-warn">
                <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
                <span>
                  Optional Cloud Mode: active case chat prompts are sent over HTTPS to{' '}
                  <span className="mono">generativelanguage.googleapis.com</span>. Switch back to
                  Local Ollama anytime for strict air-gapped operation.
                </span>
              </div>

              <div className="field-group">
                <div
                  style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}
                >
                  <label htmlFor="ai-gemini-key" className="field-label">
                    Google AI Studio API Key
                  </label>
                  {geminiKeyConfigured && !clearGeminiKey && (
                    <span className="mono" style={{ fontSize: 11, color: 'var(--status-ready)' }}>
                      Saved ({geminiKeyHint})
                    </span>
                  )}
                </div>
                <div style={{ display: 'flex', gap: 5 }}>
                  <input
                    id="ai-gemini-key"
                    type="password"
                    className="input mono"
                    value={geminiApiKeyInput}
                    onChange={(e) => {
                      setGeminiApiKeyInput(e.target.value);
                      setClearGeminiKey(false);
                    }}
                    placeholder={
                      geminiKeyConfigured && !clearGeminiKey
                        ? 'Enter new key to replace saved key'
                        : 'AIzaSy...'
                    }
                    data-testid="gemini-apikey-input"
                  />
                  {geminiKeyConfigured && !clearGeminiKey && (
                    <button
                      type="button"
                      className="btn btn-sm btn-danger"
                      onClick={() => {
                        setClearGeminiKey(true);
                        setGeminiApiKeyInput('');
                      }}
                    >
                      Clear
                    </button>
                  )}
                </div>
              </div>

              <div className="field-group">
                <label htmlFor="ai-gemini-model" className="field-label">
                  Gemini Model
                </label>
                <select
                  id="ai-gemini-model"
                  className="select mono"
                  value={geminiModel}
                  onChange={(e) => setGeminiModel(e.target.value)}
                  data-testid="gemini-model-select"
                >
                  {!geminiModelOptions.includes(geminiModel) && (
                    <option value={geminiModel}>{geminiModel}</option>
                  )}
                  {geminiModelOptions.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              </div>

              <label
                style={{
                  display: 'flex',
                  alignItems: 'flex-start',
                  gap: 7,
                  fontSize: 12,
                  padding: '6px 8px',
                  borderRadius: 3,
                  background: 'var(--bg-subtle)',
                  border: '1px solid var(--border-subtle)',
                }}
              >
                <input
                  type="checkbox"
                  checked={geminiCloudOptIn}
                  onChange={(e) => setGeminiCloudOptIn(e.target.checked)}
                  style={{ marginTop: 2 }}
                  data-testid="gemini-optin-checkbox"
                />
                <span>
                  I confirm enabling optional Cloud API mode (prompts will be transmitted to Google
                  AI Studio using my API key).
                </span>
              </label>
            </div>
          )}

          {/* DETERMINISTIC MOCK PANEL */}
          {provider === 'MOCK' && (
            <div className="callout callout-info">
              <WifiOff size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              <span>
                Deterministic Offline Fallback: answers structured case queries directly from local
                PostgreSQL rules with zero GPU or RAM overhead.
              </span>
            </div>
          )}

          {testResult && (
            <div
              className={`callout ${testResult.ok ? 'callout-success' : 'callout-error'}`}
              data-testid="ai-test-result"
            >
              {testResult.ok ? (
                <ShieldCheck size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              ) : (
                <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              )}
              <span>
                {testResult.message} ({testResult.latencyMs} ms)
              </span>
            </div>
          )}

          <div className="modal-footer" style={{ justifyContent: 'space-between' }}>
            <button
              type="button"
              className="btn btn-sm"
              disabled={testing}
              onClick={() => void handleTestConnection()}
              data-testid="ai-test-connection-btn"
            >
              {testing ? 'Testing...' : 'Test Connection'}
            </button>

            <div style={{ display: 'flex', gap: 6 }}>
              <button type="button" className="btn btn-sm" onClick={onClose}>
                {t('cancelBtn')}
              </button>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={saving}
                onClick={() => void handleSave()}
                data-testid="ai-save-config-btn"
              >
                {saving ? 'Saving...' : 'Save & Activate'}
              </button>
            </div>
          </div>
        </>
      )}
    </Modal>
  );
}
