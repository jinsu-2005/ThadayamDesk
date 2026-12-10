import { useCallback, useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  ExternalLink,
  FolderOpen,
  RefreshCw,
  ShieldCheck,
} from 'lucide-react';
import type {
  AppUpdateCheckResult,
  AppUpdateInstallResult,
  AppUpdateProgressEvent,
} from '@contracts/llm';
import {
  invokeIpc,
  normalizeAppError,
  openExternalUrlSafe,
  pickExecutableNative,
  subscribeAppUpdateProgress,
} from '@/api/client';
import { BrandShieldLogo } from '@/components/BrandShieldLogo';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';
import { formatBytes } from '@/utils/format';

export type HelpModalMode = 'about' | 'shortcuts' | 'updates' | null;

export const DEVELOPER_NAME = 'Jinsu J';
export const DEVELOPER_GITHUB_URL = 'https://github.com/jinsu-2005';
export const GITHUB_REPO_URL = 'https://github.com/jinsu-2005/ThadayamDesk';
export const GITHUB_RELEASES_URL = 'https://github.com/jinsu-2005/ThadayamDesk/releases';
export const GITHUB_ISSUES_URL = 'https://github.com/jinsu-2005/ThadayamDesk/issues';

interface HelpModalProps {
  mode: HelpModalMode;
  sessionToken: string;
  activeModelLabel: string;
  onChangeMode: (mode: HelpModalMode) => void;
  onClose: () => void;
}

const SHORTCUT_ROWS: Array<{ keys: string; desc: string }> = [
  { keys: 'Ctrl + N', desc: 'Create new case (IO workspace)' },
  { keys: 'Ctrl + B', desc: 'Toggle left case & files sidebar' },
  { keys: 'Ctrl + I', desc: 'Toggle right Source Inspector panel' },
  { keys: 'Ctrl + F', desc: 'Focus search / filter box on current view' },
  { keys: 'Ctrl + 1 .. 6', desc: 'Switch Overview, Intake, Chat, Explorer, Cross-Case, Documents' },
  { keys: 'Ctrl + L', desc: 'Lock workstation session immediately' },
  { keys: 'Esc', desc: 'Close open menu, modal, or Source Inspector' },
  { keys: 'Alt + F4', desc: 'Exit application' },
];

export function HelpModal({
  mode,
  sessionToken,
  activeModelLabel,
  onChangeMode,
  onClose,
}: HelpModalProps) {
  const { lang, t } = useI18n();
  const [checking, setChecking] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateCheckResult | null>(null);
  const [downloading, setDownloading] = useState(false);
  const [progress, setProgress] = useState<AppUpdateProgressEvent | null>(null);
  const [installResult, setInstallResult] = useState<AppUpdateInstallResult | null>(null);
  const [offlinePath, setOfflinePath] = useState('');
  const [offlineSha, setOfflineSha] = useState('');
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const runUpdateCheck = useCallback(async () => {
    setChecking(true);
    setErrorMsg(null);
    setInstallResult(null);
    try {
      const res = await invokeIpc('app_check_update', { sessionToken });
      setUpdateInfo(res);
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setChecking(false);
    }
  }, [lang, sessionToken]);

  useEffect(() => {
    if (mode === 'updates') {
      setProgress(null);
      void runUpdateCheck();
    }
  }, [mode, runUpdateCheck]);

  useEffect(() => {
    if (mode !== 'updates') return undefined;
    return subscribeAppUpdateProgress(setProgress);
  }, [mode]);

  if (!mode) return null;

  async function handleDownloadUpdate() {
    if (!updateInfo?.installerDownloadUrl || !updateInfo.installerAssetName || downloading) return;
    setDownloading(true);
    setErrorMsg(null);
    setInstallResult(null);
    try {
      const res = await invokeIpc('app_download_and_install_update', {
        sessionToken,
        downloadUrl: updateInfo.installerDownloadUrl,
        assetName: updateInfo.installerAssetName,
        checksumUrl: updateInfo.checksumAssetUrl,
      });
      setInstallResult(res);
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setDownloading(false);
    }
  }

  async function handleBrowseOfflineInstaller() {
    const picked = await pickExecutableNative('Select Offline ThadayamDesk Installer (.exe)');
    if (picked) setOfflinePath(picked);
  }

  async function handleInstallOffline() {
    if (!offlinePath.trim()) return;
    setErrorMsg(null);
    setInstallResult(null);
    try {
      const res = await invokeIpc('app_install_offline_update', {
        sessionToken,
        installerPath: offlinePath.trim(),
        expectedSha256: offlineSha.trim() || null,
      });
      setInstallResult(res);
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    }
  }

  const title =
    mode === 'about'
      ? t('aboutTitle')
      : mode === 'updates'
        ? t('updatesTitle')
        : t('shortcutsTitle');

  const testId =
    mode === 'about' ? 'about-modal' : mode === 'updates' ? 'updates-modal' : 'shortcuts-modal';

  return (
    <Modal open={Boolean(mode)} title={title} onClose={onClose} maxWidth={500} testId={testId}>
      {mode === 'about' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <BrandShieldLogo size={36} />
            <div>
              <div style={{ fontWeight: 700, fontSize: 14 }}>ThadayamDesk v0.1.0</div>
              <div style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>
                Offline-First AI Cybercrime Investigation Workbench
              </div>
              <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>{t('orgName')}</div>
            </div>
          </div>

          <div className="key-val-list">
            <div className="key-val-row">
              <span className="key-val-k">Developer</span>
              <span className="key-val-v">
                <strong>{DEVELOPER_NAME}</strong>{' '}
                <button
                  type="button"
                  className="link-inline mono"
                  onClick={() => void openExternalUrlSafe(DEVELOPER_GITHUB_URL)}
                  data-testid="about-developer-link"
                >
                  (@jinsu-2005)
                </button>
              </span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">GitHub</span>
              <span className="key-val-v">
                <button
                  type="button"
                  className="link-inline mono"
                  onClick={() => void openExternalUrlSafe(GITHUB_REPO_URL)}
                  data-testid="about-github-link"
                >
                  github.com/jinsu-2005/ThadayamDesk
                  <ExternalLink size={11} />
                </button>
              </span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Active AI</span>
              <span className="key-val-v mono">{activeModelLabel}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Database</span>
              <span className="key-val-v mono">PostgreSQL 17 (127.0.0.1:5432)</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Evidence Mode</span>
              <span className="key-val-v">Read-only · SHA-256 verified</span>
            </div>
          </div>

          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => void openExternalUrlSafe(GITHUB_RELEASES_URL)}
              data-testid="about-releases-link"
            >
              <ExternalLink size={12} />
              <span>GitHub Releases</span>
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => void openExternalUrlSafe(GITHUB_ISSUES_URL)}
              data-testid="about-issues-link"
            >
              <ExternalLink size={12} />
              <span>Report Issue</span>
            </button>
          </div>

          <div className="modal-footer" style={{ justifyContent: 'space-between' }}>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => onChangeMode('updates')}
              data-testid="about-check-updates-btn"
            >
              <RefreshCw size={12} />
              <span>{t('menuItemCheckUpdates')}</span>
            </button>
            <button type="button" className="btn btn-primary btn-sm" onClick={onClose}>
              OK
            </button>
          </div>
        </div>
      )}

      {mode === 'updates' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 9 }}>
          {errorMsg && (
            <div className="callout callout-error" role="alert">
              <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              <span>{errorMsg}</span>
            </div>
          )}

          {installResult && (
            <div className="callout callout-success" data-testid="update-install-result">
              <ShieldCheck size={14} style={{ flexShrink: 0, marginTop: 1 }} />
              <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                <strong>{installResult.message}</strong>
                <span className="mono" style={{ fontSize: 11 }}>
                  SHA-256: {installResult.sha256Hash}
                </span>
              </div>
            </div>
          )}

          {/* GitHub Releases Section */}
          <div
            style={{
              padding: '8px 10px',
              borderRadius: 3,
              background: 'var(--bg-canvas)',
              border: '1px solid var(--border-subtle)',
              display: 'flex',
              flexDirection: 'column',
              gap: 7,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
              <span className="sidebar-heading">GitHub Releases · jinsu-2005/ThadayamDesk</span>
              <button
                type="button"
                className="btn btn-sm"
                disabled={checking}
                onClick={() => void runUpdateCheck()}
                data-testid="updates-recheck-btn"
              >
                <RefreshCw size={11} />
                <span>{checking ? 'Checking...' : 'Check Now'}</span>
              </button>
            </div>

            {updateInfo && (
              <>
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                  <span className="mono" style={{ fontSize: 12 }}>
                    Installed: <strong>v{updateInfo.currentVersion}</strong>
                  </span>
                  <span className="mono" style={{ fontSize: 12 }}>
                    Latest: <strong>v{updateInfo.latestVersion}</strong>
                  </span>
                  {updateInfo.updateAvailable ? (
                    <span className="pill pill-evidence" data-testid="update-available-badge">
                      Update Available
                    </span>
                  ) : (
                    <span className="pill pill-ready" data-testid="update-current-badge">
                      <CheckCircle2 size={11} /> Up to Date
                    </span>
                  )}
                </div>

                {updateInfo.releaseNotes && (
                  <pre
                    className="doc-preview-box"
                    style={{ maxHeight: 110, margin: 0, fontSize: 11 }}
                  >
                    {updateInfo.releaseNotes}
                  </pre>
                )}

                {progress && (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 3 }}>
                    <div
                      style={{
                        display: 'flex',
                        justifyContent: 'space-between',
                        fontSize: 11,
                        color: 'var(--text-secondary)',
                      }}
                    >
                      <span className="mono">{progress.status}</span>
                      <span className="mono">
                        {progress.percent}%
                        {progress.totalBytes > 0
                          ? ` (${formatBytes(progress.downloadedBytes)} / ${formatBytes(progress.totalBytes)})`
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
                          width: `${progress.percent}%`,
                          background: 'var(--accent-primary)',
                        }}
                      />
                    </div>
                  </div>
                )}

                <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                  {updateInfo.installerDownloadUrl && updateInfo.installerAssetName && (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      disabled={downloading}
                      onClick={() => void handleDownloadUpdate()}
                      data-testid="updates-download-btn"
                    >
                      <Download size={12} />
                      <span>
                        {downloading
                          ? 'Downloading...'
                          : updateInfo.updateAvailable
                            ? `Download & Install v${updateInfo.latestVersion}`
                            : `Reinstall v${updateInfo.latestVersion}`}
                        {updateInfo.installerSizeBytes
                          ? ` (${formatBytes(updateInfo.installerSizeBytes)})`
                          : ''}
                      </span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void openExternalUrlSafe(updateInfo.releaseUrl)}
                  >
                    <ExternalLink size={12} />
                    <span>Open on GitHub</span>
                  </button>
                </div>
              </>
            )}
          </div>

          {/* Air-Gapped / Offline Installer Section */}
          <div
            style={{
              padding: '8px 10px',
              borderRadius: 3,
              background: 'var(--bg-canvas)',
              border: '1px solid var(--border-subtle)',
              display: 'flex',
              flexDirection: 'column',
              gap: 6,
            }}
          >
            <span className="sidebar-heading">Offline Update Package (Air-Gapped Workstation)</span>
            <div style={{ display: 'flex', gap: 5 }}>
              <input
                className="input mono"
                placeholder="Path to ThadayamDesk_x.y.z_x64-setup.exe"
                value={offlinePath}
                onChange={(e) => setOfflinePath(e.target.value)}
                data-testid="offline-update-path"
              />
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => void handleBrowseOfflineInstaller()}
              >
                <FolderOpen size={12} />
                <span>Browse</span>
              </button>
            </div>
            <div style={{ display: 'flex', gap: 5 }}>
              <input
                className="input mono"
                placeholder="Optional expected SHA-256 checksum (64 hex chars)"
                value={offlineSha}
                onChange={(e) => setOfflineSha(e.target.value)}
                data-testid="offline-update-sha256"
              />
              <button
                type="button"
                className="btn btn-sm btn-evidence"
                disabled={!offlinePath.trim()}
                onClick={() => void handleInstallOffline()}
                data-testid="offline-update-install-btn"
              >
                <ShieldCheck size={12} />
                <span>Verify &amp; Install</span>
              </button>
            </div>
          </div>

          <div className="modal-footer">
            <button type="button" className="btn btn-sm" onClick={onClose}>
              Close
            </button>
          </div>
        </div>
      )}

      {mode === 'shortcuts' && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className="key-val-list">
            {SHORTCUT_ROWS.map((row) => (
              <div key={row.keys} className="key-val-row">
                <span className="key-val-k mono">{row.keys}</span>
                <span className="key-val-v">{row.desc}</span>
              </div>
            ))}
          </div>

          <div className="modal-footer">
            <button type="button" className="btn btn-primary btn-sm" onClick={onClose}>
              OK
            </button>
          </div>
        </div>
      )}
    </Modal>
  );
}
