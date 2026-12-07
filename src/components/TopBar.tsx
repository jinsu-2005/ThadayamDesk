import { useEffect, useRef, useState } from 'react';
import {
  Check,
  Languages,
  Lock,
  LogOut,
  Monitor,
  Moon,
  PanelLeft,
  PanelRight,
  Sun,
} from 'lucide-react';
import { useI18n } from '@/i18n/useI18n';
import { useTheme } from '@/theme/useTheme';
import {
  closeAppWindow,
  minimizeAppWindow,
  subscribeAppWindowMaximized,
  toggleMaximizeAppWindow,
} from '@/utils/windowControls';
import { BrandShieldLogo } from './BrandShieldLogo';

export interface DesktopMenuItem {
  id: string;
  label?: string;
  shortcut?: string;
  checked?: boolean;
  disabled?: boolean;
  separator?: boolean;
  onSelect?: () => void;
}

export interface DesktopMenuGroup {
  id: string;
  label: string;
  items: DesktopMenuItem[];
}

interface TopBarProps {
  contextTitle?: string;
  minimal?: boolean;
  menus?: DesktopMenuGroup[];
  showSidebarToggle?: boolean;
  sidebarOpen?: boolean;
  onToggleSidebar?: () => void;
  showInspectorToggle?: boolean;
  inspectorOpen?: boolean;
  onToggleInspector?: () => void;
  onLock?: () => void;
  onLogout?: () => void;
}

export function TopBar({
  contextTitle,
  minimal = false,
  menus = [],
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
  const [openMenuId, setOpenMenuId] = useState<string | null>(null);
  const [isMaximized, setIsMaximized] = useState(false);
  const menubarRef = useRef<HTMLDivElement | null>(null);

  const ThemeIcon = mode === 'system' ? Monitor : mode === 'light' ? Sun : Moon;
  const themeLabel =
    mode === 'system' ? t('themeSystem') : mode === 'light' ? t('themeLight') : t('themeDark');

  useEffect(() => {
    return subscribeAppWindowMaximized(setIsMaximized);
  }, []);

  useEffect(() => {
    if (!openMenuId) return undefined;
    const onPointerDown = (e: MouseEvent) => {
      if (menubarRef.current && !menubarRef.current.contains(e.target as Node)) {
        setOpenMenuId(null);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setOpenMenuId(null);
      } else if (e.key === 'ArrowRight' && menus.length > 0) {
        const idx = menus.findIndex((m) => m.id === openMenuId);
        if (idx >= 0) setOpenMenuId(menus[(idx + 1) % menus.length].id);
      } else if (e.key === 'ArrowLeft' && menus.length > 0) {
        const idx = menus.findIndex((m) => m.id === openMenuId);
        if (idx >= 0) setOpenMenuId(menus[(idx - 1 + menus.length) % menus.length].id);
      }
    };
    window.addEventListener('mousedown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('mousedown', onPointerDown);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [openMenuId, menus]);

  async function handleToggleMaximize() {
    const next = await toggleMaximizeAppWindow();
    setIsMaximized(next);
  }

  return (
    <header className="topbar" data-testid="topbar">
      {/* Left: App Icon + Classic Desktop Menus */}
      <div className="topbar-left" ref={menubarRef}>
        <div className="brand-lockup" data-tauri-drag-region>
          <BrandShieldLogo size={15} />
          {minimal && <span>{t('appName')}</span>}
        </div>

        {!minimal && menus.length > 0 && (
          <nav className="desktop-menubar" role="menubar" aria-label="Application menu">
            {menus.map((group) => {
              const isOpen = openMenuId === group.id;
              return (
                <div key={group.id} className="menu-group">
                  <button
                    type="button"
                    role="menuitem"
                    aria-haspopup="menu"
                    aria-expanded={isOpen}
                    className={`menu-trigger ${isOpen ? 'open' : ''}`}
                    onClick={() => setOpenMenuId(isOpen ? null : group.id)}
                    onMouseEnter={() => {
                      if (openMenuId !== null) setOpenMenuId(group.id);
                    }}
                    data-testid={`menu-${group.id}`}
                  >
                    {group.label}
                  </button>

                  {isOpen && (
                    <div
                      className="menu-dropdown"
                      role="menu"
                      aria-label={group.label}
                      data-testid={`menu-dropdown-${group.id}`}
                    >
                      {group.items.map((item) =>
                        item.separator ? (
                          <div key={item.id} className="menu-separator" role="separator" />
                        ) : (
                          <button
                            key={item.id}
                            type="button"
                            role="menuitem"
                            className="menu-item"
                            disabled={item.disabled}
                            onClick={() => {
                              setOpenMenuId(null);
                              item.onSelect?.();
                            }}
                            data-testid={`menu-item-${item.id}`}
                          >
                            <span className="menu-item-check">
                              {item.checked ? <Check size={11} /> : null}
                            </span>
                            <span className="menu-item-label">{item.label}</span>
                            {item.shortcut && (
                              <span className="menu-item-shortcut mono">{item.shortcut}</span>
                            )}
                          </button>
                        ),
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </nav>
        )}
      </div>

      {/* Center: Draggable Title Region (double-click to maximize/restore) */}
      <div
        className="topbar-drag-center"
        data-tauri-drag-region
        onDoubleClick={() => void handleToggleMaximize()}
      >
        {contextTitle && (
          <span
            className="topbar-context mono"
            data-tauri-drag-region
            data-testid="topbar-context-title"
            title={contextTitle}
          >
            {contextTitle}
          </span>
        )}
      </div>

      {/* Right: Compact Utility Icons + Native Windows Caption Controls */}
      <div className="topbar-right">
        {!minimal && (
          <div className="topbar-utilities">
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
                <PanelLeft size={13} />
              </button>
            )}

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
                <PanelRight size={13} />
              </button>
            )}

            <span className="topbar-divider" />

            <button
              type="button"
              className="tool-btn"
              onClick={toggleLang}
              data-testid="lang-toggle-btn"
              aria-label="Toggle English and Tamil language"
              title={lang === 'en' ? 'Switch to தமிழ்' : 'Switch to English'}
            >
              <Languages size={13} />
              <span>{lang === 'en' ? 'EN' : 'த'}</span>
            </button>

            <button
              type="button"
              className="tool-btn"
              onClick={cycleMode}
              data-testid="theme-toggle-btn"
              aria-label={`Theme mode: ${themeLabel}`}
              title={`Theme: ${themeLabel}`}
            >
              <ThemeIcon size={13} />
            </button>

            {onLock && (
              <button
                type="button"
                className="tool-btn"
                onClick={onLock}
                data-testid="lock-btn"
                aria-label={t('lockBtn')}
                title={`${t('lockBtn')} (Ctrl+L)`}
              >
                <Lock size={13} />
              </button>
            )}

            {onLogout && (
              <button
                type="button"
                className="tool-btn"
                onClick={onLogout}
                data-testid="signout-btn"
                aria-label={t('signOutBtn')}
                title={t('signOutBtn')}
              >
                <LogOut size={13} />
              </button>
            )}
          </div>
        )}

        <div className="win-controls" aria-label="Window controls">
          <button
            type="button"
            className="win-btn"
            onClick={() => void minimizeAppWindow()}
            aria-label={t('windowMinimize')}
            title={t('windowMinimize')}
            data-testid="window-minimize-btn"
          >
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
              <path d="M1 5h8v1H1z" fill="currentColor" />
            </svg>
          </button>

          <button
            type="button"
            className="win-btn"
            onClick={() => void handleToggleMaximize()}
            aria-label={isMaximized ? t('windowRestore') : t('windowMaximize')}
            title={isMaximized ? t('windowRestore') : t('windowMaximize')}
            data-testid="window-maximize-btn"
          >
            {isMaximized ? (
              <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
                <path
                  d="M2.5 1h6.5v6.5h-1.5V2.5h-5V1zM1 3h6.5v6.5H1V3zm1 1v4.5h4.5V4H2z"
                  fill="currentColor"
                />
              </svg>
            ) : (
              <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
                <path d="M1 1h8v8H1V1zm1 1v6h6V2H2z" fill="currentColor" />
              </svg>
            )}
          </button>

          <button
            type="button"
            className="win-btn win-btn-close"
            onClick={() => void closeAppWindow()}
            aria-label={t('windowClose')}
            title={t('windowClose')}
            data-testid="window-close-btn"
          >
            <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
              <path
                d="M1.4 0.7L5 4.3L8.6 0.7L9.3 1.4L5.7 5L9.3 8.6L8.6 9.3L5 5.7L1.4 9.3L0.7 8.6L4.3 5L0.7 1.4Z"
                fill="currentColor"
              />
            </svg>
          </button>
        </div>
      </div>
    </header>
  );
}
