import { useMemo, useState } from "react";
import { ClaudePanel } from "./ClaudePanel";
import { CursorPanel } from "./CursorPanel";
import { FileTreeSelectionContext } from "./FileTree";
import type { HarnessAgent } from "./global";

interface Props {
  agent: HarnessAgent;
  onAgentChange: (a: HarnessAgent) => void;
  projectRoot: string | null;
  onOpenFile: (path: string) => void;
  revealRequest?: { path: string; tick: number } | null;
  onRevealActive?: () => void;
  revealDisabled?: boolean;
}

export function GlobalPanel({
  agent,
  onAgentChange,
  projectRoot,
  onOpenFile,
  revealRequest,
  onRevealActive,
  revealDisabled,
}: Props) {
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const selectionValue = useMemo(
    () => ({ selectedPath, setSelectedPath }),
    [selectedPath]
  );

  return (
    <FileTreeSelectionContext.Provider value={selectionValue}>
    <div className="claude-panel">
      <div className="claude-panel-header">
        <span>Global</span>
        {onRevealActive && (
          <div className="tree-actions">
            <button
              title="Show active file in tree"
              onClick={onRevealActive}
              disabled={revealDisabled}
            >
              <i className="codicon codicon-target" />
            </button>
          </div>
        )}
      </div>
      <div className="agent-toggle" role="tablist">
        <button
          role="tab"
          aria-selected={agent === "claude"}
          className={`agent-toggle-btn${agent === "claude" ? " active" : ""}`}
          onClick={() => onAgentChange("claude")}
        >
          ./claude
        </button>
        <button
          role="tab"
          aria-selected={agent === "cursor"}
          className={`agent-toggle-btn${agent === "cursor" ? " active" : ""}`}
          onClick={() => onAgentChange("cursor")}
        >
          ./cursor
        </button>
      </div>
      {agent === "claude" ? (
        <ClaudePanel
          projectRoot={projectRoot}
          onOpenFile={onOpenFile}
          revealRequest={revealRequest}
          embedded
        />
      ) : (
        <CursorPanel
          projectRoot={projectRoot}
          onOpenFile={onOpenFile}
          revealRequest={revealRequest}
          embedded
        />
      )}
    </div>
    </FileTreeSelectionContext.Provider>
  );
}
