import { useState, type FormEvent } from 'react';
import { AlertCircle, Languages, Monitor, Moon, ShieldCheck, Sun } from 'lucide-react';
import type { AppError } from '@contracts/errors';
import type { SessionInfo } from '@contracts/rbac';
import { invokeIpc, isTauriRuntime, normalizeAppError } from '@/api/client';
import { BrandShieldLogo } from '@/components/BrandShieldLogo';
import { useI18n } from '@/i18n/useI18n';
import { useTheme } from '@/theme/useTheme';

interface LoginScreenProps {
  onLoginSuccess: (session: SessionInfo) => void;
}

export function LoginScreen({ onLoginSuccess }: LoginScreenProps) {
  const { lang, toggleLang, t } = useI18n();
  const { mode, cycleMode } = useTheme();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<AppError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const ThemeIcon = mode === 'system' ? Monitor : mode === 'light' ? Sun : Moon;
  const themeLabel =
    mode === 'system' ? t('themeSystem') : mode === 'light' ? t('themeLight') : t('themeDark');

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSubmitting(true);
    try {
      const session = await invokeIpc('auth_login', {
        username: username.trim(),
        password,
      });
      onLoginSuccess(session);
    } catch (err) {
      setError(normalizeAppError(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="login-page" data-testid="login-screen">
      <header className="topbar">
        <div className="topbar-left">
          <div className="brand-lockup">
            <BrandShieldLogo size={22} />
            <span>{t('appName')}</span>
          </div>
          <span className="topbar-divider" />
          <span className="topbar-context">{t('orgName')}</span>
        </div>

        <div className="topbar-right">
          <span className="pill pill-offline mono">
            <span className="dot-live" />
            {t('offlineBadge')}
          </span>
          <button
            type="button"
            className="btn btn-sm"
            onClick={toggleLang}
            data-testid="login-lang-toggle"
          >
            <Languages size={14} />
            <span>{lang === 'en' ? 'EN / தமிழ்' : 'தமிழ் / EN'}</span>
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={cycleMode}
            data-testid="login-theme-toggle"
          >
            <ThemeIcon size={14} />
            <span>{themeLabel}</span>
          </button>
        </div>
      </header>

      <main className="login-main">
        <section className="login-card">
          <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
            <BrandShieldLogo size={38} />
            <div>
              <h1 style={{ margin: 0, fontSize: 18, fontWeight: 700 }}>{t('appName')}</h1>
              <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{t('orgName')}</div>
            </div>
          </div>

          <div>
            <h2 style={{ margin: '0 0 4px', fontSize: 16, fontWeight: 700 }}>
              {t('loginHeading')}
            </h2>
            <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)' }}>
              {t('loginSubheading')}
            </p>
          </div>

          {error && (
            <div className="callout callout-error" role="alert" data-testid="login-error">
              <AlertCircle size={16} style={{ flexShrink: 0, marginTop: 2 }} />
              <span>{lang === 'ta' && error.messageTa ? error.messageTa : error.message}</span>
            </div>
          )}

          <form
            onSubmit={handleSubmit}
            style={{ display: 'flex', flexDirection: 'column', gap: 12 }}
          >
            <div className="field-group">
              <label htmlFor="login-username" className="field-label">
                {t('usernameLabel')}
              </label>
              <input
                id="login-username"
                name="username"
                type="text"
                autoComplete="username"
                className="input"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                required
                data-testid="login-username-input"
              />
            </div>

            <div className="field-group">
              <label htmlFor="login-password" className="field-label">
                {t('passwordLabel')}
              </label>
              <input
                id="login-password"
                name="password"
                type="password"
                autoComplete="current-password"
                className="input"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
                data-testid="login-password-input"
              />
            </div>

            <button
              type="submit"
              className="btn btn-primary"
              disabled={submitting}
              data-testid="login-submit-btn"
              style={{ marginTop: 4, padding: '9px 14px' }}
            >
              <ShieldCheck size={16} />
              <span>{submitting ? t('signingInBtn') : t('signInBtn')}</span>
            </button>
          </form>

          {!isTauriRuntime() && (
            <div
              className="callout callout-info"
              style={{ flexDirection: 'column', gap: 4, fontSize: 12 }}
              data-testid="preview-credentials-box"
            >
              <strong>{t('previewCredentialsTitle')}</strong>
              <span className="mono">{t('previewIoHint')}</span>
              <span className="mono">{t('previewAdminHint')}</span>
            </div>
          )}
        </section>
      </main>
    </div>
  );
}
