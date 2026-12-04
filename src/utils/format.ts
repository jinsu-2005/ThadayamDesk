import type { EvidenceFileStatus } from '@contracts/cases';
import type { TranslationKey } from '@/i18n/translations';

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function formatDuration(seconds: number): string {
  const mins = Math.floor(seconds / 60);
  const secs = seconds % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

export function formatTimestamp(iso: string): string {
  if (!iso) return '—';
  return iso.replace('T', ' ').slice(0, 19);
}

export function formatInr(amount: number | null): string {
  if (amount === null || Number.isNaN(amount)) return '—';
  return `₹${amount.toLocaleString('en-IN')}`;
}

export function shortHash(hash: string): string {
  if (!hash || hash.length <= 16) return hash;
  return `${hash.slice(0, 10)}…${hash.slice(-6)}`;
}

export function statusPillClass(status: EvidenceFileStatus): string {
  switch (status) {
    case 'PARSED':
    case 'OCR_DONE':
      return 'pill pill-parsed';
    case 'READY':
    case 'PARSING':
      return 'pill pill-evidence';
    case 'NEEDS_OCR':
      return 'pill pill-warn';
    case 'UNSUPPORTED':
    case 'ERROR':
      return 'pill pill-error';
    default:
      return 'pill pill-neutral';
  }
}

export function statusTranslationKey(status: EvidenceFileStatus): TranslationKey {
  switch (status) {
    case 'READY':
      return 'statusReady';
    case 'PARSING':
      return 'statusParsing';
    case 'PARSED':
      return 'statusParsed';
    case 'NEEDS_OCR':
      return 'statusNeedsOcr';
    case 'OCR_DONE':
      return 'statusOcrDone';
    case 'UNSUPPORTED':
      return 'statusUnsupported';
    case 'ERROR':
      return 'statusError';
  }
}
