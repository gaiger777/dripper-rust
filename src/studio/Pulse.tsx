import type { CliProfile, Job } from "../global";
import { useT } from "../i18n/LocaleContext";
import { ActivityTimeline } from "./ActivityTimeline";
import { AgentRollup } from "./AgentRollup";
import { HotFilesAndTools } from "./HotFilesAndTools";
import { RouterDecisionLog } from "./RouterDecisionLog";
import { TokenCostMeter } from "./TokenCostMeter";
import { ToolCallTape } from "./ToolCallTape";

interface Props {
  projectRoot: string | null;
  profiles: CliProfile[];
  jobs: Job[];
  selectedJobId: string | null;
  showAllFolders: boolean;
}

export function Pulse({
  projectRoot,
  profiles,
  jobs,
  selectedJobId,
  showAllFolders,
}: Props) {
  const t = useT();
  const router = profiles[0] ?? null;
  const routerCanHeadless =
    router && router.headlessArgs && router.headlessArgs.length > 0;

  return (
    <div className="pulse">
      <header className="pulse-head">
        <div className="pulse-title-row">
          <span className="pulse-title">{t("pulse.title")}</span>
          <span className="pulse-subtitle">{t("pulse.subtitle")}</span>
        </div>
        <div className="pulse-sub">
          {t("pulse.cliCount", { n: profiles.length })}&nbsp;
          {router ? (
            <span
              className={`pulse-router${routerCanHeadless ? "" : " disabled"}`}
            >
              {router.label}
              {!routerCanHeadless && t("pulse.routerNoHeadless")}
            </span>
          ) : (
            t("pulse.routerNone")
          )}
        </div>
      </header>

      <div className="pulse-grid">
        <ToolCallTape
          projectRoot={projectRoot}
          profiles={profiles}
          showAllFolders={showAllFolders}
        />
        <div className="pulse-row two-col">
          <AgentRollup jobs={jobs} profiles={profiles} />
          <HotFilesAndTools
            projectRoot={projectRoot}
            profiles={profiles}
            jobs={jobs}
            showAllFolders={showAllFolders}
          />
        </div>
        <TokenCostMeter
          jobs={jobs}
          profiles={profiles}
          currentJobId={selectedJobId}
        />
        <RouterDecisionLog jobs={jobs} profiles={profiles} />
        <ActivityTimeline
          projectRoot={projectRoot}
          profiles={profiles}
          showAllFolders={showAllFolders}
        />
      </div>
    </div>
  );
}
