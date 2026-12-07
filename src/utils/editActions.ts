export function copySelectionToClipboard(): void {
  const activeEl = document.activeElement;
  if (activeEl instanceof HTMLInputElement || activeEl instanceof HTMLTextAreaElement) {
    const start = activeEl.selectionStart ?? 0;
    const end = activeEl.selectionEnd ?? 0;
    const text = start !== end ? activeEl.value.slice(start, end) : activeEl.value;
    if (text && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).catch(() => undefined);
    }
    return;
  }
  const sel = window.getSelection()?.toString();
  if (sel && navigator.clipboard?.writeText) {
    void navigator.clipboard.writeText(sel).catch(() => undefined);
  }
}

export function selectAllInActiveElement(): void {
  const activeEl = document.activeElement;
  if (activeEl instanceof HTMLInputElement || activeEl instanceof HTMLTextAreaElement) {
    activeEl.select();
    return;
  }
  const main = document.querySelector<HTMLElement>('.center-pane');
  if (main && typeof window.getSelection === 'function') {
    const range = document.createRange();
    range.selectNodeContents(main);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
  }
}

export function focusPrimarySearchInput(): void {
  const selector = [
    '[data-testid="cdr-phone-filter"]',
    '[data-testid="ipdr-filter-input"]',
    '[data-testid="caf-filter-input"]',
    '[data-testid="bank-filter-input"]',
    '[data-testid="suspect-profile-input"]',
    '[data-testid="chat-input"]',
    '[data-testid="audit-username-filter"]',
    '.center-pane input:not([type="checkbox"]):not([disabled])',
  ].join(', ');
  const target = document.querySelector<HTMLElement>(selector);
  if (target) {
    target.focus();
    if (target instanceof HTMLInputElement) {
      target.select();
    }
  }
}
