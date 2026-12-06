import { useT } from "./i18n/LocaleContext";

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
  const t = useT();
  if (tabs.length === 0) return null;
  return (
    <div className="tab-bar">
      {tabs.map((tab) => {
        const isActive = tab.path === activePath;
        return (
          <div
            key={tab.path}
            className={
              "tab" + (isActive ? " active" : "") + (tab.dirty ? " dirty" : "")
            }
            onClick={() => onSelect(tab.path)}
            onAuxClick={(e) => {
              if (e.button === 1) onClose(tab.path);
            }}
            title={tab.path}
          >
            <span className="tab-name">{tab.name}</span>
            <button
              className="tab-close"
              onClick={(e) => {
                e.stopPropagation();
                onClose(tab.path);
              }}
              aria-label={t("tab.close")}
              title={t("tab.closeTip")}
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
