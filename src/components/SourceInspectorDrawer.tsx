import { FileCheck2, Lock, ShieldCheck, X } from 'lucide-react';
import type { EvidenceFileItem } from '@contracts/cases';
import type { SourceInspectionPayload } from '@contracts/records';
import { useI18n } from '@/i18n/useI18n';
import {
  formatBytes,
  formatTimestamp,
  statusPillClass,
  statusTranslationKey,
} from '@/utils/format';

export type InspectorTarget =
  | { kind: 'record'; payload: SourceInspectionPayload }
  | { kind: 'file'; file: EvidenceFileItem; crimeNumber: string }
  | null;

interface SourceInspectorDrawerProps {
  open: boolean;
  loading: boolean;
  target: InspectorTarget;
  onClose: () => void;
}

export function SourceInspectorDrawer({
  open,
  loading,
  target,
  onClose,
}: SourceInspectorDrawerProps) {
  const { t } = useI18n();

  if (!open) return null;

  return (
    <aside
      className="inspector-drawer"
      aria-label={t('inspectorTitle')}
      data-testid="source-inspector-drawer"
    >
      <div className="card-header" style={{ flexWrap: 'nowrap', alignItems: 'flex-start' }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0, flex: 1 }}>
          <FileCheck2 size={16} color="var(--accent-evidence)" style={{ flexShrink: 0 }} />
          <h2 className="card-title" style={{ minWidth: 0, overflowWrap: 'anywhere' }}>
            {t('inspectorTitle')}
          </h2>
        </div>
        <button
          type="button"
          className="btn btn-ghost btn-icon"
          style={{ flexShrink: 0 }}
          onClick={onClose}
          aria-label={t('inspectorClose')}
          data-testid="inspector-close-btn"
        >
          <X size={16} />
        </button>
      </div>

      {loading && (
        <div className="callout callout-info" data-testid="inspector-loading">
          <span>Loading source provenance...</span>
        </div>
      )}

      {!loading && !target && (
        <div
          style={{
            padding: 14,
            borderRadius: 8,
            border: '1px dashed var(--border-strong)',
            color: 'var(--text-secondary)',
            fontSize: 13,
          }}
          data-testid="inspector-empty"
        >
          {t('inspectorEmpty')}
        </div>
      )}

      {!loading && target?.kind === 'record' && (
        <div
          style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
          data-testid="inspector-record-details"
        >
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
            <span className="pill pill-evidence mono" data-testid="inspector-citation-chip">
              [{target.payload.citation.fileName}, {target.payload.citation.location}]
            </span>
            {target.payload.citation.isCrossCase && (
              <span className="pill pill-link">Cross-Case</span>
            )}
          </div>

          <div className="callout callout-success" style={{ flexDirection: 'column', gap: 6 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 700 }}>
              <ShieldCheck size={16} />
              <span>{t('inspectorVerified')}</span>
            </div>
            <div className="hash-box" data-testid="inspector-sha256">
              {target.payload.citation.sha256Hash}
            </div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 11 }}>
              <Lock size={12} />
              <span>
                {formatBytes(target.payload.fileSizeBytes)} · First read:{' '}
                <span className="mono">{formatTimestamp(target.payload.firstReadAt)}</span>
              </span>
            </div>
          </div>

          <div className="key-val-list">
            <div className="key-val-row">
              <span className="key-val-k">{t('inspectorCaseRef')}</span>
              <span className="key-val-v mono" data-testid="inspector-crime-number">
                {target.payload.citation.crimeNumber}
              </span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('inspectorRecordLoc')}</span>
              <span className="key-val-v mono">
                {target.payload.citation.recordTable} · {target.payload.citation.location}
              </span>
            </div>
          </div>

          <div>
            <div className="sidebar-heading" style={{ marginBottom: 6 }}>
              {t('inspectorRawFields')}
            </div>
            <div className="key-val-list" data-testid="inspector-raw-fields">
              {Object.entries(target.payload.rawFields).map(([k, v]) => (
                <div key={k} className="key-val-row">
                  <span className="key-val-k">{k}</span>
                  <span className="key-val-v mono">{v === null ? '—' : String(v)}</span>
                </div>
              ))}
            </div>
          </div>

          <div className="callout callout-info" style={{ flexDirection: 'column', gap: 4 }}>
            <strong style={{ fontSize: 12 }}>{t('inspectorNeighbor')}</strong>
            <span style={{ fontSize: 12 }}>{target.payload.neighboringRowSummary}</span>
          </div>
        </div>
      )}

      {!loading && target?.kind === 'file' && (
        <div
          style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
          data-testid="inspector-file-details"
        >
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
            }}
          >
            <strong className="mono" style={{ fontSize: 13, wordBreak: 'break-all' }}>
              {target.file.fileName}
            </strong>
            <span className={statusPillClass(target.file.status)}>
              {t(statusTranslationKey(target.file.status))}
            </span>
          </div>

          <div className="callout callout-success" style={{ flexDirection: 'column', gap: 6 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 700 }}>
              <ShieldCheck size={16} />
              <span>{t('inspectorVerified')}</span>
            </div>
            <div className="hash-box" data-testid="inspector-sha256">
              {target.file.sha256Hash}
            </div>
          </div>

          <div className="key-val-list">
            <div className="key-val-row">
              <span className="key-val-k">{t('inspectorCaseRef')}</span>
              <span className="key-val-v mono">{target.crimeNumber}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('colFormat')}</span>
              <span className="key-val-v mono">{target.file.fileFormat}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('colRecordType')}</span>
              <span className="key-val-v mono">{target.file.confirmedRecordType}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('colSize')}</span>
              <span className="key-val-v mono">{formatBytes(target.file.fileSizeBytes)}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Read-Only Path</span>
              <span className="key-val-v mono">{target.file.absolutePath}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">{t('rowsImportedLabel')}</span>
              <span className="key-val-v mono">
                {target.file.rowsImported} / {target.file.rowsRead} (Rejected:{' '}
                {target.file.rowsRejected})
              </span>
            </div>
          </div>

          {target.file.skipReason && (
            <div className="callout callout-warn">
              <span>{target.file.skipReason}</span>
            </div>
          )}
        </div>
      )}
    </aside>
  );
}
