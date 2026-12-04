import { useEffect, useState, type FormEvent } from 'react';
import { FolderLock } from 'lucide-react';
import { Modal } from '@/components/Modal';
import { useI18n } from '@/i18n/useI18n';

interface AssignFolderModalProps {
  open: boolean;
  initialPath: string;
  onClose: () => void;
  onConfirmPath: (folderPath: string) => void;
}

export function AssignFolderModal({
  open,
  initialPath,
  onClose,
  onConfirmPath,
}: AssignFolderModalProps) {
  const { t } = useI18n();
  const [folderPath, setFolderPath] = useState(initialPath);

  useEffect(() => {
    if (open) {
      setFolderPath(initialPath || 'D:\\Evidence\\New_Case_ReadOnly');
    }
  }, [open, initialPath]);

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (!folderPath.trim()) return;
    onConfirmPath(folderPath.trim());
    onClose();
  }

  return (
    <Modal
      open={open}
      title={t('assignFolderPromptTitle')}
      onClose={onClose}
      maxWidth={480}
      testId="assign-folder-modal"
    >
      <div className="callout callout-info">
        <FolderLock size={16} style={{ flexShrink: 0, marginTop: 2 }} />
        <span>{t('readOnlyNotice')}</span>
      </div>

      <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div className="field-group">
          <label htmlFor="assign-folder-path" className="field-label">
            {t('folderPathLabel')}
          </label>
          <input
            id="assign-folder-path"
            className="input mono"
            placeholder={t('folderPathPlaceholder')}
            value={folderPath}
            onChange={(e) => setFolderPath(e.target.value)}
            required
            data-testid="assign-folder-input"
          />
        </div>

        <div className="modal-footer">
          <button type="button" className="btn" onClick={onClose}>
            {t('cancelBtn')}
          </button>
          <button type="submit" className="btn btn-primary" data-testid="assign-folder-submit">
            {t('applyFolderBtn')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
