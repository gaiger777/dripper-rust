import { ipcRenderer } from "./ipcRenderer";

// Serves the Rust embedding provider (src-tauri/src/work/embedding.rs): the
// same model and pooling Electron ran in Node, here on onnxruntime-web.
const E5_PASSAGE_PREFIX = "passage: ";

type Extractor = (
  inputs: string[],
  opts: { pooling: "mean"; normalize: boolean }
) => Promise<{ tolist(): number[][] }>;

let extractor: Promise<Extractor> | null = null;

function load(model: string): Promise<Extractor> {
  if (!extractor) {
    extractor = import("@huggingface/transformers").then(async ({ env, pipeline }) => {
      env.allowLocalModels = false;
      env.allowRemoteModels = true;
      return (await pipeline("feature-extraction", model, { dtype: "q8" })) as unknown as Extractor;
    });
    extractor.catch(() => {
      extractor = null;
    });
  }
  return extractor;
}

ipcRenderer.on(
  "work:embed_request",
  async (_e: unknown, req: { reqId: number; model: string; texts: string[] }) => {
    try {
      const run = await load(req.model);
      const out = await run(
        req.texts.map((t) => `${E5_PASSAGE_PREFIX}${t}`),
        { pooling: "mean", normalize: true }
      );
      await ipcRenderer.invoke("work:embed_response", req.reqId, out.tolist(), null);
    } catch (e) {
      await ipcRenderer.invoke("work:embed_response", req.reqId, null, String(e));
    }
  }
);
