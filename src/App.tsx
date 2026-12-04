import { MANDATORY_REPORT_DISCLAIMER } from '@contracts/errors';

export function App() {
  return (
    <main style={{ padding: '24px', maxWidth: '720px', margin: '0 auto' }}>
      <h1>ThadayamDesk — AI Investigation Chat &amp; CoWork System</h1>
      <p>
        Phase 0 baseline shell initialized. Full investigator workspace arrives from wt-ui-design.
      </p>
      <p className="mono" data-testid="baseline-disclaimer">
        {MANDATORY_REPORT_DISCLAIMER}
      </p>
    </main>
  );
}
