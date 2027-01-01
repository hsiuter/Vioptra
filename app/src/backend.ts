// The Rust side, or a stand-in with made-up data when opened in a normal browser (pnpm dev).
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Language } from "./text";

export type Controls = Record<string, string>;
export interface Video { camera: string; size: string; fps: number; mbps: number; rotate: number; mirror: boolean; fill: boolean }
export interface Profile { name: string; controls: Controls; video?: Partial<Video> }
export interface Config extends Video {
  way: "auto" | "usb" | "wifi"; phone: string; codec: "h264" | "hevc";
  language: Language; updates: boolean;
  controls: Controls; profiles: Profile[]; lenses: string;
}
export type Phase = "no_phone" | "unauthorized" | "offline" | "idle" | "opening" | "live";
export interface Update {
  step: "none" | "checking" | "newest" | "unknown" | "available" | "downloading" | "installing" | "failed";
  version: string; percent: number;
}
export interface Mode { width: number; height: number; fps: number }
export interface State {
  phase: Phase; paused: boolean; error: string; phone: string; in_use: boolean; wifi: boolean; app: string; paired: string[]; phones: string[];
  width: number; height: number; fps: number; mbps: number; slow: boolean; hevc: boolean; lowered: [Mode, Mode] | null; info: string; status: string; installed: boolean;
  version: string; update: Update;
}
export interface Code { size: number; path: string }
export interface Words {
  open: string; quit: string; pause: string; profiles: string; lenses: string; all_auto: string;
  used: string[]; lens_list: [string, string][]; lens: string;
}
interface Backend {
  state(): Promise<State>;
  loadConfig(): Promise<Config>;
  setConfig(config: Config, save: boolean): Promise<void>;
  preview(seen: number): Promise<ArrayBuffer>;
  install(): Promise<void>;
  report(): Promise<string>;
  setTray(words: Words): Promise<void>;
  /** Calls back when the tray menu changed the configuration. */
  onConfig(changed: () => void): void;
  setPaused(on: boolean): Promise<void>;
  autostart(): Promise<boolean>;
  setAutostart(on: boolean): Promise<void>;
  checkUpdate(): Promise<void>;
  installUpdate(): Promise<void>;
  installApp(): Promise<void>;
  pairStart(): Promise<Code>;
  pairState(): Promise<"waiting" | "done" | "expired">;
  pairStop(): Promise<void>;
  unpair(name: string): Promise<void>;
}

const real: Backend = {
  state: () => invoke("state"),
  loadConfig: () => invoke("load_config"),
  setConfig: (config, save) => invoke("set_config", { config, save }),
  preview: (seen) => invoke("preview", { seen }),
  install: () => invoke("install"),
  report: () => invoke("report"),
  setTray: (words) => invoke("set_tray", { words }),
  onConfig: (changed) => { listen("config", changed); },
  setPaused: (on) => invoke("set_paused", { on }),
  autostart: () => invoke("autostart"),
  setAutostart: (on) => invoke("set_autostart", { on }),
  checkUpdate: () => invoke("check_update"),
  installUpdate: () => invoke("install_update"),
  installApp: () => invoke("install_app"),
  pairStart: () => invoke("pair_start"),
  pairState: () => invoke("pair_state"),
  pairStop: () => invoke("pair_stop"),
  unpair: (name) => invoke("unpair", { name }),
};

function fake(): Backend {
  const q = new URLSearchParams(location.search);
  const phase = (q.get("phase") ?? "live") as Phase;
  let paused = q.has("paused"), autostart = false;
  const live = phase === "live";
  let update: Update = { step: (q.get("update") ?? "none") as Update["step"], version: q.has("update") ? "0.5.0" : "", percent: 0 };
  const en = q.get("lang") === "en";
  const fast = q.has("fast");
  let paired = q.has("phones") ? ["SM-S9160", "Pixel 9"] : q.has("wifi") || q.has("paired") ? ["SM-S9160"] : [];
  let c: Config = {
    way: "auto", phone: "", language: (q.get("lang") ?? "auto") as Language, updates: true, camera: q.get("lens") ?? "0", size: "auto", fps: fast ? 60 : 30, mbps: 0, rotate: Number(q.get("rotate") ?? 0), mirror: false, fill: q.has("fill"), codec: "h264", lenses: "",
    controls: q.has("point") ? { point: q.get("point") || "0.3/0.4" } : q.has("manual") ? { iso: "400", shutter: "8333333", focus: "3.3", wb: "5000" } : {},
    profiles: [{ name: en ? "Meeting" : "會議", controls: {} }, { name: en ? "Desk at night" : "夜間書桌", controls: { iso: "800" } }],
  };
  const used = (k: string, auto: string) => (isNaN(Number(c.controls[k])) ? auto : c.controls[k]);
  const ranges = fast ? "" : "iso=50..3200 shutter_ns=49856..33333333 focus=0..10.0 wb=2000..10000 ";
  return {
    state: async () => ({
      phase: paused && live ? "idle" : phase, paused, error: q.get("error") ?? "", phone: phase === "no_phone" ? "" : "SM-S9160", in_use: q.has("used"), wifi: q.has("wifi"), app: q.get("app") ?? "", paired, phones: paired,
      width: 1920, height: 1080, fps: live ? 29.97 : 0, mbps: q.has("slow") ? 5.8 : 24.6, slow: q.has("slow"), hevc: !q.has("nohevc"),
      lowered: q.has("lowered") ? [{ width: 3840, height: 2160, fps: 30 }, { width: 1920, height: 1080, fps: 30 }] : null, installed: !q.has("setup"), version: "0.4.0", update,
      info: live ? `camera=0 sensor_fps=30 formats=${q.get("formats") ?? "3840x2160@30,1920x1080@30,1920x1080@60,1280x720@30,1280x720@60"} ${ranges}ev=-2.0..2.0 zoom=0.6..10.0 lenses=0/back/23,1/front/25,2/back/13,3/front/30 tap=1 torch=1 codec=h264` : "",
      status: live ? `iso=${used("iso", "1131")} shutter_ns=${used("shutter", "16666666")} frame_ns=33333333 focus=${used("focus", "4.76")} gains=1.43/2.17 zoom=1.0 ae=1 af=3 awb=1 af_state=4` : "",
    }),
    loadConfig: async () => c,
    setConfig: async (n) => { c = structuredClone(n); },
    preview: async (seen) => {
      if (!live || seen || paused) return new ArrayBuffer(0);
      const w = 640, h = 360, b = new ArrayBuffer(16 + w * h * 4), d = new DataView(b), p = new Uint8Array(b, 16);
      d.setUint32(0, w, true); d.setUint32(4, h, true); d.setBigUint64(8, 1n, true);
      for (let i = 0; i < w * h; i++) {
        const x = (i % w) / w, y = Math.floor(i / w) / h;
        p.set([60 + 120 * x, 70 + 70 * y, 90 + 60 * (1 - x), 255], i * 4);
      }
      return b;
    },
    install: async () => {},
    report: async () => "Vioptra 0.4.0\nWindows: 25H2, build 26200\nPhone: SM-S9160 by USB, Live, paired: no\n\nEvents (seconds since the start; now 12):\n     0.4  phone ready\n     1.0  opening camera 0 at 1920x1080, 30 fps\n",
    setTray: async () => {},
    onConfig: () => {},
    setPaused: async (on) => { paused = on; },
    autostart: async () => autostart,
    setAutostart: async (on) => { autostart = on; },
    checkUpdate: async () => { update = { ...update, step: "checking" }; setTimeout(() => { update = { ...update, step: "available", version: "0.5.0" }; }, 700); },
    installUpdate: async () => { update = { ...update, step: "downloading", percent: 42 }; },
    installApp: async () => {},
    pairStart: async () => ({ size: 21, path: "M0 0h7v7h-7zM14 0h7v7h-7zM0 14h7v7h-7zM9 9h4v4h-4z" }),
    pairState: async () => (q.has("scanned") ? ((paired = ["SM-S9160"]), "done") : "waiting"),
    pairStop: async () => {},
    unpair: async (name) => { paired = paired.filter((p) => p !== name); },
  };
}

export const backend: Backend = "__TAURI_INTERNALS__" in window ? real : fake();
