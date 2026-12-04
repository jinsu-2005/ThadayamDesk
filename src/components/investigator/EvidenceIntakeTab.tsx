import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  FolderLock,
  Play,
  RefreshCw,
} from 'lucide-react';
import type { CaseSummary, EvidenceFileItem, EvidenceRecordType } from '@contracts/cases';
import type { BatchParseResult } from '@contracts/records';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { useI18n } from '@/i18n/useI18n';
import { formatBytes, shortHash, statusPillClass, statusTranslationKey } from '@/utils/format';

interface EvidenceIntakeTabProps {
  sessionToken: string;
  activeCase: CaseSummary;
  evidenceFiles: EvidenceFileItem[];
  onAssignFolderClick: () => void;
  onRefreshCaseData: () => Promise<void>;
  onInspectFile: (file: EvidenceFileItem) => void;
}

export function EvidenceIntakeTab({
  sessionToken,
  activeCase,
  evidenceFiles,
  onAssignFolderClick,
  onRefreshCaseData,
  onInspectFile,
}: EvidenceIntakeTabProps) {
  const { lang, t } = useI18n();
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [scanning, setScanning] = useState(false);
  const [parsing, setParsing] = useState(false);
  const [parseResult, setParseResult] = useState<BatchParseResult | null>(null);
  const [rejectedExpanded, setRejectedExpanded] = useState(true);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [scanNotice, setScanNotice] = useState<string | null>(null);

  const [initializedCaseId, setInitializedCaseId] = useState<string | null>(null);

  // Reset summaries ONLY when switching to a different case
  useEffect(() => {
    setParseResult(null);
    setErrorMsg(null);
    setScanNotice(null);
    setInitializedCaseId(null);
  }, [activeCase.id]);

  // Pre-select READY files once per case without wiping post-parse import summary
  useEffect(() => {
    if (initializedCaseId !== activeCase.id && evidenceFiles.length > 0) {
      const readyIds = evidenceFiles.filter((f) => f.status === 'READY').map((f) => f.id);
      setSelectedIds(readyIds);
      setInitializedCaseId(activeCase.id);
    } else if (initializedCaseId === activeCase.id) {
      setSelectedIds((prev) =>
        prev.filter((id) =>
          evidenceFiles.some(
            (f) => f.id === id && f.status !== 'UNSUPPORTED' && f.status !== 'NEEDS_OCR',
          ),
        ),
      );
    }
  }, [activeCase.id, evidenceFiles, initializedCaseId]);

  const isSelectable = (f: EvidenceFileItem) =>
    f.status !== 'UNSUPPORTED' && f.status !== 'NEEDS_OCR';

  function toggleFileSelection(file: EvidenceFileItem) {
    if (!isSelectable(file)) return;
    setSelectedIds((prev) =>
      prev.includes(file.id) ? prev.filter((id) => id !== file.id) : [...prev, file.id],
    );
  }

  async function handleRescan() {
    setScanning(true);
    setErrorMsg(null);
    try {
      const scan = await invokeIpc('evidence_scan_folder', {
        sessionToken,
        caseId: activeCase.id,
      });
      setScanNotice(
        `Scanned ${scan.totalFiles} files (${scan.readyCount} supported, ${scan.needsOcrCount} OCR required, ${scan.unsupportedCount} unsupported). Output folder excluded.`,
      );
      await onRefreshCaseData();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setScanning(false);
    }
  }

  async function handleReclassify(file: EvidenceFileItem, nextType: EvidenceRecordType) {
    if (file.status === 'UNSUPPORTED') return;
    setErrorMsg(null);
    try {
      await invokeIpc('evidence_reclassify', {
        sessionToken,
        caseId: activeCase.id,
        evidenceFileId: file.id,
        recordType: nextType,
      });
      await onRefreshCaseData();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    }
  }

  async function handleParseSelected() {
    if (selectedIds.length === 0) return;
    setParsing(true);
    setErrorMsg(null);
    try {
      const result = await invokeIpc('evidence_parse_selected', {
        sessionToken,
        caseId: activeCase.id,
        evidenceFileIds: selectedIds,
      });
      setParseResult(result);
      setRejectedExpanded(true);
      await onRefreshCaseData();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setParsing(false);
    }
  }

  const totalDuplicates = parseResult?.summaries.reduce((acc, s) => acc + s.rowsDuplicate, 0) ?? 0;
  const allRejectedRows =
    parseResult?.summaries.flatMap((s) =>
      s.rejectedRows.map((r) => ({ ...r, fileName: s.fileName })),
    ) ?? [];

  return (
    <div className="tab-content-scroll" data-testid="tab-intake">
      <div className="card">
        <div className="card-header">
          <div>
            <h2 className="card-title">{t('intakeTitle')}</h2>
            <div className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
              {activeCase.evidenceFolderPath ?? t('noFolderAssigned')}
            </div>
          </div>

          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
            <button
              type="button"
              className="btn btn-sm"
              onClick={onAssignFolderClick}
              data-testid="intake-assign-folder-btn"
            >
              <FolderLock size={14} />
              <span>{t('assignFolderBtn')}</span>
            </button>

            <button
              type="button"
              className="btn btn-sm"
              onClick={handleRescan}
              disabled={scanning || !activeCase.evidenceFolderPath}
              data-testid="intake-rescan-btn"
            >
              <RefreshCw size={14} />
              <span>{t('rescanFolderBtn')}</span>
            </button>

            <button
              type="button"
              className="btn btn-sm btn-evidence"
              onClick={handleParseSelected}
              disabled={parsing || selectedIds.length === 0}
              data-testid="parse-selected-btn"
            >
              <Play size={14} />
              <span>
                {parsing ? t('parsingBtn') : `${t('parseSelectedBtn')} (${selectedIds.length})`}
              </span>
            </button>
          </div>
        </div>

        {errorMsg && (
          <div className="callout callout-error" role="alert">
            <span>{errorMsg}</span>
          </div>
        )}

        {scanNotice && (
          <div className="callout callout-info" data-testid="intake-scan-notice">
            <span>{scanNotice}</span>
          </div>
        )}

        <div className="table-scroll-wrap">
          <table className="data-table" data-testid="evidence-inventory-table">
            <thead>
              <tr>
                <th style={{ minWidth: 54 }}>{t('colSelect')}</th>
                <th style={{ minWidth: 200 }}>{t('colFileName')}</th>
                <th style={{ minWidth: 96 }}>{t('colFormat')}</th>
                <th style={{ minWidth: 148 }}>{t('colRecordType')}</th>
                <th style={{ minWidth: 84 }}>{t('colSize')}</th>
                <th style={{ minWidth: 140 }}>{t('colSha256')}</th>
                <th style={{ minWidth: 112 }}>{t('colStatus')}</th>
                <th style={{ minWidth: 240 }}>{t('colDetails')}</th>
              </tr>
            </thead>
            <tbody>
              {evidenceFiles.length === 0 ? (
                <tr>
                  <td colSpan={8} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                    {t('noEvidenceFiles')}
                  </td>
                </tr>
              ) : (
                evidenceFiles.map((file) => {
                  const selectable = isSelectable(file);
                  const isUnsupported = file.status === 'UNSUPPORTED';
                  const checked = selectedIds.includes(file.id);
                  return (
                    <tr key={file.id} data-testid={`evidence-row-${file.fileName}`}>
                      <td>
                        <input
                          type="checkbox"
                          aria-label={`Select ${file.fileName}`}
                          checked={checked}
                          disabled={!selectable}
                          onChange={() => toggleFileSelection(file)}
                          data-testid={`evidence-checkbox-${file.fileName}`}
                        />
                      </td>
                      <td>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm mono"
                          style={{ padding: '2px 4px', textAlign: 'left' }}
                          onClick={() => onInspectFile(file)}
                          title="Inspect file SHA-256 & read-only metadata"
                        >
                          {file.fileName}
                        </button>
                      </td>
                      <td className="mono">{file.fileFormat}</td>
                      <td>
                        <select
                          aria-label={`Record type for ${file.fileName}`}
                          className="select"
                          style={{ padding: '4px 6px', fontSize: 12 }}
                          value={file.confirmedRecordType}
                          disabled={isUnsupported}
                          onChange={(e) =>
                            handleReclassify(file, e.target.value as EvidenceRecordType)
                          }
                          data-testid={`evidence-type-select-${file.fileName}`}
                        >
                          <option value="CDR">CDR</option>
                          <option value="IPDR">IPDR</option>
                          <option value="CAF">CAF</option>
                          <option value="BANK_STATEMENT">BANK_STATEMENT</option>
                          <option value="OTHER">OTHER</option>
                        </select>
                      </td>
                      <td className="mono">{formatBytes(file.fileSizeBytes)}</td>
                      <td className="mono" title={file.sha256Hash}>
                        {shortHash(file.sha256Hash)}
                      </td>
                      <td>
                        <span className={statusPillClass(file.status)}>
                          {t(statusTranslationKey(file.status))}
                        </span>
                      </td>
                      <td style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                        {file.skipReason ? (
                          <span style={{ color: 'var(--status-warn)', fontWeight: 500 }}>
                            {file.skipReason}
                          </span>
                        ) : file.status === 'PARSED' ? (
                          <span className="mono">
                            Read: {file.rowsRead} | Imported: {file.rowsImported} | Rejected:{' '}
                            {file.rowsRejected}
                          </span>
                        ) : (
                          <span>Ready for explicit parse selection</span>
                        )}
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      </div>

      {/* Post-Parse Import Summary & Rejected Rows Panel (FR-5.6) */}
      {parseResult && (
        <section className="card" data-testid="import-summary-panel">
          <div className="card-header">
            <h3 className="card-title">{t('importSummaryTitle')}</h3>
            <span className="pill pill-ready mono">Job {parseResult.jobId}</span>
          </div>

          <div className="grid-4">
            <div className="stat-tile">
              <span className="stat-value mono" data-testid="summary-rows-read">
                {parseResult.totalRowsRead}
              </span>
              <span className="stat-label">{t('rowsReadLabel')}</span>
            </div>
            <div className="stat-tile">
              <span
                className="stat-value mono"
                style={{ color: 'var(--status-ready)' }}
                data-testid="summary-rows-imported"
              >
                {parseResult.totalRowsImported}
              </span>
              <span className="stat-label">{t('rowsImportedLabel')}</span>
            </div>
            <div className="stat-tile">
              <span className="stat-value mono" style={{ color: 'var(--status-warn)' }}>
                {totalDuplicates}
              </span>
              <span className="stat-label">{t('rowsDuplicateLabel')}</span>
            </div>
            <div className="stat-tile">
              <span
                className="stat-value mono"
                style={{ color: 'var(--status-error)' }}
                data-testid="summary-rows-rejected"
              >
                {parseResult.totalRowsRejected}
              </span>
              <span className="stat-label">{t('rowsRejectedLabel')}</span>
            </div>
          </div>

          {allRejectedRows.length > 0 && (
            <div>
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                onClick={() => setRejectedExpanded((prev) => !prev)}
                data-testid="toggle-rejected-rows-btn"
              >
                {rejectedExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                <AlertTriangle size={14} color="var(--status-warn)" />
                <span>
                  {t('rejectedRowsTitle')} ({allRejectedRows.length})
                </span>
              </button>

              {rejectedExpanded && (
                <div
                  className="table-scroll-wrap"
                  style={{ marginTop: 8 }}
                  data-testid="rejected-rows-table"
                >
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th style={{ minWidth: 160 }}>{t('colFileName')}</th>
                        <th style={{ minWidth: 74 }}>{t('colRowNum')}</th>
                        <th style={{ minWidth: 220 }}>{t('colRawExcerpt')}</th>
                        <th style={{ minWidth: 260 }}>{t('colRejectionReason')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {allRejectedRows.map((row, idx) => (
                        <tr key={`${row.fileName}-${row.rowNumber}-${idx}`}>
                          <td className="mono">{row.fileName}</td>
                          <td className="mono">Row {row.rowNumber}</td>
                          <td className="mono" style={{ fontSize: 12 }}>
                            {row.rawExcerpt}
                          </td>
                          <td style={{ color: 'var(--status-error)' }}>{row.reason}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </section>
      )}
    </div>
  );
}
