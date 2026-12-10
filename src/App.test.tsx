import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import {
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
  MANDATORY_REPORT_DISCLAIMER,
} from '@contracts/errors';
import { mockBackend } from '@/api/mockBackend';
import { App } from './App';

async function signInAs(
  user: ReturnType<typeof userEvent.setup>,
  username: string,
  password: string,
) {
  await user.clear(screen.getByTestId('login-username-input'));
  await user.type(screen.getByTestId('login-username-input'), username);
  await user.clear(screen.getByTestId('login-password-input'));
  await user.type(screen.getByTestId('login-password-input'), password);
  await user.click(screen.getByTestId('login-submit-btn'));
}

describe('ThadayamDesk Desktop UI Integration Suite', () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.documentElement.dataset.theme = 'light';
    document.documentElement.lang = 'en';
    mockBackend.reset();
  });

  it('handles invalid credentials cleanly and supports bilingual EN/தமிழ் and Light/Dark toggles', async () => {
    const user = userEvent.setup();
    render(<App />);

    expect(screen.getByTestId('login-screen')).toBeInTheDocument();
    expect(screen.getByTestId('preview-credentials-box')).toBeInTheDocument();

    // Invalid login shows alert
    await signInAs(user, 'io_chennai', 'WrongPassword!');
    expect(await screen.findByTestId('login-error')).toHaveTextContent(
      /Invalid username or password/i,
    );

    // Toggle EN -> தமிழ்
    await user.click(screen.getByTestId('login-lang-toggle'));
    expect(document.documentElement.lang).toBe('ta');
    expect(screen.getByTestId('login-submit-btn')).toHaveTextContent('கணினியில் உள்நுழைக');

    // Toggle Theme: system -> light -> dark
    await user.click(screen.getByTestId('login-theme-toggle'));
    expect(document.documentElement.dataset.theme).toBe('light');
    await user.click(screen.getByTestId('login-theme-toggle'));
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('enforces strict ADMIN console isolation with verified append-only audit trail and ONLY IO/ADMIN roles', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'admin', 'Admin@123456');
    expect(await screen.findByTestId('admin-console')).toBeInTheDocument();
    expect(screen.queryByTestId('investigator-workspace')).not.toBeInTheDocument();
    expect(screen.getByTestId('role-badge')).toHaveTextContent('ADMIN');

    // Append-Only Audit Log verified badge, export controls, zero edit/delete buttons
    expect(screen.getByTestId('audit-chain-badge')).toHaveTextContent(
      'SHA-256 Hash Chain Verified',
    );
    expect(screen.queryByRole('button', { name: /delete/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /edit/i })).not.toBeInTheDocument();

    await user.click(screen.getByTestId('audit-export-csv-btn'));
    expect(await screen.findByTestId('audit-export-result')).toHaveTextContent('CSV');

    // User Management strictly permits ONLY IO and ADMIN roles
    await user.click(screen.getByTestId('admin-nav-users'));
    await user.click(screen.getByTestId('admin-create-user-btn'));
    const roleSelect = screen.getByTestId('create-user-role');
    const roleOptions = within(roleSelect)
      .getAllByRole('option')
      .map((o) => (o as HTMLOptionElement).value);
    expect(roleOptions).toEqual(['IO', 'ADMIN']);

    // Anonymised Export works end-to-end
    await user.keyboard('{Escape}');
    await user.click(screen.getByTestId('admin-nav-anonymised'));
    await user.click(screen.getByTestId('run-anon-export-btn'));
    expect(await screen.findByTestId('anon-export-result')).toHaveTextContent(
      /Redacted PII Fields/i,
    );
  });

  it('locks automatically after 30-min inactivity via test hook and preserves active tab & case upon unlock', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'io_chennai', 'Officer@123456');
    expect(await screen.findByTestId('investigator-workspace')).toBeInTheDocument();

    // Navigate to AI Chat tab so we can verify state preservation across lock/unlock
    await user.click(screen.getByTestId('workspace-tab-chat'));
    expect(await screen.findByTestId('tab-chat')).toBeInTheDocument();

    // Advance clock past 30-minute default inactivity timeout
    await act(async () => {
      window.__THADAYAM_TEST_API__?.advanceInactivityMs(31 * 60 * 1000);
    });

    expect(await screen.findByTestId('lock-screen-overlay')).toBeInTheDocument();

    // Wrong password stays locked
    await user.type(screen.getByTestId('unlock-password-input'), 'BadPass');
    await user.click(screen.getByTestId('unlock-submit-btn'));
    expect(await screen.findByTestId('lock-error')).toBeInTheDocument();
    expect(screen.getByTestId('lock-screen-overlay')).toBeInTheDocument();

    // Correct password unlocks and preserves AI Chat tab intact
    await user.clear(screen.getByTestId('unlock-password-input'));
    await user.type(screen.getByTestId('unlock-password-input'), 'Officer@123456');
    await user.click(screen.getByTestId('unlock-submit-btn'));

    await waitFor(() => {
      expect(screen.queryByTestId('lock-screen-overlay')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('tab-chat')).toBeInTheDocument();
    expect(screen.getByTestId('topbar-context-title')).toHaveTextContent('Cr.No. 45/2026');
  });

  it('disables selection on UNSUPPORTED & NEEDS_OCR files and shows Import Summary with Rejected Rows on parse', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'io_chennai', 'Officer@123456');
    await screen.findByTestId('investigator-workspace');

    await user.click(screen.getByTestId('workspace-tab-intake'));
    expect(await screen.findByTestId('evidence-inventory-table')).toBeInTheDocument();

    // Visual Audit Fix #3: UNSUPPORTED & NEEDS_OCR checkboxes disabled; UNSUPPORTED dropdown disabled
    expect(screen.getByTestId('evidence-checkbox-Corrupt_Dump.bin')).toBeDisabled();
    expect(screen.getByTestId('evidence-type-select-Corrupt_Dump.bin')).toBeDisabled();
    expect(screen.getByTestId('evidence-checkbox-Scanned_CAF_Form.pdf')).toBeDisabled();

    // Reclassify READY file works and parsing shows Import Summary + Rejected Rows
    const readyCheckbox = screen.getByTestId('evidence-checkbox-HDFC_Mule_Statement_Oct2026.csv');
    expect(readyCheckbox).toBeEnabled();
    expect(readyCheckbox).toBeChecked();

    await user.click(screen.getByTestId('parse-selected-btn'));
    expect(await screen.findByTestId('import-summary-panel')).toBeInTheDocument();
    expect(screen.getByTestId('summary-rows-rejected')).toHaveTextContent('2');
    expect(screen.getByTestId('rejected-rows-table')).toHaveTextContent(/Invalid currency amount/i);
  });

  it('opens Source Inspector Drawer on AI Chat citation click and shows Legal Advisory ONLY when explicitly asked', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'io_chennai', 'Officer@123456');
    await screen.findByTestId('investigator-workspace');

    await user.click(screen.getByTestId('workspace-tab-chat'));
    await screen.findByTestId('tab-chat');

    // Initial grounded exchange has ZERO legal advisory callouts
    expect(screen.queryByTestId('legal-advisory-callout')).not.toBeInTheDocument();

    // Clicking inline citation opens exact source provenance + SHA-256 in Right Inspector Drawer
    await user.click(screen.getByTestId('citation-chip-cit-init-1'));
    expect(await screen.findByTestId('inspector-record-details')).toBeInTheDocument();
    expect(screen.getByTestId('inspector-citation-chip')).toHaveTextContent(
      '[Jio_CDR_Sep2026.csv, Row 42]',
    );
    expect(screen.getByTestId('inspector-sha256').textContent).toHaveLength(64);

    // Asking explicit legal provisions renders Legal Advisory callout with Legal Cell disclaimer
    await user.type(screen.getByTestId('chat-input'), 'What IT Act and BNS legal sections apply?');
    await user.click(screen.getByTestId('chat-send-btn'));

    expect(await screen.findByTestId('legal-advisory-callout')).toHaveTextContent(
      MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
    );
  });

  it('renders report disclaimer ONLY on REPORT documents and omits it on LETTER outputs (FR-4.3 & FR-12.3)', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'io_chennai', 'Officer@123456');
    await screen.findByTestId('investigator-workspace');

    await user.click(screen.getByTestId('workspace-tab-documents'));
    await screen.findByTestId('tab-documents');

    // Existing seeded REPORT shows mandatory disclaimer box
    expect(screen.getByTestId('report-mandatory-disclaimer-box')).toHaveTextContent(
      MANDATORY_REPORT_DISCLAIMER,
    );

    // Clicking seeded LETTER omits mandatory report disclaimer box and text
    await user.click(screen.getByTestId('generated-doc-item-doc-45-ltr-v1-docx'));
    expect(screen.queryByTestId('report-mandatory-disclaimer-box')).not.toBeInTheDocument();
    expect(screen.getByTestId('doc-preview-text')).not.toHaveTextContent(
      MANDATORY_REPORT_DISCLAIMER,
    );

    // Trigger MissingFieldsModal (FR-12.3) when mandatory template field is blank, then complete and generate
    await user.click(screen.getByTestId('template-item-tpl-investigation-report'));
    await user.click(screen.getByTestId('generate-doc-btn'));

    expect(await screen.findByTestId('missing-fields-modal')).toBeInTheDocument();
    await user.type(
      screen.getByTestId('missing-field-input-key_findings'),
      'Verified 5 night calls and rapid SBI IMPS debit.',
    );
    await user.click(screen.getByTestId('missing-fields-submit'));

    expect(await screen.findByTestId('doc-generate-success')).toBeInTheDocument();
    expect(screen.getByTestId('report-mandatory-disclaimer-box')).toHaveTextContent(
      MANDATORY_REPORT_DISCLAIMER,
    );
  });

  it('renders integrated Windows titlebar with File/Edit/View/Case/Help menus and caption controls', async () => {
    const user = userEvent.setup();
    render(<App />);

    // Minimal frameless titlebar with window controls on Login screen
    expect(screen.getByTestId('window-minimize-btn')).toBeInTheDocument();
    expect(screen.getByTestId('window-maximize-btn')).toBeInTheDocument();
    expect(screen.getByTestId('window-close-btn')).toBeInTheDocument();

    // IO workspace renders File / Edit / View / Case / Help menus
    await signInAs(user, 'io_chennai', 'Officer@123456');
    await screen.findByTestId('investigator-workspace');

    expect(screen.getByTestId('menu-file')).toBeInTheDocument();
    expect(screen.getByTestId('menu-edit')).toBeInTheDocument();
    expect(screen.getByTestId('menu-view')).toBeInTheDocument();
    expect(screen.getByTestId('menu-case')).toBeInTheDocument();
    expect(screen.getByTestId('menu-help')).toBeInTheDocument();
    expect(screen.queryByTestId('menu-admin')).not.toBeInTheDocument();

    // View -> Theme: Dark switches theme cleanly
    await user.click(screen.getByTestId('menu-view'));
    await user.click(screen.getByTestId('menu-item-theme-dark'));
    expect(document.documentElement.dataset.theme).toBe('dark');

    // Help -> About opens native About dialog with developer credit & GitHub links
    await user.click(screen.getByTestId('menu-help'));
    await user.click(screen.getByTestId('menu-item-about'));
    const aboutModal = await screen.findByTestId('about-modal');
    expect(aboutModal).toHaveTextContent('ThadayamDesk v0.1.0');
    expect(aboutModal).toHaveTextContent('Jinsu J');
    expect(screen.getByTestId('about-github-link')).toHaveTextContent(
      'github.com/jinsu-2005/ThadayamDesk',
    );

    // Check for Updates opens GitHub Releases + Offline Package updater
    await user.click(screen.getByTestId('about-check-updates-btn'));
    expect(await screen.findByTestId('updates-modal')).toBeInTheDocument();
    expect(await screen.findByTestId('update-current-badge')).toHaveTextContent(/Up to Date/i);
  });

  it('supports switching between Local Ollama models (D:\\OLLAMA) and opt-in Google AI Studio API mode', async () => {
    const user = userEvent.setup();
    render(<App />);

    await signInAs(user, 'io_chennai', 'Officer@123456');
    await screen.findByTestId('investigator-workspace');

    // Open AI Engine Settings directly from StatusBar model button
    await user.click(screen.getByTestId('model-badge'));
    expect(await screen.findByTestId('ai-settings-modal')).toBeInTheDocument();

    // Switch to Local Ollama, select qwen3.5:4b, test connection & activate
    await user.click(screen.getByTestId('ai-mode-ollama'));
    expect(await screen.findByTestId('ollama-models-dir-input')).toHaveValue('D:\\OLLAMA\\models');
    await user.selectOptions(screen.getByTestId('ollama-model-select'), 'qwen3.5:4b');
    await user.click(screen.getByTestId('ai-test-connection-btn'));
    expect(await screen.findByTestId('ai-test-result')).toHaveTextContent(/qwen3\.5:4b/i);

    await user.click(screen.getByTestId('ai-save-config-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('ai-settings-modal')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('model-badge')).toHaveTextContent('qwen3.5:4b (local)');
    expect(screen.getByTestId('offline-badge')).toHaveTextContent(/Offline/i);

    // Reopen AI Settings -> switch to Google AI Studio (requires explicit opt-in + key)
    await user.click(screen.getByTestId('model-badge'));
    await screen.findByTestId('ai-settings-modal');
    await user.click(screen.getByTestId('ai-mode-gemini'));
    await user.type(screen.getByTestId('gemini-apikey-input'), 'AIzaTestKeyForUnitCheck9999');
    await user.click(screen.getByTestId('ai-save-config-btn'));
    expect(await screen.findByTestId('ai-settings-error')).toHaveTextContent(/opt-in/i);

    await user.click(screen.getByTestId('gemini-optin-checkbox'));
    await user.click(screen.getByTestId('ai-save-config-btn'));
    await waitFor(() => {
      expect(screen.queryByTestId('ai-settings-modal')).not.toBeInTheDocument();
    });
    expect(screen.getByTestId('model-badge')).toHaveTextContent('gemini-3.8-flash (cloud)');
    expect(screen.getByTestId('offline-badge')).toHaveTextContent(/Cloud API/i);
  });
});
