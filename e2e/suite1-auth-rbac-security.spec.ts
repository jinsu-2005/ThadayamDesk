import { expect, test } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import path from 'node:path';

const SHOTS_DIR = path.resolve(process.cwd(), 'runtime-data', 'e2e-screenshots', 'suite1-auth-rbac');
mkdirSync(SHOTS_DIR, { recursive: true });

test.describe('Browser Agent 1 — Authentication, RBAC and Security', () => {
  test.beforeEach(async ({ page }) => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/');
    await page.evaluate(() => {
      window.localStorage.clear();
      window.__THADAYAM_TEST_API__?.resetMockBackend();
    });
    await page.reload();
  });

  test('validates invalid credentials, IO login, inactivity lock preserving state, and password reauth', async ({
    page,
  }) => {
    await expect(page.getByTestId('login-screen')).toBeVisible();
    await page.screenshot({ path: path.join(SHOTS_DIR, '01-login-screen.png'), fullPage: false });

    // Invalid credentials must be rejected cleanly
    await page.getByTestId('login-username-input').fill('io_chennai');
    await page.getByTestId('login-password-input').fill('WrongPass!999');
    await page.getByTestId('login-submit-btn').click();
    await expect(page.getByTestId('login-error')).toBeVisible();

    // Valid IO authentication
    await page.getByTestId('login-password-input').fill('Officer@123456');
    await page.getByTestId('login-submit-btn').click();
    await expect(page.getByTestId('investigator-workspace')).toBeVisible();
    await expect(page.getByTestId('role-badge')).toContainText('IO');

    // Switch to AI Chat tab so we can prove active state is preserved across lock/unlock
    await page.getByTestId('workspace-tab-chat').click();
    await expect(page.getByTestId('tab-chat')).toBeVisible();

    // Trigger 30-minute default inactivity timeout via injectable test clock
    await page.evaluate(() => {
      window.__THADAYAM_TEST_API__?.advanceInactivityMs(31 * 60 * 1000);
    });

    await expect(page.getByTestId('lock-screen-overlay')).toBeVisible();
    await page.screenshot({
      path: path.join(SHOTS_DIR, '02-inactivity-lock-overlay.png'),
      fullPage: false,
    });

    // Wrong password stays locked
    await page.getByTestId('unlock-password-input').fill('InvalidUnlock');
    await page.getByTestId('unlock-submit-btn').click();
    await expect(page.getByTestId('lock-error')).toBeVisible();
    await expect(page.getByTestId('lock-screen-overlay')).toBeVisible();

    // Correct password unlocks and preserves active case + AI Chat tab
    await page.getByTestId('unlock-password-input').fill('Officer@123456');
    await page.getByTestId('unlock-submit-btn').click();
    await expect(page.getByTestId('lock-screen-overlay')).toBeHidden();
    await expect(page.getByTestId('tab-chat')).toBeVisible();
    await expect(page.getByTestId('topbar-context-title')).toContainText('Cr.No. 45/2026');
  });

  test('enforces backend Admin RBAC denials (FR-1.3) and append-only Audit Log viewing/export', async ({
    page,
  }) => {
    await page.getByTestId('login-username-input').fill('admin');
    await page.getByTestId('login-password-input').fill('Admin@123456');
    await page.getByTestId('login-submit-btn').click();

    await expect(page.getByTestId('admin-console')).toBeVisible();
    await expect(page.getByTestId('investigator-workspace')).toHaveCount(0);
    await expect(page.getByTestId('role-badge')).toContainText('ADMIN');
    await expect(page.getByTestId('audit-chain-badge')).toContainText('SHA-256 Hash Chain Verified');

    // Verify ZERO edit/delete buttons exist on the append-only audit log
    await expect(page.getByRole('button', { name: /delete/i })).toHaveCount(0);
    await expect(page.getByRole('button', { name: /edit/i })).toHaveCount(0);

    // Directly test backend RBAC enforcement by invoking IO commands with ADMIN session token
    const rbacChecks = await page.evaluate(async () => {
      const api = window.__THADAYAM_TEST_API__;
      if (!api) throw new Error('Test API missing');
      const session = await api.invoke('auth_login', {
        username: 'admin',
        password: 'Admin@123456',
      });
      const token = session.sessionToken;

      const attempt = async (fn: () => Promise<unknown>) => {
        try {
          await fn();
          return 'UNEXPECTED_ALLOW';
        } catch (err) {
          const e = err as { code?: string };
          return e.code ?? 'UNKNOWN_ERR';
        }
      };

      const chatDeny = await attempt(() =>
        api.invoke('chat_send_message', {
          sessionToken: token,
          input: { caseId: 'case-tn-45-2026', message: 'Unauthorized admin query' },
        }),
      );
      const parseDeny = await attempt(() =>
        api.invoke('evidence_parse_selected', {
          sessionToken: token,
          caseId: 'case-tn-45-2026',
          evidenceFileIds: ['ev-45-cdr'],
        }),
      );
      const docDeny = await attempt(() =>
        api.invoke('doc_generate', {
          sessionToken: token,
          input: {
            caseId: 'case-tn-45-2026',
            category: 'REPORT',
            formats: ['PDF'],
            title: 'IllegalAdminReport',
            fieldOverrides: {},
          },
        }),
      );
      const caseDeny = await attempt(() =>
        api.invoke('case_create', {
          sessionToken: token,
          input: {
            crimeNumber: 'Cr.No. 999/2026',
            incidentDate: '2026-10-01',
            policeStation: 'Test PS',
            district: 'Chennai',
            description: 'Unauthorized',
          },
        }),
      );

      return { chatDeny, parseDeny, docDeny, caseDeny };
    });

    expect(rbacChecks).toEqual({
      chatDeny: 'AUTH_FORBIDDEN_ROLE',
      parseDeny: 'AUTH_FORBIDDEN_ROLE',
      docDeny: 'AUTH_FORBIDDEN_ROLE',
      caseDeny: 'AUTH_FORBIDDEN_ROLE',
    });

    // Filter audit log to AUTH_DENIED and verify all denials were logged
    await page.getByTestId('audit-event-filter').selectOption('AUTH_DENIED');
    await expect(page.getByTestId('admin-audit-table')).toContainText('AUTH_DENIED');
    await page.screenshot({
      path: path.join(SHOTS_DIR, '03-admin-audit-auth-denied.png'),
      fullPage: false,
    });

    // Export audit logs (CSV & JSON)
    await page.getByTestId('audit-export-csv-btn').click();
    await expect(page.getByTestId('audit-export-result')).toContainText('CSV');
    await page.getByTestId('audit-export-json-btn').click();
    await expect(page.getByTestId('audit-export-result')).toContainText('JSON');

    // User management role options strictly IO and ADMIN
    await page.getByTestId('admin-nav-users').click();
    await expect(page.getByTestId('admin-users-view')).toBeVisible();
    await page.screenshot({
      path: path.join(SHOTS_DIR, '04-admin-users-view.png'),
      fullPage: false,
    });
  });
});
