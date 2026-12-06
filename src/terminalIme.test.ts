import { describe, expect, it } from "vitest";
import { computeImeReplacementWrite } from "./terminalIme";

describe("computeImeReplacementWrite", () => {
  it("turns WKWebView Korean replacement text into backspace plus composed syllable", () => {
    expect(computeImeReplacementWrite("ㅎ", "하")).toBe("\x7f하");
  });

  it("replaces only the previous composing tail", () => {
    expect(computeImeReplacementWrite("안녕ㅎ", "안녕하")).toBe("\x7f하");
  });
});
