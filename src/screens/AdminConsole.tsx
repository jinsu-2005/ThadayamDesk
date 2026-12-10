import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  CheckCircle2,
  Cpu,
  Download,
  FileLock2,
  ScrollText,
  ShieldAlert,
  ShieldCheck,
  UserPlus,
  Users,
} from 'lucide-react';
import type {
  AnonymisedExportResult,
  AuditEventRecord,
  AuditEventType,
  AuditExportResult,
} from '@contracts/audit';
import type { LlmProviderKind, ModelReleaseInfo } from '@contracts/llm';
import type { SessionInfo, UserAccount } from '@contracts/rbac';
import { invokeIpc, normalizeAppError, openExternalUrlSafe } from '@/api/client';
import { StatusBar } from '@/components/StatusBar';
import { TopBar, type DesktopMenuGroup } from '@/components/TopBar';
import { CreateUserModal } from '@/components/modals/CreateUserModal';
import { GITHUB_REPO_URL, HelpModal, type HelpModalMode } from '@/components/modals/HelpModal';
import { useI18n } from '@/i18n/useI18n';
import { useTheme } from '@/theme/useTheme';
import {
  copySelectionToClipboard,
  focusPrimarySearchInput,
  selectAllInActiveElement,
} from '@/utils/editActions';
import { formatTimestamp, shortHash } from '@/utils/format';
import { closeAppWindow } from '@/utils/windowControls';

type AdminSection = 'users' | 'audit' | 'anonymised' | 'models';

interface AdminConsoleProps {
  session: SessionInfo;
  activeModelLabel: string;
  isOfflineMode: boolean;
  onOpenAiSettings: () => void;
  onModelUpdated: () => void;
  onLock: () => void;
  onLogout: () => void;
}

const AUDIT_EVENT_TYPES: AuditEventType[] = [
  'LOGIN',
  'LOGIN_FAILED',
  'LOGOUT',
  'LOCK',
  'UNLOCK',
  'CASE_CREATE',
  'CASE_ACCESS',
  'FOLDER_ASSIGN',
  'FILE_SCAN',
  'FILE_PARSE',
  'OCR_RUN',
  'ANALYSIS_QUERY',
  'CHAT_QUERY',
  'DOC_GENERATE',
  'AUDIT_EXPORT',
  'ANONYMISED_EXPORT',
  'USER_MANAGE',
  'MODEL_UPDATE',
  'AUTH_DENIED',
];

export function AdminConsole({
  session,
  activeModelLabel,
  isOfflineMode,
  onOpenAiSettings,
  onModelUpdated,
  onLock,
  onLogout,
}: AdminConsoleProps) {
  const { lang, toggleLang, t } = useI18n();
  const { mode: themeMode, setMode: setThemeMode } = useTheme();
  const [section, setSection] = useState<AdminSection>('audit');
  const [helpModalMode, setHelpModalMode] = useState<HelpModalMode>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  // Users state
  const [users, setUsers] = useState<UserAccount[]>([]);
  const [createUserOpen, setCreateUserOpen] = useState(false);
  const [timeoutDrafts, setTimeoutDrafts] = useState<Record<string, number>>({});

  // Audit state
  const [auditRows, setAuditRows] = useState<AuditEventRecord[]>([]);
  const [auditTotal, setAuditTotal] = useState(0);
  const [chainVerified, setChainVerified] = useState(true);
  const [eventTypeFilter, setEventTypeFilter] = useState<string>('');
  const [usernameFilter, setUsernameFilter] = useState('');
  const [lastAuditExport, setLastAuditExport] = useState<AuditExportResult | null>(null);

  // Anonymised export state
  const [anonExporting, setAnonExporting] = useState(false);
  const [anonResult, setAnonResult] = useState<AnonymisedExportResult | null>(null);

  // Models state
  const [models, setModels] = useState<ModelReleaseInfo[]>([]);
  const [modelName, setModelName] = useState('');
  const [modelVersion, setModelVersion] = useState('');
  const [modelProvider, setModelProvider] = useState<LlmProviderKind>('OLLAMA');
  const [modelLicense, setModelLicense] = useState('Apache-2.0');
  const [modelSha256, setModelSha256] = useState('');
  const [modelActivate, setModelActivate] = useState(false);
  const [modelSuccess, setModelSuccess] = useState<string | null>(null);

  const loadUsers = useCallback(async () => {
    try {
      const list = await invokeIpc('admin_list_users', {
        sessionToken: session.sessionToken,
      });
      setUsers(list);
      const drafts: Record<string, number> = {};
      for (const u of list) drafts[u.id] = u.inactivityTimeoutMins;
      setTimeoutDrafts(drafts);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    }
  }, [session.sessionToken]);

  const loadAudit = useCallback(async () => {
    try {
      const res = await invokeIpc('admin_query_audit_logs', {
        sessionToken: session.sessionToken,
        filter: {
          eventType: (eventTypeFilter || undefined) as AuditEventType | undefined,
          username: usernameFilter.trim() || undefined,
          limit: 200,
        },
      });
      setAuditRows(res.rows);
      setAuditTotal(res.total);
      setChainVerified(res.chainVerified);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    }
  }, [session.sessionToken, eventTypeFilter, usernameFilter]);

  const loadModels = useCallback(async () => {
    try {
      const list = await invokeIpc('admin_list_models', {
        sessionToken: session.sessionToken,
      });
      setModels(list);
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    }
  }, [session.sessionToken]);

  useEffect(() => {
    void loadUsers();
    void loadModels();
  }, [loadUsers, loadModels]);

  useEffect(() => {
    void loadAudit();
  }, [loadAudit]);

  async function handleToggleUserActive(u: UserAccount) {
    setErrorMsg(null);
    try {
      const updated = await invokeIpc('admin_update_user_status', {
        sessionToken: session.sessionToken,
        userId: u.id,
        isActive: !u.isActive,
      });
      setUsers((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
      void loadAudit();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    }
  }

  async function handleSaveTimeout(u: UserAccount) {
    setErrorMsg(null);
    const nextMins = timeoutDrafts[u.id] ?? u.inactivityTimeoutMins;
    try {
      const updated = await invokeIpc('admin_update_user_status', {
        sessionToken: session.sessionToken,
        userId: u.id,
        isActive: u.isActive,
        inactivityTimeoutMins: nextMins,
      });
      setUsers((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
      void loadAudit();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    }
  }

  const handleExportAudit = useCallback(
    async (format: 'CSV' | 'JSON') => {
      setErrorMsg(null);
      try {
        const res = await invokeIpc('admin_export_audit_logs', {
          sessionToken: session.sessionToken,
          filter: {
            eventType: (eventTypeFilter || undefined) as AuditEventType | undefined,
            username: usernameFilter.trim() || undefined,
          },
          format,
        });
        setLastAuditExport(res);
        void loadAudit();
      } catch (err) {
        setErrorMsg(normalizeAppError(err).message);
      }
    },
    [session.sessionToken, eventTypeFilter, usernameFilter, loadAudit],
  );

  async function handleRunAnonymisedExport() {
    setAnonExporting(true);
    setErrorMsg(null);
    try {
      const res = await invokeIpc('admin_export_anonymised_data', {
        sessionToken: session.sessionToken,
      });
      setAnonResult(res);
      void loadAudit();
    } catch (err) {
      setErrorMsg(normalizeAppError(err).message);
    } finally {
      setAnonExporting(false);
    }
  }

  async function handleRegisterModel(e: FormEvent) {
    e.preventDefault();
    setErrorMsg(null);
    setModelSuccess(null);
    try {
      const created = await invokeIpc('admin_register_model', {
        sessionToken: session.sessionToken,
        modelName: modelName.trim(),
        version: modelVersion.trim(),
        provider: modelProvider,
        license: modelLicense.trim(),
        sha256Hash: modelSha256.trim(),
        activate: modelActivate,
      });
      setModelName('');
      setModelVersion('');
      setModelSha256('');
      setModelActivate(false);
      setModelSuccess(`Registered ${created.modelName} (${created.version}).`);
      await loadModels();
      onModelUpdated();
      void loadAudit();
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    }
  }

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        focusPrimarySearchInput();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const adminMenus = useMemo<DesktopMenuGroup[]>(
    () => [
      {
        id: 'file',
        label: t('menuFile'),
        items: [
          {
            id: 'new-user',
            label: t('menuItemNewUser'),
            onSelect: () => {
              setSection('users');
              setCreateUserOpen(true);
            },
          },
          { id: 'sep-afile-1', separator: true },
          {
            id: 'export-csv',
            label: t('menuItemExportAuditCsv'),
            onSelect: () => {
              setSection('audit');
              void handleExportAudit('CSV');
            },
          },
          {
            id: 'export-json',
            label: t('menuItemExportAuditJson'),
            onSelect: () => {
              setSection('audit');
              void handleExportAudit('JSON');
            },
          },
          { id: 'sep-afile-2', separator: true },
          {
            id: 'lock-session',
            label: t('menuItemLockSession'),
            shortcut: 'Ctrl+L',
            onSelect: onLock,
          },
          {
            id: 'sign-out',
            label: t('menuItemSignOut'),
            onSelect: onLogout,
          },
          { id: 'sep-afile-3', separator: true },
          {
            id: 'exit',
            label: t('menuItemExit'),
            shortcut: 'Alt+F4',
            onSelect: () => void closeAppWindow(),
          },
        ],
      },
      {
        id: 'edit',
        label: t('menuEdit'),
        items: [
          {
            id: 'copy',
            label: t('menuItemCopy'),
            shortcut: 'Ctrl+C',
            onSelect: copySelectionToClipboard,
          },
          {
            id: 'select-all',
            label: t('menuItemSelectAll'),
            shortcut: 'Ctrl+A',
            onSelect: selectAllInActiveElement,
          },
          { id: 'sep-aedit-1', separator: true },
          {
            id: 'find',
            label: t('menuItemFind'),
            shortcut: 'Ctrl+F',
            onSelect: focusPrimarySearchInput,
          },
        ],
      },
      {
        id: 'view',
        label: t('menuView'),
        items: [
          {
            id: 'nav-users',
            label: t('adminNavUsers'),
            checked: section === 'users',
            onSelect: () => setSection('users'),
          },
          {
            id: 'nav-audit',
            label: t('adminNavAudit'),
            checked: section === 'audit',
            onSelect: () => setSection('audit'),
          },
          {
            id: 'nav-anon',
            label: t('adminNavAnon'),
            checked: section === 'anonymised',
            onSelect: () => setSection('anonymised'),
          },
          {
            id: 'nav-models',
            label: t('adminNavModels'),
            checked: section === 'models',
            onSelect: () => setSection('models'),
          },
          { id: 'sep-aview-1', separator: true },
          {
            id: 'theme-system',
            label: t('menuItemThemeAuto'),
            checked: themeMode === 'system',
            onSelect: () => setThemeMode('system'),
          },
          {
            id: 'theme-light',
            label: t('menuItemThemeLight'),
            checked: themeMode === 'light',
            onSelect: () => setThemeMode('light'),
          },
          {
            id: 'theme-dark',
            label: t('menuItemThemeDark'),
            checked: themeMode === 'dark',
            onSelect: () => setThemeMode('dark'),
          },
          { id: 'sep-aview-2', separator: true },
          {
            id: 'toggle-lang',
            label: t('menuItemToggleLang'),
            onSelect: toggleLang,
          },
        ],
      },
      {
        id: 'admin',
        label: t('menuAdmin'),
        items: [
          {
            id: 'adm-users',
            label: t('adminNavUsers'),
            onSelect: () => setSection('users'),
          },
          {
            id: 'adm-audit',
            label: t('adminNavAudit'),
            onSelect: () => setSection('audit'),
          },
          {
            id: 'adm-anon',
            label: t('adminNavAnon'),
            onSelect: () => setSection('anonymised'),
          },
          {
            id: 'adm-models',
            label: t('adminNavModels'),
            onSelect: () => setSection('models'),
          },
          { id: 'sep-admin-1', separator: true },
          {
            id: 'ai-settings',
            label: t('menuItemAiSettings'),
            onSelect: onOpenAiSettings,
          },
        ],
      },
      {
        id: 'help',
        label: t('menuHelp'),
        items: [
          {
            id: 'shortcuts',
            label: t('menuItemShortcuts'),
            onSelect: () => setHelpModalMode('shortcuts'),
          },
          {
            id: 'check-updates',
            label: t('menuItemCheckUpdates'),
            onSelect: () => setHelpModalMode('updates'),
          },
          {
            id: 'github-repo',
            label: t('menuItemGitHub'),
            onSelect: () => void openExternalUrlSafe(GITHUB_REPO_URL),
          },
          { id: 'sep-ahelp-1', separator: true },
          {
            id: 'about',
            label: t('menuItemAbout'),
            onSelect: () => setHelpModalMode('about'),
          },
        ],
      },
    ],
    [
      handleExportAudit,
      onLock,
      onLogout,
      onOpenAiSettings,
      section,
      setThemeMode,
      t,
      themeMode,
      toggleLang,
    ],
  );

  return (
    <div className="app-shell" data-testid="admin-console">
      <TopBar
        contextTitle={t('adminConsoleTitle')}
        menus={adminMenus}
        onLock={onLock}
        onLogout={onLogout}
      />

      <div className="admin-body">
        {/* Left Admin Navigation Rail (240px) */}
        <aside className="admin-rail" aria-label="Administrator sections">
          <nav style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <button
              type="button"
              className={`admin-nav-btn ${section === 'users' ? 'active' : ''}`}
              onClick={() => setSection('users')}
              data-testid="admin-nav-users"
            >
              <Users size={16} />
              <span>{t('adminNavUsers')}</span>
            </button>

            <button
              type="button"
              className={`admin-nav-btn ${section === 'audit' ? 'active' : ''}`}
              onClick={() => setSection('audit')}
              data-testid="admin-nav-audit"
            >
              <ScrollText size={16} />
              <span>{t('adminNavAudit')}</span>
            </button>

            <button
              type="button"
              className={`admin-nav-btn ${section === 'anonymised' ? 'active' : ''}`}
              onClick={() => setSection('anonymised')}
              data-testid="admin-nav-anonymised"
            >
              <FileLock2 size={16} />
              <span>{t('adminNavAnon')}</span>
            </button>

            <button
              type="button"
              className={`admin-nav-btn ${section === 'models' ? 'active' : ''}`}
              onClick={() => setSection('models')}
              data-testid="admin-nav-models"
            >
              <Cpu size={16} />
              <span>{t('adminNavModels')}</span>
            </button>
          </nav>

          {/* Subtle Admin Scope Note */}
          <div
            style={{
              padding: '8px 9px',
              borderRadius: 4,
              background: 'var(--bg-subtle)',
              border: '1px solid var(--border-subtle)',
              display: 'flex',
              flexDirection: 'column',
              gap: 3,
              fontSize: 11,
              color: 'var(--text-secondary)',
            }}
            data-testid="admin-rbac-notice"
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 5,
                fontWeight: 600,
                color: 'var(--text-primary)',
              }}
            >
              <ShieldAlert size={13} color="var(--text-secondary)" />
              <span>{t('adminRbacBoxTitle')}</span>
            </div>
            <span>{t('adminRbacBoxBody')}</span>
          </div>
        </aside>

        {/* Main Content Area */}
        <main className="center-pane">
          <div className="tab-content-scroll">
            {errorMsg && (
              <div className="callout callout-error" role="alert" data-testid="admin-error-banner">
                <span>{errorMsg}</span>
              </div>
            )}

            {/* USER MANAGEMENT */}
            {section === 'users' && (
              <section className="card" data-testid="admin-users-view">
                <div className="card-header">
                  <h2 className="card-title">{t('adminUsersTitle')}</h2>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => setCreateUserOpen(true)}
                    data-testid="admin-create-user-btn"
                  >
                    <UserPlus size={14} />
                    <span>{t('newUserBtn')}</span>
                  </button>
                </div>

                <div className="table-scroll-wrap">
                  <table className="data-table" data-testid="admin-users-table">
                    <thead>
                      <tr>
                        <th style={{ minWidth: 130 }}>{t('colUsername')}</th>
                        <th style={{ minWidth: 170 }}>{t('colFullName')}</th>
                        <th style={{ minWidth: 120 }}>{t('colBadge')}</th>
                        <th style={{ minWidth: 90 }}>{t('colRole')}</th>
                        <th style={{ minWidth: 165 }}>{t('colTimeout')}</th>
                        <th style={{ minWidth: 110 }}>{t('colActive')}</th>
                        <th style={{ minWidth: 130 }}>{t('colActions')}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {users.map((u) => (
                        <tr key={u.id} data-testid={`user-row-${u.username}`}>
                          <td className="mono" style={{ fontWeight: 600 }}>
                            {u.username}
                          </td>
                          <td>{u.fullName}</td>
                          <td className="mono">{u.badgeNumber ?? '—'}</td>
                          <td>
                            <span
                              className={`pill ${u.role === 'IO' ? 'pill-role-io' : 'pill-role-admin'} mono`}
                            >
                              {u.role}
                            </span>
                          </td>
                          <td>
                            <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                              <input
                                type="number"
                                min={1}
                                max={480}
                                aria-label={`Inactivity timeout for ${u.username}`}
                                className="input mono"
                                style={{ width: 68, padding: '3px 6px' }}
                                value={timeoutDrafts[u.id] ?? u.inactivityTimeoutMins}
                                onChange={(e) =>
                                  setTimeoutDrafts((prev) => ({
                                    ...prev,
                                    [u.id]: Number(e.target.value),
                                  }))
                                }
                              />
                              <button
                                type="button"
                                className="btn btn-sm"
                                onClick={() => void handleSaveTimeout(u)}
                              >
                                Save
                              </button>
                            </div>
                          </td>
                          <td>
                            <span className={`pill ${u.isActive ? 'pill-ready' : 'pill-error'}`}>
                              {u.isActive ? t('activePill') : t('inactivePill')}
                            </span>
                          </td>
                          <td>
                            <button
                              type="button"
                              className={`btn btn-sm ${u.isActive ? 'btn-danger' : 'btn-primary'}`}
                              disabled={u.id === session.user.id}
                              onClick={() => void handleToggleUserActive(u)}
                              data-testid={`toggle-user-${u.username}`}
                            >
                              {u.isActive ? t('deactivateBtn') : t('activateBtn')}
                            </button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </section>
            )}

            {/* APPEND-ONLY AUDIT LOG (ZERO EDIT / DELETE CONTROLS!) */}
            {section === 'audit' && (
              <section className="card" data-testid="admin-audit-view">
                <div className="card-header">
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                    <h2 className="card-title">{t('adminAuditTitle')}</h2>
                    <span
                      className={`pill ${chainVerified ? 'pill-ready' : 'pill-error'}`}
                      data-testid="audit-chain-badge"
                    >
                      <ShieldCheck size={12} />
                      <span>{chainVerified ? t('chainVerifiedPill') : t('chainBrokenPill')}</span>
                    </span>
                    <span
                      style={{ fontSize: 11, color: 'var(--text-muted)' }}
                      data-testid="audit-readonly-notice"
                    >
                      {t('auditReadOnlyNotice')}
                    </span>
                  </div>

                  <div style={{ display: 'flex', gap: 6 }}>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void handleExportAudit('CSV')}
                      data-testid="audit-export-csv-btn"
                    >
                      <Download size={13} />
                      <span>{t('exportCsvBtn')}</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      onClick={() => void handleExportAudit('JSON')}
                      data-testid="audit-export-json-btn"
                    >
                      <Download size={13} />
                      <span>{t('exportJsonBtn')}</span>
                    </button>
                  </div>
                </div>

                {lastAuditExport && (
                  <div className="callout callout-success" data-testid="audit-export-result">
                    <CheckCircle2 size={16} style={{ flexShrink: 0, marginTop: 2 }} />
                    <div className="mono" style={{ fontSize: 12 }}>
                      Exported {lastAuditExport.recordCount} entries ({lastAuditExport.format}) →{' '}
                      {lastAuditExport.exportPath} | SHA-256:{' '}
                      {shortHash(lastAuditExport.sha256Hash)}
                    </div>
                  </div>
                )}

                <div className="filter-strip">
                  <select
                    className="select"
                    style={{ width: 'auto', minWidth: 190 }}
                    value={eventTypeFilter}
                    onChange={(e) => setEventTypeFilter(e.target.value)}
                    aria-label="Filter audit event type"
                    data-testid="audit-event-filter"
                  >
                    <option value="">{t('filterEventType')}</option>
                    {AUDIT_EVENT_TYPES.map((ev) => (
                      <option key={ev} value={ev}>
                        {ev}
                      </option>
                    ))}
                  </select>

                  <input
                    className="input"
                    style={{ maxWidth: 240 }}
                    placeholder={t('filterUsernamePlaceholder')}
                    value={usernameFilter}
                    onChange={(e) => setUsernameFilter(e.target.value)}
                    data-testid="audit-username-filter"
                  />

                  <span className="mono" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
                    Total: {auditTotal}
                  </span>
                </div>

                <div className="table-scroll-wrap">
                  <table className="data-table" data-testid="admin-audit-table">
                    <thead>
                      <tr>
                        <th style={{ minWidth: 162 }}>Timestamp</th>
                        <th style={{ minWidth: 140 }}>Event Type</th>
                        <th style={{ minWidth: 115 }}>User</th>
                        <th style={{ minWidth: 80 }}>Role</th>
                        <th style={{ minWidth: 140 }}>Workstation</th>
                        <th style={{ minWidth: 185 }}>Source / Model</th>
                        <th style={{ minWidth: 150 }}>Entry Hash</th>
                      </tr>
                    </thead>
                    <tbody>
                      {auditRows.map((row) => (
                        <tr key={row.id}>
                          <td className="mono">{formatTimestamp(row.createdAt)}</td>
                          <td>
                            <span
                              className={`pill mono ${
                                row.eventType === 'AUTH_DENIED' || row.eventType === 'LOGIN_FAILED'
                                  ? 'pill-error'
                                  : row.eventType === 'DOC_GENERATE' ||
                                      row.eventType === 'CHAT_QUERY'
                                    ? 'pill-evidence'
                                    : 'pill-neutral'
                              }`}
                            >
                              {row.eventType}
                            </span>
                          </td>
                          <td className="mono">{row.username}</td>
                          <td>
                            {row.userRole ? (
                              <span
                                className={`pill ${row.userRole === 'IO' ? 'pill-role-io' : 'pill-role-admin'} mono`}
                              >
                                {row.userRole}
                              </span>
                            ) : (
                              '—'
                            )}
                          </td>
                          <td className="mono">{row.computerName}</td>
                          <td className="mono" style={{ fontSize: 12 }}>
                            {row.sourceFileRef ?? row.modelVersion ?? '—'}
                          </td>
                          <td className="mono" title={row.entryHash}>
                            {shortHash(row.entryHash)}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </section>
            )}

            {/* ANONYMISED EXPORT (FR-15.6) */}
            {section === 'anonymised' && (
              <section className="card" data-testid="admin-anonymised-view">
                <h2 className="card-title">{t('adminAnonTitle')}</h2>
                <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)' }}>
                  {t('adminAnonDesc')}
                </p>

                <div>
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={anonExporting}
                    onClick={() => void handleRunAnonymisedExport()}
                    data-testid="run-anon-export-btn"
                  >
                    <FileLock2 size={15} />
                    <span>{t('runAnonExportBtn')}</span>
                  </button>
                </div>

                {anonResult && (
                  <div
                    className="card"
                    style={{ background: 'var(--bg-canvas)' }}
                    data-testid="anon-export-result"
                  >
                    <div className="grid-4">
                      <div className="stat-tile">
                        <span className="stat-value mono">{anonResult.caseCount}</span>
                        <span className="stat-label">Cases Exported</span>
                      </div>
                      <div className="stat-tile">
                        <span className="stat-value mono" style={{ color: 'var(--status-ready)' }}>
                          {anonResult.redactedFieldCount}
                        </span>
                        <span className="stat-label">Redacted PII Fields</span>
                      </div>
                      <div className="stat-tile" style={{ gridColumn: 'span 2' }}>
                        <span className="stat-label">Export Path</span>
                        <span className="mono" style={{ fontSize: 12, wordBreak: 'break-all' }}>
                          {anonResult.exportPath}
                        </span>
                      </div>
                    </div>
                    <div className="hash-box">SHA-256: {anonResult.sha256Hash}</div>
                  </div>
                )}
              </section>
            )}

            {/* LOCAL MODEL REGISTRY (FR-15.2 / FR-15.9) */}
            {section === 'models' && (
              <div
                style={{ display: 'flex', flexDirection: 'column', gap: 14 }}
                data-testid="admin-models-view"
              >
                <section className="card">
                  <div className="card-header">
                    <h2 className="card-title">{t('adminModelsTitle')}</h2>
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      onClick={onOpenAiSettings}
                      data-testid="admin-open-ai-settings-btn"
                    >
                      <Cpu size={13} />
                      <span>{t('aiSettingsTitle')}</span>
                    </button>
                  </div>
                  <div className="table-scroll-wrap">
                    <table className="data-table" data-testid="admin-models-table">
                      <thead>
                        <tr>
                          <th style={{ minWidth: 155 }}>Model</th>
                          <th style={{ minWidth: 100 }}>Version</th>
                          <th style={{ minWidth: 90 }}>Provider</th>
                          <th style={{ minWidth: 190 }}>License</th>
                          <th style={{ minWidth: 165 }}>Loopback Endpoint</th>
                          <th style={{ minWidth: 140 }}>SHA-256</th>
                          <th style={{ minWidth: 96 }}>Status</th>
                        </tr>
                      </thead>
                      <tbody>
                        {models.map((m) => (
                          <tr key={m.id}>
                            <td className="mono" style={{ fontWeight: 700 }}>
                              {m.modelName}
                            </td>
                            <td className="mono">{m.version}</td>
                            <td>
                              <span className="pill pill-neutral mono">{m.provider}</span>
                            </td>
                            <td>{m.license}</td>
                            <td className="mono" style={{ fontSize: 12 }}>
                              {m.endpointUrl}
                            </td>
                            <td className="mono" title={m.sha256Hash}>
                              {shortHash(m.sha256Hash)}
                            </td>
                            <td>
                              <span
                                className={`pill ${m.isActive ? 'pill-ready' : 'pill-neutral'}`}
                              >
                                {m.isActive ? t('activeModelPill') : t('standbyModelPill')}
                              </span>
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                </section>

                <section className="card">
                  <h3 className="card-title">{t('registerModelHeading')}</h3>
                  {modelSuccess && (
                    <div className="callout callout-success" data-testid="model-register-success">
                      <span>{modelSuccess}</span>
                    </div>
                  )}
                  <form
                    onSubmit={handleRegisterModel}
                    style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
                  >
                    <div className="grid-2">
                      <div className="field-group">
                        <label htmlFor="mdl-name" className="field-label">
                          {t('modelNameLabel')} *
                        </label>
                        <input
                          id="mdl-name"
                          className="input mono"
                          placeholder="bonsai-2:9b"
                          value={modelName}
                          onChange={(e) => setModelName(e.target.value)}
                          required
                          data-testid="register-model-name"
                        />
                      </div>
                      <div className="field-group">
                        <label htmlFor="mdl-version" className="field-label">
                          {t('modelVersionLabel')} *
                        </label>
                        <input
                          id="mdl-version"
                          className="input mono"
                          placeholder="v2.1.0-q4"
                          value={modelVersion}
                          onChange={(e) => setModelVersion(e.target.value)}
                          required
                          data-testid="register-model-version"
                        />
                      </div>
                    </div>

                    <div className="grid-2">
                      <div className="field-group">
                        <label htmlFor="mdl-provider" className="field-label">
                          {t('modelProviderLabel')}
                        </label>
                        <select
                          id="mdl-provider"
                          className="select"
                          value={modelProvider}
                          onChange={(e) => setModelProvider(e.target.value as LlmProviderKind)}
                        >
                          <option value="OLLAMA">OLLAMA (127.0.0.1:11434)</option>
                          <option value="GEMINI">GEMINI (Google AI Studio)</option>
                          <option value="MOCK">MOCK (Deterministic Local)</option>
                        </select>
                      </div>
                      <div className="field-group">
                        <label htmlFor="mdl-license" className="field-label">
                          {t('modelLicenseLabel')} *
                        </label>
                        <input
                          id="mdl-license"
                          className="input"
                          value={modelLicense}
                          onChange={(e) => setModelLicense(e.target.value)}
                          required
                        />
                      </div>
                    </div>

                    <div className="field-group">
                      <label htmlFor="mdl-sha256" className="field-label">
                        {t('modelSha256Label')} *
                      </label>
                      <input
                        id="mdl-sha256"
                        className="input mono"
                        placeholder="64 lowercase hex characters"
                        value={modelSha256}
                        onChange={(e) => setModelSha256(e.target.value)}
                        required
                        data-testid="register-model-sha256"
                      />
                    </div>

                    <label
                      style={{ display: 'inline-flex', alignItems: 'center', gap: 8, fontSize: 13 }}
                    >
                      <input
                        type="checkbox"
                        checked={modelActivate}
                        onChange={(e) => setModelActivate(e.target.checked)}
                      />
                      <span>{t('modelActivateLabel')}</span>
                    </label>

                    <div>
                      <button
                        type="submit"
                        className="btn btn-primary"
                        data-testid="register-model-submit"
                      >
                        {t('registerModelBtn')}
                      </button>
                    </div>
                  </form>
                </section>
              </div>
            )}
          </div>
        </main>
      </div>

      <StatusBar
        session={session}
        activeModelLabel={activeModelLabel}
        isOfflineMode={isOfflineMode}
        onOpenAiSettings={onOpenAiSettings}
      />

      <CreateUserModal
        open={createUserOpen}
        sessionToken={session.sessionToken}
        onClose={() => setCreateUserOpen(false)}
        onCreated={(created) => {
          setUsers((prev) => [...prev, created]);
          setTimeoutDrafts((prev) => ({
            ...prev,
            [created.id]: created.inactivityTimeoutMins,
          }));
          void loadAudit();
        }}
      />

      <HelpModal
        mode={helpModalMode}
        sessionToken={session.sessionToken}
        activeModelLabel={activeModelLabel}
        onChangeMode={setHelpModalMode}
        onClose={() => setHelpModalMode(null)}
      />
    </div>
  );
}
