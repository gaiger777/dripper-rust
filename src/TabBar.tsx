interface TabInfo {
  path: string;
  name: string;
  dirty?: boolean;
}

interface Props {
  tabs: TabInfo[];
  activePath: string | null;
  onSelect: (path: string) => void;
  onClose: (path: string) => void;
}

export function TabBar({ tabs, activePath, onSelect, onClose }: Props) {
  if (tabs.length === 0) return null;
  return (
    <div className="tab-bar">
      {tabs.map((t) => {
        const isActive = t.path === activePath;
        return (
          <div
            key={t.path}
            className={
              "tab" + (isActive ? " active" : "") + (t.dirty ? " dirty" : "")
            }
            onClick={() => onSelect(t.path)}
            onAuxClick={(e) => {
              if (e.button === 1) onClose(t.path);
            }}
            title={t.path}
          >
            <span className="tab-name">{t.name}</span>
            <button
              className="tab-close"
              onClick={(e) => {
                e.stopPropagation();
                onClose(t.path);
              }}
              aria-label="Close tab"
              title="Close (⌘W)"
            >
              <span className="tab-close-x codicon codicon-close" />
              <span className="tab-close-dot codicon codicon-circle-filled" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
