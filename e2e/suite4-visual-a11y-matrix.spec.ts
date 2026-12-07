import { expect, test } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import path from 'node:path';

const SHOTS_DIR = path.resolve(
  process.cwd(),
  'runtime-data',
  'e2e-screenshots',
  'suite4-visual-matrix',
);
mkdirSync(SHOTS_DIR, { recursive: true });

interface MatrixCell {
  theme: 'light' | 'dark';
  lang: 'en' | 'ta';
  width: number;
  height: number;
}

const MATRIX: MatrixCell[] = [
  { theme: 'light', lang: 'en', width: 1366, height: 768 },
  { theme: 'light', lang: 'ta', width: 1366, height: 768 },
  { theme: 'dark', lang: 'en', width: 1366, height: 768 },
  { theme: 'dark', lang: 'ta', width: 1366, height: 768 },
  { theme: 'light', lang: 'en', width: 1920, height: 1080 },
  { theme: 'light', lang: 'ta', width: 1920, height: 1080 },
  { theme: 'dark', lang: 'en', width: 1920, height: 1080 },
  { theme: 'dark', lang: 'ta', width: 1920, height: 1080 },
];

test.describe('Browser Agent 4 — Visual, Accessibility & Offline Cross-Platform Matrix', () => {
  for (const cell of MATRIX) {
    const label = `${cell.theme}-${cell.lang}-${cell.width}x${cell.height}`;

    test(`audits ${label} for typography, layout overflow, offline isolation, and console hygiene`, async ({
      page,
    }) => {
      const consoleErrors: string[] = [];
      const pageErrors: string[] = [];
      const externalRequests: string[] = [];

      page.on('console', (msg) => {
        if (msg.type() === 'error') consoleErrors.push(msg.text());
      });
      page.on('pageerror', (err) => {
        pageErrors.push(err.message);
      });
      page.on('request', (req) => {
        const url = req.url();
        if (
          !url.startsWith('http://127.0.0.1') &&
          !url.startsWith('http://localhost') &&
          !url.startsWith('data:') &&
          !url.startsWith('blob:')
        ) {
          externalRequests.push(url);
        }
      });

      await page.setViewportSize({ width: cell.width, height: cell.height });
      await page.addInitScript(
        ({ theme, lang }) => {
          window.localStorage.setItem('thadayam_theme_mode', theme);
          window.localStorage.setItem('thadayam_ui_lang', lang);
        },
        { theme: cell.theme, lang: cell.lang },
      );

      await page.goto('/');
      await page.getByTestId('login-username-input').fill('io_chennai');
      await page.getByTestId('login-password-input').fill('Officer@123456');
      await page.getByTestId('login-submit-btn').click();
      await expect(page.getByTestId('investigator-workspace')).toBeVisible();

      // Verify theme & language applied cleanly
      const attrs = await page.evaluate(() => ({
        theme: document.documentElement.dataset.theme,
        lang: document.documentElement.lang,
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
      }));
      expect(attrs.theme).toBe(cell.theme);
      expect(attrs.lang).toBe(cell.lang);
      expect(attrs.overflowX).toBeLessThanOrEqual(2);

      // Verify all 6 workspace tabs are visible and unclipped (Visual Audit Fix #1)
      for (const tabId of ['overview', 'intake', 'chat', 'explorer', 'crosscase', 'documents']) {
        const tab = page.getByTestId(`workspace-tab-${tabId}`);
        await expect(tab).toBeVisible();
        const box = await tab.boundingBox();
        expect(box).not.toBeNull();
        expect(box!.width).toBeGreaterThan(36);
        expect(box!.x + box!.width).toBeLessThanOrEqual(cell.width);
      }

      // Open Data Explorer tab and verify table scrolls cleanly inside wrapper without clipping page
      await page.getByTestId('workspace-tab-explorer').click();
      await expect(page.getByTestId('cdr-table')).toBeVisible();

      // Verify local bundled fonts are loaded (zero CDN!)
      const loadedFonts = await page.evaluate(async () => {
        await document.fonts.ready;
        return Array.from(document.fonts)
          .filter((f) => f.status === 'loaded')
          .map((f) => f.family);
      });
      expect(loadedFonts.length).toBeGreaterThan(0);

      // Capture Data Explorer + AI Chat screenshot for the matrix cell
      await page.screenshot({
        path: path.join(SHOTS_DIR, `${label}-explorer.png`),
        fullPage: false,
      });

      await page.getByTestId('workspace-tab-chat').click();
      await expect(page.getByTestId('tab-chat')).toBeVisible();
      await page.screenshot({
        path: path.join(SHOTS_DIR, `${label}-chat.png`),
        fullPage: false,
      });

      // Verify sidebar & inspector toggles work cleanly
      await page.getByTestId('toggle-sidebar-btn').click();
      await expect(page.getByTestId('left-sidebar')).toHaveCount(0);
      await page.getByTestId('toggle-sidebar-btn').click();
      await expect(page.getByTestId('left-sidebar')).toBeVisible();

      // Inspector starts collapsed by default for unobstructed workspace; toggles open & closed cleanly
      await expect(page.getByTestId('source-inspector-drawer')).toHaveCount(0);
      await page.getByTestId('toggle-inspector-btn').click();
      await expect(page.getByTestId('source-inspector-drawer')).toBeVisible();
      await page.getByTestId('toggle-inspector-btn').click();
      await expect(page.getByTestId('source-inspector-drawer')).toHaveCount(0);

      // Strict hygiene assertions: ZERO external network calls, ZERO console/page errors
      expect(externalRequests).toEqual([]);
      expect(consoleErrors).toEqual([]);
      expect(pageErrors).toEqual([]);
    });
  }
});
