import { useEffect, useState } from "react";
import { Terminal } from "./Terminal";
import { basename } from "./FileTree";
import { PromptEditor } from "./PromptEditor";

type TerminalKey = "claude" | "cursor";

interface Spec {
  key: TerminalKey;
  label: string;
  cmd: string;
  args: string[];
}

const SPECS: Spec[] = [
  { key: "claude", label: "claude", cmd: "d_claude", args: [] },
  { key: "cursor", label: "cursor-agent", cmd: "cursor-agent", args: [] },
];

interface Props {
  root: string;
}

type FlagMap = Record<TerminalKey, boolean>;
type CountMap = Record<TerminalKey, number>;

const initialFlags = (): FlagMap => ({ claude: false, cursor: false });
const initialCounts = (): CountMap => ({ claude: 0, cursor: 0 });

export function TerminalTabs({ root }: Props) {
  const [active, setActive] = useState<TerminalKey>("claude");
  const [exited, setExited] = useState<FlagMap>(initialFlags);
  const [nonce, setNonce] = useState<CountMap>(initialCounts);

  useEffect(() => {
    setExited(initialFlags());
    setNonce(initialCounts());
  }, [root]);

  useEffect(() => {
    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{ target: string }>).detail;
      if (detail?.target === "claude" || detail?.target === "cursor") {
        setActive(detail.target);
      }
    };
    window.addEventListener("dripper:focus-terminal", handler);
    return () => window.removeEventListener("dripper:focus-terminal", handler);
  }, []);

  const restart = (key: TerminalKey) => {
    setActive(key);
    setExited((s) => ({ ...s, [key]: false }));
    setNonce((s) => ({ ...s, [key]: s[key] + 1 }));
  };

  return (
    <>
      <div className="panel-header">
        <div className="terminal-tab-bar" role="tablist">
          {SPECS.map((s) => (
            <div key={s.key} className="terminal-tab-group">
              <button
                role="tab"
                aria-selected={active === s.key}
                className={`terminal-tab${active === s.key ? " active" : ""}`}
                onClick={() => setActive(s.key)}
                title={`${s.cmd} · ${basename(root)}`}
              >
                {s.label}
              </button>
              {exited[s.key] && (
                <button
                  className="terminal-tab-restart"
                  onClick={() => restart(s.key)}
                  title={`Restart ${s.cmd}`}
                  aria-label={`Restart ${s.cmd}`}
                >
                  ↻
                </button>
              )}
            </div>
          ))}
        </div>
      </div>
      <div className="panel-body terminal-panel-body">
        {SPECS.map((s) => (
          <div
            key={s.key}
            className={`terminal-slot${active === s.key ? "" : " inactive"}`}
          >
            <Terminal
              key={`${root}:${s.key}:${nonce[s.key]}`}
              cwd={root}
              cmd={s.cmd}
              args={s.args}
              targetKey={s.key}
              onExit={() => setExited((st) => ({ ...st, [s.key]: true }))}
            />
          </div>
        ))}
      </div>
      <PromptEditor target={active} />
    </>
  );
}
