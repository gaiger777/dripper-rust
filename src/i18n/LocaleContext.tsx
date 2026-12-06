import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { MESSAGES, format, type Locale } from "./messages";

interface LocaleCtx {
  locale: Locale;
  setLocale: (l: Locale) => void;
  t: (key: string, args?: Record<string, string | number>) => string;
}

const Ctx = createContext<LocaleCtx | null>(null);

export function LocaleProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>("en");

  useEffect(() => {
    void window.api.localeGet().then((l) => setLocaleState(l));
  }, []);

  const setLocale = useCallback((l: Locale) => {
    setLocaleState(l);
    void window.api.localeSet(l);
  }, []);

  const t = useCallback(
    (key: string, args?: Record<string, string | number>) => {
      const dict = MESSAGES[locale] ?? MESSAGES.en;
      const tpl = dict[key] ?? MESSAGES.en[key];
      if (tpl === undefined) return key;
      return format(tpl, args);
    },
    [locale]
  );

  const value = useMemo(() => ({ locale, setLocale, t }), [locale, setLocale, t]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useLocale(): LocaleCtx {
  const v = useContext(Ctx);
  if (!v) throw new Error("useLocale must be used inside <LocaleProvider>");
  return v;
}

export function useT(): LocaleCtx["t"] {
  return useLocale().t;
}
