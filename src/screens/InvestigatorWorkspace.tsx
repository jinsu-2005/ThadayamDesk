import { useCallback, useEffect, useState } from 'react';
import {
  FileSpreadsheet,
  FileText,
  FolderLock,
  FolderPlus,
  GitCompare,
  LayoutDashboard,
  MessageSquareText,
  Plus,
  TableProperties,
} from 'lucide-react';
import type { CaseSummary, EvidenceFileItem } from '@contracts/cases';
import type { SessionInfo } from '@contracts/rbac';
import type { CrossCaseMatch, SourceCitation } from '@contracts/records';
import { invokeIpc, normalizeAppError, pickEvidenceFolderNative } from '@/api/client';
import { SourceInspectorDrawer, type InspectorTarget } from '@/components/SourceInspectorDrawer';
import { TopBar } from '@/components/TopBar';
import { CaseOverviewTab, type WorkspaceTabId } from '@/components/investigator/CaseOverviewTab';
import { CrossCaseLinksTab } from '@/components/investigator/CrossCaseLinksTab';
import { DataExplorerTab } from '@/components/investigator/DataExplorerTab';
import { DocumentsTab } from '@/components/investigator/DocumentsTab';
import { EvidenceIntakeTab } from '@/components/investigator/EvidenceIntakeTab';
import { InvestigationChatTab } from '@/components/investigator/InvestigationChatTab';
import { AssignFolderModal } from '@/components/modals/AssignFolderModal';
import { CreateCaseModal } from '@/components/modals/CreateCaseModal';
import { useI18n } from '@/i18n/useI18n';
import { statusPillClass, statusTranslationKey } from '@/utils/format';

interface InvestigatorWorkspaceProps {
  session: SessionInfo;
  activeModelLabel: string;
  onLock: () => void;
  onLogout: () => void;
}

const TAB_ORDER: WorkspaceTabId[] = [
  'overview',
  'intake',
  'chat',
  'explorer',
  'crosscase',
  'documents',
];

export function InvestigatorWorkspace({
  session,
  activeModelLabel,
  onLock,
  onLogout,
}: InvestigatorWorkspaceProps) {
  const { t } = useI18n();
  const [cases, setCases] = useState<CaseSummary[]>([]);
  const [activeCaseId, setActiveCaseId] = useState<string>('');
  const [activeTab, setActiveTab] = useState<WorkspaceTabId>('overview');

  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [inspectorLoading, setInspectorLoading] = useState(false);
  const [inspectorTarget, setInspectorTarget] = useState<InspectorTarget>(null);

  const [evidenceFiles, setEvidenceFiles] = useState<EvidenceFileItem[]>([]);
  const [crossCaseMatches, setCrossCaseMatches] = useState<CrossCaseMatch[]>([]);
  const [counts, setCounts] = useState({ cdr: 0, ipdr: 0, caf: 0, bank: 0 });
  const [refreshTick, setRefreshTick] = useState(0);

  const [createCaseOpen, setCreateCaseOpen] = useState(false);
  const [assignFolderOpen, setAssignFolderOpen] = useState(false);
  const [workspaceError, setWorkspaceError] = useState<string | null>(null);

  const activeCase = cases.find((c) => c.id === activeCaseId) ?? cases[0] ?? null;

  const loadCases = useCallback(async () => {
    try {
      const list = await invokeIpc('case_list', { sessionToken: session.sessionToken });
      setCases(list);
      setActiveCaseId((prev) =>
        prev && list.some((c) => c.id === prev) ? prev : (list[0]?.id ?? ''),
      );
    } catch (err) {
      setWorkspaceError(normalizeAppError(err).message);
    }
  }, [session.sessionToken]);

  const loadCaseDetails = useCallback(
    async (caseId: string) => {
      if (!caseId) return;
      try {
        const [files, links, cdrRes, ipdrRes, cafRes, bankRes] = await Promise.all([
          invokeIpc('evidence_list', { sessionToken: session.sessionToken, caseId }),
          invokeIpc('analysis_cross_case_links', { sessionToken: session.sessionToken, caseId }),
          invokeIpc('records_query_cdr', { sessionToken: session.sessionToken, caseId, limit: 1 }),
          invokeIpc('records_query_ipdr', { sessionToken: session.sessionToken, caseId, limit: 1 }),
          invokeIpc('records_query_caf', { sessionToken: session.sessionToken, caseId, limit: 1 }),
          invokeIpc('records_query_bank', { sessionToken: session.sessionToken, caseId, limit: 1 }),
        ]);
        setEvidenceFiles(files);
        setCrossCaseMatches(links);
        setCounts({
          cdr: cdrRes.total,
          ipdr: ipdrRes.total,
          caf: cafRes.total,
          bank: bankRes.total,
        });
      } catch (err) {
        setWorkspaceError(normalizeAppError(err).message);
      }
    },
    [session.sessionToken],
  );

  useEffect(() => {
    void loadCases();
  }, [loadCases]);

  useEffect(() => {
    if (activeCase?.id) {
      void loadCaseDetails(activeCase.id);
    }
  }, [activeCase?.id, loadCaseDetails, refreshTick]);

  // Desktop HIG keyboard shortcuts (Ctrl+1..6, Ctrl+B, Ctrl+I, Escape)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.shiftKey && !e.altKey) {
        const keyLower = e.key.toLowerCase();
        if (keyLower === 'b') {
          e.preventDefault();
          setSidebarOpen((prev) => !prev);
          return;
        }
        if (keyLower === 'i') {
          e.preventDefault();
          setInspectorOpen((prev) => !prev);
          return;
        }
        const num = Number(e.key);
        if (num >= 1 && num <= 6) {
          e.preventDefault();
          setActiveTab(TAB_ORDER[num - 1]);
          return;
        }
      }
      if (e.key === 'Escape' && !createCaseOpen && !assignFolderOpen && inspectorOpen) {
        setInspectorOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [createCaseOpen, assignFolderOpen, inspectorOpen]);

  const handleInspectRow = useCallback(
    async (recordTable: string, recordId: number, targetCaseId?: string) => {
      const cid = targetCaseId ?? activeCase?.id;
      if (!cid) return;
      setInspectorOpen(true);
      setInspectorLoading(true);
      try {
        const payload = await invokeIpc('evidence_inspect_source', {
          sessionToken: session.sessionToken,
          caseId: cid,
          recordTable,
          recordId,
        });
        setInspectorTarget({ kind: 'record', payload });
      } catch (err) {
        setWorkspaceError(normalizeAppError(err).message);
      } finally {
        setInspectorLoading(false);
      }
    },
    [session.sessionToken, activeCase?.id],
  );

  const handleInspectCitation = useCallback(
    (citation: SourceCitation) => {
      const numericId = Number(citation.recordId);
      if (!Number.isNaN(numericId)) {
        void handleInspectRow(citation.recordTable, numericId, citation.caseId);
      }
    },
    [handleInspectRow],
  );

  const handleInspectFile = useCallback(
    (file: EvidenceFileItem) => {
      if (!activeCase) return;
      setInspectorOpen(true);
      setInspectorTarget({ kind: 'file', file, crimeNumber: activeCase.crimeNumber });
    },
    [activeCase],
  );

  async function handleAssignFolderTrigger() {
    if (!activeCase) return;
    const nativePath = await pickEvidenceFolderNative();
    if (nativePath) {
      await applyFolderPath(nativePath);
    } else {
      setAssignFolderOpen(true);
    }
  }

  async function applyFolderPath(folderPath: string) {
    if (!activeCase) return;
    setWorkspaceError(null);
    try {
      await invokeIpc('case_assign_folder', {
        sessionToken: session.sessionToken,
        caseId: activeCase.id,
        folderPath,
      });
      await loadCases();
      setRefreshTick((n) => n + 1);
    } catch (err) {
      setWorkspaceError(normalizeAppError(err).message);
    }
  }

  async function handleRefreshCaseData() {
    await loadCases();
    setRefreshTick((n) => n + 1);
  }

  const contextTitle = activeCase
    ? `${activeCase.crimeNumber} — ${activeCase.policeStation}`
    : t('appSubtitle');

  const tabs: Array<{ id: WorkspaceTabId; label: string; icon: typeof LayoutDashboard }> = [
    { id: 'overview', label: t('tabOverview'), icon: LayoutDashboard },
    { id: 'intake', label: t('tabIntake'), icon: FileSpreadsheet },
    { id: 'chat', label: t('tabChat'), icon: MessageSquareText },
    { id: 'explorer', label: t('tabExplorer'), icon: TableProperties },
    { id: 'crosscase', label: t('tabCrossCase'), icon: GitCompare },
    { id: 'documents', label: t('tabDocuments'), icon: FileText },
  ];

  return (
    <div className="app-shell" data-testid="investigator-workspace">
      <TopBar
        session={session}
        contextTitle={contextTitle}
        activeModelLabel={activeModelLabel}
        showSidebarToggle
        sidebarOpen={sidebarOpen}
        onToggleSidebar={() => setSidebarOpen((p) => !p)}
        showInspectorToggle
        inspectorOpen={inspectorOpen}
        onToggleInspector={() => setInspectorOpen((p) => !p)}
        onLock={onLock}
        onLogout={onLogout}
      />

      <div className="workbench-body">
        {/* Left Collapsible Sidebar (256px) */}
        {sidebarOpen && (
          <aside className="left-sidebar" aria-label={t('casesHeading')} data-testid="left-sidebar">
            <div className="sidebar-section">
              <div style={{ display: 'flex', gap: 6 }}>
                <select
                  aria-label="Select active case"
                  className="select mono"
                  style={{ flex: 1, minWidth: 0, padding: '5px 7px', fontSize: 12 }}
                  value={activeCase?.id ?? ''}
                  onChange={(e) => setActiveCaseId(e.target.value)}
                  data-testid="case-selector-dropdown"
                >
                  {cases.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.crimeNumber}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() => setCreateCaseOpen(true)}
                  data-testid="new-case-btn"
                >
                  <Plus size={14} />
                  <span>{t('newCaseBtn').replace(/^\+\s*/, '')}</span>
                </button>
              </div>
            </div>

            <div className="sidebar-section">
              <span className="sidebar-heading">{t('casesHeading')}</span>
              {cases.map((c) => (
                <button
                  key={c.id}
                  type="button"
                  className={`case-list-item ${activeCase?.id === c.id ? 'active' : ''}`}
                  onClick={() => setActiveCaseId(c.id)}
                  data-testid={`sidebar-case-${c.id}`}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 4,
                    }}
                  >
                    <strong className="mono" style={{ fontSize: 12 }}>
                      {c.crimeNumber}
                    </strong>
                    <span
                      className="pill pill-neutral"
                      style={{ fontSize: 10, padding: '1px 6px' }}
                    >
                      {c.status}
                    </span>
                  </div>
                  <span style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                    {c.policeStation}
                  </span>
                </button>
              ))}
            </div>

            {activeCase && (
              <>
                <div className="readonly-folder-card" data-testid="readonly-folder-card">
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 6,
                      fontWeight: 700,
                      fontSize: 12,
                    }}
                  >
                    <FolderLock size={14} color="var(--accent-evidence)" />
                    <span>{t('readOnlyFolderTitle')}</span>
                  </div>
                  <div
                    className="mono"
                    style={{ fontSize: 11, wordBreak: 'break-all', color: 'var(--text-secondary)' }}
                  >
                    {activeCase.evidenceFolderPath ?? t('noFolderAssigned')}
                  </div>
                  <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                    {t('readOnlyNotice')}
                  </div>
                  <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                    {t('excludedOutputNotice')}
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void handleAssignFolderTrigger()}
                    data-testid="sidebar-assign-folder-btn"
                  >
                    <FolderPlus size={13} />
                    <span>{t('assignFolderBtn')}</span>
                  </button>
                </div>

                <div className="sidebar-section">
                  <span className="sidebar-heading">
                    {t('evidenceTreeHeading')} ({evidenceFiles.length})
                  </span>
                  {evidenceFiles.length === 0 ? (
                    <span style={{ fontSize: 12, color: 'var(--text-muted)' }}>
                      {t('noEvidenceFiles')}
                    </span>
                  ) : (
                    evidenceFiles.map((file) => (
                      <button
                        key={file.id}
                        type="button"
                        className="evidence-tree-btn"
                        onClick={() => handleInspectFile(file)}
                        title={`${file.fileName} — SHA-256 ${file.sha256Hash}`}
                        data-testid={`sidebar-file-${file.fileName}`}
                      >
                        <span className="evidence-tree-name mono">{file.fileName}</span>
                        <span
                          className={statusPillClass(file.status)}
                          style={{ fontSize: 10, padding: '1px 6px' }}
                        >
                          {t(statusTranslationKey(file.status))}
                        </span>
                      </button>
                    ))
                  )}
                </div>
              </>
            )}
          </aside>
        )}

        {/* Center Multi-Tab Workspace */}
        <main className="center-pane">
          {workspaceError && (
            <div className="callout callout-error" style={{ margin: '10px 14px 0' }} role="alert">
              <span>{workspaceError}</span>
            </div>
          )}

          <nav className="workspace-tab-bar" role="tablist" aria-label="Case workspace tabs">
            {tabs.map((tab, idx) => {
              const Icon = tab.icon;
              const isActive = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={isActive}
                  className={`workspace-tab ${isActive ? 'active' : ''}`}
                  onClick={() => setActiveTab(tab.id)}
                  title={`${tab.label} (Ctrl+${idx + 1})`}
                  data-testid={`workspace-tab-${tab.id}`}
                >
                  <Icon size={14} />
                  <span>{tab.label}</span>
                </button>
              );
            })}
          </nav>

          {activeCase && activeTab === 'overview' && (
            <CaseOverviewTab
              sessionToken={session.sessionToken}
              activeCase={activeCase}
              evidenceFiles={evidenceFiles}
              counts={counts}
              crossCaseCount={crossCaseMatches.length}
              onStatusUpdated={(updated) => {
                setCases((prev) => prev.map((c) => (c.id === updated.id ? updated : c)));
              }}
              onNavigateTab={setActiveTab}
            />
          )}

          {activeCase && activeTab === 'intake' && (
            <EvidenceIntakeTab
              sessionToken={session.sessionToken}
              activeCase={activeCase}
              evidenceFiles={evidenceFiles}
              onAssignFolderClick={() => void handleAssignFolderTrigger()}
              onRefreshCaseData={handleRefreshCaseData}
              onInspectFile={handleInspectFile}
            />
          )}

          {activeCase && activeTab === 'chat' && (
            <InvestigationChatTab
              sessionToken={session.sessionToken}
              activeCase={activeCase}
              onInspectCitation={handleInspectCitation}
            />
          )}

          {activeCase && activeTab === 'explorer' && (
            <DataExplorerTab
              sessionToken={session.sessionToken}
              activeCase={activeCase}
              refreshTick={refreshTick}
              onInspectRow={(table, id) => void handleInspectRow(table, id)}
              onInspectCitation={handleInspectCitation}
            />
          )}

          {activeCase && activeTab === 'crosscase' && (
            <CrossCaseLinksTab
              matches={crossCaseMatches}
              onInspectCitation={handleInspectCitation}
            />
          )}

          {activeCase && activeTab === 'documents' && (
            <DocumentsTab
              sessionToken={session.sessionToken}
              user={session.user}
              activeCase={activeCase}
            />
          )}
        </main>

        {/* Collapsible Right Source Inspector Drawer (320px) */}
        <SourceInspectorDrawer
          open={inspectorOpen}
          loading={inspectorLoading}
          target={inspectorTarget}
          onClose={() => setInspectorOpen(false)}
        />
      </div>

      <CreateCaseModal
        open={createCaseOpen}
        sessionToken={session.sessionToken}
        onClose={() => setCreateCaseOpen(false)}
        onCreated={(created) => {
          setCases((prev) => [created, ...prev]);
          setActiveCaseId(created.id);
          setActiveTab('overview');
        }}
      />

      <AssignFolderModal
        open={assignFolderOpen}
        initialPath={activeCase?.evidenceFolderPath ?? ''}
        onClose={() => setAssignFolderOpen(false)}
        onConfirmPath={(folderPath) => void applyFolderPath(folderPath)}
      />
    </div>
  );
}
