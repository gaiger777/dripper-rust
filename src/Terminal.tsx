import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import "@xterm/xterm/css/xterm.css";
import { computeImeReplacementWrite } from "./terminalIme";

interface Props {
  cwd: string;
  cmd: string;
  args?: string[];
  targetKey?: string;
  onExit?: () => void;
}

export function Terminal({ cwd, cmd, args = [], targetKey, onExit }: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const argsKey = args.join(" ");
  const onExitRef = useRef(onExit);
  onExitRef.current = onExit;
  const writeRef = useRef<((data: string) => void) | null>(null);
  const readyRef = useRef(false);
  const pendingRef = useRef<string | null>(null);

  useEffect(() => {
    const host = containerRef.current;
    if (!host) return;

    const term = new XTerm({
      fontFamily:
        '"SF Mono", Menlo, Monaco, "D2Coding", "Apple Color Emoji", monospace',
      fontSize: 13,
      lineHeight: 1.0,
      letterSpacing: 0,
      cursorBlink: true,
      cursorStyle: "block",
      convertEol: false,
      allowProposedApi: true,
      customGlyphs: true,
      scrollback: 50000,
      theme: {
        background: "#1e1e1e",
        foreground: "#d4d4d4",
      },
    });

    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    term.open(host);

    let sessionId: string | null = null;
    let unlistenData: (() => void) | null = null;
    let unlistenExit: (() => void) | null = null;
    let disposed = false;

    let writeQueue: Promise<unknown> = Promise.resolve();

    const enqueueWrite = (data: string) => {
      writeQueue = writeQueue
        .then(() => {
          if (!sessionId) return;
          return window.api.ptyWrite(sessionId, data);
        })
        .catch(() => {});
    };

    // Copy-on-select: xterm's onSelectionChange fires whenever the selection
    // settles (mouse drag, double-click word select, shift-click extend, …),
    // so the latest selection is always pushed to the clipboard. Empty
    // selections (clearing) are skipped.
    const selectionDisposable = term.onSelectionChange(() => {
      const sel = term.getSelection();
      if (!sel) return;
      void navigator.clipboard.writeText(sel).catch(() => {});
    });

    const shellEscape = (s: string) =>
      s.replace(/([ \\'"()[\]<>|&;*?$`])/g, "\\$1");

    const onDragOver = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    };
    const onDrop = (e: DragEvent) => {
      const files = e.dataTransfer?.files;
      if (!files || !files.length) return;
      e.preventDefault();
      const paths: string[] = [];
      for (const f of Array.from(files)) {
        const p = window.api.getPathForFile(f);
        if (p) paths.push(shellEscape(p));
      }
      if (!paths.length) return;
      // Wrap in bracketed paste mode so claude / cursor-agent recognize this
      // as a drop (Terminal.app / iTerm2 do the same), which lets them
      // convert image paths to `[Image #N]` placeholders instead of typing
      // the raw path as user input.
      enqueueWrite("\x1b[200~" + paths.join(" ") + "\x1b[201~");
      term.focus();
    };
    host.addEventListener("dragover", onDragOver);
    host.addEventListener("drop", onDrop);

    let imeTail = "";
    const isTerminalTextArea = (target: EventTarget | null): target is HTMLTextAreaElement =>
      target instanceof HTMLTextAreaElement && host.contains(target);
    const onBeforeInput = (e: InputEvent) => {
      if (!isTerminalTextArea(e.target)) return;
      if (e.inputType === "insertReplacementText" && e.data) {
        e.preventDefault();
        e.stopPropagation();
        enqueueWrite(computeImeReplacementWrite(imeTail, e.data));
        imeTail = e.data;
        return;
      }
      if (e.inputType === "insertText" && e.data) {
        imeTail = e.data;
        return;
      }
      if (e.inputType.startsWith("delete") || e.inputType === "insertLineBreak") {
        imeTail = "";
      }
    };
    const onCompositionEnd = () => {
      imeTail = "";
    };
    host.addEventListener("beforeinput", onBeforeInput, true);
    host.addEventListener("compositionend", onCompositionEnd, true);

    // FitAddon.fit() unconditionally calls term.resize(), which fires
    // onResize even when the proposed dimensions match the current ones.
    // Chromium re-composites the xterm canvas layer when the window
    // regains focus, which trips our ResizeObserver — without these
    // guards, focus-in fires a no-op SIGWINCH that makes Ink (claude)
    // redraw its banner inline, pushing the previous frame into scrollback.
    //
    // Three layers, cheapest first:
    //   1. Host pixel size unchanged → bail before measuring cells.
    //   2. proposeDimensions() matches current cols/rows → bail.
    //   3. proposed dims exactly revert to the pre-last-fit state within
    //      250ms → flutter (scrollbar overlay, font metric recalc,
    //      devtools toggle), not a real user resize.
    let lastFitW = 0;
    let lastFitH = 0;
    let lastFitAt = 0;
    let prevFitCols = 0;
    let prevFitRows = 0;
    const safeFit = () => {
      try {
        const w = host.clientWidth;
        const h = host.clientHeight;
        if (w === lastFitW && h === lastFitH) return;

        const proposed = fit.proposeDimensions();
        if (!proposed) return;
        if (proposed.cols === term.cols && proposed.rows === term.rows) {
          lastFitW = w;
          lastFitH = h;
          return;
        }

        const dc = Math.abs(proposed.cols - term.cols);
        const dr = Math.abs(proposed.rows - term.rows);
        const reversing =
          proposed.cols === prevFitCols && proposed.rows === prevFitRows;
        if (
          dc <= 1 &&
          dr <= 1 &&
          reversing &&
          performance.now() - lastFitAt < 250
        ) {
          return;
        }

        // If the user was viewing the bottom (common mid-session),
        // shrinking the host (e.g. prompt editor opening) leaves xterm's
        // viewport anchored to its prior scrollback offset, hiding the
        // latest output until a wheel-tick re-snaps the viewport. Detect
        // the at-bottom case before fit() and re-anchor afterwards.
        const buf = term.buffer.active;
        const wasAtBottom = buf.viewportY === buf.length - term.rows;

        prevFitCols = term.cols;
        prevFitRows = term.rows;
        lastFitAt = performance.now();
        fit.fit();
        lastFitW = w;
        lastFitH = h;

        if (wasAtBottom) term.scrollToBottom();
      } catch {}
    };

    const waitFonts = (document as any).fonts?.ready
      ? (document as any).fonts.ready
      : Promise.resolve();

    const setup = async () => {
      await waitFonts;
      await new Promise<void>((r) =>
        requestAnimationFrame(() => requestAnimationFrame(() => r()))
      );
      if (disposed) return;
      safeFit();

      try {
        const id = await window.api.ptySpawn({
          cwd,
          cmd,
          args,
          cols: term.cols,
          rows: term.rows,
        });
        if (disposed) {
          window.api.ptyKill(id).catch(() => {});
          return;
        }
        sessionId = id;

        // Ink TUIs (claude, cursor-agent) redraw inline without alt-screen,
        // so the banner gets re-emitted whenever fit() resizes during startup
        // (font load, ResizeObserver) — earlier copies pile up in scrollback.
        // Wipe scrollback once, 600ms after the first chunk arrives, to clean
        // those startup duplicates while keeping the visible viewport intact.
        // After this one-shot, scrollback accumulates normally.
        let startupWipeTimer: number | null = null;
        let startupWipeDone = false;
        const scheduleStartupWipe = () => {
          if (startupWipeDone) return;
          if (startupWipeTimer !== null) window.clearTimeout(startupWipeTimer);
          startupWipeTimer = window.setTimeout(() => {
            startupWipeDone = true;
            startupWipeTimer = null;
            if (!disposed) term.write("\x1b[3J");
          }, 600);
        };

        writeRef.current = enqueueWrite;
        let readyTimer: number | null = null;
        unlistenData = window.api.onPtyData(id, (data) => {
          term.write(data);
          scheduleStartupWipe();
          if (readyTimer === null && !readyRef.current) {
            readyTimer = window.setTimeout(() => {
              readyTimer = null;
              readyRef.current = true;
              if (pendingRef.current && writeRef.current) {
                writeRef.current(pendingRef.current);
                pendingRef.current = null;
              }
            }, 1500);
          }
        });
        unlistenExit = window.api.onPtyExit(id, ({ exitCode, signal }) => {
          const detail =
            signal && signal > 0
              ? `signal ${signal}`
              : `exit code ${exitCode}`;
          term.write(
            `\r\n\x1b[33m[process exited — ${detail}]\x1b[0m\r\n`
          );
          onExitRef.current?.();
        });

        term.onData((data) => {
          enqueueWrite(data);
        });
        term.onResize(({ cols, rows }) => {
          window.api.ptyResize(id, cols, rows).catch(() => {});
        });
      } catch (e) {
        term.write(`\r\n\x1b[31mfailed to spawn: ${String(e)}\x1b[0m\r\n`);
      }
    };
    setup();

    let resizeTimer: number | null = null;
    const debouncedFit = () => {
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(safeFit, 80);
    };
    window.addEventListener("resize", debouncedFit);
    const ro = new ResizeObserver(debouncedFit);
    ro.observe(host);

    return () => {
      disposed = true;
      ro.disconnect();
      host.removeEventListener("dragover", onDragOver);
      host.removeEventListener("drop", onDrop);
      host.removeEventListener("beforeinput", onBeforeInput, true);
      host.removeEventListener("compositionend", onCompositionEnd, true);
      window.removeEventListener("resize", debouncedFit);
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      selectionDisposable.dispose();
      unlistenData?.();
      unlistenExit?.();
      writeRef.current = null;
      readyRef.current = false;
      if (sessionId) window.api.ptyKill(sessionId).catch(() => {});
      term.dispose();
    };
  }, [cwd, cmd, argsKey]);

  useEffect(() => {
    if (!targetKey) return;
    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{
        target: string;
        text: string;
        submit?: boolean;
        paths?: string[];
      }>).detail;
      if (!detail || detail.target !== targetKey) return;
      const submit = detail.submit !== false; // default: send Enter at end
      const paths = detail.paths ?? [];
      const text = detail.text ?? "";
      const hasPaths = paths.length > 0;
      const hasText = text.length > 0;
      const isMulti = text.includes("\n");
      if (!hasPaths && !hasText) return;

      // cursor-agent uses Enter (\r) as "newline in input"; actual submit
      // is Cmd+Enter via xterm modifyOtherKeys CSI u. claude's Ink TUI
      // submits on a plain \r.
      const submitSeq =
        targetKey === "cursor" ? "\x1b[13;9u" : "\r";

      const send = (chunk: string) => {
        if (readyRef.current && writeRef.current) {
          writeRef.current(chunk);
        } else {
          pendingRef.current = (pendingRef.current ?? "") + chunk;
        }
      };

      let t = 0;

      // (1) Paths first, in their OWN bracketed paste. Mixing paths and
      // user text in one paste makes claude keep the raw path next to
      // [Image #N], and prevents cursor-agent from recognising the path
      // at all. Sending them separately matches the manual drop flow
      // (drop image → wait for [Image #N] → type text).
      if (hasPaths) {
        send(`\x1b[200~${paths.join(" ")}\x1b[201~`);
        // The TUI needs time to read the file and render [Image #N]
        // before it accepts more input — submitting too early drops
        // the attachment.
        t = 500;
      }

      // (2) Text after paths (or alone). Leading space when paths were
      // sent so the cursor sits AFTER [Image #N] with separation.
      if (hasText) {
        const delay = t;
        const prefix = hasPaths ? " " : "";
        if (isMulti) {
          window.setTimeout(
            () => send(`\x1b[200~${prefix}${text}\x1b[201~`),
            delay
          );
          t += 150;
        } else {
          window.setTimeout(() => send(prefix + text), delay);
          t += 60;
        }
      }

      // (3) Submit sequence.
      if (submit) {
        const submitDelay = t;
        window.setTimeout(() => {
          send(submitSeq);
          // cursor-agent leaves the input intact after CSI u Cmd+Enter,
          // so flood Backspaces to clear residual TEXT. Skip when the
          // user only sent attachments — cursor handles [Image #N]
          // cleanup itself and BSes would chew into the next prompt.
          if (targetKey === "cursor" && hasText) {
            const n = Math.max(text.length + 8, 32);
            window.setTimeout(() => send("\x7f".repeat(n)), 160);
          }
        }, submitDelay);
      }
    };
    window.addEventListener("dripper:send-to-terminal", handler);
    return () =>
      window.removeEventListener("dripper:send-to-terminal", handler);
  }, [targetKey]);

  return <div ref={containerRef} className="terminal-host" />;
}
