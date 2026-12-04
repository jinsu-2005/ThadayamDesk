import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { TRANSLATIONS, type TranslationKey, type UiLanguage } from './translations';
import { I18nContext } from './useI18n';

const STORAGE_KEY = 'thadayam_ui_lang';

function loadInitialLang(): UiLanguage {
  if (typeof window === 'undefined') return 'en';
  try {
    const saved = window.localStorage?.getItem(STORAGE_KEY);
    if (saved === 'en' || saved === 'ta') return saved;
  } catch {
    // Ignore storage issues
  }
  return 'en';
}

export function I18nProvider({ children }: { children: ReactNode }) {
  const [lang, setLangState] = useState<UiLanguage>(loadInitialLang);

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  const setLang = useCallback((next: UiLanguage) => {
    setLangState(next);
    try {
      window.localStorage?.setItem(STORAGE_KEY, next);
    } catch {
      // Ignore storage errors
    }
  }, []);

  const toggleLang = useCallback(() => {
    setLangState((prev) => {
      const next: UiLanguage = prev === 'en' ? 'ta' : 'en';
      try {
        window.localStorage?.setItem(STORAGE_KEY, next);
      } catch {
        // Ignore storage errors
      }
      return next;
    });
  }, []);

  const t = useCallback(
    (key: TranslationKey): string => {
      return TRANSLATIONS[lang][key] ?? TRANSLATIONS.en[key];
    },
    [lang],
  );

  return (
    <I18nContext.Provider value={{ lang, setLang, toggleLang, t }}>{children}</I18nContext.Provider>
  );
}
