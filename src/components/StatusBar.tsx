import type { SessionInfo } from '@contracts/rbac';
import { useI18n } from '@/i18n/useI18n';

interface StatusBarProps {
  session: SessionInfo;
  activeModelLabel: string;
  isOfflineMode?: boolean;
  onOpenAiSettings?: () => void;
}

export function StatusBar({
  session,
  activeModelLabel,
  isOfflineMode = true,
  onOpenAiSettings,
}: StatusBarProps) {
  const { t } = useI18n();

  return (
    <footer className="statusbar" data-testid="statusbar">
      <div className="statusbar-group">
        <span
          className={`status-item mono ${isOfflineMode ? '' : 'status-cloud'}`}
          data-testid="offline-badge"
        >
          <span className={isOfflineMode ? 'dot-live' : 'dot-cloud'} />
          <span>{isOfflineMode ? t('offlineBadge') : t('cloudApiBadge')}</span>
        </span>
        <span className="status-sep" />
        <span className="status-item mono" data-testid="role-badge">
          {session.user.role === 'IO' ? t('roleIo') : t('roleAdmin')} · {session.user.username}
        </span>
      </div>

      <div className="statusbar-group">
        {onOpenAiSettings ? (
          <button
            type="button"
            className="status-btn mono"
            data-testid="model-badge"
            title={t('aiSettingsTitle')}
            onClick={onOpenAiSettings}
          >
            {activeModelLabel}
          </button>
        ) : (
          <span className="status-item mono" data-testid="model-badge" title="Active AI Model">
            {activeModelLabel}
          </span>
        )}
        <span className="status-sep" />
        <span className="status-item mono status-shortcuts">Ctrl+B · Ctrl+I · Ctrl+L</span>
      </div>
    </footer>
  );
}
