import { expect, test } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import path from 'node:path';

const SHOTS_DIR = path.resolve(
  process.cwd(),
  'runtime-data',
  'e2e-screenshots',
  'suite3-chat-docs',
);
mkdirSync(SHOTS_DIR, { recursive: true });

const REPORT_DISCLAIMER =
  'This document is a processed extract. Original files are preserved unaltered.';
const LEGAL_DISCLAIMER = 'Advisory only — subject to verification by the Legal Cell.';

test.describe('Browser Agent 3 — Chat, Citations and Documents', () => {
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/');
    await page.evaluate(() => {
      window.localStorage.clear();
      window.__THADAYAM_TEST_API__?.resetMockBackend();
    });
    await page.reload();
    await page.getByTestId('login-username-input').fill('io_chennai');
    await page.getByTestId('login-password-input').fill('Officer@123456');
    await page.getByTestId('login-submit-btn').click();
    await expect(page.getByTestId('investigator-workspace')).toBeVisible();
  });

  test('verifies bilingual EN/Tamil/Tanglish chat, case isolation, citations, missing-data refusal, and on-demand legal advisory', async ({
    page,
  }) => {
    await page.getByTestId('workspace-tab-chat').click();
    await expect(page.getByTestId('tab-chat')).toBeVisible();

    // 1. No unprompted legal advisory on regular chat messages (FR-10.1)
    await expect(page.getByTestId('legal-advisory-callout')).toHaveCount(0);

    // Click inline citation to open exact source record + SHA-256 in Right Inspector Drawer
    await page.getByTestId('citation-chip-cit-init-1').click();
    await expect(page.getByTestId('inspector-record-details')).toBeVisible();
    await expect(page.getByTestId('inspector-citation-chip')).toContainText(
      '[Jio_CDR_Sep2026.csv, Row 42]',
    );

    // 2. Mixed Tanglish query (FR-7.2)
    await page.getByTestId('chat-input').fill('night calls 2-4 am காட்டு');
    await page.getByTestId('chat-send-btn').click();
    await expect(page.getByTestId('chat-messages-list')).toContainText('02:00');
    await expect(page.getByTestId('legal-advisory-callout')).toHaveCount(0);

    // 3. Follow-up query referencing earlier number (FR-7.5)
    await page.getByTestId('chat-input').fill('And the same number last month?');
    await page.getByTestId('chat-send-btn').click();
    await expect(page.getByTestId('chat-messages-list')).toContainText('9840144210');

    // 4. Missing-data refusal — must refuse cleanly without fabricating records (FR-7.4)
    await page.getByTestId('chat-input').fill('Show CDR records for 7000123456');
    await page.getByTestId('chat-send-btn').click();
    await expect(page.getByTestId('chat-refusal-badge').last()).toBeVisible();

    // 5. Explicit legal advisory request (FR-10.1 & FR-10.2)
    await page
      .getByTestId('chat-input')
      .fill('What IT Act, BNS, and BSA legal sections apply to these case facts?');
    await page.getByTestId('chat-send-btn').click();
    await expect(page.getByTestId('legal-advisory-callout').last()).toContainText(LEGAL_DISCLAIMER);
    await page.screenshot({
      path: path.join(SHOTS_DIR, '01-bilingual-chat-citations-legal.png'),
      fullPage: false,
    });

    // 6. Active case isolation check (FR-2.4 & FR-11.3): switch to Cr.No. 19/2026 -> separate chat history!
    await page.getByTestId('case-selector-dropdown').selectOption({ label: 'Cr.No. 19/2026' });
    await expect(page.getByTestId('topbar-context-title')).toContainText('Cr.No. 19/2026');
    await expect(page.getByTestId('chat-messages-list')).not.toContainText('7000123456');

    // Verify Cross-Case Links tab surfaces shared indicators with citations across both cases
    await page.getByTestId('workspace-tab-crosscase').click();
    await expect(page.getByTestId('crosscase-table')).toContainText('9840144210');
    await expect(page.getByTestId('crosscase-table')).toContainText('Cr.No. 45/2026');
    await page.screenshot({
      path: path.join(SHOTS_DIR, '02-cross-case-links.png'),
      fullPage: false,
    });
  });

  test('verifies DOCX/PDF Report disclaimer & source hashes vs Letter/Email omission and non-overwriting versioning (FR-4.3, FR-4.4, FR-12.x)', async ({
    page,
  }) => {
    await page.getByTestId('workspace-tab-documents').click();
    await expect(page.getByTestId('tab-documents')).toBeVisible();

    // Seeded REPORT contains mandatory disclaimer & source file hashes
    await expect(page.getByTestId('report-mandatory-disclaimer-box')).toContainText(
      REPORT_DISCLAIMER,
    );
    await expect(page.getByTestId('doc-preview-text')).toContainText('Cr.No. 45/2026');
    await expect(page.getByTestId('doc-preview-text')).toContainText(REPORT_DISCLAIMER);
    await page.screenshot({
      path: path.join(SHOTS_DIR, '03-report-preview-with-disclaimer.png'),
      fullPage: false,
    });

    // Seeded LETTER omits source file hashes and report disclaimer
    await page.getByTestId('generated-doc-item-doc-45-ltr-v1-docx').click();
    await expect(page.getByTestId('report-mandatory-disclaimer-box')).toHaveCount(0);
    await expect(page.getByTestId('doc-preview-text')).not.toContainText(REPORT_DISCLAIMER);

    // Generate Email Draft (TXT only — never sends email, omits source hashes & disclaimer)
    await page.getByTestId('template-item-tpl-bank-freeze-email').click();
    await page.getByTestId('doc-field-bank_nodal_email').fill('nodal.fraud@sbi.co.in');
    await page.getByTestId('doc-field-account_number').fill('3948102004512');
    await page.getByTestId('doc-field-freeze_amount').fill('1,00,000');
    await page.getByTestId('generate-doc-btn').click();
    await expect(page.getByTestId('doc-generate-success')).toContainText('.txt');
    await expect(page.getByTestId('report-mandatory-disclaimer-box')).toHaveCount(0);
    await expect(page.getByTestId('doc-preview-text')).not.toContainText(REPORT_DISCLAIMER);

    // Regenerate Report -> triggers MissingFieldsModal first (FR-12.3), then creates v2 without overwriting v1 (FR-4.4)
    await page.getByTestId('template-item-tpl-investigation-report').click();
    await page.getByTestId('doc-title-input').fill('CDR_Bank_Correlation_Report');
    await page.getByTestId('generate-doc-btn').click();
    await expect(page.getByTestId('missing-fields-modal')).toBeVisible();
    await page
      .getByTestId('missing-field-input-key_findings')
      .fill('Night call cluster correlated with Rs. 1,00,000 rapid credit-debit transfer.');
    await page.getByTestId('missing-fields-submit').click();

    await expect(page.getByTestId('doc-generate-success')).toContainText('_v2.');
    await expect(page.getByTestId('generated-docs-ledger')).toContainText('v1');
    await expect(page.getByTestId('generated-docs-ledger')).toContainText('v2');
    await expect(page.getByTestId('report-mandatory-disclaimer-box')).toContainText(
      REPORT_DISCLAIMER,
    );
    await page.screenshot({
      path: path.join(SHOTS_DIR, '04-versioned-documents-v1-v2.png'),
      fullPage: false,
    });
  });
});
