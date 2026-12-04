import { useState, type FormEvent } from 'react';
import { AlertCircle } from 'lucide-react';
import type { CaseSummary } from '@contracts/cases';
import type { AppError } from '@contracts/errors';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

interface CreateCaseModalProps {
  open: boolean;
  sessionToken: string;
  onClose: () => void;
  onCreated: (created: CaseSummary) => void;
}

export function CreateCaseModal({ open, sessionToken, onClose, onCreated }: CreateCaseModalProps) {
  const { lang, t } = useI18n();
  const [crimeNumber, setCrimeNumber] = useState('');
  const [incidentDate, setIncidentDate] = useState('2026-10-12');
  const [policeStation, setPoliceStation] = useState('');
  const [district, setDistrict] = useState('');
  const [description, setDescription] = useState('');
  const [error, setError] = useState<AppError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const created = await invokeIpc('case_create', {
        sessionToken,
        input: {
          crimeNumber: crimeNumber.trim(),
          incidentDate,
          policeStation: policeStation.trim(),
          district: district.trim(),
          description: description.trim(),
        },
      });
      setCrimeNumber('');
      setPoliceStation('');
      setDistrict('');
      setDescription('');
      onCreated(created);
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
      title={t('createCaseTitle')}
      onClose={onClose}
      maxWidth={520}
      testId="create-case-modal"
    >
      {error && (
        <div className="callout callout-error" role="alert">
          <AlertCircle size={16} style={{ flexShrink: 0 }} />
          <span>{lang === 'ta' && error.messageTa ? error.messageTa : error.message}</span>
        </div>
      )}

      <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div className="grid-2">
          <div className="field-group">
            <label htmlFor="case-crime-no" className="field-label">
              {t('crimeNumberLabel')} *
            </label>
            <input
              id="case-crime-no"
              className="input mono"
              placeholder="Cr.No. 62/2026"
              value={crimeNumber}
              onChange={(e) => setCrimeNumber(e.target.value)}
              required
              data-testid="create-case-crime-number"
            />
          </div>

          <div className="field-group">
            <label htmlFor="case-incident-date" className="field-label">
              {t('incidentDateLabel')} *
            </label>
            <input
              id="case-incident-date"
              type="date"
              className="input mono"
              value={incidentDate}
              onChange={(e) => setIncidentDate(e.target.value)}
              required
              data-testid="create-case-date"
            />
          </div>
        </div>

        <div className="grid-2">
          <div className="field-group">
            <label htmlFor="case-station" className="field-label">
              {t('policeStationLabel')} *
            </label>
            <input
              id="case-station"
              className="input"
              placeholder="Madurai Cyber Crime PS"
              value={policeStation}
              onChange={(e) => setPoliceStation(e.target.value)}
              required
              data-testid="create-case-station"
            />
          </div>

          <div className="field-group">
            <label htmlFor="case-district" className="field-label">
              {t('districtLabel')} *
            </label>
            <input
              id="case-district"
              className="input"
              placeholder="Madurai"
              value={district}
              onChange={(e) => setDistrict(e.target.value)}
              required
              data-testid="create-case-district"
            />
          </div>
        </div>

        <div className="field-group">
          <label htmlFor="case-desc" className="field-label">
            {t('descriptionLabel')} *
          </label>
          <textarea
            id="case-desc"
            className="textarea"
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            required
            data-testid="create-case-description"
          />
        </div>

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onClose}>
            {t('cancelBtn')}
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={submitting}
            data-testid="create-case-submit"
          >
            {t('createCaseSubmit')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
