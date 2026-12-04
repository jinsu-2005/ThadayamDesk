import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { App } from './App';
import { MANDATORY_REPORT_DISCLAIMER } from '@contracts/errors';

describe('ThadayamDesk Phase 0 baseline', () => {
  it('renders application shell with locked report disclaimer constant', () => {
    render(<App />);
    expect(screen.getByText(/ThadayamDesk/i)).toBeInTheDocument();
    expect(screen.getByTestId('baseline-disclaimer')).toHaveTextContent(
      MANDATORY_REPORT_DISCLAIMER,
    );
  });
});
