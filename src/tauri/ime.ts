import type { Terminal } from "@xterm/xterm";

// Korean (any) IME for xterm under WKWebView.
//
// WKWebView does not reliably emit compositionstart/update/end for the macOS
// Korean input source: it fires `input` with inputType insertText for the first
// jamo and insertReplacementText for every recomposition (ㅎ → 하 → 한). xterm
// only forwards insertText, so the PTY used to receive just the first jamo.
//
// Do what native terminals (Terminal.app, iTerm2) do instead of patching the
// PTY with backspaces: keep the syllable being composed LOCAL (drawn as an
// overlay at the cursor) and send it to the PTY only once it is committed —
// when the next syllable starts, a non-IME key is pressed, or focus leaves.
// The PTY never sees an uncommitted jamo, so there is nothing to erase and no
// timing dependency on how the TUI (Ink) chunks stdin. Composition events, if
// WebKit does send them, drive the same state machine.

const IME_TEXT = /[^\x00-\x7f]/;

export interface ImeController {
  dispose(): void;
}

export function attachIme(
  term: Terminal,
  host: HTMLElement,
  send: (data: string) => void
): ImeController {
  const ta = host.querySelector<HTMLTextAreaElement>(".xterm-helper-textarea");
  if (!ta) return { dispose() {} };

  let pending = "";
  const debug = localStorage.getItem("dripper.imeDebug") === "1";
  const log = (...a: unknown[]) => {
    if (debug) console.log("[ime]", ...a);
  };

  const overlay = document.createElement("span");
  overlay.className = "terminal-ime-preview";
  host.appendChild(overlay);

  const render = () => {
    if (!pending) {
      overlay.style.display = "none";
      return;
    }
    const screen = host.querySelector<HTMLElement>(".xterm-screen");
    if (!screen) return;
    const cellW = screen.clientWidth / term.cols;
    const cellH = screen.clientHeight / term.rows;
    const buf = term.buffer.active;
    const hostRect = host.getBoundingClientRect();
    const screenRect = screen.getBoundingClientRect();
    overlay.textContent = pending;
    overlay.style.display = "block";
    overlay.style.left = `${screenRect.left - hostRect.left + host.scrollLeft + buf.cursorX * cellW}px`;
    overlay.style.top = `${screenRect.top - hostRect.top + host.scrollTop + buf.cursorY * cellH}px`;
    overlay.style.height = `${cellH}px`;
    overlay.style.lineHeight = `${cellH}px`;
  };

  const setPending = (s: string) => {
    pending = s;
    render();
  };

  const commit = () => {
    if (!pending) return;
    log("commit", JSON.stringify(pending));
    const s = pending;
    setPending("");
    send(s);
  };

  // Everything below runs in the CAPTURE phase on the textarea so xterm's own
  // input/composition handlers never see IME text (they would send it again).
  const swallow = (e: Event) => {
    e.stopImmediatePropagation();
    e.preventDefault();
    ta.value = "";
  };

  const onBeforeInput = (e: Event) => {
    const ie = e as InputEvent;
    const data = ie.data ?? "";
    log(ie.inputType, JSON.stringify(data), "composing:", ie.isComposing, "pending:", pending);
    switch (ie.inputType) {
      case "insertReplacementText":
      case "insertCompositionText":
        swallow(e);
        setPending(data);
        return;
      case "insertText":
        if (!IME_TEXT.test(data) && !ie.isComposing) {
          commit();
          return; // plain ASCII: let xterm handle it
        }
        swallow(e);
        commit();
        setPending(data);
        return;
      case "deleteContentBackward":
      case "deleteCompositionText":
        if (pending) {
          swallow(e);
          setPending("");
        }
        return;
      case "insertFromComposition":
        swallow(e);
        setPending("");
        send(data);
        return;
      default:
        commit();
    }
  };

  // xterm also reacts to `input` (its fallback path); keep IME text from it.
  const onInput = (e: Event) => {
    const ie = e as InputEvent;
    if (
      ie.inputType === "insertReplacementText" ||
      ie.inputType === "insertCompositionText" ||
      ie.isComposing ||
      IME_TEXT.test(ie.data ?? "")
    ) {
      swallow(e);
    }
  };

  const onCompositionStart = (e: CompositionEvent) => {
    log("compositionstart", JSON.stringify(e.data));
    e.stopImmediatePropagation();
    commit();
  };
  const onCompositionUpdate = (e: CompositionEvent) => {
    log("compositionupdate", JSON.stringify(e.data));
    e.stopImmediatePropagation();
    setPending(e.data);
  };
  const onCompositionEnd = (e: CompositionEvent) => {
    log("compositionend", JSON.stringify(e.data));
    e.stopImmediatePropagation();
    setPending(e.data);
    commit();
    ta.value = "";
  };

  // A real (non-IME) key commits the syllable first, then xterm handles the
  // key itself: `한` + Space sends "한 ", `한` + Enter sends "한\r".
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.isComposing || e.keyCode === 229) {
      log("keydown(ime)", e.key);
      if (e.key === "Enter" && pending) {
        // WebKit can deliver the committing Enter as an IME keydown that xterm
        // ignores; submit it ourselves so the prompt isn't left unsent.
        e.stopImmediatePropagation();
        e.preventDefault();
        commit();
        send("\r");
      }
      return;
    }
    log("keydown", e.key);
    if (e.key === "Backspace" && pending) {
      e.stopImmediatePropagation();
      e.preventDefault();
      setPending(Array.from(pending).slice(0, -1).join(""));
      return;
    }
    commit();
  };

  const onBlur = () => commit();

  const opts = { capture: true } as const;
  ta.addEventListener("beforeinput", onBeforeInput, opts);
  ta.addEventListener("input", onInput, opts);
  ta.addEventListener("compositionstart", onCompositionStart, opts);
  ta.addEventListener("compositionupdate", onCompositionUpdate, opts);
  ta.addEventListener("compositionend", onCompositionEnd, opts);
  ta.addEventListener("keydown", onKeyDown, opts);
  ta.addEventListener("blur", onBlur);
  const offRender = term.onRender(() => pending && render());

  return {
    dispose() {
      ta.removeEventListener("beforeinput", onBeforeInput, opts);
      ta.removeEventListener("input", onInput, opts);
      ta.removeEventListener("compositionstart", onCompositionStart, opts);
      ta.removeEventListener("compositionupdate", onCompositionUpdate, opts);
      ta.removeEventListener("compositionend", onCompositionEnd, opts);
      ta.removeEventListener("keydown", onKeyDown, opts);
      ta.removeEventListener("blur", onBlur);
      offRender.dispose();
      overlay.remove();
    },
  };
}
