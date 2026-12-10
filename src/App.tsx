import { useCallback, useEffect, useRef, useState } from 'react';
import type { LlmRuntimeConfigView } from '@contracts/llm';
import type { SessionInfo } from '@contracts/rbac';
import { invokeIpc } from '@/api/client';
import { mockBackend } from '@/api/mockBackend';
import { AiSettingsModal } from '@/components/modals/AiSettingsModal';
import { I18nProvider } from '@/i18n/I18nContext';
import { AdminConsole } from '@/screens/AdminConsole';
import { InvestigatorWorkspace } from '@/screens/InvestigatorWorkspace';
import { LockScreenOverlay } from '@/screens/LockScreenOverlay';
import { LoginScreen } from '@/screens/LoginScreen';
import { ThemeProvider } from '@/theme/ThemeContext';

function AppRoot() {
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [activeModelLabel, setActiveModelLabel] = useState('mock-deterministic v1.0.0');
  const [isOfflineMode, setIsOfflineMode] = useState(true);
  const [aiSettingsOpen, setAiSettingsOpen] = useState(false);
  const lastTouchRef = useRef<number>(0);

  const applyLlmConfigView = useCallback((cfg: LlmRuntimeConfigView) => {
    setActiveModelLabel(cfg.activeModelLabel);
    setIsOfflineMode(cfg.isOfflineMode);
  }, []);

  const refreshActiveModel = useCallback(
    async (token: string) => {
      try {
        const cfg = await invokeIpc('llm_get_config', { sessionToken: token });
        applyLlmConfigView(cfg);
        return;
      } catch {
        // Fallback to model_releases if llm_get_config unavailable
      }
      try {
        const models = await invokeIpc('admin_list_models', { sessionToken: token });
        const active = models.find((m) => m.isActive) ?? models[0];
        if (active) {
          setActiveModelLabel(`${active.modelName} ${active.version}`);
          setIsOfflineMode(active.provider !== 'GEMINI');
        }
      } catch {
        // Keep default label if model list unavailable
      }
    },
    [applyLlmConfigView],
  );

  useEffect(() => {
    if (session && !session.isLocked) {
      void refreshActiveModel(session.sessionToken);
    }
  }, [session, refreshActiveModel]);

  const handleLock = useCallback(async () => {
    if (!session || session.isLocked) return;
    try {
      await invokeIpc('auth_lock_session', { sessionToken: session.sessionToken });
      setSession((prev) => (prev ? { ...prev, isLocked: true } : null));
    } catch {
      setSession((prev) => (prev ? { ...prev, isLocked: true } : null));
    }
  }, [session]);

  const handleLogout = useCallback(async () => {
    if (session) {
      try {
        await invokeIpc('auth_logout', { sessionToken: session.sessionToken });
      } catch {
        // Proceed with local sign-out cleanly
      }
    }
    setSession(null);
  }, [session]);

  // Global Ctrl+L lock shortcut
  useEffect(() => {
    if (!session) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'l') {
        e.preventDefault();
        void handleLock();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [session, handleLock]);

  // Inactivity polling + instant deterministic mock clock sync (preserves mounted workspace!)
  useEffect(() => {
    if (!session || session.isLocked) return undefined;
    const token = session.sessionToken;

    const syncSessionLockState = async () => {
      try {
        const latest = await invokeIpc('auth_get_session', { sessionToken: token });
        if (latest.isLocked) {
          setSession(latest);
        }
      } catch {
        // If session expired/locked error is returned, reflect locked state
        setSession((prev) => (prev ? { ...prev, isLocked: true } : null));
      }
    };

    const unsubscribeClock = mockBackend.subscribeClock(() => {
      void syncSessionLockState();
    });

    const interval = window.setInterval(() => {
      void syncSessionLockState();
    }, 15_000);

    const handleUserActivity = () => {
      const now = Date.now();
      if (now - lastTouchRef.current < 30_000) return;
      lastTouchRef.current = now;
      void invokeIpc('auth_touch_activity', { sessionToken: token })
        .then((res) => {
          if (res.isLocked) {
            setSession((prev) => (prev ? { ...prev, isLocked: true } : null));
          }
        })
        .catch(() => {
          // Ignore background touch failure
        });
    };

    window.addEventListener('pointerdown', handleUserActivity);
    window.addEventListener('keydown', handleUserActivity);

    return () => {
      unsubscribeClock();
      window.clearInterval(interval);
      window.removeEventListener('pointerdown', handleUserActivity);
      window.removeEventListener('keydown', handleUserActivity);
    };
  }, [session]);

  if (!session) {
    return (
      <LoginScreen
        onLoginSuccess={(nextSession) => {
          lastTouchRef.current = Date.now();
          setSession(nextSession);
        }}
      />
    );
  }

  return (
    <>
      <div aria-hidden={session.isLocked || undefined} style={{ height: '100%', width: '100%' }}>
        {session.user.role === 'ADMIN' ? (
          <AdminConsole
            session={session}
            activeModelLabel={activeModelLabel}
            isOfflineMode={isOfflineMode}
            onOpenAiSettings={() => setAiSettingsOpen(true)}
            onModelUpdated={() => void refreshActiveModel(session.sessionToken)}
            onLock={() => void handleLock()}
            onLogout={() => void handleLogout()}
          />
        ) : (
          <InvestigatorWorkspace
            session={session}
            activeModelLabel={activeModelLabel}
            isOfflineMode={isOfflineMode}
            onOpenAiSettings={() => setAiSettingsOpen(true)}
            onLock={() => void handleLock()}
            onLogout={() => void handleLogout()}
          />
        )}
      </div>

      <AiSettingsModal
        open={aiSettingsOpen && !session.isLocked}
        sessionToken={session.sessionToken}
        onClose={() => setAiSettingsOpen(false)}
        onConfigUpdated={applyLlmConfigView}
      />

      {session.isLocked && (
        <LockScreenOverlay
          session={session}
          onUnlockSuccess={(unlocked) => {
            lastTouchRef.current = Date.now();
            setSession(unlocked);
          }}
          onSignOut={() => void handleLogout()}
        />
      )}
    </>
  );
}

export function App() {
  return (
    <ThemeProvider>
      <I18nProvider>
        <AppRoot />
      </I18nProvider>
    </ThemeProvider>
  );
}
