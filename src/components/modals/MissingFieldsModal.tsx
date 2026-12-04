import { useEffect, useState, type FormEvent } from 'react';
import { AlertTriangle } from 'lucide-react';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

interface MissingFieldsModalProps {
  open: boolean;
  missingFields: string[];
  promptMessage: string;
  onClose: () => void;
  onSubmitFields: (values: Record<string, string>) => void;
}

export function MissingFieldsModal({
  open,
  missingFields,
  promptMessage,
  onClose,
  onSubmitFields,
}: MissingFieldsModalProps) {
  const { t } = useI18n();
  const [values, setValues] = useState<Record<string, string>>({});

  useEffect(() => {
    if (open) {
      const init: Record<string, string> = {};
      for (const field of missingFields) {
        init[field] = '';
      }
      setValues(init);
    }
  }, [open, missingFields]);

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    onSubmitFields(values);
  }

  return (
    <Modal
      open={open}
      title={t('missingFieldsTitle')}
      onClose={onClose}
      maxWidth={480}
      testId="missing-fields-modal"
    >
      <div className="callout callout-warn">
        <AlertTriangle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
        <span>{promptMessage}</span>
      </div>

      <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        {missingFields.map((field) => (
          <div key={field} className="field-group">
            <label htmlFor={`missing-${field}`} className="field-label mono">
              {field} *
            </label>
            <input
              id={`missing-${field}`}
              className="input"
              value={values[field] ?? ''}
              onChange={(e) => setValues((prev) => ({ ...prev, [field]: e.target.value }))}
              required
              data-testid={`missing-field-input-${field}`}
            />
          </div>
        ))}

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onClose}>
            {t('cancelBtn')}
          </button>
          <button type="submit" className="btn btn-primary" data-testid="missing-fields-submit">
            {t('missingFieldsSubmit')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
