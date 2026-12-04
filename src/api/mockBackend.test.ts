import { beforeEach, describe, expect, it } from 'vitest';
import {
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
  MANDATORY_REPORT_DISCLAIMER,
  type AppError,
} from '@contracts/errors';
import { mockBackend } from './mockBackend';
import { CASE_19_ID, CASE_45_ID, FILE_45_READY_ID } from './mockSeed';

describe('MockThadayamBackend — IPC, RBAC, Audit Chain & Guardrails', () => {
  beforeEach(() => {
    mockBackend.reset();
  });

  it('enforces backend RBAC denying ADMIN from IO commands and logs AUTH_DENIED', async () => {
    const adminSession = await mockBackend.invoke('auth_login', {
      username: 'admin',
      password: 'Admin@123456',
    });

    const forbiddenCalls: Array<() => Promise<unknown>> = [
      () =>
        mockBackend.invoke('chat_send_message', {
          sessionToken: adminSession.sessionToken,
          input: { caseId: CASE_45_ID, message: 'show night calls' },
        }),
      () =>
        mockBackend.invoke('evidence_parse_selected', {
          sessionToken: adminSession.sessionToken,
          caseId: CASE_45_ID,
          evidenceFileIds: [FILE_45_READY_ID],
        }),
      () =>
        mockBackend.invoke('doc_generate', {
          sessionToken: adminSession.sessionToken,
          input: {
            caseId: CASE_45_ID,
            templateId: 'tpl-airtel-notice',
            category: 'LETTER',
            formats: ['DOCX'],
            title: 'Unauthorized_Notice',
            fieldOverrides: {},
          },
        }),
      () =>
        mockBackend.invoke('case_create', {
          sessionToken: adminSession.sessionToken,
          input: {
            crimeNumber: 'Cr.No. 99/2026',
            incidentDate: '2026-10-12',
            policeStation: 'Chennai',
            district: 'Chennai',
            description: 'Forbidden for admin',
          },
        }),
    ];

    for (const call of forbiddenCalls) {
      let caught: AppError | null = null;
      try {
        await call();
      } catch (err) {
        caught = err as AppError;
      }
      expect(caught?.code).toBe('AUTH_FORBIDDEN_ROLE');
    }

    const audit = await mockBackend.invoke('admin_query_audit_logs', {
      sessionToken: adminSession.sessionToken,
      filter: { eventType: 'AUTH_DENIED', username: 'admin' },
    });
    expect(audit.chainVerified).toBe(true);
    expect(audit.total).toBeGreaterThanOrEqual(5); // 1 seeded + 4 newly denied
  });

  it('enforces case-isolated memory, follow-up context, refusal, and on-demand legal guardrail', async () => {
    const ioSession = await mockBackend.invoke('auth_login', {
      username: 'io_chennai',
      password: 'Officer@123456',
    });

    // Tanglish night calls query -> no unprompted legal advice
    const nightReply = await mockBackend.invoke('chat_send_message', {
      sessionToken: ioSession.sessionToken,
      input: { caseId: CASE_45_ID, message: 'night calls 2-4 am காட்டு' },
    });
    expect(nightReply.isLegalAdvisory).toBe(false);
    expect(nightReply.isRefusal).toBe(false);
    expect(nightReply.citations.length).toBeGreaterThan(0);
    expect(nightReply.content).not.toContain('Legal Cell');

    // Follow-up context ("and the same number last month?")
    const followUp = await mockBackend.invoke('chat_send_message', {
      sessionToken: ioSession.sessionToken,
      input: { caseId: CASE_45_ID, message: 'and the same number last month?' },
    });
    expect(followUp.isRefusal).toBe(false);
    expect(followUp.content).toContain('9840144210');
    expect(followUp.citations.length).toBeGreaterThan(0);

    // Unknown phone number -> strict refusal
    const refusal = await mockBackend.invoke('chat_send_message', {
      sessionToken: ioSession.sessionToken,
      input: { caseId: CASE_45_ID, message: 'Show calls for 9999912345' },
    });
    expect(refusal.isRefusal).toBe(true);
    expect(refusal.citations).toHaveLength(0);

    // Explicit legal query -> legal advisory with mandatory Legal Cell disclaimer
    const legalReply = await mockBackend.invoke('chat_send_message', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        message: 'What IT Act and BNS legal sections apply?',
      },
    });
    expect(legalReply.isLegalAdvisory).toBe(true);
    expect(legalReply.content).toContain(MANDATORY_LEGAL_ADVISORY_DISCLAIMER);

    // Strict Case B isolation: Case 19 has empty chat history unaffected by Case 45
    const case19History = await mockBackend.invoke('chat_get_history', {
      sessionToken: ioSession.sessionToken,
      caseId: CASE_19_ID,
    });
    expect(case19History).toHaveLength(0);
  });

  it('enforces FR-4.3 disclaimer strictly on REPORT and omits it on LETTER and EMAIL_DRAFT with v1->v2 versioning', async () => {
    const ioSession = await mockBackend.invoke('auth_login', {
      username: 'io_chennai',
      password: 'Officer@123456',
    });

    // Missing mandatory field returns MISSING_FIELDS
    const missing = await mockBackend.invoke('doc_generate', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        templateId: 'tpl-investigation-report',
        category: 'REPORT',
        formats: ['DOCX', 'PDF'],
        title: 'Unit_Test_Report',
        fieldOverrides: {},
      },
    });
    expect(missing.status).toBe('MISSING_FIELDS');
    if (missing.status === 'MISSING_FIELDS') {
      expect(missing.missingFields).toContain('key_findings');
    }

    // Generate REPORT v1
    const rpt1 = await mockBackend.invoke('doc_generate', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        templateId: 'tpl-investigation-report',
        category: 'REPORT',
        formats: ['DOCX', 'PDF'],
        title: 'Unit_Test_Report',
        fieldOverrides: { key_findings: 'Night calls matched UPI/IMPS mule layering.' },
      },
    });
    expect(rpt1.status).toBe('GENERATED');
    if (rpt1.status === 'GENERATED') {
      expect(rpt1.documents).toHaveLength(2);
      expect(rpt1.documents[0].version).toBe(1);
      expect(rpt1.documents[0].disclaimerIncluded).toBe(true);
      expect(rpt1.documents[0].sourceFileHashes.length).toBeGreaterThan(0);
      expect(rpt1.documents[0].previewText).toContain(MANDATORY_REPORT_DISCLAIMER);
    }

    // Regenerate REPORT -> v2 without overwriting v1
    const rpt2 = await mockBackend.invoke('doc_generate', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        templateId: 'tpl-investigation-report',
        category: 'REPORT',
        formats: ['DOCX'],
        title: 'Unit_Test_Report',
        fieldOverrides: { key_findings: 'Updated findings v2.' },
      },
    });
    expect(rpt2.status).toBe('GENERATED');
    if (rpt2.status === 'GENERATED') {
      expect(rpt2.documents[0].version).toBe(2);
    }

    // LETTER omits report disclaimer and source file hashes
    const letter = await mockBackend.invoke('doc_generate', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        templateId: 'tpl-airtel-notice',
        category: 'LETTER',
        formats: ['DOCX'],
        title: 'Airtel_Notice_Test',
        fieldOverrides: {
          nodal_officer_name: 'S. Ramesh',
          target_phone: '9840144210',
          date_range: '2026-08-01 to 2026-09-30',
        },
      },
    });
    expect(letter.status).toBe('GENERATED');
    if (letter.status === 'GENERATED') {
      expect(letter.documents[0].disclaimerIncluded).toBe(false);
      expect(letter.documents[0].sourceFileHashes).toHaveLength(0);
      expect(letter.documents[0].previewText).not.toContain(MANDATORY_REPORT_DISCLAIMER);
    }

    // EMAIL_DRAFT exports TXT only and omits report disclaimer and source hashes
    const email = await mockBackend.invoke('doc_generate', {
      sessionToken: ioSession.sessionToken,
      input: {
        caseId: CASE_45_ID,
        templateId: 'tpl-bank-freeze-email',
        category: 'EMAIL_DRAFT',
        formats: ['TXT'],
        title: 'SBI_Freeze_Draft',
        fieldOverrides: {
          bank_nodal_email: 'nodal.fraud@sbi.co.in',
          account_number: '389104420198',
          freeze_amount: '50000',
        },
      },
    });
    expect(email.status).toBe('GENERATED');
    if (email.status === 'GENERATED') {
      expect(email.documents[0].format).toBe('TXT');
      expect(email.documents[0].disclaimerIncluded).toBe(false);
      expect(email.documents[0].sourceFileHashes).toHaveLength(0);
      expect(email.documents[0].previewText).not.toContain(MANDATORY_REPORT_DISCLAIMER);
    }
  });
});
