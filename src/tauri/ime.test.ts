// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { attachIme } from "./ime";

function setup() {
  const host = document.createElement("div");
  const ta = document.createElement("textarea");
  ta.className = "xterm-helper-textarea";
  host.appendChild(ta);
  document.body.appendChild(host);
  const sent: string[] = [];
  const xtermSaw: string[] = [];
  // Stand-in for xterm's own listeners, registered on the textarea FIRST and in
  // the capture phase like the real ones: anything reaching them would be sent
  // a second time.
  ta.addEventListener("input", (e) => xtermSaw.push(`input:${(e as InputEvent).data ?? ""}`), true);
  ta.addEventListener(
    "keydown",
    (e) => {
      const k = e as KeyboardEvent;
      if (k.keyCode === 229) xtermSaw.push(`keydown229:${k.key}`);
    },
    true
  );
  ta.addEventListener("compositionend", (e) => xtermSaw.push(`compositionend:${(e as CompositionEvent).data}`));
  const term = {
    cols: 80,
    rows: 24,
    buffer: { active: { cursorX: 0, cursorY: 0 } },
    onRender: () => ({ dispose() {} }),
  };
  const ime = attachIme(term as never, host, (d) => sent.push(d));

  // What the IME does to the textarea, then the event WebKit fires.
  const setValue = (v: string, inputType = "insertText", data: string | null = null) => {
    ta.value = v;
    ta.dispatchEvent(new InputEvent("input", { inputType, data, bubbles: true }));
  };
  // Append a jamo that starts a new syllable / replace the composing syllable.
  const ins = (ch: string) => setValue(ta.value + ch, "insertText", ch);
  const rep = (ch: string) =>
    setValue(Array.from(ta.value).slice(0, -1).join("") + ch, "insertReplacementText", ch);
  const key = (k: string, keyCode: number, type = "keydown") =>
    ta.dispatchEvent(new KeyboardEvent(type, { key: k, keyCode, bubbles: true, cancelable: true }));
  const imeKey = (k = "Process") => key(k, 229);
  // happy-dom's CompositionEvent ignores the `data` init field.
  const comp = (type: string, data: string) => {
    const e = new CompositionEvent(type, { data, bubbles: true });
    Object.defineProperty(e, "data", { value: data });
    ta.dispatchEvent(e);
  };
  return { sent, xtermSaw, setValue, ins, rep, key, imeKey, comp, ime, ta };
}

describe("IME under WKWebView (insertText / insertReplacementText)", () => {
  it("sends only committed syllables: 도레미", () => {
    const t = setup();
    // 2-set: ㄷ ㅗ ㄹ ㅔ ㅁ ㅣ → ㄷ 도 돌 | 도+레 렘 | 레+미
    t.imeKey(); t.ins("ㄷ");
    t.imeKey(); t.rep("도");
    t.imeKey(); t.rep("돌");
    t.imeKey(); t.rep("도"); t.ins("레");
    t.imeKey(); t.rep("렘");
    t.imeKey(); t.rep("레"); t.ins("미");
    expect(t.sent.join("")).toBe("도레");
    t.key(" ", 32);
    expect(t.sent.join("")).toBe("도레미");
    expect(t.xtermSaw).toEqual([]);
  });

  it("Shift for a double consonant does not commit the syllable", () => {
    const t = setup();
    t.imeKey(); t.ins("ㄱ");
    t.imeKey(); t.rep("가");
    t.key("Shift", 16);
    t.imeKey(); t.rep("갔");
    expect(t.sent).toEqual([]);
    t.key("Enter", 13);
    expect(t.sent.join("")).toBe("갔");
  });

  it("drops an uncommitted jamo on IME backspace without touching the PTY", () => {
    const t = setup();
    t.imeKey(); t.ins("ㅎ");
    t.imeKey("Backspace"); t.setValue("", "deleteContentBackward");
    t.key("a", 65);
    expect(t.sent).toEqual([]);
  });

  it("commits before an IME Enter and submits, ignoring the IME's own commit", () => {
    const t = setup();
    t.imeKey(); t.ins("ㄱ");
    t.imeKey(); t.rep("가");
    t.key("Enter", 229);
    t.setValue("가\n", "insertLineBreak");
    t.key("Enter", 229, "keyup");
    expect(t.sent).toEqual(["가", "\r"]);
    expect(t.ta.value).toBe("");
  });

  it("commits on blur", () => {
    const t = setup();
    t.imeKey(); t.ins("ㄷ");
    t.imeKey(); t.rep("다");
    t.ta.dispatchEvent(new FocusEvent("blur"));
    expect(t.sent).toEqual(["다"]);
  });

  it("sends ASCII typed through the IME (digits under the Korean source)", () => {
    const t = setup();
    t.imeKey(); t.ins("1");
    expect(t.sent).toEqual(["1"]);
    t.key("1", 229, "keyup");
    expect(t.ta.value).toBe("");
  });
});

describe("IME with composition events", () => {
  it("sends compositionend text once", async () => {
    const t = setup();
    t.comp("compositionstart", "");
    t.setValue("ㅎ", "insertCompositionText");
    t.comp("compositionupdate", "ㅎ");
    t.setValue("한", "insertCompositionText");
    t.comp("compositionupdate", "한");
    t.comp("compositionend", "한");
    await new Promise((r) => setTimeout(r, 0));
    expect(t.sent).toEqual(["한"]);
    expect(t.xtermSaw).toEqual([]);
  });

  it("splits syllables across back-to-back compositions", async () => {
    const t = setup();
    t.comp("compositionstart", "");
    t.setValue("돌", "insertCompositionText");
    t.setValue("도", "insertCompositionText");
    t.comp("compositionend", "도");
    t.comp("compositionstart", "");
    t.setValue("도레", "insertCompositionText");
    expect(t.sent).toEqual(["도"]);
    await new Promise((r) => setTimeout(r, 0));
    expect(t.sent).toEqual(["도"]);
  });
});
