import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { mockBackend } from '@/api/mockBackend';
import { App } from '@/App';

describe('Data Explorer, Cross-Case Links & Case Overview Flows', () => {
  beforeEach(() => {
    window.localStorage.clear();
    mockBackend.reset();
  });

  async function loginIo(user: ReturnType<typeof userEvent.setup>) {
    await user.type(screen.getByTestId('login-username-input'), 'io_chennai');
    await user.type(screen.getByTestId('login-password-input'), 'Officer@123456');
    await user.click(screen.getByTestId('login-submit-btn'));
    await screen.findByTestId('investigator-workspace');
  }

  it('verifies SHA-256 hashes on Overview and supports creating a new case', async () => {
    const user = userEvent.setup();
    render(<App />);
    await loginIo(user);

    // Verify SHA-256 hashes button renders verified integrity table
    await user.click(screen.getByTestId('verify-hashes-btn'));
    expect(await screen.findByTestId('integrity-results-table')).toHaveTextContent(
      'Jio_CDR_Sep2026.csv',
    );

    // Create a new case via modal
    await user.click(screen.getByTestId('new-case-btn'));
    expect(await screen.findByTestId('create-case-modal')).toBeInTheDocument();
    await user.type(screen.getByTestId('create-case-crime-number'), 'Cr.No. 88/2026');
    await user.type(screen.getByTestId('create-case-station'), 'Madurai Cyber Crime PS');
    await user.type(screen.getByTestId('create-case-district'), 'Madurai');
    await user.type(screen.getByTestId('create-case-description'), 'Synthetic phishing complaint.');
    await user.click(screen.getByTestId('create-case-submit'));

    expect(await screen.findByTestId('topbar-context-title')).toHaveTextContent('Cr.No. 88/2026');
  });

  it('filters Night Calls in Data Explorer, opens Source Inspector on row click, and displays FR-8.6 indicator disclaimer', async () => {
    const user = userEvent.setup();
    render(<App />);
    await loginIo(user);

    await user.click(screen.getByTestId('workspace-tab-explorer'));
    expect(await screen.findByTestId('cdr-table')).toBeInTheDocument();

    // Toggle Night Calls 02:00-04:00 filter
    await user.click(screen.getByTestId('cdr-night-toggle'));
    expect(await screen.findByTestId('cdr-row-103')).toBeInTheDocument();

    // Click CDR row -> opens Source Inspector Drawer with raw fields & SHA-256
    await user.click(screen.getByTestId('cdr-row-103'));
    expect(await screen.findByTestId('inspector-record-details')).toBeInTheDocument();
    expect(screen.getByTestId('inspector-raw-fields')).toHaveTextContent('9840144210');

    // Switch to Patterns & Suspect Profile sub-tab
    await user.click(screen.getByTestId('explorer-subtab-patterns'));
    expect(await screen.findByTestId('patterns-disclaimer-banner')).toHaveTextContent(
      /never a conclusion of guilt/i,
    );
    expect(screen.getByTestId('pattern-indicators-grid')).toHaveTextContent(
      /Late-Night Call Cluster/i,
    );
  });

  it('lists cross-case shared indicators and opens linked-case provenance in Source Inspector', async () => {
    const user = userEvent.setup();
    render(<App />);
    await loginIo(user);

    await user.click(screen.getByTestId('workspace-tab-crosscase'));
    expect(await screen.findByTestId('crosscase-table')).toBeInTheDocument();
    expect(screen.getByTestId('crosscase-isolation-banner')).toHaveTextContent(
      /chat histories and case notes remain strictly isolated/i,
    );
    expect(screen.getByTestId('crosscase-table')).toHaveTextContent('9840144210');
    expect(screen.getByTestId('crosscase-table')).toHaveTextContent('358920114509231');
    expect(screen.getByTestId('crosscase-table')).toHaveTextContent('103.48.198.42');

    // Click matched case citation to inspect Cr.No. 19/2026 provenance
    await user.click(screen.getByTestId('crosscase-dst-cite-0'));
    expect(await screen.findByTestId('inspector-crime-number')).toHaveTextContent('Cr.No. 19/2026');
  });
});
