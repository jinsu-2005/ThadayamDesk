import { useMemo, useState, type FormEvent } from 'react';
import { AlertCircle } from 'lucide-react';
import type { DocumentCategory, DocumentTemplateItem } from '@contracts/documents';
import type { AppError } from '@contracts/errors';
import type { SupportedLanguage } from '@contracts/llm';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

interface SaveTemplateModalProps {
  open: boolean;
  sessionToken: string;
  onClose: () => void;
  onSaved: (template: DocumentTemplateItem) => void;
}

export function SaveTemplateModal({
  open,
  sessionToken,
  onClose,
  onSaved,
}: SaveTemplateModalProps) {
  const { lang, t } = useI18n();
  const [name, setName] = useState('');
  const [category, setCategory] = useState<DocumentCategory>('LETTER');
  const [targetOrg, setTargetOrg] = useState('');
  const [language, setLanguage] = useState<SupportedLanguage>('en');
  const [templateBody, setTemplateBody] = useState(
    'OFFICE OF THE INSPECTOR OF POLICE, {{police_station}}\nCrime No.: {{crime_number}}\n\nTo: {{recipient_name}}\nSubject: Requisition for {{target_phone}}\n\nInvestigating Officer: {{io_name}}',
  );
  const [error, setError] = useState<AppError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const detectedPlaceholders = useMemo(() => {
    const found = new Set<string>();
    const rx = /\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g;
    let m: RegExpExecArray | null = rx.exec(templateBody);
    while (m !== null) {
      found.add(m[1]);
      m = rx.exec(templateBody);
    }
    return Array.from(found);
  }, [templateBody]);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const saved = await invokeIpc('doc_save_template', {
        sessionToken,
        input: {
          name: name.trim(),
          category,
          targetOrg: targetOrg.trim() || null,
          language,
          templateBody,
        },
      });
      setName('');
      setTargetOrg('');
      onSaved(saved);
      onClose();
    } catch (err) {
      setError(normalizeAppError(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <Modal
      open={open}
      title={t('saveTemplateTitle')}
      onClose={onClose}
      maxWidth={600}
      testId="save-template-modal"
    >
      {error && (
        <div className="callout callout-error" role="alert">
          <AlertCircle size={16} style={{ flexShrink: 0 }} />
          <span>{lang === 'ta' && error.messageTa ? error.messageTa : error.message}</span>
        </div>
      )}

      <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div className="field-group">
          <label htmlFor="tpl-name" className="field-label">
            {t('templateNameLabel')} *
          </label>
          <input
            id="tpl-name"
            className="input"
            value={name}
            onChange={(e) => setName(e.target.value)}
            required
            data-testid="save-template-name"
          />
        </div>

        <div className="grid-2">
          <div className="field-group">
            <label htmlFor="tpl-category" className="field-label">
              {t('docCategoryLabel')}
            </label>
            <select
              id="tpl-category"
              className="select"
              value={category}
              onChange={(e) => setCategory(e.target.value as DocumentCategory)}
              data-testid="save-template-category"
            >
              <option value="REPORT">REPORT (DOCX + PDF)</option>
              <option value="LETTER">LETTER / NOTICE (DOCX + PDF)</option>
              <option value="EMAIL_DRAFT">EMAIL_DRAFT (TXT Only)</option>
            </select>
          </div>

          <div className="field-group">
            <label htmlFor="tpl-lang" className="field-label">
              {t('templateLangLabel')}
            </label>
            <select
              id="tpl-lang"
              className="select"
              value={language}
              onChange={(e) => setLanguage(e.target.value as SupportedLanguage)}
            >
              <option value="en">English (en)</option>
              <option value="ta">தமிழ் (ta)</option>
              <option value="ta-en">Bilingual (ta-en)</option>
            </select>
          </div>
        </div>

        <div className="field-group">
          <label htmlFor="tpl-org" className="field-label">
            {t('templateOrgLabel')}
          </label>
          <input
            id="tpl-org"
            className="input"
            placeholder="e.g. Jio Nodal Officer / SBI Fraud Desk"
            value={targetOrg}
            onChange={(e) => setTargetOrg(e.target.value)}
          />
        </div>

        <div className="field-group">
          <label htmlFor="tpl-body" className="field-label">
            {t('templateBodyLabel')} *
          </label>
          <textarea
            id="tpl-body"
            className="textarea mono"
            style={{ minHeight: 140 }}
            value={templateBody}
            onChange={(e) => setTemplateBody(e.target.value)}
            required
            data-testid="save-template-body"
          />
        </div>

        {detectedPlaceholders.length > 0 && (
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, alignItems: 'center' }}>
            <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>Placeholders:</span>
            {detectedPlaceholders.map((p) => (
              <span key={p} className="pill pill-evidence mono">
                {`{{${p}}}`}
              </span>
            ))}
          </div>
        )}

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onClose}>
            {t('cancelBtn')}
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={submitting}
            data-testid="save-template-submit"
          >
            {t('saveTemplateSubmit')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
