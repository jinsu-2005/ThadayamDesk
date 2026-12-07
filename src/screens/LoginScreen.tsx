import { useState, type FormEvent } from 'react';
import { AlertCircle, Languages, Monitor, Moon, Sun } from 'lucide-react';
import type { AppError } from '@contracts/errors';
import type { SessionInfo } from '@contracts/rbac';
import { invokeIpc, isTauriRuntime, normalizeAppError } from '@/api/client';
import { BrandShieldLogo } from '@/components/BrandShieldLogo';
import { TopBar } from '@/components/TopBar';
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
      <TopBar minimal />
      <main className="login-main">
        <section className="login-card">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <BrandShieldLogo size={32} />
            <div>
              <h1 style={{ margin: 0, fontSize: 16, fontWeight: 700, lineHeight: 1.25 }}>
                {t('appName')}
              </h1>
              <div style={{ fontSize: 11, color: 'var(--text-secondary)' }}>{t('orgName')}</div>
            </div>
          </div>

          {error && (
            <div className="callout callout-error" role="alert" data-testid="login-error">
              <AlertCircle size={15} style={{ flexShrink: 0, marginTop: 1 }} />
              <span>{lang === 'ta' && error.messageTa ? error.messageTa : error.message}</span>
            </div>
          )}

          <form
            onSubmit={handleSubmit}
            style={{ display: 'flex', flexDirection: 'column', gap: 10 }}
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
                autoFocus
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
              style={{ marginTop: 4, padding: '7px 12px' }}
            >
              <span>{submitting ? t('signingInBtn') : t('signInBtn')}</span>
            </button>
          </form>

          {!isTauriRuntime() && (
            <div
              style={{
                padding: '7px 9px',
                borderRadius: 4,
                background: 'var(--bg-subtle)',
                border: '1px solid var(--border-subtle)',
                display: 'flex',
                flexDirection: 'column',
                gap: 2,
                fontSize: 11,
                color: 'var(--text-secondary)',
              }}
              data-testid="preview-credentials-box"
            >
              <span className="mono">{t('previewIoHint')}</span>
              <span className="mono">{t('previewAdminHint')}</span>
            </div>
          )}

          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              paddingTop: 8,
              borderTop: '1px solid var(--border-subtle)',
              fontSize: 11,
              color: 'var(--text-muted)',
            }}
          >
            <span className="status-item mono">
              <span className="dot-live" />
              <span>{t('offlineBadge')}</span>
            </span>
            <div style={{ display: 'flex', alignItems: 'center', gap: 2 }}>
              <button
                type="button"
                className="tool-btn"
                onClick={toggleLang}
                data-testid="login-lang-toggle"
              >
                <Languages size={13} />
                <span>{lang === 'en' ? 'EN / தமிழ்' : 'தமிழ் / EN'}</span>
              </button>
              <button
                type="button"
                className="tool-btn"
                onClick={cycleMode}
                data-testid="login-theme-toggle"
              >
                <ThemeIcon size={13} />
                <span>{themeLabel}</span>
              </button>
            </div>
          </div>
        </section>
      </main>
    </div>
  );
}
