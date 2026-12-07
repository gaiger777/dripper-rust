import type { Terminal } from "@xterm/xterm";

// Korean (any) IME for xterm under WKWebView.
//
// WKWebView's event stream for the macOS Korean input source varies between
// WebKit versions: sometimes compositionstart/update/end, sometimes only
// `input` with insertText / insertReplacementText, sometimes both. Reacting to
// event *types* leaked intermediate jamo (ㄷ 도 돌 …) to the PTY. So this works
// from the textarea's actual VALUE instead, which is always the truth:
//
//   - The IME edits the helper textarea normally (we never preventDefault or
//     rewrite its value mid-composition).
//   - `sentLen` marks how much of the value has already gone to the PTY.
//   - The unsent tail is either sent, or kept LOCAL as the syllable being
//     composed (drawn as an overlay at the cursor) — like Terminal.app/iTerm2.
//     Korean composes at most one syllable, so a trailing Hangul char is held
//     back; with composition events the whole marked text is held back.
//   - It is sent once committed: a new syllable starts, a non-IME key is
//     pressed, Enter, or focus leaves.
//
// Listeners sit on the HOST in the capture phase so they run before xterm's own
// (which xterm registers on the textarea, also in capture). xterm must never see
// IME keydowns (keyCode 229 makes it diff the textarea and send the diff),
// input events, or composition events — those would send the text a second time.

const isHangul = (ch: string) => {
  const c = ch.charCodeAt(0);
  return (
    (c >= 0x1100 && c <= 0x11ff) || // jamo
    (c >= 0x3130 && c <= 0x318f) || // compatibility jamo (ㄱ, ㅏ …)
    (c >= 0xa960 && c <= 0xa97f) ||
    (c >= 0xac00 && c <= 0xd7a3) || // syllables
    (c >= 0xd7b0 && c <= 0xd7ff)
  );
};

const MODIFIER_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock", "Fn", "Process"]);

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

  let sentLen = 0; // chars of ta.value already sent to the PTY
  let pending = ""; // locally drawn, not yet sent
  let composing = false; // between compositionstart and compositionend
  let discardUntilKeyup = false; // after an IME Enter: ignore the IME's own commit/newline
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
    if (s === pending) return;
    pending = s;
    render();
  };

  const emit = (s: string) => {
    if (!s) return;
    log("send", JSON.stringify(s));
    send(s);
  };

  // The textarea may have been cleared/shortened under us (xterm clears it on
  // Enter / Ctrl-C); never index past its end.
  const tail = () => {
    const v = ta.value;
    if (sentLen > v.length) sentLen = v.length;
    return v.slice(sentLen);
  };

  // Send everything not yet sent, including the syllable being composed.
  const flushAll = () => {
    emit(tail());
    sentLen = ta.value.length;
    setPending("");
  };

  // Re-derive what is committed vs. still composing from the textarea value.
  const sync = () => {
    if (discardUntilKeyup) return;
    const t = tail();
    if (composing) {
      setPending(t);
      return;
    }
    const last = t.slice(-1);
    if (last && isHangul(last)) {
      emit(t.slice(0, -1));
      sentLen = ta.value.length - 1;
      setPending(last);
    } else {
      flushAll();
    }
  };

  // Once nothing is outstanding, empty the textarea so it never grows.
  const resetIfIdle = () => {
    if (!composing && !pending && sentLen >= ta.value.length) {
      ta.value = "";
      sentLen = 0;
    }
  };

  const fromTa = (e: Event) => e.target === ta;

  const onKeyDown = (e: KeyboardEvent) => {
    if (!fromTa(e)) return;
    const isEnter = e.key === "Enter" || e.code === "Enter" || e.code === "NumpadEnter";
    if (e.isComposing || e.keyCode === 229) {
      log("keydown(ime)", e.key, e.code);
      e.stopImmediatePropagation(); // xterm would diff the textarea and send it
      if (isEnter) {
        // The committing Enter arrives as an IME keydown that xterm ignores:
        // send the syllable and submit ourselves, then drop whatever the IME
        // writes into the textarea for this key (the commit, a "\n").
        e.preventDefault();
        flushAll();
        emit("\r");
        discardUntilKeyup = true;
      }
      return;
    }
    log("keydown", e.key);
    if (MODIFIER_KEYS.has(e.key)) return; // Shift for ㅆ/ㄲ… must not commit
    // A real key commits the syllable first, then xterm handles the key:
    // `한` + Space sends "한 ", `한` + Enter sends "한\r".
    flushAll();
  };

  const onKeyUp = (e: KeyboardEvent) => {
    if (!fromTa(e)) return;
    if (discardUntilKeyup) {
      discardUntilKeyup = false;
      composing = false;
      ta.value = "";
      sentLen = 0;
      setPending("");
      return;
    }
    resetIfIdle();
  };

  const onInput = (e: Event) => {
    if (!fromTa(e)) return;
    const ie = e as InputEvent;
    log(ie.inputType, JSON.stringify(ie.data), "value:", JSON.stringify(ta.value), "sent:", sentLen);
    e.stopImmediatePropagation(); // xterm's input path would send it again
    sync();
  };

  const onCompositionStart = (e: CompositionEvent) => {
    if (!fromTa(e)) return;
    log("compositionstart");
    e.stopImmediatePropagation();
    // Whatever is before the new composition is committed.
    if (!discardUntilKeyup) flushAll();
    composing = true;
  };
  const onCompositionUpdate = (e: CompositionEvent) => {
    if (!fromTa(e)) return;
    log("compositionupdate", JSON.stringify(e.data));
    e.stopImmediatePropagation();
  };
  const onCompositionEnd = (e: CompositionEvent) => {
    if (!fromTa(e)) return;
    log("compositionend", JSON.stringify(e.data));
    e.stopImmediatePropagation();
    composing = false;
    // The textarea holds the final text once this event chain completes; a
    // following compositionstart (Korean syllable split) flushes it itself.
    setTimeout(() => {
      if (!composing && !discardUntilKeyup) flushAll();
    }, 0);
  };

  const onBlur = () => {
    if (!discardUntilKeyup) flushAll();
  };

  const opts = { capture: true } as const;
  host.addEventListener("keydown", onKeyDown, opts);
  host.addEventListener("keyup", onKeyUp, opts);
  host.addEventListener("input", onInput, opts);
  host.addEventListener("compositionstart", onCompositionStart, opts);
  host.addEventListener("compositionupdate", onCompositionUpdate, opts);
  host.addEventListener("compositionend", onCompositionEnd, opts);
  ta.addEventListener("blur", onBlur);
  const offRender = term.onRender(() => pending && render());

  return {
    dispose() {
      host.removeEventListener("keydown", onKeyDown, opts);
      host.removeEventListener("keyup", onKeyUp, opts);
      host.removeEventListener("input", onInput, opts);
      host.removeEventListener("compositionstart", onCompositionStart, opts);
      host.removeEventListener("compositionupdate", onCompositionUpdate, opts);
      host.removeEventListener("compositionend", onCompositionEnd, opts);
      ta.removeEventListener("blur", onBlur);
      offRender.dispose();
      overlay.remove();
    },
  };
}
