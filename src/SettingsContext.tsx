import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import type { AppSettings } from "./global";

const DEFAULTS: AppSettings = {
  maxJobs: 100,
  pulseWindowMin: 30,
  tapeMax: 30,
  historyMax: 600,
  skillsMax: 40,
  relayUrl: "",
  contextLimitPct: 70,
  contextMode: "banner",
};

interface SettingsCtx {
  settings: AppSettings;
  // Persists the patch via IPC (main clamps) and adopts the clamped result.
  update: (patch: Partial<AppSettings>) => Promise<AppSettings>;
}

const Ctx = createContext<SettingsCtx>({
  settings: DEFAULTS,
  update: async () => DEFAULTS,
});

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<AppSettings>(DEFAULTS);

  useEffect(() => {
    void window.api.settingsGet().then(setSettings);
  }, []);

  const update = useCallback(async (patch: Partial<AppSettings>) => {
    const next = await window.api.settingsSet(patch);
    setSettings(next);
    return next;
  }, []);

  return <Ctx.Provider value={{ settings, update }}>{children}</Ctx.Provider>;
}

export function useSettings(): SettingsCtx {
  return useContext(Ctx);
}
