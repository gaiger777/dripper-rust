import type { PtySpawnArgs } from "./global";

export interface PtyTransport {
  spawn(args: PtySpawnArgs): Promise<string>;
  write(id: string, data: string): Promise<void>;
  resize(id: string, cols: number, rows: number): Promise<void>;
  kill(id: string): Promise<void>;
  onData(id: string, cb: (data: string) => void): () => void;
  onCleanFrame(id: string, cb: (snapshot: string) => void): () => void;
  // The effective (smallest-wins) grid size to render at, so a viewer wider than
  // the shared PTY letterboxes instead of ghosting on inline-TUI redraws.
  onSize(id: string, cb: (size: { cols: number; rows: number }) => void): () => void;
  onExit(id: string, cb: (info: { exitCode: number; signal?: number }) => void): () => void;
  // Remote-only: ship a local attachment to the host, returning the host path.
  // Absent on local transports, where the PTY shares the file's filesystem.
  // onProgress reports (sent, total) bytes as the host ACKs the transfer;
  // aborting `signal` cancels the in-flight transfer (the promise rejects).
  upload?(
    localPath: string,
    onProgress?: (sent: number, total: number) => void,
    signal?: AbortSignal
  ): Promise<string>;
}

let uploadSeq = 0;

export const localTransport: PtyTransport = {
  spawn: (a) => window.api.ptySpawn(a),
  write: (id, d) => window.api.ptyWrite(id, d),
  resize: (id, c, r) => window.api.ptyResize(id, c, r),
  kill: (id) => window.api.ptyKill(id),
  onData: (id, cb) => window.api.onPtyData(id, cb),
  onCleanFrame: (id, cb) => window.api.onPtyCleanFrame(id, cb),
  onSize: (id, cb) => window.api.onPtySize(id, cb),
  onExit: (id, cb) => window.api.onPtyExit(id, cb),
};

export const remoteTransport: PtyTransport = {
  spawn: (a) => window.api.remotePtySpawn(a),
  write: (id, d) => window.api.remotePtyWrite(id, d),
  resize: (id, c, r) => window.api.remotePtyResize(id, c, r),
  kill: (id) => window.api.remotePtyKill(id),
  onData: (id, cb) => window.api.onRemotePtyData(id, cb),
  onCleanFrame: (id, cb) => window.api.onRemotePtyCleanFrame(id, cb),
  onSize: (id, cb) => window.api.onRemotePtySize(id, cb),
  onExit: (id, cb) => window.api.onRemotePtyExit(id, cb),
  upload: (p, onProgress, signal) => {
    const uploadId = `up-${++uploadSeq}`;
    const cleanups: Array<() => void> = [];
    if (onProgress) {
      cleanups.push(
        window.api.onRemoteUploadProgress((d) => {
          if (d.uploadId === uploadId) onProgress(d.sent, d.total);
        })
      );
    }
    if (signal) {
      const onAbort = () => void window.api.remoteUploadCancel(uploadId);
      signal.addEventListener("abort", onAbort, { once: true });
      cleanups.push(() => signal.removeEventListener("abort", onAbort));
    }
    return window.api
      .remoteUpload(p, uploadId)
      .finally(() => cleanups.forEach((f) => f()));
  },
};
