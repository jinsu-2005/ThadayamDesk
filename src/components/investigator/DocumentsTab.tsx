import { useEffect, useState, type FormEvent } from 'react';
import {
  ExternalLink,
  FileCheck,
  FilePlus2,
  FileText,
  FolderOpen,
  ShieldCheck,
} from 'lucide-react';
import type { CaseSummary } from '@contracts/cases';
import type {
  DocumentCategory,
  DocumentFormat,
  DocumentTemplateItem,
  GeneratedDocumentItem,
} from '@contracts/documents';
import { MANDATORY_REPORT_DISCLAIMER } from '@contracts/errors';
import type { UserAccount } from '@contracts/rbac';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { MissingFieldsModal } from '@/components/modals/MissingFieldsModal';
import { SaveTemplateModal } from '@/components/modals/SaveTemplateModal';
import { useI18n } from '@/i18n/useI18n';
import { formatTimestamp, shortHash } from '@/utils/format';

interface DocumentsTabProps {
  sessionToken: string;
  user: UserAccount;
  activeCase: CaseSummary;
}

export function DocumentsTab({ sessionToken, user, activeCase }: DocumentsTabProps) {
  const { lang, t } = useI18n();
  const [templates, setTemplates] = useState<DocumentTemplateItem[]>([]);
  const [selectedTemplateId, setSelectedTemplateId] = useState<string>('');
  const [generatedDocs, setGeneratedDocs] = useState<GeneratedDocumentItem[]>([]);
  const [previewDocId, setPreviewDocId] = useState<string | null>(null);

  const [category, setCategory] = useState<DocumentCategory>('REPORT');
  const [title, setTitle] = useState('Forensic_Evidence_Analysis_Report');
  const [selectedFormats, setSelectedFormats] = useState<DocumentFormat[]>(['DOCX', 'PDF']);
  const [fieldValues, setFieldValues] = useState<Record<string, string>>({});

  const [saveModalOpen, setSaveModalOpen] = useState(false);
  const [missingState, setMissingState] = useState<{
    open: boolean;
    fields: string[];
    promptMessage: string;
  }>({ open: false, fields: [], promptMessage: '' });

  const [generating, setGenerating] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [successMsg, setSuccessMsg] = useState<string | null>(null);

  const selectedTemplate = templates.find((tpl) => tpl.id === selectedTemplateId) ?? null;
  const previewDoc = generatedDocs.find((d) => d.id === previewDocId) ?? generatedDocs[0] ?? null;

  useEffect(() => {
    let active = true;
    Promise.all([
      invokeIpc('doc_list_templates', { sessionToken }),
      invokeIpc('doc_list_generated', { sessionToken, caseId: activeCase.id }),
    ])
      .then(([tpls, docs]) => {
        if (!active) return;
        setTemplates(tpls);
        setGeneratedDocs(docs);
        setPreviewDocId(docs[0]?.id ?? null);
        if (tpls.length > 0) {
          const initial = tpls[0];
          setSelectedTemplateId(initial.id);
          setCategory(initial.category);
          setTitle(initial.name.replace(/[^A-Za-z0-9]+/g, '_').replace(/^_|_$/g, ''));
          setSelectedFormats(initial.category === 'EMAIL_DRAFT' ? ['TXT'] : ['DOCX', 'PDF']);
          setFieldValues({
            crime_number: activeCase.crimeNumber,
            police_station: activeCase.policeStation,
            district: activeCase.district,
            incident_date: activeCase.incidentDate,
            io_name: user.fullName,
          });
        }
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      });
    return () => {
      active = false;
    };
  }, [
    sessionToken,
    activeCase.id,
    activeCase.crimeNumber,
    activeCase.policeStation,
    activeCase.district,
    activeCase.incidentDate,
    user.fullName,
  ]);

  function handleSelectTemplate(tpl: DocumentTemplateItem) {
    setSelectedTemplateId(tpl.id);
    setCategory(tpl.category);
    setTitle(tpl.name.replace(/[^A-Za-z0-9]+/g, '_').replace(/^_|_$/g, '') || 'Case_Document');
    setSelectedFormats(tpl.category === 'EMAIL_DRAFT' ? ['TXT'] : ['DOCX', 'PDF']);
    setFieldValues({
      crime_number: activeCase.crimeNumber,
      police_station: activeCase.policeStation,
      district: activeCase.district,
      incident_date: activeCase.incidentDate,
      io_name: user.fullName,
    });
    setErrorMsg(null);
    setSuccessMsg(null);
  }

  function handleCategoryChange(nextCat: DocumentCategory) {
    setCategory(nextCat);
    if (nextCat === 'EMAIL_DRAFT') {
      setSelectedFormats(['TXT']);
    } else if (selectedFormats.includes('TXT') || selectedFormats.length === 0) {
      setSelectedFormats(['DOCX', 'PDF']);
    }
  }

  function toggleFormat(fmt: DocumentFormat) {
    if (category === 'EMAIL_DRAFT') {
      setSelectedFormats(['TXT']);
      return;
    }
    setSelectedFormats((prev) => {
      const exists = prev.includes(fmt);
      const next = exists ? prev.filter((f) => f !== fmt) : [...prev, fmt];
      return next.length > 0 ? next : [fmt];
    });
  }

  async function runGenerate(overrides: Record<string, string>) {
    setGenerating(true);
    setErrorMsg(null);
    setSuccessMsg(null);
    try {
      const result = await invokeIpc('doc_generate', {
        sessionToken,
        input: {
          caseId: activeCase.id,
          templateId: selectedTemplate?.id ?? null,
          category,
          formats: category === 'EMAIL_DRAFT' ? ['TXT'] : selectedFormats,
          title: title.trim(),
          fieldOverrides: overrides,
        },
      });
      if (result.status === 'MISSING_FIELDS') {
        setMissingState({
          open: true,
          fields: result.missingFields,
          promptMessage: lang === 'ta' ? result.promptMessageTa : result.promptMessage,
        });
        return;
      }
      const refreshed = await invokeIpc('doc_list_generated', {
        sessionToken,
        caseId: activeCase.id,
      });
      setGeneratedDocs(refreshed);
      if (result.documents[0]) {
        setPreviewDocId(result.documents[0].id);
      }
      setSuccessMsg(
        `Generated ${result.documents.map((d) => `${d.title}_v${d.version}.${d.format.toLowerCase()}`).join(', ')} inside Output Folder.`,
      );
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setGenerating(false);
    }
  }

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    void runGenerate(fieldValues);
  }

  function handleMissingFieldsSubmit(supplied: Record<string, string>) {
    const merged = { ...fieldValues, ...supplied };
    setFieldValues(merged);
    setMissingState({ open: false, fields: [], promptMessage: '' });
    void runGenerate(merged);
  }

  return (
    <div className="tab-content-scroll" data-testid="tab-documents">
      <div className="grid-2">
        {/* Left: Template Library & Generator Form */}
        <section className="card">
          <div className="card-header">
            <h2 className="card-title">{t('templatesHeading')}</h2>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => setSaveModalOpen(true)}
              data-testid="new-template-btn"
            >
              <FilePlus2 size={14} />
              <span>{t('newTemplateBtn')}</span>
            </button>
          </div>

          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              gap: 6,
              maxHeight: 190,
              overflowY: 'auto',
            }}
            data-testid="template-list"
          >
            {templates.map((tpl) => (
              <button
                key={tpl.id}
                type="button"
                className={`case-list-item ${selectedTemplateId === tpl.id ? 'active' : ''}`}
                onClick={() => handleSelectTemplate(tpl)}
                data-testid={`template-item-${tpl.id}`}
              >
                <div
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    gap: 6,
                    width: '100%',
                  }}
                >
                  <strong style={{ fontSize: 13 }}>{tpl.name}</strong>
                  <span className="pill pill-neutral mono">{tpl.category}</span>
                </div>
                <span style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                  {tpl.targetOrg ?? 'General'} · {tpl.placeholders.length} fields
                </span>
              </button>
            ))}
          </div>

          <hr
            style={{ border: 'none', borderTop: '1px solid var(--border-subtle)', margin: '4px 0' }}
          />

          <h3 className="card-title">{t('generatorHeading')}</h3>

          {errorMsg && (
            <div className="callout callout-error" role="alert">
              <span>{errorMsg}</span>
            </div>
          )}

          {successMsg && (
            <div className="callout callout-success" data-testid="doc-generate-success">
              <FileCheck size={16} style={{ flexShrink: 0, marginTop: 2 }} />
              <span>{successMsg}</span>
            </div>
          )}

          <form
            onSubmit={handleSubmit}
            style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
          >
            <div className="grid-2">
              <div className="field-group">
                <label htmlFor="doc-category" className="field-label">
                  {t('docCategoryLabel')}
                </label>
                <select
                  id="doc-category"
                  className="select"
                  value={category}
                  onChange={(e) => handleCategoryChange(e.target.value as DocumentCategory)}
                  data-testid="doc-category-select"
                >
                  <option value="REPORT">REPORT</option>
                  <option value="LETTER">LETTER / NOTICE</option>
                  <option value="EMAIL_DRAFT">EMAIL_DRAFT (TXT Only)</option>
                </select>
              </div>

              <div className="field-group">
                <label htmlFor="doc-title" className="field-label">
                  {t('docTitleLabel')}
                </label>
                <input
                  id="doc-title"
                  className="input mono"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  required
                  data-testid="doc-title-input"
                />
              </div>
            </div>

            <div className="field-group">
              <span className="field-label">{t('docFormatsLabel')}</span>
              {category === 'EMAIL_DRAFT' ? (
                <div style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                  {t('emailNoSendNotice')}
                </div>
              ) : (
                <div style={{ display: 'flex', gap: 12, alignItems: 'center' }}>
                  <label
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 12 }}
                  >
                    <input
                      type="checkbox"
                      checked={selectedFormats.includes('DOCX')}
                      onChange={() => toggleFormat('DOCX')}
                    />
                    <span className="mono">DOCX</span>
                  </label>
                  <label
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: 12 }}
                  >
                    <input
                      type="checkbox"
                      checked={selectedFormats.includes('PDF')}
                      onChange={() => toggleFormat('PDF')}
                    />
                    <span className="mono">PDF</span>
                  </label>
                </div>
              )}
            </div>

            {selectedTemplate && selectedTemplate.placeholders.length > 0 && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
                <span className="sidebar-heading">{t('docFieldsHeading')}</span>
                <div className="grid-2">
                  {selectedTemplate.placeholders.map((ph) => (
                    <div key={ph} className="field-group">
                      <label htmlFor={`doc-field-${ph}`} className="field-label mono">
                        {ph}
                      </label>
                      <input
                        id={`doc-field-${ph}`}
                        className="input"
                        value={fieldValues[ph] ?? ''}
                        onChange={(e) =>
                          setFieldValues((prev) => ({ ...prev, [ph]: e.target.value }))
                        }
                        data-testid={`doc-field-${ph}`}
                      />
                    </div>
                  ))}
                </div>
              </div>
            )}

            <button
              type="submit"
              className="btn btn-primary"
              disabled={generating || !selectedTemplate}
              data-testid="generate-doc-btn"
            >
              <FileText size={15} />
              <span>{generating ? t('generatingDocBtn') : t('generateDocBtn')}</span>
            </button>
          </form>
        </section>

        {/* Right: Versioned Ledger & Inline Preview */}
        <section className="card">
          <div className="card-header">
            <h2 className="card-title">{t('versionLedgerHeading')}</h2>
            <span className="pill pill-neutral mono">{generatedDocs.length} versions</span>
          </div>

          <div
            style={{
              display: 'flex',
              flexDirection: 'column',
              gap: 6,
              maxHeight: 220,
              overflowY: 'auto',
            }}
            data-testid="generated-docs-ledger"
          >
            {generatedDocs.length === 0 ? (
              <div style={{ fontSize: 13, color: 'var(--text-muted)' }}>{t('noGeneratedDocs')}</div>
            ) : (
              generatedDocs.map((doc) => (
                <button
                  key={doc.id}
                  type="button"
                  className={`case-list-item ${previewDoc?.id === doc.id ? 'active' : ''}`}
                  onClick={() => setPreviewDocId(doc.id)}
                  data-testid={`generated-doc-item-${doc.id}`}
                >
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 6,
                      width: '100%',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
                      <span className="pill pill-evidence mono">v{doc.version}</span>
                      <strong
                        className="mono"
                        style={{
                          fontSize: 12,
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        {doc.title}.{doc.format.toLowerCase()}
                      </strong>
                    </div>
                    <span className="pill pill-neutral mono">{doc.docType}</span>
                  </div>
                  <div className="mono" style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
                    SHA-256: {shortHash(doc.sha256Hash)} · {doc.generatedByUsername} ·{' '}
                    {formatTimestamp(doc.createdAt)}
                  </div>
                </button>
              ))
            )}
          </div>

          {previewDoc && (
            <div
              style={{ display: 'flex', flexDirection: 'column', gap: 8, marginTop: 4 }}
              data-testid="doc-preview-panel"
            >
              <div className="card-header">
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <h3 className="card-title">{t('docPreviewHeading')}</h3>
                  <span className="pill pill-neutral mono">
                    {previewDoc.docType} · v{previewDoc.version} · {previewDoc.format}
                  </span>
                </div>
                <div style={{ display: 'flex', gap: 4 }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() =>
                      void invokeIpc('app_open_local_path', {
                        sessionToken,
                        path: previewDoc.filePath,
                        revealInFolder: false,
                      }).catch((err) => setErrorMsg(normalizeAppError(err).message))
                    }
                    data-testid="doc-open-file-btn"
                  >
                    <ExternalLink size={11} />
                    <span>Open</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() =>
                      void invokeIpc('app_open_local_path', {
                        sessionToken,
                        path: previewDoc.filePath,
                        revealInFolder: true,
                      }).catch((err) => setErrorMsg(normalizeAppError(err).message))
                    }
                    data-testid="doc-reveal-folder-btn"
                  >
                    <FolderOpen size={11} />
                    <span>Folder</span>
                  </button>
                </div>
              </div>

              <div
                className="mono"
                style={{
                  fontSize: 11,
                  color: 'var(--text-secondary)',
                  wordBreak: 'break-all',
                  overflowWrap: 'anywhere',
                }}
              >
                Output Path: {previewDoc.filePath}
              </div>

              {/* FR-4.3 & Visual Audit Fix #3: Report disclaimer & source hashes ONLY on REPORT! */}
              {previewDoc.docType === 'REPORT' && previewDoc.disclaimerIncluded && (
                <div
                  className="callout callout-info"
                  style={{ flexDirection: 'column', gap: 6, minWidth: 0, maxWidth: '100%' }}
                  data-testid="report-mandatory-disclaimer-box"
                >
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontWeight: 700 }}>
                    <ShieldCheck
                      size={15}
                      color="var(--accent-evidence)"
                      style={{ flexShrink: 0 }}
                    />
                    <span>{MANDATORY_REPORT_DISCLAIMER}</span>
                  </div>
                  {previewDoc.sourceFileHashes.length > 0 && (
                    <div
                      style={{
                        fontSize: 11,
                        width: '100%',
                        wordBreak: 'break-all',
                        overflowWrap: 'anywhere',
                      }}
                      className="mono"
                    >
                      {previewDoc.sourceFileHashes.map((s) => (
                        <div key={s.evidenceFileId}>
                          {s.fileName}: {s.sha256Hash}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}

              <pre className="doc-preview-box" data-testid="doc-preview-text">
                {previewDoc.previewText}
              </pre>
            </div>
          )}
        </section>
      </div>

      <SaveTemplateModal
        open={saveModalOpen}
        sessionToken={sessionToken}
        onClose={() => setSaveModalOpen(false)}
        onSaved={(tpl) => {
          setTemplates((prev) => [tpl, ...prev]);
          handleSelectTemplate(tpl);
        }}
      />

      <MissingFieldsModal
        open={missingState.open}
        missingFields={missingState.fields}
        promptMessage={missingState.promptMessage}
        onClose={() => setMissingState({ open: false, fields: [], promptMessage: '' })}
        onSubmitFields={handleMissingFieldsSubmit}
      />
    </div>
  );
}
