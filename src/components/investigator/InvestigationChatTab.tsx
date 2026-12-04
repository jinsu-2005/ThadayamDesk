import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react';
import { AlertTriangle, Ban, FileSearch, Scale, Send, ShieldCheck, Sparkles } from 'lucide-react';
import type { CaseSummary } from '@contracts/cases';
import {
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER,
  MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA,
} from '@contracts/errors';
import type { ChatMessageItem } from '@contracts/llm';
import type { SourceCitation } from '@contracts/records';
import { invokeIpc, normalizeAppError } from '@/api/client';
import { useI18n } from '@/i18n/useI18n';
import { formatTimestamp } from '@/utils/format';

interface InvestigationChatTabProps {
  sessionToken: string;
  activeCase: CaseSummary;
  onInspectCitation: (citation: SourceCitation) => void;
}

export function InvestigationChatTab({
  sessionToken,
  activeCase,
  onInspectCitation,
}: InvestigationChatTabProps) {
  const { lang, t } = useI18n();
  const [messages, setMessages] = useState<ChatMessageItem[]>([]);
  const [input, setInput] = useState('');
  const [loadingHistory, setLoadingHistory] = useState(false);
  const [sending, setSending] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const endRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let active = true;
    setLoadingHistory(true);
    setErrorMsg(null);
    invokeIpc('chat_get_history', { sessionToken, caseId: activeCase.id })
      .then((history) => {
        if (active) setMessages(history);
      })
      .catch((err) => {
        if (active) setErrorMsg(normalizeAppError(err).message);
      })
      .finally(() => {
        if (active) setLoadingHistory(false);
      });
    return () => {
      active = false;
    };
  }, [sessionToken, activeCase.id]);

  useEffect(() => {
    if (typeof endRef.current?.scrollIntoView === 'function') {
      endRef.current.scrollIntoView({ behavior: 'smooth' });
    }
  }, [messages.length]);

  async function sendPrompt(text: string) {
    const trimmed = text.trim();
    if (!trimmed || sending) return;
    setErrorMsg(null);
    setSending(true);
    try {
      await invokeIpc('chat_send_message', {
        sessionToken,
        input: {
          caseId: activeCase.id,
          message: trimmed,
          preferredLanguage: lang,
        },
      });
      const updated = await invokeIpc('chat_get_history', {
        sessionToken,
        caseId: activeCase.id,
      });
      setMessages(updated);
      setInput('');
    } catch (err) {
      const appErr = normalizeAppError(err);
      setErrorMsg(lang === 'ta' && appErr.messageTa ? appErr.messageTa : appErr.message);
    } finally {
      setSending(false);
    }
  }

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    void sendPrompt(input);
  }

  function handleKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void sendPrompt(input);
    }
  }

  const quickPrompts = [
    {
      label: t('chipSuspectProfile'),
      prompt:
        lang === 'ta'
          ? '9840144210 சந்தேக எண் விவரத்தைக் காட்டு'
          : 'Build suspect profile for 9840144210',
    },
    {
      label: t('chipNightCalls'),
      prompt:
        lang === 'ta'
          ? 'night calls 2-4 am காட்டு'
          : 'Show all night calls between 02:00 and 04:00 AM',
    },
    {
      label: t('chipFollowUp'),
      prompt:
        lang === 'ta' ? 'கடந்த மாதம் அதே எண்ணில் அழைப்புகள் உள்ளதா?' : 'And the same number last month?',
    },
    {
      label: t('chipWhatNext'),
      prompt: lang === 'ta' ? 'அடுத்த கட்ட விசாரணை என்ன?' : 'What next? Suggest investigative leads.',
    },
    {
      label: t('chipSummarize'),
      prompt: lang === 'ta' ? 'இந்த வழக்கின் ஆதாரச் சுருக்கம் தாருங்கள்' : 'Summarize all case evidence.',
    },
    {
      label: t('chipDraftNotice'),
      prompt: 'Generate notice to Airtel Nodal Officer for 9840144210',
    },
    {
      label: t('chipLegalAdvisory'),
      prompt:
        lang === 'ta'
          ? 'இந்த வழக்கிற்குப் பொருந்தும் சட்டப் பிரிவுகள் என்ன?'
          : 'What legal provisions (IT Act / BNS / BNSS sections) may apply to these case facts?',
    },
  ];

  return (
    <div className="chat-layout" data-testid="tab-chat">
      <div
        style={{
          padding: '8px 14px',
          background: 'var(--bg-surface)',
          borderBottom: '1px solid var(--border-subtle)',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 8,
          flexWrap: 'wrap',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <Sparkles size={15} color="var(--accent-evidence)" />
          <strong style={{ fontSize: 13 }}>{t('chatTitle')}</strong>
          <span className="pill pill-neutral mono">{activeCase.crimeNumber}</span>
        </div>
        <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
          {t('chatIsolationNote')}
        </span>
      </div>

      <div className="chat-messages" data-testid="chat-messages-list">
        {loadingHistory && (
          <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>Loading case chat...</div>
        )}

        {!loadingHistory && messages.length === 0 && (
          <div
            className="card"
            style={{ maxWidth: 680, alignSelf: 'center', marginTop: 24 }}
            data-testid="chat-empty-state"
          >
            <strong style={{ fontSize: 14 }}>{activeCase.crimeNumber}</strong>
            <p style={{ margin: 0, fontSize: 13, color: 'var(--text-secondary)' }}>
              {t('chatEmptyState')}
            </p>
          </div>
        )}

        {messages.map((msg) => {
          const isUser = msg.role === 'USER';
          const bubbleClass = isUser
            ? 'chat-bubble chat-bubble-user'
            : msg.isRefusal
              ? 'chat-bubble chat-bubble-assistant chat-bubble-refusal'
              : msg.isLegalAdvisory
                ? 'chat-bubble chat-bubble-assistant chat-bubble-legal'
                : 'chat-bubble chat-bubble-assistant';

          return (
            <article
              key={msg.id}
              className={bubbleClass}
              data-testid={`chat-message-${msg.role.toLowerCase()}`}
            >
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: 8,
                  flexWrap: 'wrap',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                  <span className={`pill ${isUser ? 'pill-role-io' : 'pill-evidence'}`}>
                    {isUser ? 'IO' : (msg.modelName ?? 'ThadayamDesk AI')}
                  </span>

                  {!isUser && !msg.isRefusal && !msg.isLegalAdvisory && (
                    <span className="pill pill-warn" data-testid="chat-indicator-badge">
                      <ShieldCheck size={12} />
                      {t('indicatorBadge')}
                    </span>
                  )}

                  {msg.isRefusal && (
                    <span className="pill pill-error" data-testid="chat-refusal-badge">
                      <Ban size={12} />
                      {t('refusalBadge')}
                    </span>
                  )}

                  {msg.isLegalAdvisory && (
                    <span className="pill pill-warn" data-testid="chat-legal-badge">
                      <Scale size={12} />
                      {t('legalAdvisoryBadge')}
                    </span>
                  )}
                </div>

                <span className="mono" style={{ fontSize: 11, color: 'var(--text-muted)' }}>
                  {formatTimestamp(msg.createdAt)}
                </span>
              </div>

              {msg.isLegalAdvisory && (
                <div className="callout callout-warn" data-testid="legal-advisory-callout">
                  <AlertTriangle size={15} style={{ flexShrink: 0, marginTop: 2 }} />
                  <span>
                    {lang === 'ta'
                      ? `${MANDATORY_LEGAL_ADVISORY_DISCLAIMER_TA} (${MANDATORY_LEGAL_ADVISORY_DISCLAIMER})`
                      : MANDATORY_LEGAL_ADVISORY_DISCLAIMER}
                  </span>
                </div>
              )}

              <p className="chat-text">{msg.content}</p>

              {msg.citations.length > 0 && (
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                  {msg.citations.map((cit) => (
                    <button
                      key={cit.citationId}
                      type="button"
                      className="citation-chip"
                      onClick={() => onInspectCitation(cit)}
                      data-testid={`citation-chip-${cit.citationId}`}
                      title={`Inspect ${cit.fileName}, ${cit.location} (SHA-256 ${cit.sha256Hash.slice(0, 12)}…)`}
                    >
                      <FileSearch size={12} />
                      <span>
                        [{cit.fileName}, {cit.location}]
                      </span>
                    </button>
                  ))}
                </div>
              )}
            </article>
          );
        })}

        <div ref={endRef} />
      </div>

      <div className="chat-composer-bar">
        {errorMsg && (
          <div className="callout callout-error" role="alert">
            <span>{errorMsg}</span>
          </div>
        )}

        <div className="prompt-chips" aria-label="Quick investigation prompts">
          {quickPrompts.map((qp) => (
            <button
              key={qp.label}
              type="button"
              className="prompt-chip"
              disabled={sending}
              onClick={() => void sendPrompt(qp.prompt)}
              data-testid={`quick-prompt-${qp.label.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`}
            >
              {qp.label}
            </button>
          ))}
        </div>

        <form onSubmit={handleSubmit} style={{ display: 'flex', gap: 8, alignItems: 'flex-end' }}>
          <textarea
            className="textarea"
            style={{ minHeight: 54, maxHeight: 120 }}
            placeholder={t('chatPlaceholder')}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={handleKeyDown}
            disabled={sending}
            aria-label={t('chatPlaceholder')}
            data-testid="chat-input"
          />
          <button
            type="submit"
            className="btn btn-primary"
            disabled={sending || !input.trim()}
            style={{ height: 54, padding: '0 16px' }}
            data-testid="chat-send-btn"
          >
            <Send size={15} />
            <span>{sending ? t('chatSendingBtn') : t('chatSendBtn')}</span>
          </button>
        </form>
      </div>
    </div>
  );
}
