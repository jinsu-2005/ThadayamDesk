import { Languages, Lock, LogOut, Monitor, Moon, PanelLeft, PanelRight, Sun } from 'lucide-react';
import type { SessionInfo } from '@contracts/rbac';
import { useI18n } from '@/i18n/useI18n';
import { useTheme } from '@/theme/useTheme';
import { BrandShieldLogo } from './BrandShieldLogo';

interface TopBarProps {
  session: SessionInfo;
  contextTitle: string;
  activeModelLabel: string;
  showSidebarToggle?: boolean;
  sidebarOpen?: boolean;
  onToggleSidebar?: () => void;
  showInspectorToggle?: boolean;
  inspectorOpen?: boolean;
  onToggleInspector?: () => void;
  onLock: () => void;
  onLogout: () => void;
}

export function TopBar({
  session,
  contextTitle,
  activeModelLabel,
  showSidebarToggle,
  sidebarOpen,
  onToggleSidebar,
  showInspectorToggle,
  inspectorOpen,
  onToggleInspector,
  onLock,
  onLogout,
}: TopBarProps) {
  const { lang, toggleLang, t } = useI18n();
  const { mode, cycleMode } = useTheme();

  const ThemeIcon = mode === 'system' ? Monitor : mode === 'light' ? Sun : Moon;
  const themeLabel =
    mode === 'system' ? t('themeSystem') : mode === 'light' ? t('themeLight') : t('themeDark');

  return (
    <header className="topbar" data-testid="topbar">
      <div className="topbar-left">
        {showSidebarToggle && onToggleSidebar && (
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            onClick={onToggleSidebar}
            aria-label={t('toggleSidebar')}
            aria-pressed={sidebarOpen}
            title={t('toggleSidebar')}
            data-testid="toggle-sidebar-btn"
          >
            <PanelLeft size={16} />
          </button>
        )}

        <div className="brand-lockup">
          <BrandShieldLogo size={22} />
          <span>{t('appName')}</span>
        </div>

        <span className="topbar-divider" />

        <span className="topbar-context" data-testid="topbar-context-title" title={contextTitle}>
          {contextTitle}
        </span>
      </div>

      <div className="topbar-right">
        <span className="pill pill-offline mono" data-testid="offline-badge">
          <span className="dot-live" />
          {t('offlineBadge')}
        </span>

        <span
          className={`pill ${session.user.role === 'IO' ? 'pill-role-io' : 'pill-role-admin'}`}
          data-testid="role-badge"
          title={`${session.user.fullName} (${session.user.username})`}
        >
          {session.user.role === 'IO' ? t('roleIo') : t('roleAdmin')}
        </span>

        <span className="pill pill-model mono" data-testid="model-badge" title="Active Local Model">
          {activeModelLabel}
        </span>

        <button
          type="button"
          className="btn btn-sm"
          onClick={toggleLang}
          data-testid="lang-toggle-btn"
          aria-label="Toggle English and Tamil language"
        >
          <Languages size={14} />
          <span>{lang === 'en' ? 'EN / தமிழ்' : 'தமிழ் / EN'}</span>
        </button>

        <button
          type="button"
          className="btn btn-sm"
          onClick={cycleMode}
          data-testid="theme-toggle-btn"
          aria-label={`Theme mode: ${themeLabel}`}
        >
          <ThemeIcon size={14} />
          <span>{themeLabel}</span>
        </button>

        {showInspectorToggle && onToggleInspector && (
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            onClick={onToggleInspector}
            aria-label={t('toggleInspector')}
            aria-pressed={inspectorOpen}
            title={t('toggleInspector')}
            data-testid="toggle-inspector-btn"
          >
            <PanelRight size={16} />
          </button>
        )}

        <button
          type="button"
          className="btn btn-sm"
          onClick={onLock}
          data-testid="lock-btn"
          title="Ctrl+L"
        >
          <Lock size={14} />
          <span>{t('lockBtn')}</span>
        </button>

        <button
          type="button"
          className="btn btn-sm btn-ghost"
          onClick={onLogout}
          data-testid="signout-btn"
        >
          <LogOut size={14} />
          <span>{t('signOutBtn')}</span>
        </button>
      </div>
    </header>
  );
}
