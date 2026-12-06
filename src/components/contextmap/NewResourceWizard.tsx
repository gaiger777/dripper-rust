import { useMemo, useState } from "react";
import type {
  CreatableResourceKind,
  CreateResourceArgs,
  HarnessAgent,
} from "../../global";
import { useT } from "../../i18n/LocaleContext";
import { templatesFor, type TemplateOption } from "../../harness/templates";

interface Props {
  agent: HarnessAgent;
  projectRoot: string | null;
  onClose: () => void;
  onCreated: (path: string) => void;
}

interface KindOption {
  id: CreatableResourceKind;
  labelKey: string;
  descKey: string;
}

const CLAUDE_KIND_OPTIONS: KindOption[] = [
  { id: "skill", labelKey: "wizard.kind.skill", descKey: "wizard.kind.skill.claude.desc" },
  { id: "agent", labelKey: "wizard.kind.agent", descKey: "wizard.kind.agent.desc" },
  { id: "command", labelKey: "wizard.kind.command", descKey: "wizard.kind.command.desc" },
  { id: "claudemd", labelKey: "wizard.kind.claudemd", descKey: "wizard.kind.claudemd.desc" },
];

const CURSOR_KIND_OPTIONS: KindOption[] = [
  { id: "skill", labelKey: "wizard.kind.skill", descKey: "wizard.kind.skill.cursor.desc" },
  { id: "rule", labelKey: "wizard.kind.rule", descKey: "wizard.kind.rule.desc" },
  { id: "agentsmd", labelKey: "wizard.kind.agentsmd", descKey: "wizard.kind.agentsmd.desc" },
];

export function NewResourceWizard({
  agent,
  projectRoot,
  onClose,
  onCreated,
}: Props) {
  const t = useT();
  const kindOptions = agent === "claude" ? CLAUDE_KIND_OPTIONS : CURSOR_KIND_OPTIONS;
  const [step, setStep] = useState<1 | 2 | 3 | 4>(1);
  const [kind, setKind] = useState<CreatableResourceKind>(kindOptions[0].id);
  const [scope, setScope] = useState<"global" | "project">("global");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [template, setTemplate] = useState<TemplateOption | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const templates = useMemo(() => templatesFor(kind, t), [kind, t]);
  const nameValid = /^[a-z][a-z0-9-]*$/.test(name);
  const needsName = kind !== "claudemd" && kind !== "agentsmd";
  const projectOnly = kind === "agentsmd";

  const canNext = (s: number): boolean => {
    if (s === 1) return true;
    if (s === 2) return scope === "global" || !!projectRoot;
    if (s === 3) return !needsName || nameValid;
    return !!template;
  };

  const submit = async () => {
    setError(null);
    setSubmitting(true);
    try {
      const body = template?.body(name || "doc", description) ?? "";
      const args: CreateResourceArgs = {
        agent,
        scope: projectOnly ? "project" : scope,
        kind,
        name: needsName ? name : kind === "agentsmd" ? "AGENTS" : "CLAUDE",
        description,
        body,
      };
      const result = await window.api.createResource(args);
      onCreated(result.path);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="wizard-overlay" role="dialog" aria-modal="true">
      <div className="wizard-panel">
        <header className="wizard-head">
          <span>{t("wizard.title", { agent })}</span>
          <button className="wizard-close" onClick={onClose} aria-label={t("wizard.close")}>
            ×
          </button>
        </header>
        <ol className="wizard-steps">
          {[1, 2, 3, 4].map((n) => (
            <li key={n} className={n === step ? "active" : n < step ? "done" : ""}>
              {n}
            </li>
          ))}
        </ol>

        {step === 1 && (
          <section className="wizard-body">
            <h3>{t("wizard.step1.heading")}</h3>
            <div className="wizard-grid">
              {kindOptions.map((opt) => (
                <button
                  key={opt.id}
                  className={`wizard-card${kind === opt.id ? " selected" : ""}`}
                  onClick={() => {
                    setKind(opt.id);
                    setTemplate(null);
                    if (opt.id === "agentsmd") setScope("project");
                  }}
                >
                  <strong>{t(opt.labelKey)}</strong>
                  <small>{t(opt.descKey)}</small>
                </button>
              ))}
            </div>
          </section>
        )}

        {step === 2 && (
          <section className="wizard-body">
            <h3>{t("wizard.step2.heading")}</h3>
            <div className="wizard-grid two">
              <button
                className={`wizard-card${scope === "global" ? " selected" : ""}`}
                disabled={projectOnly}
                onClick={() => !projectOnly && setScope("global")}
                title={projectOnly ? t("wizard.agentsProjectOnly") : ""}
              >
                <strong>{t("wizard.scope.global")}</strong>
                <small>{t("wizard.scope.global.sub", { agent })}</small>
              </button>
              <button
                className={`wizard-card${scope === "project" ? " selected" : ""}`}
                disabled={!projectRoot}
                onClick={() => projectRoot && setScope("project")}
                title={projectRoot ? "" : t("harness.wizard.projectDisabled")}
              >
                <strong>{t("wizard.scope.project")}</strong>
                <small>{projectRoot ?? t("harness.wizard.projectDisabled")}</small>
              </button>
            </div>
          </section>
        )}

        {step === 3 && (
          <section className="wizard-body">
            <h3>
              {needsName ? t("wizard.step3.heading.name") : t("wizard.step3.heading.body")}
            </h3>
            {needsName && (
              <>
                <label className="wizard-field">
                  <span>name</span>
                  <input
                    autoFocus
                    value={name}
                    onChange={(e) => setName(e.target.value.toLowerCase())}
                    placeholder={kind === "rule" ? "my-rule" : "my-skill"}
                  />
                  <small className={nameValid || !name ? "" : "bad"}>
                    {t("harness.wizard.kebabHint")}
                  </small>
                </label>
                <label className="wizard-field">
                  <span>description</span>
                  <input
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                    placeholder={
                      kind === "rule"
                        ? t("wizard.step3.placeholder.ruleDesc")
                        : t("wizard.step3.placeholder.skillDesc")
                    }
                  />
                  <small>{t("harness.wizard.descriptionHint")}</small>
                </label>
                <pre className="wizard-preview">
                  {kind === "rule"
                    ? `---\ndescription: ${description}\nglobs: \nalwaysApply: false\n---`
                    : `---\nname: ${name || "my-skill"}\ndescription: ${description}\n---`}
                </pre>
              </>
            )}
            {!needsName && (
              <p className="wizard-hint">
                {kind === "claudemd"
                  ? t("wizard.step3.hint.claude")
                  : t("wizard.step3.hint.cursor")}
              </p>
            )}
          </section>
        )}

        {step === 4 && (
          <section className="wizard-body">
            <h3>{t("wizard.step4.heading")}</h3>
            <div className="wizard-grid">
              {templates.map((opt) => (
                <button
                  key={opt.id}
                  className={`wizard-card${template?.id === opt.id ? " selected" : ""}`}
                  onClick={() => setTemplate(opt)}
                >
                  <strong>{opt.label}</strong>
                  <small>{opt.description}</small>
                </button>
              ))}
            </div>
            {error && <div className="wizard-error">{error}</div>}
          </section>
        )}

        <footer className="wizard-foot">
          <button onClick={onClose} className="wizard-btn ghost">
            {t("wizard.cancel")}
          </button>
          <div className="wizard-foot-right">
            {step > 1 && (
              <button
                className="wizard-btn"
                onClick={() => setStep((s) => (s - 1) as 1 | 2 | 3 | 4)}
              >
                {t("wizard.prev")}
              </button>
            )}
            {step < 4 ? (
              <button
                className="wizard-btn primary"
                disabled={!canNext(step)}
                onClick={() => setStep((s) => (s + 1) as 1 | 2 | 3 | 4)}
              >
                {t("wizard.next")}
              </button>
            ) : (
              <button
                className="wizard-btn primary"
                disabled={!template || submitting}
                onClick={submit}
              >
                {submitting ? t("wizard.creating") : t("wizard.create")}
              </button>
            )}
          </div>
        </footer>
      </div>
    </div>
  );
}
