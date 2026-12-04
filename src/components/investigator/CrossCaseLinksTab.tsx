import { useState } from 'react';
import { FileSearch, GitCompare, ShieldAlert } from 'lucide-react';
import type { CrossCaseMatch, IndicatorType, SourceCitation } from '@contracts/records';
import { useI18n } from '@/i18n/useI18n';

interface CrossCaseLinksTabProps {
  matches: CrossCaseMatch[];
  onInspectCitation: (citation: SourceCitation) => void;
}

const INDICATOR_FILTERS: Array<'ALL' | IndicatorType> = [
  'ALL',
  'PHONE',
  'IMEI',
  'IP',
  'BANK_ACCOUNT',
  'NAME',
];

export function CrossCaseLinksTab({ matches, onInspectCitation }: CrossCaseLinksTabProps) {
  const { t } = useI18n();
  const [filter, setFilter] = useState<'ALL' | IndicatorType>('ALL');

  const filtered = filter === 'ALL' ? matches : matches.filter((m) => m.indicatorType === filter);

  return (
    <div className="tab-content-scroll" data-testid="tab-crosscase">
      <div className="card">
        <div className="card-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <GitCompare size={17} color="var(--status-link)" />
            <h2 className="card-title">{t('crossCaseTitle')}</h2>
          </div>
          <span className="pill pill-link mono">{filtered.length} matches</span>
        </div>

        <div className="callout callout-info" data-testid="crosscase-isolation-banner">
          <ShieldAlert size={16} style={{ flexShrink: 0, marginTop: 2 }} />
          <span>{t('crossCaseIsolationBanner')}</span>
        </div>

        <div className="filter-strip" role="group" aria-label="Filter cross-case indicators">
          {INDICATOR_FILTERS.map((kind) => (
            <button
              key={kind}
              type="button"
              className={`subtab-btn ${filter === kind ? 'active' : ''}`}
              onClick={() => setFilter(kind)}
              data-testid={`crosscase-filter-${kind.toLowerCase()}`}
            >
              {kind === 'ALL' ? t('filterAll') : kind}
            </button>
          ))}
        </div>

        <div className="table-scroll-wrap">
          <table className="data-table" data-testid="crosscase-table">
            <thead>
              <tr>
                <th style={{ minWidth: 120 }}>{t('colIndicatorType')}</th>
                <th style={{ minWidth: 165 }}>{t('colIndicatorValue')}</th>
                <th style={{ minWidth: 230 }}>{t('colActiveCaseRef')}</th>
                <th style={{ minWidth: 230 }}>{t('colMatchedCaseRef')}</th>
              </tr>
            </thead>
            <tbody>
              {filtered.length === 0 ? (
                <tr>
                  <td colSpan={4} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                    {t('noCrossCaseLinks')}
                  </td>
                </tr>
              ) : (
                filtered.map((m, idx) => (
                  <tr
                    key={`${m.indicatorType}-${m.normalizedValue}-${m.matchedCaseId}-${idx}`}
                    data-testid={`crosscase-row-${m.indicatorType}`}
                  >
                    <td>
                      <span className="pill pill-link mono">{m.indicatorType}</span>
                    </td>
                    <td className="mono" style={{ fontWeight: 700 }}>
                      {m.normalizedValue}
                    </td>
                    <td>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                        <span className="mono" style={{ fontSize: 12, fontWeight: 600 }}>
                          {m.sourceCrimeNumber}
                        </span>
                        <button
                          type="button"
                          className="citation-chip"
                          style={{ alignSelf: 'flex-start' }}
                          onClick={() => onInspectCitation(m.sourceCitation)}
                          data-testid={`crosscase-src-cite-${idx}`}
                        >
                          <FileSearch size={12} />
                          <span>
                            [{m.sourceCitation.fileName}, {m.sourceCitation.location}]
                          </span>
                        </button>
                      </div>
                    </td>
                    <td>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                        <span className="mono" style={{ fontSize: 12, fontWeight: 600 }}>
                          {m.matchedCrimeNumber}
                        </span>
                        <button
                          type="button"
                          className="citation-chip"
                          style={{ alignSelf: 'flex-start' }}
                          onClick={() => onInspectCitation(m.matchedCitation)}
                          data-testid={`crosscase-dst-cite-${idx}`}
                        >
                          <FileSearch size={12} />
                          <span>
                            [{m.matchedCitation.fileName}, {m.matchedCitation.location}]
                          </span>
                        </button>
                      </div>
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
