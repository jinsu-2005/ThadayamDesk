import { useState, type FormEvent } from 'react';
import { AlertCircle } from 'lucide-react';
import { VALIDATION_RULES, type AppError } from '@contracts/errors';
import type { UserAccount, UserRole } from '@contracts/rbac';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

interface CreateUserModalProps {
  open: boolean;
  sessionToken: string;
  onClose: () => void;
  onCreated: (user: UserAccount) => void;
}

export function CreateUserModal({ open, sessionToken, onClose, onCreated }: CreateUserModalProps) {
  const { lang, t } = useI18n();
  const [username, setUsername] = useState('');
  const [fullName, setFullName] = useState('');
  const [badgeNumber, setBadgeNumber] = useState('');
  const [role, setRole] = useState<UserRole>('IO');
  const [password, setPassword] = useState('');
  const [inactivityTimeoutMins, setInactivityTimeoutMins] = useState<number>(
    VALIDATION_RULES.defaultInactivityTimeoutMins,
  );
  const [error, setError] = useState<AppError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const created = await invokeIpc('admin_create_user', {
        sessionToken,
        username: username.trim(),
        fullName: fullName.trim(),
        badgeNumber: badgeNumber.trim() || undefined,
        role,
        password,
        inactivityTimeoutMins,
      });
      setUsername('');
      setFullName('');
      setBadgeNumber('');
      setPassword('');
      setRole('IO');
      setInactivityTimeoutMins(VALIDATION_RULES.defaultInactivityTimeoutMins);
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
      title={t('createUserTitle')}
      onClose={onClose}
      maxWidth={480}
      testId="create-user-modal"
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
            <label htmlFor="new-user-username" className="field-label">
              {t('usernameLabel')} *
            </label>
            <input
              id="new-user-username"
              className="input mono"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              minLength={VALIDATION_RULES.usernameMinLen}
              required
              data-testid="create-user-username"
            />
          </div>

          <div className="field-group">
            <label htmlFor="new-user-badge" className="field-label">
              {t('badgeNumberLabel')}
            </label>
            <input
              id="new-user-badge"
              className="input mono"
              placeholder="TN-CYB-4500"
              value={badgeNumber}
              onChange={(e) => setBadgeNumber(e.target.value)}
            />
          </div>
        </div>

        <div className="field-group">
          <label htmlFor="new-user-fullname" className="field-label">
            {t('fullNameLabel')} *
          </label>
          <input
            id="new-user-fullname"
            className="input"
            value={fullName}
            onChange={(e) => setFullName(e.target.value)}
            required
            data-testid="create-user-fullname"
          />
        </div>

        <div className="grid-2">
          <div className="field-group">
            <label htmlFor="new-user-role" className="field-label">
              {t('roleLabel')} *
            </label>
            {/* Strictly ONLY IO and ADMIN per FR-1.2 & Visual Audit #4 */}
            <select
              id="new-user-role"
              className="select"
              value={role}
              onChange={(e) => setRole(e.target.value as UserRole)}
              data-testid="create-user-role"
            >
              <option value="IO">IO — Investigating Officer</option>
              <option value="ADMIN">ADMIN — Administrator</option>
            </select>
          </div>

          <div className="field-group">
            <label htmlFor="new-user-timeout" className="field-label">
              {t('timeoutLabel')}
            </label>
            <input
              id="new-user-timeout"
              type="number"
              className="input mono"
              min={VALIDATION_RULES.minInactivityTimeoutMins}
              max={VALIDATION_RULES.maxInactivityTimeoutMins}
              value={inactivityTimeoutMins}
              onChange={(e) => setInactivityTimeoutMins(Number(e.target.value))}
            />
          </div>
        </div>

        <div className="field-group">
          <label htmlFor="new-user-password" className="field-label">
            {t('passwordLabel')} * (min {VALIDATION_RULES.passwordMinLen} chars)
          </label>
          <input
            id="new-user-password"
            type="password"
            className="input"
            minLength={VALIDATION_RULES.passwordMinLen}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
            data-testid="create-user-password"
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
            data-testid="create-user-submit"
          >
            {t('createUserSubmit')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
