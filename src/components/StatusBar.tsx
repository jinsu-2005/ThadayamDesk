import type { SessionInfo } from '@contracts/rbac';
import { useI18n } from '@/i18n/useI18n';

interface StatusBarProps {
  session: SessionInfo;
  activeModelLabel: string;
}

export function StatusBar({ session, activeModelLabel }: StatusBarProps) {
  const { t } = useI18n();

  return (
    <footer className="statusbar" data-testid="statusbar">
      <div className="statusbar-group">
        <span className="status-item mono" data-testid="offline-badge">
          <span className="dot-live" />
          <span>{t('offlineBadge')}</span>
        </span>
        <span className="status-sep" />
        <span className="status-item mono" data-testid="role-badge">
          {session.user.role === 'IO' ? t('roleIo') : t('roleAdmin')} · {session.user.username}
        </span>
      </div>

      <div className="statusbar-group">
        <span className="status-item mono" data-testid="model-badge" title="Active Local Model">
          {activeModelLabel}
        </span>
        <span className="status-sep" />
        <span className="status-item mono status-shortcuts">Ctrl+B · Ctrl+I · Ctrl+L</span>
      </div>
    </footer>
  );
}
