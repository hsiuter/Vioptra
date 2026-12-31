// The Rust side, or a stand-in with made-up data when opened in a normal browser (pnpm dev).
import { invoke } from "@tauri-apps/api/core";

export type Controls = Record<string, string>;
export interface Video { camera: string; size: string; fps: number; mbps: number }
export interface Profile { name: string; controls: Controls; video?: Video }
export interface Config extends Video {
  controls: Controls; profiles: Profile[]; lenses: string;
}
export type Phase = "no_phone" | "unauthorized" | "offline" | "idle" | "opening" | "live";
export interface State {
  phase: Phase; error: string; phone: string; in_use: boolean;
  width: number; height: number; fps: number; info: string; status: string; installed: boolean;
}
interface Backend {
  state(): Promise<State>;
  loadConfig(): Promise<Config>;
  setConfig(config: Config, save: boolean): Promise<void>;
  preview(seen: number): Promise<ArrayBuffer>;
  install(): Promise<void>;
}

const real: Backend = {
  state: () => invoke("state"),
  loadConfig: () => invoke("load_config"),
  setConfig: (config, save) => invoke("set_config", { config, save }),
  preview: (seen) => invoke("preview", { seen }),
  install: () => invoke("install"),
};

function fake(): Backend {
  const q = new URLSearchParams(location.search);
  const phase = (q.get("phase") ?? "live") as Phase;
  const live = phase === "live";
  const fast = q.has("fast");
  let c: Config = {
    camera: "0", size: "auto", fps: fast ? 60 : 30, mbps: 0, lenses: "",
    controls: q.has("manual") ? { iso: "400", shutter: "8333333", focus: "3.3", wb: "5000" } : {},
    profiles: [{ name: "會議", controls: {} }, { name: "夜間書桌", controls: { iso: "800" } }],
  };
  const ranges = fast ? "" : "iso=50..3200 shutter_ns=49856..33333333 focus=0..10.0 wb=2000..10000 ";
  return {
    state: async () => ({
      phase, error: q.get("error") ?? "", phone: phase === "no_phone" ? "" : "SM-S9160", in_use: q.has("used"),
      width: 1920, height: 1080, fps: live ? 29.97 : 0, installed: !q.has("setup"),
      info: live ? `sensor_fps=30 ${ranges}ev=-2.0..2.0 zoom=0.6..10.0 lenses=0/back/23,1/front/25,2/back/13,3/front/30 torch=1` : "",
      status: live ? "iso=1131 shutter_ns=16666666 frame_ns=33333333 focus=4.76 gains=1.43/2.17 zoom=1.0 ae=1 af=3 awb=1" : "",
    }),
    loadConfig: async () => c,
    setConfig: async (n) => { c = structuredClone(n); },
    preview: async (seen) => {
      if (!live || seen) return new ArrayBuffer(0);
      const w = 640, h = 360, b = new ArrayBuffer(16 + w * h * 4), d = new DataView(b), p = new Uint8Array(b, 16);
      d.setUint32(0, w, true); d.setUint32(4, h, true); d.setBigUint64(8, 1n, true);
      for (let i = 0; i < w * h; i++) {
        const x = (i % w) / w, y = Math.floor(i / w) / h;
        p.set([60 + 120 * x, 70 + 70 * y, 90 + 60 * (1 - x), 255], i * 4);
      }
      return b;
    },
    install: async () => {},
  };
}

export const backend: Backend = "__TAURI_INTERNALS__" in window ? real : fake();
