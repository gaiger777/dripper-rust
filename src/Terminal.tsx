import { useEffect, useRef, useState } from "react";
import { attachIme } from "./tauri/ime";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import "@xterm/xterm/css/xterm.css";
import { localTransport, remoteTransport, type PtyTransport } from "./RemoteTransport";
import { useT } from "./i18n/LocaleContext";

const shellEscapePath = (s: string) =>
  s.replace(/([ \\'"()[\]<>|&;*?$`])/g, "\\$1");

// Turn raw filesystem paths into the space-joined, shell-escaped tokens pasted
// into the PTY. On a remote terminal the files live on the CLIENT disk, so each
// is first uploaded to the host (transport.upload) and the returned HOST path is
// used instead — on upload failure we fall back to the original path. When
// uploading, onProgress reports the summed (sent, total) bytes across all files.
async function resolvePastePaths(
  transport: PtyTransport,
  rawPaths: string[],
  onProgress?: (sent: number, total: number) => void,
  signal?: AbortSignal
): Promise<string[]> {
  if (!transport.upload) return rawPaths.map(shellEscapePath);
  const sent = new Array(rawPaths.length).fill(0);
  const total = new Array(rawPaths.length).fill(0);
  const report = () =>
    onProgress?.(
      sent.reduce((a, b) => a + b, 0),
      total.reduce((a, b) => a + b, 0)
    );
  const resolved = await Promise.all(
    rawPaths.map((p, i) =>
      transport
        .upload!(
          p,
          (s, t) => {
            sent[i] = s;
            total[i] = t;
            report();
          },
          signal
        )
        // A cancel propagates so the whole paste aborts; any other upload
        // failure falls back to the original path (best-effort).
        .catch((e) => {
          if (signal?.aborted) throw e;
          return p;
        })
    )
  );
  return resolved.map(shellEscapePath);
}

interface Props {
  cwd: string;
  cmd: string;
  args?: string[];
  targetKey?: string;
  // Identity used for the daemon spawn/attach key. Defaults to targetKey for
  // local terminals (where they're the same). The remote terminal passes a
  // `remote:`-prefixed targetKey to scope prompt-editor routing, but must keep
  // the RAW profileId here so the attach key matches the existing host session
  // (`${cwd}:${profileId}`) instead of spawning a brand-new one.
  spawnProfileId?: string;
  format?: "claude" | "cursor" | "agy" | "codex" | "single-file" | "none";
  onExit?: () => void;
  transport?: PtyTransport;
}

export function Terminal({
  cwd,
  cmd,
  args = [],
  targetKey,
  spawnProfileId,
  format,
  onExit,
  transport: transportProp,
}: Props) {
  const t = useT();
  const transport = transportProp ?? localTransport;
  // A remote viewer doesn't size the PTY — the host is authoritative. It renders
  // the grid at the host's size (delivered via onSize) and crops/scrolls, so it
  // skips FitAddon (which would fit to its own panel and fight that size).
  const isRemote = transport === remoteTransport;
  const containerRef = useRef<HTMLDivElement>(null);
  // Non-null while remote attachment uploads are in flight; drives the overlay
  // progress bar. Both the prompt-editor send path and direct drop go through
  // resolvePaste below, so either source shows progress.
  const [upload, setUpload] = useState<{ sent: number; total: number } | null>(
    null
  );
  // AbortController for the in-flight upload batch; the overlay's cancel button
  // aborts it, which rejects resolvePaste and aborts the whole paste.
  const uploadAbortRef = useRef<AbortController | null>(null);
  const resolvePasteRef = useRef<(rawPaths: string[]) => Promise<string[]>>(
    (raw) => resolvePastePaths(transport, raw)
  );
  resolvePasteRef.current = async (rawPaths: string[]) => {
    if (!transport.upload) return resolvePastePaths(transport, rawPaths);
    const ac = new AbortController();
    uploadAbortRef.current = ac;
    setUpload({ sent: 0, total: 0 });
    try {
      return await resolvePastePaths(
        transport,
        rawPaths,
        (sent, total) => setUpload({ sent, total }),
        ac.signal
      );
    } finally {
      uploadAbortRef.current = null;
      setUpload(null);
    }
  };
  const argsKey = args.join(" ");
  const onExitRef = useRef(onExit);
  onExitRef.current = onExit;
  const writeRef = useRef<((data: string) => void) | null>(null);
  const scrollRef = useRef<(() => void) | null>(null);
  const readyRef = useRef(false);
  const pendingRef = useRef<string | null>(null);
  // performance.now() of the most recent PTY output chunk. The send-to-terminal
  // handler watches this to know when the TUI has finished rendering (e.g. an
  // attached image's [Image #N] placeholder) before typing more / submitting.
  const lastDataAtRef = useRef(0);
  // Rolling tail of recent raw PTY output. The send-to-terminal handler resets
  // it before pasting image paths, then waits for the literal "[Image #"
  // placeholder to appear here — proof the async image read finished — before
  // typing user text, so the text never lands ahead of the placeholder.
  const recentOutputRef = useRef("");

  useEffect(() => {
    const host = containerRef.current;
    if (!host) return;

    const term = new XTerm({
      fontFamily:
        '"D2Coding", "SF Mono", Menlo, Monaco, "Apple Color Emoji", monospace',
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

    // Remote-only: a spacer whose height is the FULL buffer (scrollback + live
    // grid) so the container can scroll past the live grid into history. The
    // .xterm element is taken out of flow (CSS) and we translateY it per scroll
    // tick onto the matching virtual position — see remoteLayout/applyRemoteScroll.
    let sizer: HTMLDivElement | null = null;
    let xtermEl: HTMLElement | null = null;
    let cellH = 0;
    if (isRemote) {
      xtermEl = host.querySelector(".xterm") as HTMLElement | null;
      sizer = document.createElement("div");
      sizer.className = "terminal-host-remote-sizer";
      host.appendChild(sizer);
    }

    let sessionId: string | null = null;
    let unlistenData: (() => void) | null = null;
    let unlistenCleanFrame: (() => void) | null = null;
    let unlistenSize: (() => void) | null = null;
    let unlistenExit: (() => void) | null = null;
    let disposed = false;
    // A re-attach repaints from the daemon's serialized clean frame; a fresh
    // spawn gets no such frame, so its startup banners (emitted while fonts
    // load and layout settles, e.g. agy's full-screen 2J/3J repaints) pile
    // up in scrollback with nothing to clear them. Wipe scrollback once, 600ms
    // after the first byte — unless a clean frame already arrived (re-attach).
    let cleanFrameSeen = false;
    let startupWipeArmed = false;
    let startupWipeTimer: number | null = null;

    let writeQueue: Promise<unknown> = Promise.resolve();

    // Sticky bottom: Ink redraws after a width reflow can overshoot into
    // scrollback and detach the viewport with no resize event to recover
    // from — a time-boxed post-resize anchor misses detaches that happen
    // mid-stream (long cursor-agent turns outlast any window). Instead,
    // pin every output chunk to the bottom unless the user scrolled up to
    // read something (re-pins when they scroll back down). Same scheme as
    // the JobDetail transcript body.
    let stickToBottom = true;
    // The programmatic snap below fires its own scroll event, which would
    // read as "at bottom" and re-pin while the user is mid wheel-up. Flag
    // snaps so onScroll ignores them, and treat any upward wheel as an
    // explicit unpin so the user wins immediately.
    let programmaticScroll = false;
    let snapRaf: number | null = null;
    let layoutRaf: number | null = null;

    // --- Remote virtualized scroll ---------------------------------------
    // The container scrolls over the FULL buffer (scrollback + live grid), but
    // xterm only renders the live grid (term.rows) into the DOM. Bridge the two:
    // a `sizer` spacer gives the container a scrollHeight of total-rows × cellH,
    // and on every scroll tick we map the container's scrollTop to a buffer line
    // (scrollToLine) and translateY the rendered grid onto that virtual row, so
    // scrolling up past the live grid reveals scrollback rather than dead-ending.
    //
    // R = floor(scrollTop / cellH) clamped to [0, baseY] is the buffer line we
    // park at the viewport top; translateY(R × cellH) places the rendered grid at
    // its virtual position so on-screen row R lands at (R×cellH − scrollTop) px,
    // i.e. within one cell of the visible top. Beyond baseY the clamp pins
    // viewportY and the growing translateY shifts the live grid up to expose its
    // lower rows (down to the very last line at max scroll).
    const applyRemoteScroll = (scrollTop: number) => {
      if (!isRemote || cellH <= 0) return;
      const buf = term.buffer.active;
      let r = Math.floor(scrollTop / cellH);
      if (r < 0) r = 0;
      if (r > buf.baseY) r = buf.baseY;
      // scrollToLine moves xterm's internal buffer viewport (no container scroll
      // event, so no programmaticScroll bookkeeping needed); the term.onScroll
      // handler ignores it for remote.
      if (buf.viewportY !== r) term.scrollToLine(r);
      if (xtermEl) xtermEl.style.transform = `translateY(${r * cellH}px)`;
    };
    // Resize the sizer to the current buffer height (cheap; coalesced to a frame
    // via scheduleRemoteLayout since it runs per output chunk). Measures the live
    // cell height off .xterm-screen so it tracks font-load / DPR changes. Does NOT
    // apply the scroll map — callers do, so the snap path doesn't scrollToLine to
    // the pre-snap row and then correct it (one-frame flicker).
    const remoteLayout = () => {
      if (!isRemote || !sizer) return;
      const screen = host.querySelector(".xterm-screen") as HTMLElement | null;
      if (!screen) return;
      const ch = screen.clientHeight / term.rows;
      if (!(ch > 0)) return;
      cellH = ch;
      sizer.style.height = `${term.buffer.active.length * ch}px`;
      sizer.style.width = `${screen.clientWidth}px`;
    };
    const scheduleRemoteLayout = () => {
      if (!isRemote || layoutRaf !== null) return;
      layoutRaf = requestAnimationFrame(() => {
        layoutRaf = null;
        remoteLayout();
        if (stickToBottom) snapToBottom();
        else applyRemoteScroll(host.scrollTop);
      });
    };

    const atBottom = () => {
      if (isRemote) {
        return host.scrollHeight - host.scrollTop - host.clientHeight <= 4;
      }
      const buf = term.buffer.active;
      return buf.viewportY >= buf.baseY;
    };
    const snapToBottom = () => {
      if (isRemote) {
        // A remote TUI repaints ~1/sec even when idle, so a snap is scheduled
        // constantly. Set programmaticScroll INSIDE the rAF (right before the
        // mutation) — not here at schedule time — so a user scroll that lands
        // during the wait isn't swallowed by a flag set frames earlier, and
        // re-check stickToBottom so that scroll (which unpins) aborts the snap.
        // Without this the user can never reach/hold the top: every repaint
        // yanks them back down. remoteLayout first so scrollHeight reflects the
        // just-written rows; skip if already at the bottom (setting scrollTop to
        // its current value fires no scroll event, stranding the flag true).
        if (snapRaf !== null) cancelAnimationFrame(snapRaf);
        snapRaf = requestAnimationFrame(() => {
          snapRaf = null;
          if (!stickToBottom) return;
          remoteLayout();
          const max = host.scrollHeight - host.clientHeight;
          if (max - host.scrollTop <= 1) {
            applyRemoteScroll(host.scrollTop);
            return;
          }
          programmaticScroll = true;
          host.scrollTop = max;
        });
        return;
      }
      if (atBottom()) return;
      programmaticScroll = true;
      term.scrollToBottom();
    };
    const onWheel = (e: WheelEvent) => {
      if (e.deltaY < 0) stickToBottom = false;
      // The container (.terminal-host-remote) is the sole scroller; its scroll
      // handler drives xterm's buffer via applyRemoteScroll. xterm's own wheel
      // handler would scroll the buffer on a separate axis and desync that map,
      // so stop the wheel in the capture phase before xterm sees it (no
      // preventDefault → the container still scrolls natively).
      if (isRemote) e.stopPropagation();
    };
    host.addEventListener("wheel", onWheel, { passive: true, capture: isRemote });
    const onHostScroll = () => {
      applyRemoteScroll(host.scrollTop);
      if (programmaticScroll) {
        programmaticScroll = false;
        return;
      }
      stickToBottom = atBottom();
    };
    if (isRemote) host.addEventListener("scroll", onHostScroll, { passive: true });
    const scrollDisposable = term.onScroll(() => {
      // Remote: the container (onHostScroll) is the sole stickiness authority.
      // xterm's buffer scroll here is write-driven, not user-driven, and sharing
      // programmaticScroll across both handlers lets one consume the other's flag.
      if (isRemote) return;
      if (programmaticScroll) {
        programmaticScroll = false;
        return;
      }
      stickToBottom = atBottom();
    });
    scrollRef.current = () => {
      // Re-anchor to the bottom on send only if the user is still following the
      // tail. If they scrolled up to read history, leave their position alone
      // instead of yanking them back down.
      if (stickToBottom) snapToBottom();
    };

    const enqueueWrite = (data: string) => {
      writeQueue = writeQueue
        .then(() => {
          if (!sessionId) return;
          return transport.write(sessionId, data);
        })
        .catch(() => {});
    };
    const ime = attachIme(term, host, enqueueWrite);

    // Copy-on-select: xterm's onSelectionChange fires whenever the selection
    // settles (mouse drag, double-click word select, shift-click extend, …),
    // so the latest selection is always pushed to the clipboard. Empty
    // selections (clearing) are skipped.
    const selectionDisposable = term.onSelectionChange(() => {
      const sel = term.getSelection();
      if (!sel) return;
      void navigator.clipboard.writeText(sel).catch(() => {});
    });

    const onDragOver = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes("Files")) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    };
    const onDrop = (e: DragEvent) => {
      const files = e.dataTransfer?.files;
      if (!files || !files.length) return;
      e.preventDefault();
      const rawPaths: string[] = [];
      for (const f of Array.from(files)) {
        const p = window.api.getPathForFile(f);
        if (p) rawPaths.push(p);
      }
      if (!rawPaths.length) return;
      // Wrap in bracketed paste mode so claude / cursor-agent recognize this
      // as a drop (Terminal.app / iTerm2 do the same), which lets them
      // convert image paths to `[Image #N]` placeholders instead of typing
      // the raw path as user input. resolvePaste uploads to the host first on
      // a remote terminal (with progress overlay).
      void resolvePasteRef.current(rawPaths)
        .then((paths) => {
          enqueueWrite("\x1b[200~" + paths.join(" ") + "\x1b[201~");
          term.focus();
        })
        // Cancelled (or upload failed) → paste nothing.
        .catch(() => {});
    };
    host.addEventListener("dragover", onDragOver);
    host.addEventListener("drop", onDrop);

    // FitAddon.fit() unconditionally calls term.resize(), which fires
    // onResize even when the proposed dimensions match the current ones.
    // Chromium re-composites the xterm canvas layer when the window
    // regains focus, which trips our ResizeObserver — without a guard,
    // focus-in fires a no-op SIGWINCH that makes Ink (claude) redraw its
    // banner inline, pushing the previous frame into scrollback.
    //
    // safeFit() returns true when the terminal already matches the host's
    // proposed dimensions (nothing to do) and false when it applied a
    // resize. The settle poll uses that to converge on the invariant
    // `term dims === proposeDimensions(host)`. Do NOT cache on host pixel
    // size: a first fit that lands a column short (xterm's render metrics
    // still catching up to a maximize that happened — e.g. titlebar
    // double-click — before this terminal even mounted, so no later resize
    // event arrives) would be locked in forever by a pixel-equality bail.
    //
    // Two guards remain:
    //   1. proposeDimensions() matches current cols/rows → already correct.
    //   2. proposed dims exactly revert to the pre-last-fit state within
    //      250ms → flutter (scrollbar overlay, font metric recalc,
    //      devtools toggle), not a real user resize.
    let lastFitAt = 0;
    let prevPropCols = 0;
    let prevPropRows = 0;
    // The NATURAL size we last fit to and reported to the daemon. safeFit
    // compares the proposed fit against this, NOT term's current dims — a
    // letterboxed viewer sits at a smaller effective size (driven by the
    // daemon's onSize) that we must not keep fighting back up to natural on
    // every settle/resize tick.
    let reportedCols = 0;
    let reportedRows = 0;
    let ptyResizeTimer: number | null = null;
    // Report our natural size to the daemon (debounced). The daemon takes the
    // min across all viewers and echoes the effective size back via onSize, so
    // a drag fits per ResizeObserver tick but the PTY only learns the settled
    // size once. No-op until the session exists — the initial size rides the
    // spawn args.
    const reportSize = (cols: number, rows: number) => {
      if (ptyResizeTimer !== null) window.clearTimeout(ptyResizeTimer);
      ptyResizeTimer = window.setTimeout(() => {
        ptyResizeTimer = null;
        if (sessionId) transport.resize(sessionId, cols, rows).catch(() => {});
      }, 150);
    };
    const safeFit = (): boolean => {
      // Remote viewers render at the daemon's effective size (onSize), never
      // fit their own grid — fitting would override that size every
      // ResizeObserver tick. They still REPORT their panel size: with no host
      // attached the PTY follows it, otherwise the grid stays at xterm's 80x24
      // default and the rest of the pane is left black.
      if (isRemote) {
        const proposed = fit.proposeDimensions();
        if (
          proposed &&
          (proposed.cols !== reportedCols || proposed.rows !== reportedRows)
        ) {
          reportedCols = proposed.cols;
          reportedRows = proposed.rows;
          reportSize(proposed.cols, proposed.rows);
        }
        return true;
      }
      try {
        const proposed = fit.proposeDimensions();
        if (!proposed) return true;
        if (proposed.cols === reportedCols && proposed.rows === reportedRows) {
          return true;
        }

        const dc = Math.abs(proposed.cols - reportedCols);
        const dr = Math.abs(proposed.rows - reportedRows);
        const reversing =
          proposed.cols === prevPropCols && proposed.rows === prevPropRows;
        if (
          dc <= 1 &&
          dr <= 1 &&
          reversing &&
          performance.now() - lastFitAt < 250
        ) {
          return true;
        }

        // If the user was viewing the bottom (common mid-session),
        // shrinking the host (e.g. prompt editor opening) leaves xterm's
        // viewport anchored to its prior scrollback offset, hiding the
        // latest output until a wheel-tick re-snaps the viewport. Detect
        // the at-bottom case before fit() and re-anchor afterwards.
        const buf = term.buffer.active;
        const wasAtBottom = buf.viewportY === buf.length - term.rows;

        prevPropCols = reportedCols;
        prevPropRows = reportedRows;
        reportedCols = proposed.cols;
        reportedRows = proposed.rows;
        lastFitAt = performance.now();
        // Render at natural now for responsive feedback; if another viewer is
        // smaller, the daemon's onSize shrinks us to the effective size next.
        fit.fit();

        if (wasAtBottom) snapToBottom();
        reportSize(proposed.cols, proposed.rows);
        return false;
      } catch {
        return true;
      }
    };

    // macOS maximize / fullscreen animates the content size over several
    // hundred ms and may stop firing resize events before it reaches the
    // final size, leaving xterm fit to an intermediate (pre-maximize) width.
    // After a resize burst — and after the initial mount — poll the host size
    // and re-fit until it holds steady for two consecutive samples (or a hard
    // cap), so we always land on the settled width. safeFit() is a guarded
    // no-op when the size hasn't changed, so each tick is cheap.
    let settlePoll: number | null = null;
    const scheduleSettle = () => {
      if (isRemote) return;
      if (settlePoll !== null) window.clearTimeout(settlePoll);
      let prevW = host.clientWidth;
      let prevH = host.clientHeight;
      let stable = 0;
      const deadline = performance.now() + 2500;
      const tick = () => {
        const w = host.clientWidth;
        const h = host.clientHeight;
        const sizeStable = w === prevW && h === prevH;
        prevW = w;
        prevH = h;
        // Settle only when the host size held AND the terminal already
        // matches the proposed dims. A fit that lands a column short (xterm
        // internals still catching up to a mid-launch maximize) returns
        // false and keeps the poll alive instead of being treated as final.
        const converged = safeFit();
        if (sizeStable && converged) {
          stable++;
        } else {
          stable = 0;
        }
        if (stable < 2 && performance.now() < deadline) {
          settlePoll = window.setTimeout(tick, 120);
        } else {
          settlePoll = null;
        }
      };
      settlePoll = window.setTimeout(tick, 120);
    };

    const waitFonts = (document as any).fonts?.ready
      ? (document as any).fonts.ready
      : Promise.resolve();

    const setup = async () => {
      await waitFonts;
      // rAF never fires while the window isn't painting (display asleep,
      // minimized), which would stall the spawn indefinitely — fatal after a
      // context-handoff restart has already killed the old session. The timer
      // still runs (throttled) in the background.
      await new Promise<void>((r) => {
        requestAnimationFrame(() => requestAnimationFrame(() => r()));
        window.setTimeout(r, 200);
      });
      if (disposed) return;
      safeFit();
      scheduleSettle();
      scheduleRemoteLayout();

      try {
        const id = await transport.spawn({
          cwd,
          cmd,
          args,
          cols: isRemote && reportedCols > 0 ? reportedCols : term.cols,
          rows: isRemote && reportedRows > 0 ? reportedRows : term.rows,
          profileId: spawnProfileId ?? targetKey,
          claudeStatus: format === "claude" && transport === localTransport,
        });
        if (disposed) {
          transport.kill(id).catch(() => {});
          return;
        }
        sessionId = id;

        writeRef.current = enqueueWrite;
        // (Re-)attach: the daemon's headless model serializes one clean frame.
        // Reset the freshly-mounted xterm and write it — no mid-escape-sliced
        // bytes, no stale Ink frames — then re-pin to the bottom.
        unlistenCleanFrame = transport.onCleanFrame(id, (snapshot) => {
          if (disposed) return;
          cleanFrameSeen = true;
          if (startupWipeTimer !== null) {
            window.clearTimeout(startupWipeTimer);
            startupWipeTimer = null;
          }
          term.reset();
          stickToBottom = true;
          term.write(snapshot, () => {
            if (!disposed) snapToBottom();
          });
          // A clean frame means we're attached to a live remote session with
          // its current screen on display — the PTY is interactive, so mark the
          // terminal ready. Without this, an idle TUI that emits no further
          // onData (cursor/agy/codex sitting at a prompt) never flips readyRef,
          // so every prompt-editor write buffers in pendingRef forever. (claude's
          // Ink repaints via onData and flipped readyRef on its own.)
          lastDataAtRef.current = performance.now();
          if (!readyRef.current) {
            readyRef.current = true;
            if (pendingRef.current && writeRef.current) {
              writeRef.current(pendingRef.current);
              pendingRef.current = null;
            }
          }
        });
        // The effective (smallest-wins) size across all viewers. Render our grid
        // at it — letterboxing any extra pane space — so inline-TUI cursor-up
        // redraws align. A viewer wider than the shared PTY would otherwise wrap
        // differently and ghost on every redraw. For a sole viewer this equals
        // our own reported size, so it's a no-op.
        unlistenSize = transport.onSize(id, ({ cols, rows }) => {
          if (disposed || cols < 1 || rows < 1) return;
          if (cols === term.cols && rows === term.rows) return;
          const buf = term.buffer.active;
          const wasAtBottom = buf.viewportY === buf.length - term.rows;
          term.resize(cols, rows);
          scheduleRemoteLayout();
          if (wasAtBottom) snapToBottom();
        });
        let readyTimer: number | null = null;
        unlistenData = transport.onData(id, (data) => {
          if (!startupWipeArmed && !cleanFrameSeen) {
            startupWipeArmed = true;
            startupWipeTimer = window.setTimeout(() => {
              startupWipeTimer = null;
              if (!disposed && !cleanFrameSeen) term.write("\x1b[3J");
            }, 600);
          }
          if (stickToBottom) {
            term.write(data, () => {
              if (stickToBottom && !term.hasSelection()) snapToBottom();
            });
          } else {
            // Scrolled up reading history: keep the position but resize the sizer
            // so the thumb shrinks as the buffer grows (remote only).
            term.write(data, isRemote ? () => scheduleRemoteLayout() : undefined);
          }
          lastDataAtRef.current = performance.now();
          recentOutputRef.current = (recentOutputRef.current + data).slice(
            -4000
          );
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
        unlistenExit = transport.onExit(id, ({ exitCode, signal }) => {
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
      } catch (e) {
        term.write(`\r\n\x1b[31mfailed to spawn: ${String(e)}\x1b[0m\r\n`);
      }
    };
    setup();

    let resizeTimer: number | null = null;
    const debouncedFit = () => {
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        safeFit();
        scheduleSettle();
        // Remote: the grid size is fixed, but the panel (clientHeight) changed,
        // so re-map the scroll and re-pin to bottom if stuck.
        scheduleRemoteLayout();
      }, 80);
    };
    window.addEventListener("resize", debouncedFit);
    const ro = new ResizeObserver(debouncedFit);
    ro.observe(host);

    return () => {
      disposed = true;
      ime.dispose();
      ro.disconnect();
      host.removeEventListener("dragover", onDragOver);
      host.removeEventListener("drop", onDrop);
      host.removeEventListener("wheel", onWheel, { capture: isRemote });
      if (isRemote) host.removeEventListener("scroll", onHostScroll);
      scrollDisposable.dispose();
      window.removeEventListener("resize", debouncedFit);
      if (ptyResizeTimer !== null) window.clearTimeout(ptyResizeTimer);
      if (resizeTimer !== null) window.clearTimeout(resizeTimer);
      if (settlePoll !== null) window.clearTimeout(settlePoll);
      if (snapRaf !== null) cancelAnimationFrame(snapRaf);
      if (layoutRaf !== null) cancelAnimationFrame(layoutRaf);
      if (startupWipeTimer !== null) window.clearTimeout(startupWipeTimer);
      sizer?.remove();
      selectionDisposable.dispose();
      unlistenData?.();
      unlistenCleanFrame?.();
      unlistenSize?.();
      unlistenExit?.();
      writeRef.current = null;
      scrollRef.current = null;
      readyRef.current = false;
      if (sessionId) transport.kill(sessionId).catch(() => {});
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
        // Unescaped attachment paths. When present they're resolved (uploaded
        // to the host on a remote terminal, then escaped) instead of `paths`.
        rawPaths?: string[];
      }>).detail;
      if (!detail || detail.target !== targetKey) return;
      const submit = detail.submit !== false; // default: send Enter at end
      const escapedPaths = detail.paths ?? [];
      const rawPaths = detail.rawPaths ?? null;
      const text = detail.text ?? "";
      const hasPaths = (rawPaths ?? escapedPaths).length > 0;
      const hasText = text.length > 0;
      const isMulti = text.includes("\n");
      if (!hasPaths && !hasText) return;

      // cursor-agent uses Enter (\r) as "newline in input"; actual submit
      // is Cmd+Enter via xterm modifyOtherKeys CSI u. claude's Ink TUI
      // submits on a plain \r.
      const isCursor = format === "cursor";
      const submitSeq = isCursor ? "\x1b[13;9u" : "\r";

      const send = (chunk: string) => {
        if (readyRef.current && writeRef.current) {
          writeRef.current(chunk);
        } else {
          pendingRef.current = (pendingRef.current ?? "") + chunk;
        }
      };

      const sleep = (ms: number) =>
        new Promise<void>((r) => window.setTimeout(r, ms));

      // Poll until `cond()` is true or `capMs` elapses. Returns whether the
      // condition was met (vs. timed out).
      const waitUntil = async (
        cond: () => boolean,
        capMs: number,
        stepMs = 50
      ): Promise<boolean> => {
        const start = performance.now();
        while (!cond()) {
          if (performance.now() - start > capMs) return false;
          await sleep(stepMs);
        }
        return true;
      };

      // Wait for the TUI to finish rendering whatever the previous write
      // triggered: it must emit at least one output chunk AFTER `since`, then
      // fall quiet for `quietMs`. This replaces fixed delays — an attached
      // image's [Image #N] placeholder can take far longer than any guess to
      // read+render, and sending text/Enter mid-render reorders the input and
      // drops the submit. `capMs` bounds the wait if no output ever comes.
      const waitForRenderSettle = async (
        since: number,
        quietMs: number,
        capMs: number
      ): Promise<void> => {
        const start = performance.now();
        while (performance.now() - start <= capMs) {
          const sawOutput = lastDataAtRef.current > since;
          const quietFor = performance.now() - lastDataAtRef.current;
          if (sawOutput && quietFor >= quietMs) return;
          await sleep(50);
        }
      };

      // Resolve once at least `need` "[Image #N]" placeholders have rendered
      // into recentOutputRef (reset to "" by the caller right before the
      // paste, so every match is from this send). Returns false on timeout.
      // claude's Ink TUI styles the placeholder, so the raw bytes interleave
      // ANSI escapes (e.g. "[Image\x1b[2m #1\x1b[22m]") — strip CSI sequences
      // before matching or the marker is never seen and we burn the full cap.
      const stripAnsi = (s: string): string =>
        s.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, "");
      const waitForImageMarkers = async (
        need: number,
        capMs: number
      ): Promise<boolean> => {
        const start = performance.now();
        while (performance.now() - start <= capMs) {
          const seen = (
            stripAnsi(recentOutputRef.current).match(/\[Image\s*#/g) ?? []
          ).length;
          if (seen >= need) return true;
          await sleep(50);
        }
        return false;
      };

      void (async () => {
        // Programmatic ptyWrite bypasses xterm's scrollOnUserInput, so if the
        // user had scrolled up, the sent message and its response would run
        // below the viewport unseen. Re-anchor once per send.
        scrollRef.current?.();

        // Gate the whole sequence on the terminal being interactive. Before
        // readyRef flips, send() buffers into pendingRef and concatenates —
        // which would collapse the image-paste, text, and \r into one chunk
        // and break both ordering and submit. Wait it out (best-effort cap).
        await waitUntil(() => readyRef.current, 6000);

        // (1) Paths first, in their OWN bracketed paste. Mixing paths and
        // user text in one paste makes claude keep the raw path next to
        // [Image #N], and prevents cursor-agent from recognising the path
        // at all. Sending them separately matches the manual drop flow
        // (drop image → wait for [Image #N] → type text).
        if (hasPaths) {
          let pastePaths: string[];
          try {
            pastePaths = rawPaths
              ? await resolvePasteRef.current(rawPaths)
              : escapedPaths;
          } catch {
            // Upload cancelled → abort the whole send (no text, no submit).
            return;
          }
          recentOutputRef.current = "";
          const at = performance.now();
          send(`\x1b[200~${pastePaths.join(" ")}\x1b[201~`);
          // Wait for the [Image #N] placeholder to actually render before
          // typing more — otherwise the text lands before the image and the
          // submit is swallowed mid-load. A bare quiet-settle isn't enough:
          // claude echoes the raw path immediately, then resolves it to the
          // placeholder only after reading the file, which can outlast any
          // quiet window. Wait for the literal markers (one per path), then a
          // short settle; fall back to a longer settle if they never appear
          // (e.g. a non-image attachment).
          const got = await waitForImageMarkers(pastePaths.length, 4000);
          await waitForRenderSettle(at, got ? 200 : 400, got ? 1500 : 2000);
        }

        // (2) Text after paths (or alone). Leading space when paths were
        // sent so the cursor sits AFTER [Image #N] with separation.
        if (hasText) {
          const prefix = hasPaths ? " " : "";
          const at = performance.now();
          if (isMulti) {
            send(`\x1b[200~${prefix}${text}\x1b[201~`);
          } else {
            send(prefix + text);
          }
          // Let the echo settle so the trailing \r arrives as its own read
          // (a paste+Enter in one chunk is treated as a newline, not submit).
          await waitForRenderSettle(at, 150, 1500);
        }

        // (3) Submit sequence.
        if (submit) {
          send(submitSeq);
          // cursor-agent leaves the input intact after CSI u Cmd+Enter,
          // so flood Backspaces to clear residual TEXT. Skip when the
          // user only sent attachments — cursor handles [Image #N]
          // cleanup itself and BSes would chew into the next prompt.
          if (isCursor && hasText) {
            await sleep(160);
            const n = Math.max(text.length + 8, 32);
            send("\x7f".repeat(n));
          }
        }
      })();
    };
    window.addEventListener("dripper:send-to-terminal", handler);
    return () =>
      window.removeEventListener("dripper:send-to-terminal", handler);
  }, [targetKey, format]);

  const uploadPct =
    upload && upload.total > 0
      ? Math.min(100, Math.round((upload.sent / upload.total) * 100))
      : 0;

  return (
    <div className="terminal-host-wrap">
      <div
        ref={containerRef}
        className={isRemote ? "terminal-host terminal-host-remote" : "terminal-host"}
      />
      {upload && (
        <div className="terminal-upload-overlay">
          <span className="terminal-upload-label">
            {t("remote.uploading")}
          </span>
          <div className="terminal-upload-track">
            <div
              className="terminal-upload-fill"
              style={{ width: `${uploadPct}%` }}
            />
          </div>
          <span className="terminal-upload-pct">{uploadPct}%</span>
          <button
            className="terminal-upload-cancel"
            onClick={() => uploadAbortRef.current?.abort()}
            title={t("remote.cancelUpload")}
            aria-label={t("remote.cancelUpload")}
          >
            <i className="codicon codicon-close" />
          </button>
        </div>
      )}
    </div>
  );
}
