import { useState } from 'react';
import {
  CheckCircle2,
  FileText,
  FolderSearch,
  GitCompare,
  MessageSquareText,
  ShieldCheck,
  XCircle,
} from 'lucide-react';
import type {
  CaseStatus,
  CaseSummary,
  EvidenceFileItem,
  IntegrityVerificationItem,
} from '@contracts/cases';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { useI18n } from '@/i18n/useI18n';
import { formatTimestamp, shortHash } from '@/utils/format';

export type WorkspaceTabId =
  'overview' | 'intake' | 'chat' | 'explorer' | 'crosscase' | 'documents';

interface CaseOverviewTabProps {
  sessionToken: string;
  activeCase: CaseSummary;
  evidenceFiles: EvidenceFileItem[];
  counts: { cdr: number; ipdr: number; caf: number; bank: number };
  crossCaseCount: number;
  onStatusUpdated: (updated: CaseSummary) => void;
  onNavigateTab: (tab: WorkspaceTabId) => void;
}

export function CaseOverviewTab({
  sessionToken,
  activeCase,
  evidenceFiles,
  counts,
  crossCaseCount,
  onStatusUpdated,
  onNavigateTab,
}: CaseOverviewTabProps) {
  const { t } = useI18n();
  const [updatingStatus, setUpdatingStatus] = useState(false);
  const [verifying, setVerifying] = useState(false);
  const [verificationResults, setVerificationResults] = useState<
    IntegrityVerificationItem[] | null
  >(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  async function handleStatusChange(nextStatus: CaseStatus) {
    setUpdatingStatus(true);
    setErrorMsg(null);
    try {
      const updated = await invokeIpc('case_update_status', {
        sessionToken,
        caseId: activeCase.id,
        status: nextStatus,
      });
      onStatusUpdated(updated);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    } finally {
      setUpdatingStatus(false);
    }
  }

  async function handleVerifyHashes() {
    setVerifying(true);
    setErrorMsg(null);
    try {
      const items = await invokeIpc('evidence_verify_integrity', {
        sessionToken,
        caseId: activeCase.id,
      });
      setVerificationResults(items);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    } finally {
      setVerifying(false);
    }
  }

  const parsedFiles = evidenceFiles.filter((f) => f.status === 'PARSED').length;
  const ocrFiles = evidenceFiles.filter((f) => f.status === 'NEEDS_OCR').length;
  const unsupportedFiles = evidenceFiles.filter((f) => f.status === 'UNSUPPORTED').length;

  return (
    <div className="tab-content-scroll" data-testid="tab-overview">
      {errorMsg && (
        <div className="callout callout-error" role="alert">
          <span>{errorMsg}</span>
        </div>
      )}

      {crossCaseCount > 0 && (
        <div
          className="callout callout-link"
          style={{ justifyContent: 'space-between', alignItems: 'center' }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <GitCompare size={18} color="var(--status-link)" />
            <div>
              <strong>{t('crossCaseAlertTitle')}</strong>
              <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
                <span className="mono" style={{ fontWeight: 700 }}>
                  {crossCaseCount}
                </span>{' '}
                {t('crossCaseAlertBody')}
              </div>
            </div>
          </div>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => onNavigateTab('crosscase')}
            data-testid="overview-open-crosscase-btn"
          >
            {t('openCrossCaseBtn')}
          </button>
        </div>
      )}

      <div className="grid-2">
        {/* Case Metadata & Status */}
        <section className="card">
          <div className="card-header">
            <h2 className="card-title">{t('caseMetaTitle')}</h2>
            <select
              aria-label={t('caseStatusLabel')}
              className="select"
              style={{ width: 'auto', minWidth: 150 }}
              value={activeCase.status}
              disabled={updatingStatus}
              onChange={(e) => handleStatusChange(e.target.value as CaseStatus)}
              data-testid="case-status-select"
            >
              <option value="OPEN">OPEN</option>
              <option value="IN_PROGRESS">IN_PROGRESS</option>
              <option value="UNDER_REVIEW">UNDER_REVIEW</option>
              <option value="CLOSED">CLOSED</option>
            </select>
          </div>

          <div className="key-val-list">
            <div className="key-val-row">
              <span className="key-val-k">{t('crimeNumberLabel')}</span>
              <span className="key-val-v mono" style={{ fontWeight: 700 }}>
                {activeCase.crimeNumber}
              </span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('incidentDateLabel')}</span>
              <span className="key-val-v mono">{activeCase.incidentDate}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('policeStationLabel')}</span>
              <span className="key-val-v">{activeCase.policeStation}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('districtLabel')}</span>
              <span className="key-val-v">{activeCase.district}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('evidenceFolderLabel')}</span>
              <span className="key-val-v mono">
                {activeCase.evidenceFolderPath ?? t('noFolderAssigned')}
              </span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('outputFolderLabel')}</span>
              <span className="key-val-v mono">{activeCase.outputFolderPath}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Last Activity</span>
              <span className="key-val-v mono">{formatTimestamp(activeCase.lastActivityAt)}</span>
            </div>
          </div>

          <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)' }}>
            {activeCase.description}
          </p>
        </section>

        {/* Evidence Integrity & Quick Actions */}
        <section className="card">
          <div className="card-header">
            <h2 className="card-title">{t('integrityTitle')}</h2>
            <button
              type="button"
              className="btn btn-evidence btn-sm"
              onClick={handleVerifyHashes}
              disabled={verifying || evidenceFiles.length === 0}
              data-testid="verify-hashes-btn"
            >
              <ShieldCheck size={14} />
              <span>{verifying ? t('verifyingBtn') : t('verifyHashesBtn')}</span>
            </button>
          </div>

          <div className="grid-4">
            <div className="stat-tile">
              <span className="stat-value mono">{evidenceFiles.length}</span>
              <span className="stat-label">Total Files</span>
            </div>
            <div className="stat-tile">
              <span className="stat-value mono" style={{ color: 'var(--status-ready)' }}>
                {parsedFiles}
              </span>
              <span className="stat-label">{t('statusParsed')}</span>
            </div>
            <div className="stat-tile">
              <span className="stat-value mono" style={{ color: 'var(--status-warn)' }}>
                {ocrFiles}
              </span>
              <span className="stat-label">{t('statusNeedsOcr')}</span>
            </div>
            <div className="stat-tile">
              <span className="stat-value mono" style={{ color: 'var(--status-error)' }}>
                {unsupportedFiles}
              </span>
              <span className="stat-label">{t('statusUnsupported')}</span>
            </div>
          </div>

          {verificationResults && (
            <div className="table-scroll-wrap" data-testid="integrity-results-table">
              <table className="data-table">
                <thead>
                  <tr>
                    <th style={{ minWidth: 160 }}>{t('colFileName')}</th>
                    <th style={{ minWidth: 140 }}>SHA-256</th>
                    <th style={{ minWidth: 100 }}>{t('colStatus')}</th>
                  </tr>
                </thead>
                <tbody>
                  {verificationResults.map((item) => (
                    <tr key={item.evidenceFileId}>
                      <td className="mono">{item.fileName}</td>
                      <td className="mono" title={item.expectedSha256}>
                        {shortHash(item.expectedSha256)}
                      </td>
                      <td>
                        {item.verified ? (
                          <span className="pill pill-ready">
                            <CheckCircle2 size={12} /> Verified
                          </span>
                        ) : (
                          <span className="pill pill-error">
                            <XCircle size={12} /> Mismatch
                          </span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          <div>
            <div className="sidebar-heading" style={{ marginBottom: 6 }}>
              {t('quickActionsTitle')}
            </div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
              <button type="button" className="btn btn-sm" onClick={() => onNavigateTab('intake')}>
                <FolderSearch size={14} />
                <span>{t('goToIntakeBtn')}</span>
              </button>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                onClick={() => onNavigateTab('chat')}
              >
                <MessageSquareText size={14} />
                <span>{t('goToChatBtn')}</span>
              </button>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => onNavigateTab('documents')}
              >
                <FileText size={14} />
                <span>{t('goToDocsBtn')}</span>
              </button>
            </div>
          </div>
        </section>
      </div>

      {/* Parsed Record Inventory */}
      <section className="card">
        <h2 className="card-title">{t('parsedCountersTitle')}</h2>
        <div className="grid-4">
          <button
            type="button"
            className="stat-tile"
            style={{ textAlign: 'left', cursor: 'pointer' }}
            onClick={() => onNavigateTab('explorer')}
          >
            <span className="stat-value mono">{counts.cdr}</span>
            <span className="stat-label">CDR Rows</span>
          </button>
          <button
            type="button"
            className="stat-tile"
            style={{ textAlign: 'left', cursor: 'pointer' }}
            onClick={() => onNavigateTab('explorer')}
          >
            <span className="stat-value mono">{counts.ipdr}</span>
            <span className="stat-label">IPDR Sessions</span>
          </button>
          <button
            type="button"
            className="stat-tile"
            style={{ textAlign: 'left', cursor: 'pointer' }}
            onClick={() => onNavigateTab('explorer')}
          >
            <span className="stat-value mono">{counts.caf}</span>
            <span className="stat-label">CAF Subscribers</span>
          </button>
          <button
            type="button"
            className="stat-tile"
            style={{ textAlign: 'left', cursor: 'pointer' }}
            onClick={() => onNavigateTab('explorer')}
          >
            <span className="stat-value mono">{counts.bank}</span>
            <span className="stat-label">Bank Transactions</span>
          </button>
        </div>
      </section>
    </div>
  );
}
