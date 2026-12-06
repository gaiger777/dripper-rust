import { useEffect, useState } from "react";
import type { CliFormat, CliProfile } from "../global";
import {
  argsToString,
  defaultMdRoot,
  inferFormat,
  parseArgsString,
} from "./profiles";
import { useT } from "../i18n/LocaleContext";

interface Props {
  profile: CliProfile | null;
  onSave: (profile: Partial<CliProfile>) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
  onClose: () => void;
}

const FORMAT_KEYS: Record<CliFormat, string> = {
  claude: "profile.format.claude",
  cursor: "profile.format.cursor",
  agy: "profile.format.agy",
  codex: "profile.format.codex",
  "single-file": "profile.format.singleFile",
  none: "profile.format.none",
};

export function ProfileDialog({ profile, onSave, onDelete, onClose }: Props) {
  const t = useT();
  const editing = profile !== null;
  const [label, setLabel] = useState(profile?.label ?? "");
  const [cmd, setCmd] = useState(profile?.cmd ?? "");
  const [argsStr, setArgsStr] = useState(argsToString(profile?.args ?? []));
  const [headlessArgsStr, setHeadlessArgsStr] = useState(
    argsToString(profile?.headlessArgs ?? [])
  );
  const [format, setFormat] = useState<CliFormat>(profile?.format ?? "none");
  const [mdRoot, setMdRoot] = useState(
    profile?.mdRoot ?? defaultMdRoot("none") ?? ""
  );
  const [touchedMdRoot, setTouchedMdRoot] = useState(false);
  const [touchedFormat, setTouchedFormat] = useState(false);
  const [saving, setSaving] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  // claude/cursor/agy/codex each read a fixed path the CLI dictates (.claude,
  // .cursor, GEMINI.md, AGENTS.md) — editing it only breaks Studio scaffolding,
  // so the field is locked to the convention. single-file is user-defined (its
  // whole point is picking the file, e.g. CONVENTIONS.md vs AGENTS.md).
  const mdRootFixed = format !== "single-file" && format !== "none";

  useEffect(() => {
    // A fixed-convention format always forces its default (even over a custom
    // value carried in from a prior single-file pick); single-file only
    // auto-fills until the user edits it.
    if (mdRootFixed || !touchedMdRoot) {
      setMdRoot(defaultMdRoot(format) ?? "");
    }
  }, [format, touchedMdRoot, mdRootFixed]);

  // For a new profile, infer the Studio integration style from the command as
  // the user types it, so claude/cursor/agy auto-select. A manual radio
  // pick (touchedFormat) or editing an existing profile wins.
  useEffect(() => {
    if (editing || touchedFormat) return;
    setFormat(inferFormat(cmd));
  }, [cmd, editing, touchedFormat]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const submit = async () => {
    setErr(null);
    setSaving(true);
    try {
      await onSave({
        id: profile?.id,
        label: label.trim(),
        cmd: cmd.trim(),
        args: parseArgsString(argsStr),
        headlessArgs: parseArgsString(headlessArgsStr),
        format,
        mdRoot: format === "none" ? null : mdRoot.trim() || defaultMdRoot(format),
      });
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setSaving(false);
    }
  };

  const removeProfile = async () => {
    if (!profile) return;
    const ok = confirm(t("profile.delete.confirm", { label: profile.label }));
    if (!ok) return;
    setSaving(true);
    try {
      await onDelete(profile.id);
      onClose();
    } catch (e) {
      setErr(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="cli-dialog-backdrop" onClick={onClose}>
      <div
        className="cli-dialog"
        role="dialog"
        aria-modal="true"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="cli-dialog-head">
          <div className="cli-dialog-title">
            {editing ? t("profile.title.edit") : t("profile.title.add")}
          </div>
          <button
            className="cli-dialog-close"
            onClick={onClose}
            aria-label={t("profile.close")}
          >
            ×
          </button>
        </header>

        <div className="cli-dialog-body">
          <label className="cli-field">
            <span>{t("profile.label")}</span>
            <input
              type="text"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              placeholder="claude (opus)"
            />
          </label>

          <label className="cli-field">
            <span>{t("profile.command")}</span>
            <input
              type="text"
              value={cmd}
              onChange={(e) => setCmd(e.target.value)}
              placeholder="claude"
            />
          </label>

          <label className="cli-field">
            <span>{t("profile.args")}</span>
            <input
              type="text"
              value={argsStr}
              onChange={(e) => setArgsStr(e.target.value)}
              placeholder="--model claude-opus-4-7"
            />
          </label>

          <label className="cli-field">
            <span>{t("profile.headlessArgs")}</span>
            <input
              type="text"
              value={headlessArgsStr}
              onChange={(e) => setHeadlessArgsStr(e.target.value)}
              placeholder="--print"
            />
            <small className="cli-field-hint">
              {t("profile.headlessArgs.hint")} <code>--print</code>
            </small>
          </label>

          <fieldset className="cli-field cli-field-radio">
            <legend>{t("profile.format.legend")}</legend>
            {(["claude", "cursor", "agy", "codex", "none"] as CliFormat[]).map((f) => (
              <label key={f} className="cli-radio">
                <input
                  type="radio"
                  name="format"
                  value={f}
                  checked={format === f}
                  onChange={() => {
                    setFormat(f);
                    setTouchedFormat(true);
                  }}
                />
                <span>{t(FORMAT_KEYS[f])}</span>
              </label>
            ))}
          </fieldset>

          {format !== "none" && (
            <label className="cli-field">
              <span>
                {format === "single-file" || format === "agy" || format === "codex"
                  ? t("profile.mdRoot.file")
                  : t("profile.mdRoot.folder")}
              </span>
              <input
                type="text"
                value={mdRoot}
                disabled={mdRootFixed}
                onChange={(e) => {
                  setMdRoot(e.target.value);
                  setTouchedMdRoot(true);
                }}
                placeholder={defaultMdRoot(format) ?? ""}
              />
              <small className="cli-field-hint">
                {mdRootFixed
                  ? t("profile.mdRoot.fixed.hint")
                  : t("profile.mdRoot.file.hint")}
              </small>
            </label>
          )}

          {err && <div className="cli-dialog-error">{err}</div>}
        </div>

        <footer className="cli-dialog-foot">
          {editing && (
            <button
              className="acm-btn cli-dialog-delete"
              onClick={removeProfile}
              disabled={saving}
            >
              {t("profile.delete")}
            </button>
          )}
          <span className="cli-dialog-spacer" />
          <button className="acm-btn" onClick={onClose} disabled={saving}>
            {t("profile.cancel")}
          </button>
          <button
            className="acm-btn primary"
            onClick={submit}
            disabled={saving || !label.trim() || !cmd.trim()}
          >
            {saving ? t("profile.saving") : t("profile.save")}
          </button>
        </footer>
      </div>
    </div>
  );
}
