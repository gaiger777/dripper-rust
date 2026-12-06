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
  // Stand-in for xterm's own (bubble-phase) listeners: anything reaching them
  // would be sent a second time.
  ta.addEventListener("input", (e) => xtermSaw.push((e as InputEvent).data ?? ""));
  ta.addEventListener("compositionend", (e) => xtermSaw.push((e as CompositionEvent).data));
  const term = {
    cols: 80,
    rows: 24,
    buffer: { active: { cursorX: 0, cursorY: 0 } },
    onRender: () => ({ dispose() {} }),
  };
  const ime = attachIme(term as never, host, (d) => sent.push(d));
  const input = (inputType: string, data: string | null, isComposing = false) => {
    ta.dispatchEvent(new InputEvent("beforeinput", { inputType, data, isComposing, cancelable: true, bubbles: true }));
    ta.dispatchEvent(new InputEvent("input", { inputType, data, isComposing, bubbles: true }));
  };
  const key = (k: string, keyCode = 0) =>
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: k, keyCode, bubbles: true, cancelable: true }));
  // happy-dom's CompositionEvent ignores the `data` init field.
  const comp = (type: string, data: string) => {
    const e = new CompositionEvent(type, { data, bubbles: true });
    Object.defineProperty(e, "data", { value: data });
    ta.dispatchEvent(e);
  };
  return { sent, xtermSaw, input, key, comp, ime, ta };
}

describe("IME under WKWebView (insertText / insertReplacementText)", () => {
  it("sends only committed syllables", () => {
    const t = setup();
    // 하늘 typed on 2-set: ㅎ 하 → (new syllable) ㄴ 느 늘
    t.input("insertText", "ㅎ");
    t.input("insertReplacementText", "하");
    t.input("insertText", "ㄴ");
    t.input("insertReplacementText", "느");
    t.input("insertReplacementText", "늘");
    expect(t.sent).toEqual(["하"]);
    t.key(" ", 32);
    expect(t.sent).toEqual(["하", "늘"]);
    expect(t.xtermSaw).toEqual([]);
  });

  it("drops an uncommitted jamo on backspace without touching the PTY", () => {
    const t = setup();
    t.input("insertText", "ㅎ");
    t.input("deleteContentBackward", null);
    t.key("a", 65);
    expect(t.sent).toEqual([]);
  });

  it("commits before an IME Enter and submits", () => {
    const t = setup();
    t.input("insertText", "ㄱ");
    t.input("insertReplacementText", "가");
    t.key("Enter", 229);
    expect(t.sent).toEqual(["가", "\r"]);
  });

  it("commits on blur", () => {
    const t = setup();
    t.input("insertText", "ㄷ");
    t.input("insertReplacementText", "다");
    t.ta.dispatchEvent(new FocusEvent("blur"));
    expect(t.sent).toEqual(["다"]);
  });

  it("leaves plain ASCII to xterm", () => {
    const t = setup();
    t.input("insertText", "a");
    expect(t.sent).toEqual([]);
    expect(t.xtermSaw).toEqual(["a"]);
  });
});

describe("IME with composition events", () => {
  it("sends compositionend text once", () => {
    const t = setup();
    t.comp("compositionstart", "");
    t.comp("compositionupdate", "ㅎ");
    t.comp("compositionupdate", "한");
    t.comp("compositionend", "한");
    expect(t.sent).toEqual(["한"]);
    expect(t.xtermSaw).toEqual([]);
  });
});
