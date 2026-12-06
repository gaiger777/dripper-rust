#!/bin/sh
# Re-derive src/tauri/api.ts from the Electron preload.
set -e
src="${1:-../wFlowApp/electron/preload.ts}"
sed -e 's#^import { contextBridge, ipcRenderer, webUtils } from "electron";#import { ipcRenderer, webUtils } from "./ipcRenderer";#' \
    -e 's#^contextBridge.exposeInMainWorld("api", api);#(window as unknown as { api: typeof api }).api = api;#' \
    "$src" > src/tauri/api.ts
