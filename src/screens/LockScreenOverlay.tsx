import { useState, type FormEvent } from 'react';
import { AlertCircle, Lock, LogOut, Unlock } from 'lucide-react';
import type { AppError } from '@contracts/errors';
import type { SessionInfo } from '@contracts/rbac';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { useI18n } from '@/i18n/useI18n';

interface LockScreenOverlayProps {
  session: SessionInfo;
  onUnlockSuccess: (session: SessionInfo) => void;
  onSignOut: () => void;
}

export function LockScreenOverlay({ session, onUnlockSuccess, onSignOut }: LockScreenOverlayProps) {
  const { lang, t } = useI18n();
  const [password, setPassword] = useState('');
  const [error, setError] = useState<AppError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  async function handleUnlock(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const unlocked = await invokeIpc('auth_unlock_session', {
        sessionToken: session.sessionToken,
        password,
      });
      setPassword('');
      onUnlockSuccess(unlocked);
    } catch (err) {
      setError(normalizeAppError(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div
      className="lock-overlay"
      role="dialog"
      aria-modal="true"
      aria-label={t('lockHeading')}
      data-testid="lock-screen-overlay"
    >
      <div className="lock-card">
        <div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 7 }}>
            <Lock size={15} color="var(--accent-primary)" />
            <h1 style={{ margin: 0, fontSize: 15, fontWeight: 700 }}>{t('lockHeading')}</h1>
          </div>
          <p style={{ margin: '3px 0 0', fontSize: 12, color: 'var(--text-secondary)' }}>
            {t('lockSubheading')}
          </p>
        </div>

        <div
          style={{
            padding: '8px 10px',
            borderRadius: 4,
            background: 'var(--bg-subtle)',
            border: '1px solid var(--border-subtle)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: 8,
          }}
        >
          <div style={{ minWidth: 0 }}>
            <div style={{ fontWeight: 600, fontSize: 13 }}>
              {session.user.fullName}{' '}
              <span className="mono" style={{ fontWeight: 400, color: 'var(--text-secondary)' }}>
                ({session.user.username})
              </span>
            </div>
          </div>
          <span
            className={`pill ${session.user.role === 'IO' ? 'pill-role-io' : 'pill-role-admin'} mono`}
          >
            {session.user.role}
          </span>
        </div>

        {error && (
          <div className="callout callout-error" role="alert" data-testid="lock-error">
            <AlertCircle size={15} style={{ flexShrink: 0, marginTop: 1 }} />
            <span>{lang === 'ta' && error.messageTa ? error.messageTa : error.message}</span>
          </div>
        )}

        <form onSubmit={handleUnlock} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className="field-group">
            <label htmlFor="unlock-password" className="field-label">
              {t('passwordLabel')}
            </label>
            <input
              id="unlock-password"
              type="password"
              className="input"
              placeholder={t('lockPasswordPlaceholder')}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              required
              autoFocus
              data-testid="unlock-password-input"
            />
          </div>

          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
              paddingTop: 2,
            }}
          >
            <button
              type="button"
              className="btn btn-ghost"
              onClick={onSignOut}
              data-testid="lock-signout-btn"
            >
              <LogOut size={13} />
              <span>{t('signOutBtn')}</span>
            </button>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={submitting}
              data-testid="unlock-submit-btn"
            >
              <Unlock size={13} />
              <span>{submitting ? t('lockUnlockingBtn') : t('lockUnlockBtn')}</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
