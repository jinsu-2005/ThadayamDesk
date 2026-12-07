import { useEffect, useState, type FormEvent } from 'react';
import { AlertTriangle, FileSearch, Moon, Search, ShieldAlert, UserSearch } from 'lucide-react';
import type { CaseSummary } from '@contracts/cases';
import type {
  BankTransactionRecord,
  CafRecord,
  CdrRecord,
  IpdrRecord,
  PatternIndicator,
  SourceCitation,
  SuspectNumberProfile,
} from '@contracts/records';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { useI18n } from '@/i18n/useI18n';
import { formatBytes, formatDuration, formatInr, formatTimestamp } from '@/utils/format';

type ExplorerSubTab = 'cdr' | 'ipdr' | 'caf' | 'bank' | 'patterns';

interface DataExplorerTabProps {
  sessionToken: string;
  activeCase: CaseSummary;
  refreshTick: number;
  onInspectRow: (recordTable: string, recordId: number) => void;
  onInspectCitation: (citation: SourceCitation) => void;
}

export function DataExplorerTab({
  sessionToken,
  activeCase,
  refreshTick,
  onInspectRow,
  onInspectCitation,
}: DataExplorerTabProps) {
  const { lang, t } = useI18n();
  const [subTab, setSubTab] = useState<ExplorerSubTab>('cdr');
  const [selectedRowKey, setSelectedRowKey] = useState<string | null>(null);

  // Filters
  const [phoneFilter, setPhoneFilter] = useState('');
  const [callType, setCallType] = useState('ALL');
  const [nightOnly, setNightOnly] = useState(false);
  const [ipFilter, setIpFilter] = useState('');
  const [cafQuery, setCafQuery] = useState('');
  const [bankQuery, setBankQuery] = useState('');
  const [bankMode, setBankMode] = useState('ALL');

  // Datasets
  const [cdrRows, setCdrRows] = useState<CdrRecord[]>([]);
  const [ipdrRows, setIpdrRows] = useState<IpdrRecord[]>([]);
  const [cafRows, setCafRows] = useState<CafRecord[]>([]);
  const [bankRows, setBankRows] = useState<BankTransactionRecord[]>([]);
  const [patterns, setPatterns] = useState<PatternIndicator[]>([]);
  const [profilePhone, setProfilePhone] = useState('9840144210');
  const [profile, setProfile] = useState<SuspectNumberProfile | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  // Query CDR
  useEffect(() => {
    let active = true;
    invokeIpc('records_query_cdr', {
      sessionToken,
      caseId: activeCase.id,
      phoneFilter: phoneFilter || undefined,
      callType: callType === 'ALL' ? undefined : callType,
      nightOnly,
    })
      .then((res) => {
        if (active) setCdrRows(res.rows);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id, phoneFilter, callType, nightOnly, refreshTick]);

  // Query IPDR
  useEffect(() => {
    let active = true;
    invokeIpc('records_query_ipdr', {
      sessionToken,
      caseId: activeCase.id,
      ipFilter: ipFilter || undefined,
    })
      .then((res) => {
        if (active) setIpdrRows(res.rows);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id, ipFilter, refreshTick]);

  // Query CAF
  useEffect(() => {
    let active = true;
    invokeIpc('records_query_caf', {
      sessionToken,
      caseId: activeCase.id,
      query: cafQuery || undefined,
    })
      .then((res) => {
        if (active) setCafRows(res.rows);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id, cafQuery, refreshTick]);

  // Query Bank
  useEffect(() => {
    let active = true;
    invokeIpc('records_query_bank', {
      sessionToken,
      caseId: activeCase.id,
      query: bankQuery || undefined,
      mode: bankMode === 'ALL' ? undefined : bankMode,
    })
      .then((res) => {
        if (active) setBankRows(res.rows);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id, bankQuery, bankMode, refreshTick]);

  // Load Patterns & Default Suspect Profile
  useEffect(() => {
    let active = true;
    Promise.all([
      invokeIpc('analysis_detect_patterns', {
        sessionToken,
        caseId: activeCase.id,
        callBankWindowMinutes: 30,
      }),
      invokeIpc('analysis_suspect_profile', {
        sessionToken,
        caseId: activeCase.id,
        phoneNumber: '9840144210',
      }),
    ])
      .then(([pats, prof]) => {
        if (!active) return;
        setPatterns(pats);
        setProfile(prof);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id, refreshTick]);

  async function handleLookupProfile(e: FormEvent) {
    e.preventDefault();
    if (!profilePhone.trim()) return;
    setErrorMsg(null);
    try {
      const prof = await invokeIpc('analysis_suspect_profile', {
        sessionToken,
        caseId: activeCase.id,
        phoneNumber: profilePhone.trim(),
      });
      setProfile(prof);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    }
  }

  function handleSelectRow(table: string, id: number) {
    setSelectedRowKey(`${table}:${id}`);
    onInspectRow(table, id);
  }

  return (
    <div className="tab-content-scroll" data-testid="tab-explorer">
      <div className="card">
        <div className="subtab-bar" role="tablist" aria-label="Data Explorer categories">
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'cdr'}
            className={`subtab-btn ${subTab === 'cdr' ? 'active' : ''}`}
            onClick={() => setSubTab('cdr')}
            data-testid="explorer-subtab-cdr"
          >
            {t('subTabCdr')} ({cdrRows.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'ipdr'}
            className={`subtab-btn ${subTab === 'ipdr' ? 'active' : ''}`}
            onClick={() => setSubTab('ipdr')}
            data-testid="explorer-subtab-ipdr"
          >
            {t('subTabIpdr')} ({ipdrRows.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'caf'}
            className={`subtab-btn ${subTab === 'caf' ? 'active' : ''}`}
            onClick={() => setSubTab('caf')}
            data-testid="explorer-subtab-caf"
          >
            {t('subTabCaf')} ({cafRows.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'bank'}
            className={`subtab-btn ${subTab === 'bank' ? 'active' : ''}`}
            onClick={() => setSubTab('bank')}
            data-testid="explorer-subtab-bank"
          >
            {t('subTabBank')} ({bankRows.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'patterns'}
            className={`subtab-btn ${subTab === 'patterns' ? 'active' : ''}`}
            onClick={() => setSubTab('patterns')}
            data-testid="explorer-subtab-patterns"
          >
            {t('subTabPatterns')} ({patterns.length})
          </button>
        </div>

        {errorMsg && (
          <div className="callout callout-error" role="alert">
            <span>{errorMsg}</span>
          </div>
        )}

        {/* CDR SUB-TAB */}
        {subTab === 'cdr' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div className="filter-strip">
              <div style={{ position: 'relative', flex: '1 1 220px', maxWidth: 300 }}>
                <Search
                  size={14}
                  style={{
                    position: 'absolute',
                    left: 9,
                    top: '50%',
                    transform: 'translateY(-50%)',
                    color: 'var(--text-muted)',
                  }}
                />
                <input
                  className="input"
                  style={{ paddingLeft: 28 }}
                  placeholder={t('searchPhonePlaceholder')}
                  value={phoneFilter}
                  onChange={(e) => setPhoneFilter(e.target.value)}
                  data-testid="cdr-phone-filter"
                />
              </div>

              <select
                className="select"
                style={{ width: 'auto', minWidth: 145 }}
                value={callType}
                onChange={(e) => setCallType(e.target.value)}
                aria-label="Filter call type"
                data-testid="cdr-calltype-filter"
              >
                <option value="ALL">{t('callTypeAll')}</option>
                <option value="IN">IN</option>
                <option value="OUT">OUT</option>
                <option value="CF">CF (Call Forward)</option>
                <option value="SMS_IN">SMS_IN</option>
                <option value="SMS_OUT">SMS_OUT</option>
              </select>

              <button
                type="button"
                className={`btn btn-sm ${nightOnly ? 'btn-primary' : ''}`}
                aria-pressed={nightOnly}
                onClick={() => setNightOnly((prev) => !prev)}
                data-testid="cdr-night-toggle"
              >
                <Moon size={14} />
                <span>{t('nightCallsToggle')}</span>
              </button>
            </div>

            {profile && profile.topContacts.length > 0 && (
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  flexWrap: 'wrap',
                  padding: '8px 10px',
                  borderRadius: 6,
                  background: 'var(--bg-subtle)',
                  border: '1px solid var(--border-subtle)',
                }}
                data-testid="top-contacts-strip"
              >
                <strong style={{ fontSize: 12 }}>{t('topContactsTitle')}:</strong>
                {profile.topContacts.slice(0, 4).map((tc, idx) => (
                  <span key={tc.phoneNumber} className="pill pill-evidence mono">
                    #{idx + 1} {tc.phoneNumber} ({tc.totalCalls} calls ·{' '}
                    {formatDuration(tc.totalDurationSeconds)})
                  </span>
                ))}
              </div>
            )}

            <div className="table-scroll-wrap">
              <table className="data-table" data-testid="cdr-table">
                <thead>
                  <tr>
                    <th style={{ minWidth: 64 }}>Row #</th>
                    <th style={{ minWidth: 120 }}>Calling No.</th>
                    <th style={{ minWidth: 120 }}>Called No.</th>
                    <th style={{ minWidth: 164 }}>Date &amp; Time</th>
                    <th style={{ minWidth: 82 }}>Duration</th>
                    <th style={{ minWidth: 74 }}>Type</th>
                    <th style={{ minWidth: 152 }}>IMEI</th>
                    <th style={{ minWidth: 148 }}>Cell ID</th>
                    <th style={{ minWidth: 170 }}>Tower Location</th>
                  </tr>
                </thead>
                <tbody>
                  {cdrRows.length === 0 ? (
                    <tr>
                      <td colSpan={9} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                        {t('noRowsFound')}
                      </td>
                    </tr>
                  ) : (
                    cdrRows.map((row) => {
                      const rk = `cdr_records:${row.id}`;
                      return (
                        <tr
                          key={row.id}
                          className={`clickable-row ${selectedRowKey === rk ? 'selected-row' : ''}`}
                          onClick={() => handleSelectRow('cdr_records', row.id)}
                          data-testid={`cdr-row-${row.id}`}
                        >
                          <td className="mono">{row.sourceRowNumber}</td>
                          <td className="mono">{row.callingNumber}</td>
                          <td className="mono">{row.calledNumber}</td>
                          <td className="mono">{formatTimestamp(row.callTimestamp)}</td>
                          <td className="mono">{formatDuration(row.durationSeconds)}</td>
                          <td>
                            <span
                              className={`pill ${row.callType === 'CF' ? 'pill-warn' : 'pill-neutral'} mono`}
                            >
                              {row.callType}
                            </span>
                          </td>
                          <td className="mono">{row.imei ?? '—'}</td>
                          <td className="mono">{row.cellId ?? '—'}</td>
                          <td>{row.towerLocation ?? '—'}</td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {/* IPDR SUB-TAB */}
        {subTab === 'ipdr' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div className="filter-strip">
              <input
                className="input"
                style={{ maxWidth: 320 }}
                placeholder={t('searchIpPlaceholder')}
                value={ipFilter}
                onChange={(e) => setIpFilter(e.target.value)}
                data-testid="ipdr-filter-input"
              />
            </div>

            <div className="table-scroll-wrap">
              <table className="data-table" data-testid="ipdr-table">
                <thead>
                  <tr>
                    <th style={{ minWidth: 64 }}>Row #</th>
                    <th style={{ minWidth: 118 }}>Subscriber</th>
                    <th style={{ minWidth: 132 }}>Private IP:Port</th>
                    <th style={{ minWidth: 148 }}>Public IP:Port</th>
                    <th style={{ minWidth: 136 }}>Destination</th>
                    <th style={{ minWidth: 116 }}>NAT Type</th>
                    <th style={{ minWidth: 162 }}>Session Start</th>
                    <th style={{ minWidth: 96 }}>Volume</th>
                  </tr>
                </thead>
                <tbody>
                  {ipdrRows.length === 0 ? (
                    <tr>
                      <td colSpan={8} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                        {t('noRowsFound')}
                      </td>
                    </tr>
                  ) : (
                    ipdrRows.map((row) => {
                      const rk = `ipdr_records:${row.id}`;
                      return (
                        <tr
                          key={row.id}
                          className={`clickable-row ${selectedRowKey === rk ? 'selected-row' : ''}`}
                          onClick={() => handleSelectRow('ipdr_records', row.id)}
                        >
                          <td className="mono">{row.sourceRowNumber}</td>
                          <td className="mono">{row.subscriberNumber ?? '—'}</td>
                          <td className="mono">
                            {row.sourceIp}:{row.sourcePort ?? '—'}
                          </td>
                          <td className="mono" style={{ fontWeight: 600 }}>
                            {row.publicIp ?? '—'}:{row.publicPort ?? '—'}
                          </td>
                          <td className="mono">
                            {row.destinationIp}:{row.destinationPort ?? '—'}
                          </td>
                          <td>
                            <span className="pill pill-evidence mono">{row.natType ?? '—'}</span>
                          </td>
                          <td className="mono">{formatTimestamp(row.sessionStart)}</td>
                          <td className="mono">
                            {row.dataVolumeBytes !== null ? formatBytes(row.dataVolumeBytes) : '—'}
                          </td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {/* CAF SUB-TAB */}
        {subTab === 'caf' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div className="filter-strip">
              <input
                className="input"
                style={{ maxWidth: 320 }}
                placeholder={t('searchCafPlaceholder')}
                value={cafQuery}
                onChange={(e) => setCafQuery(e.target.value)}
                data-testid="caf-filter-input"
              />
            </div>

            <div className="table-scroll-wrap">
              <table className="data-table" data-testid="caf-table">
                <thead>
                  <tr>
                    <th style={{ minWidth: 84 }}>Source</th>
                    <th style={{ minWidth: 118 }}>Phone</th>
                    <th style={{ minWidth: 164 }}>Subscriber Name</th>
                    <th style={{ minWidth: 230 }}>Address</th>
                    <th style={{ minWidth: 140 }}>ID Proof</th>
                    <th style={{ minWidth: 148 }}>IMEI at Activation</th>
                    <th style={{ minWidth: 136 }}>Operator</th>
                  </tr>
                </thead>
                <tbody>
                  {cafRows.length === 0 ? (
                    <tr>
                      <td colSpan={7} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                        {t('noRowsFound')}
                      </td>
                    </tr>
                  ) : (
                    cafRows.map((row) => {
                      const rk = `caf_records:${row.id}`;
                      return (
                        <tr
                          key={row.id}
                          className={`clickable-row ${selectedRowKey === rk ? 'selected-row' : ''}`}
                          onClick={() => handleSelectRow('caf_records', row.id)}
                        >
                          <td className="mono">{row.sourceRowOrPage}</td>
                          <td className="mono">{row.phoneNumber}</td>
                          <td style={{ fontWeight: 600 }}>{row.subscriberName ?? '—'}</td>
                          <td>{row.address ?? '—'}</td>
                          <td className="mono">
                            {row.idType ?? '—'} {row.idNumber ?? ''}
                          </td>
                          <td className="mono">{row.imeiAtActivation ?? '—'}</td>
                          <td>{row.operator ?? '—'}</td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {/* BANK STATEMENTS SUB-TAB */}
        {subTab === 'bank' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div className="filter-strip">
              <input
                className="input"
                style={{ maxWidth: 320 }}
                placeholder={t('searchBankPlaceholder')}
                value={bankQuery}
                onChange={(e) => setBankQuery(e.target.value)}
                data-testid="bank-filter-input"
              />
              <select
                className="select"
                style={{ width: 'auto', minWidth: 140 }}
                value={bankMode}
                onChange={(e) => setBankMode(e.target.value)}
                aria-label="Filter bank transaction mode"
              >
                <option value="ALL">{t('bankModeAll')}</option>
                <option value="UPI">UPI</option>
                <option value="IMPS">IMPS</option>
                <option value="NEFT">NEFT</option>
                <option value="RTGS">RTGS</option>
                <option value="ATM">ATM</option>
              </select>
            </div>

            <div className="table-scroll-wrap">
              <table className="data-table" data-testid="bank-table">
                <thead>
                  <tr>
                    <th style={{ minWidth: 100 }}>Source</th>
                    <th style={{ minWidth: 162 }}>Date &amp; Time</th>
                    <th style={{ minWidth: 132 }}>Account</th>
                    <th style={{ minWidth: 80 }}>Mode</th>
                    <th style={{ minWidth: 112 }}>Credit</th>
                    <th style={{ minWidth: 112 }}>Debit</th>
                    <th style={{ minWidth: 112 }}>Balance</th>
                    <th style={{ minWidth: 260 }}>Narration</th>
                  </tr>
                </thead>
                <tbody>
                  {bankRows.length === 0 ? (
                    <tr>
                      <td colSpan={8} style={{ textAlign: 'center', color: 'var(--text-muted)' }}>
                        {t('noRowsFound')}
                      </td>
                    </tr>
                  ) : (
                    bankRows.map((row) => {
                      const rk = `bank_transactions:${row.id}`;
                      return (
                        <tr
                          key={row.id}
                          className={`clickable-row ${selectedRowKey === rk ? 'selected-row' : ''}`}
                          onClick={() => handleSelectRow('bank_transactions', row.id)}
                        >
                          <td className="mono">{row.sourceRowOrPage}</td>
                          <td className="mono">{formatTimestamp(row.txnDate)}</td>
                          <td className="mono">{row.accountNumber ?? '—'}</td>
                          <td>
                            <span className="pill pill-neutral mono">{row.mode ?? 'OTHER'}</span>
                          </td>
                          <td
                            className="mono"
                            style={{ color: 'var(--status-ready)', fontWeight: 600 }}
                          >
                            {formatInr(row.creditAmount)}
                          </td>
                          <td
                            className="mono"
                            style={{ color: 'var(--status-error)', fontWeight: 600 }}
                          >
                            {formatInr(row.debitAmount)}
                          </td>
                          <td className="mono">{formatInr(row.balanceAmount)}</td>
                          <td className="mono" style={{ fontSize: 12 }}>
                            {row.narration}
                          </td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {/* PATTERNS & SUSPECT PROFILE SUB-TAB */}
        {subTab === 'patterns' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 6,
                padding: '5px 8px',
                borderRadius: 4,
                background: 'var(--bg-subtle)',
                border: '1px solid var(--border-subtle)',
                fontSize: 11,
                color: 'var(--text-secondary)',
              }}
              data-testid="patterns-disclaimer-banner"
            >
              <AlertTriangle size={13} color="var(--status-warn)" style={{ flexShrink: 0 }} />
              <span>{t('patternDisclaimerBanner')}</span>
            </div>

            {/* Suspect Number Profile Lookup */}
            <div className="card" style={{ background: 'var(--bg-canvas)' }}>
              <div className="card-header">
                <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <UserSearch size={16} color="var(--accent-primary)" />
                  <h3 className="card-title">{t('suspectProfileTitle')}</h3>
                </div>
                <form onSubmit={handleLookupProfile} style={{ display: 'flex', gap: 6 }}>
                  <input
                    className="input mono"
                    style={{ width: 220 }}
                    placeholder={t('lookupPhonePlaceholder')}
                    value={profilePhone}
                    onChange={(e) => setProfilePhone(e.target.value)}
                    data-testid="suspect-profile-input"
                  />
                  <button
                    type="submit"
                    className="btn btn-primary btn-sm"
                    data-testid="suspect-profile-btn"
                  >
                    {t('lookupBtn')}
                  </button>
                </form>
              </div>

              {profile && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                  <div className="grid-4">
                    <div className="stat-tile">
                      <span className="stat-value mono">{profile.phoneNumber}</span>
                      <span className="stat-label">
                        {profile.cafRecords[0]?.subscriberName ?? 'No CAF match'}
                      </span>
                    </div>
                    <div className="stat-tile">
                      <span className="stat-value mono">{profile.totalCdrCount}</span>
                      <span className="stat-label">CDR Events</span>
                    </div>
                    <div className="stat-tile">
                      <span className="stat-value mono">{profile.uniqueContacts}</span>
                      <span className="stat-label">Unique ({profile.repeatContacts} repeat)</span>
                    </div>
                    <div className="stat-tile">
                      <span className="stat-value mono">
                        {profile.linkedBankTransactions.length}
                      </span>
                      <span className="stat-label">Linked Bank Txns</span>
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* Pattern Indicators List */}
            <div>
              <h3 className="card-title" style={{ marginBottom: 8 }}>
                {t('patternsTitle')} ({patterns.length})
              </h3>
              <div className="grid-2" data-testid="pattern-indicators-grid">
                {patterns.map((pat) => (
                  <div key={pat.id} className="card" style={{ gap: 8 }}>
                    <div className="card-header">
                      <span
                        className={`pill ${
                          pat.severity === 'HIGH'
                            ? 'pill-error'
                            : pat.severity === 'MEDIUM'
                              ? 'pill-warn'
                              : 'pill-evidence'
                        }`}
                      >
                        <ShieldAlert size={12} />
                        {pat.severity} · {pat.category}
                      </span>
                    </div>
                    <strong style={{ fontSize: 14 }}>
                      {lang === 'ta' ? pat.titleTa : pat.title}
                    </strong>
                    <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)' }}>
                      {lang === 'ta' ? pat.descriptionTa : pat.description}
                    </p>
                    <div
                      style={{
                        fontSize: 11,
                        fontWeight: 600,
                        color: 'var(--status-warn)',
                      }}
                    >
                      {pat.disclaimer}
                    </div>
                    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                      {pat.citations.map((cit) => (
                        <button
                          key={cit.citationId}
                          type="button"
                          className="citation-chip"
                          onClick={() => onInspectCitation(cit)}
                        >
                          <FileSearch size={12} />
                          <span>
                            [{cit.fileName}, {cit.location}]
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
