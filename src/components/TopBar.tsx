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
  contextTitle,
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
            className={`tool-btn ${sidebarOpen ? 'active' : ''}`}
            onClick={onToggleSidebar}
            aria-label={t('toggleSidebar')}
            aria-pressed={sidebarOpen}
            title={t('toggleSidebar')}
            data-testid="toggle-sidebar-btn"
          >
            <PanelLeft size={15} />
          </button>
        )}

        <div className="brand-lockup">
          <BrandShieldLogo size={18} />
          <span>{t('appName')}</span>
        </div>

        <span className="topbar-divider" />

        <span
          className="topbar-context mono"
          data-testid="topbar-context-title"
          title={contextTitle}
        >
          {contextTitle}
        </span>
      </div>

      <div className="topbar-right">
        <button
          type="button"
          className="tool-btn"
          onClick={toggleLang}
          data-testid="lang-toggle-btn"
          aria-label="Toggle English and Tamil language"
        >
          <Languages size={14} />
          <span>{lang === 'en' ? 'EN / தமிழ்' : 'தமிழ் / EN'}</span>
        </button>

        <button
          type="button"
          className="tool-btn"
          onClick={cycleMode}
          data-testid="theme-toggle-btn"
          aria-label={`Theme mode: ${themeLabel}`}
          title={`Theme: ${themeLabel}`}
        >
          <ThemeIcon size={14} />
          <span>{themeLabel}</span>
        </button>

        {showInspectorToggle && onToggleInspector && (
          <button
            type="button"
            className={`tool-btn ${inspectorOpen ? 'active' : ''}`}
            onClick={onToggleInspector}
            aria-label={t('toggleInspector')}
            aria-pressed={inspectorOpen}
            title={t('toggleInspector')}
            data-testid="toggle-inspector-btn"
          >
            <PanelRight size={15} />
          </button>
        )}

        <span className="topbar-divider" />

        <button
          type="button"
          className="tool-btn"
          onClick={onLock}
          data-testid="lock-btn"
          title="Lock (Ctrl+L)"
        >
          <Lock size={14} />
          <span>{t('lockBtn')}</span>
        </button>

        <button
          type="button"
          className="tool-btn"
          onClick={onLogout}
          data-testid="signout-btn"
          title={t('signOutBtn')}
        >
          <LogOut size={14} />
          <span>{t('signOutBtn')}</span>
        </button>
      </div>
    </header>
  );
}
