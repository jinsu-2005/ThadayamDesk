import { BrandShieldLogo } from '@/components/BrandShieldLogo';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

export type HelpModalMode = 'about' | 'shortcuts' | null;

interface HelpModalProps {
  mode: HelpModalMode;
  activeModelLabel: string;
  onClose: () => void;
}

const SHORTCUT_ROWS: Array<{ keys: string; desc: string }> = [
  { keys: 'Ctrl + N', desc: 'Create new case (IO workspace)' },
  { keys: 'Ctrl + B', desc: 'Toggle left case & files sidebar' },
  { keys: 'Ctrl + I', desc: 'Toggle right Source Inspector panel' },
  { keys: 'Ctrl + F', desc: 'Focus search / filter box on current view' },
  { keys: 'Ctrl + 1 .. 6', desc: 'Switch Overview, Intake, Chat, Explorer, Cross-Case, Documents' },
  { keys: 'Ctrl + L', desc: 'Lock workstation session immediately' },
  { keys: 'Esc', desc: 'Close open menu, modal, or Source Inspector' },
  { keys: 'Alt + F4', desc: 'Exit application' },
];

export function HelpModal({ mode, activeModelLabel, onClose }: HelpModalProps) {
  const { t } = useI18n();

  if (!mode) return null;

  return (
    <Modal
      open={Boolean(mode)}
      title={mode === 'about' ? t('aboutTitle') : t('shortcutsTitle')}
      onClose={onClose}
      maxWidth={440}
      testId={mode === 'about' ? 'about-modal' : 'shortcuts-modal'}
    >
      {mode === 'about' ? (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <BrandShieldLogo size={34} />
            <div>
              <div style={{ fontWeight: 700, fontSize: 14 }}>ThadayamDesk v0.1.0</div>
              <div style={{ fontSize: 11.5, color: 'var(--text-secondary)' }}>{t('orgName')}</div>
            </div>
          </div>

          <div className="key-val-list">
            <div className="key-val-row">
              <span className="key-val-k">Runtime</span>
              <span className="key-val-v mono">Offline Loopback · 127.0.0.1</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Active Model</span>
              <span className="key-val-v mono">{activeModelLabel}</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Database</span>
              <span className="key-val-v mono">PostgreSQL 17 (127.0.0.1:5432)</span>
            </div>
            <div className="key-val-row">
              <span className="key-val-k">Evidence Mode</span>
              <span className="key-val-v">Read-only · SHA-256 verified</span>
            </div>
          </div>

          <div className="modal-footer">
            <button type="button" className="btn btn-primary btn-sm" onClick={onClose}>
              OK
            </button>
          </div>
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className="key-val-list">
            {SHORTCUT_ROWS.map((row) => (
              <div key={row.keys} className="key-val-row">
                <span className="key-val-k mono">{row.keys}</span>
                <span className="key-val-v">{row.desc}</span>
              </div>
            ))}
          </div>

          <div className="modal-footer">
            <button type="button" className="btn btn-primary btn-sm" onClick={onClose}>
              OK
            </button>
          </div>
        </div>
      )}
    </Modal>
  );
}
