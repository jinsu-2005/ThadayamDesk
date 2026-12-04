import { expect, test } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import path from 'node:path';

const SHOTS_DIR = path.resolve(
  process.cwd(),
  'runtime-data',
  'e2e-screenshots',
  'suite2-case-intake',
);
mkdirSync(SHOTS_DIR, { recursive: true });

test.describe('Browser Agent 2 — Case Intake and Evidence Processing', () => {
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

  test('creates Tamil Nadu cybercrime case, manually assigns folder, scans, reclassifies, and parses selectively with rejected-row reporting', async ({
    page,
  }) => {
    // 1. Inspect seeded case Evidence Intake: verify UNSUPPORTED/NEEDS_OCR controls and parse READY file
    await page.getByTestId('workspace-tab-intake').click();
    await expect(page.getByTestId('evidence-inventory-table')).toBeVisible();

    // Unsupported and Needs OCR files must have disabled checkboxes; Unsupported dropdown disabled
    await expect(page.getByTestId('evidence-checkbox-Corrupt_Dump.bin')).toBeDisabled();
    await expect(page.getByTestId('evidence-type-select-Corrupt_Dump.bin')).toBeDisabled();
    await expect(page.getByTestId('evidence-checkbox-Scanned_CAF_Form.pdf')).toBeDisabled();
    await expect(page.getByTestId('evidence-row-Corrupt_Dump.bin')).toContainText(/Unsupported/i);

    // Reclassify a READY file (FR-3.4) then switch back to BANK_STATEMENT
    const typeSelect = page.getByTestId('evidence-type-select-HDFC_Mule_Statement_Oct2026.csv');
    await typeSelect.selectOption('OTHER');
    await expect(typeSelect).toHaveValue('OTHER');
    await typeSelect.selectOption('BANK_STATEMENT');
    await expect(typeSelect).toHaveValue('BANK_STATEMENT');

    // Parse selected READY file — unsupported/OCR files must not interrupt remaining batch
    await page.getByTestId('parse-selected-btn').click();
    await expect(page.getByTestId('import-summary-panel')).toBeVisible();
    await expect(page.getByTestId('summary-rows-rejected')).toHaveText('2');
    await expect(page.getByTestId('rejected-rows-table')).toContainText('Invalid currency amount');
    await page.screenshot({
      path: path.join(SHOTS_DIR, '01-intake-import-summary-rejected-rows.png'),
      fullPage: false,
    });

    // Click file name to inspect SHA-256 hash & read-only provenance in Right Inspector Drawer
    await page.getByTestId('sidebar-file-Jio_CDR_Sep2026.csv').click();
    await expect(page.getByTestId('source-inspector-drawer')).toBeVisible();
    const shaText = await page.getByTestId('inspector-sha256').textContent();
    expect((shaText ?? '').trim().length).toBe(64);
    await page.screenshot({
      path: path.join(SHOTS_DIR, '02-file-sha256-inspector.png'),
      fullPage: false,
    });

    // 2. Create a new case with Tamil Nadu metadata (FR-2.1) — folder must NOT be auto-assigned (FR-2.2)
    await page.getByTestId('new-case-btn').click();
    await expect(page.getByTestId('create-case-modal')).toBeVisible();
    await page.getByTestId('create-case-crime-number').fill('Cr.No. 78/2026');
    await page.getByTestId('create-case-date').fill('2026-11-02');
    await page.getByTestId('create-case-station').fill('Madurai Cyber Crime PS');
    await page.getByTestId('create-case-district').fill('Madurai');
    await page
      .getByTestId('create-case-description')
      .fill('UPI phishing complaint reported via NCRP portal.');
    await page.getByTestId('create-case-submit').click();

    await expect(page.getByTestId('topbar-context-title')).toContainText('Cr.No. 78/2026');
    await expect(page.getByTestId('readonly-folder-card')).toContainText(/No evidence folder/i);

    // Manually assign evidence folder and verify scan discovers READY, NEEDS_OCR, and UNSUPPORTED files
    await page.getByTestId('sidebar-assign-folder-btn').click();
    await expect(page.getByTestId('assign-folder-modal')).toBeVisible();
    await page.getByTestId('assign-folder-input').fill('D:\\Evidence\\Cr78_2026_Madurai');
    await page.getByTestId('assign-folder-submit').click();

    await page.getByTestId('workspace-tab-intake').click();
    await expect(page.getByTestId('evidence-inventory-table')).toContainText(
      'Carrier_CDR_Extract.csv',
    );
    await expect(page.getByTestId('evidence-inventory-table')).toContainText(
      'Raw_Hex_Capture.bin',
    );
    await expect(page.getByTestId('evidence-inventory-table')).toContainText(/Unsupported/i);
    await page.screenshot({
      path: path.join(SHOTS_DIR, '03-new-case-manual-folder-scan.png'),
      fullPage: false,
    });

    // Verify SHA-256 integrity from Case Overview tab
    await page.getByTestId('workspace-tab-overview').click();
    await page.getByTestId('verify-hashes-btn').click();
    await expect(page.getByTestId('integrity-results-table')).toContainText(/Verified/i);
  });
});
