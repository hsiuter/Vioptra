<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { backend, type Code, type Config, type Mode, type Profile, type State, type Video, type Words } from "./backend";
import Dial from "./Dial.vue";
import { focusText, isoStops, lenses, nearest, pairs, range, shutterStops, shutterText } from "./lens";
import { htmlLanguage, language, t } from "./text";

const state = ref<State | null>(null);
const config = ref<Config | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const settings = ref<HTMLDialogElement | null>(null);
const problem = ref("");
const naming = ref(false);
const newName = ref("");
// Eight teeth around the middle.
const GEAR = Array.from({ length: 32 }, (_, i) => {
  const r = i % 4 < 2 ? 10 : 7.4, a = ((i + (i % 2 ? -0.15 : 0.15)) * Math.PI) / 16;
  return `${i ? "L" : "M"}${(12 + r * Math.cos(a)).toFixed(2)} ${(12 + r * Math.sin(a)).toFixed(2)}`;
}).join("") + "Z";
let alive = true;
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

const info = computed(() => pairs(state.value?.info ?? ""));
const now = computed(() => pairs(state.value?.status ?? ""));
const live = computed(() => state.value?.phase === "live");
const canManual = computed(() => !!range(info.value, "iso"));
// What this lens can do, once the phone has said so about the chosen one; phone apps before 0.4.0 do not say which.
const formats = computed(() => (info.value.camera && info.value.camera === lensNow.value ? (info.value.formats ?? "").split(",").filter(Boolean) : []));
const can = (size: string, fps: number) => (formats.value.length ? formats.value.includes(`${size}@${fps}`) : fps <= 30 || size !== "3840x2160");
const SIZES = [["3840x2160", "4K"], ["1920x1080", "1080p"], ["1280x720", "720p"]];
const sizes = computed(() => SIZES.map(([id, name]) => {
  const ok = can(id, config.value?.fps ?? 30);
  return { id, ok, name: ok || !formats.value.length ? name : `${name}${t.value.not}` };
}));
/** The size to use at 60 fps: the chosen one if possible, or "" if this lens has none. */
const fastSize = computed(() => [config.value?.size ?? "", "1920x1080", "1280x720"].find((s) => s !== "auto" && s && can(s, 60)) ?? "");
function goFast() { config.value!.fps = 60; config.value!.size = fastSize.value; }
const fast = computed(() => (config.value?.fps ?? 30) > 30);

// ---- keeping the Rust side up to date: at most every 60 ms while dragging, saved when it settles
let sendTimer = 0, saveTimer = 0, dirty = false, known = "";
async function push(save: boolean) {
  try {
    await backend.setConfig(JSON.parse(JSON.stringify(config.value)), save);
    problem.value = "";
  } catch (e) {
    problem.value = String(e);
  }
}
watch(config, (_, old) => {
  if (!old || JSON.stringify(config.value) === known) return; // just read, nothing to send
  known = "";
  dirty = true;
  sendTimer ||= window.setTimeout(() => { sendTimer = 0; push(false); }, 60);
  clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => { dirty = false; push(true); }, 600);
}, { deep: true });
async function reload() {
  const c = await backend.loadConfig();
  known = JSON.stringify(c);
  clearTimeout(sendTimer); clearTimeout(saveTimer);
  sendTimer = 0; dirty = false;
  config.value = c;
  if (isManual("wb")) kelvin.value = Number(get("wb"));
}
const flush = () => { if (dirty) push(true); };

const get = (k: string) => config.value?.controls[k] ?? "auto";
const set = (k: string, v: string | number) => { if (config.value) config.value.controls[k] = String(v); };
// Settings are kept but have no effect where the phone does not allow them (60 fps).
const isManual = (k: string) => (!live.value || canManual.value) && !["auto", "lock"].includes(get(k));
const shown = (k: string, reported: string) => Number(isManual(k) ? get(k) : now.value[reported] ?? NaN);

// ---- exposure: ISO and shutter turn manual together, starting from what the phone was using
const isos = computed(() => isoStops(range(info.value, "iso") ?? [50, 3200]));
const shutters = computed(() => shutterStops(range(info.value, "shutter_ns") ?? [1e5, 33333333]));
const iso = computed(() => shown("iso", "iso"));
const shutter = computed(() => shown("shutter", "shutter_ns"));
const exposureManual = computed(() => isManual("iso") || isManual("shutter"));
function exposure(mode: string) {
  if (mode === "auto") { set("iso", "auto"); set("shutter", "auto"); return; }
  const i = isos.value[nearest(isos.value, iso.value || 400)], s = shutters.value[nearest(shutters.value, shutter.value || 16666667)];
  set("iso", i); set("shutter", s);
}
const ev = computed(() => (get("ev") === "auto" ? 0 : Number(get("ev"))));
const evRange = computed(() => range(info.value, "ev") ?? [-2, 2]);

const focus = computed(() => shown("focus", "focus"));
const focusMax = computed(() => range(info.value, "focus")?.[1] ?? 10);
function focusMode(m: string) { set("focus", m === "auto" ? "auto" : (focus.value || 1).toFixed(2)); }

const wbMode = computed(() => (isManual("wb") ? "manual" : get("wb") === "lock" ? "lock" : "auto"));
const kelvin = ref(5000);
function whiteBalance(m: string) { set("wb", m === "manual" ? kelvin.value : m); }
function moveKelvin(v: number) { kelvin.value = v; set("wb", v); }

const zoomRange = computed(() => range(info.value, "zoom") ?? [1, 8]);
const zoom = computed(() => (get("zoom") === "auto" ? 1 : Number(get("zoom"))));
// The slider is logarithmic: 1x to 2x feels as far as 4x to 8x.
const zoomPos = computed(() => Math.log2(zoom.value));
const setZoom = (p: number) => { const z = 2 ** p; set("zoom", (Math.abs(z - 1) < 0.04 ? 1 : z).toFixed(2)); };
const torch = computed({ get: () => get("torch") === "1", set: (v) => set("torch", v ? 1 : 0) });

// ---- phones
const phones = computed(() => {
  const all = [...(state.value?.phones ?? [])], chosen = config.value?.phone;
  if (chosen && !all.includes(chosen)) all.push(chosen);
  return all;
});

// ---- lenses
const lensList = computed(() => {
  const l = lenses(info.value.lenses || config.value?.lenses || "");
  return l.length ? l : [{ id: config.value?.camera ?? "0", front: false, mm: 0 }];
});
/** The lens in use: the phone takes its main one if it does not have the chosen one. */
const lensNow = computed({
  get: () => {
    const id = config.value?.camera ?? "0", used = info.value.camera;
    return used && !lenses(info.value.lenses ?? "").some((l) => l.id === id) ? used : id;
  },
  set: (id) => { config.value!.camera = id; },
});
const otherLens = computed(() => live.value && lensNow.value !== config.value?.camera);
const lensName = (l: { id: string; front: boolean; mm: number }) =>
  !l.mm ? `${t.value.lens} ${l.id}` : `${l.front ? t.value.front : t.value.back} ${l.mm} mm${!l.front && l.mm < 18 ? t.value.ultrawide : ""}`;
watch(() => info.value.lenses, (l) => { if (l && config.value && config.value.lenses !== l) config.value.lenses = l; });

// ---- profiles
const videoNow = (): Video => ({ camera: config.value!.camera, size: config.value!.size, fps: config.value!.fps, mbps: config.value!.mbps, rotate: config.value!.rotate, mirror: config.value!.mirror });
const sameVideo = (v?: Partial<Video>) => !v || (Object.keys(v) as (keyof Video)[]).every((k) => v[k] === config.value![k]);
// Several can match; one that also names the lens and format says more than the others.
const matches = computed(() => { const m = config.value!.profiles.filter(fits); const full = m.filter((p) => p.video); return full.length ? full : m; });
const allAuto = computed(() => !matches.value.length && same({}, config.value!.controls));
const inUse = (p: Profile) => matches.value.includes(p);
const fits = (p: Profile) => sameVideo(p.video) && same(p.controls, config.value!.controls);
function same(a: Record<string, string>, b: Record<string, string>) {
  const off: Record<string, string> = { torch: "0", zoom: "1", ev: "0" };
  const value = (c: Record<string, string>, k: string) => {
    const v = c[k] ?? "auto";
    return v === "auto" ? off[k] ?? "auto" : isNaN(Number(v)) ? v : String(Number(v));
  };
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].every((k) => value(a, k) === value(b, k));
}
function useProfile(c: Record<string, string>, video?: Partial<Video>) {
  Object.assign(config.value!, video);
  const all = { iso: "auto", shutter: "auto", focus: "auto", wb: "auto", ev: "auto", zoom: "auto", torch: "0" };
  config.value!.controls = { ...all, ...c };
}
function saveProfile() {
  const name = newName.value.trim();
  if (!name || !config.value) return;
  const p: Profile = { name, controls: { ...config.value.controls }, video: videoNow() };
  const i = config.value.profiles.findIndex((x) => x.name === name);
  if (i >= 0) config.value.profiles[i] = p; else config.value.profiles.push(p);
  naming.value = false;
  newName.value = "";
}
const removeProfile = (name: string) => { config.value!.profiles = config.value!.profiles.filter((p) => p.name !== name); };

// ---- Wi-Fi pairing
const code = ref<Code | null>(null);
const pairing = ref<"" | "waiting" | "done" | "expired">("");
const appStep = ref<"" | "busy" | "done">("");
const appProblem = ref("");
let round = 0;
async function pair() {
  const mine = ++round;
  try { code.value = await backend.pairStart(); } catch (e) { problem.value = String(e); return; }
  pairing.value = "waiting";
  appStep.value = "";
  appProblem.value = "";
  while (alive && mine === round && pairing.value === "waiting") {
    await pause(400);
    const s = await backend.pairState();
    if (mine === round) pairing.value = s;
  }
  if (mine === round && pairing.value === "done") {
    await pause(1800);
    if (mine === round) closePairing();
  }
}
function closePairing() {
  round++;
  pairing.value = "";
  code.value = null;
  backend.pairStop();
}
const unpair = (name: string) => backend.unpair(name).catch((e) => { problem.value = String(e); });
async function installApp() {
  appStep.value = "busy";
  appProblem.value = "";
  try { await backend.installApp(); appStep.value = "done"; } catch (e) {
    appStep.value = "";
    appProblem.value = String(e).includes("no phone on USB") ? t.value.needCable : t.value.installFailed + e;
  }
}

// ---- what to tell the user
const badge = computed(() => {
  const s = state.value;
  if (!s) return { tone: "", text: t.value.starting };
  if (!s.installed) return { tone: "warn", text: t.value.notInstalled };
  if (s.paused) return { tone: "warn", text: t.value.paused };
  if (s.phase === "live") return s.in_use ? { tone: "on", text: t.value.inUse } : { tone: "ok", text: t.value.previewing };
  if (s.phase === "idle" || s.phase === "opening") return { tone: "ok", text: t.value.standby };
  return { tone: "warn", text: t.value.notConnected };
});
const message = computed((): { title: string; body: string; install?: boolean; pair?: boolean; resume?: boolean } | null => {
  const s = state.value;
  if (!s || live.value) return null;
  if (!s.installed) return { title: t.value.installTitle, body: t.value.installBody, install: true };
  if (s.paused) return { title: t.value.pausedTitle, body: t.value.pausedBody, resume: true };
  switch (s.phase) {
    case "no_phone": if (config.value?.phone && phones.value.length > 1) return { title: t.value.chosenTitle(config.value.phone), body: t.value.chosenBody };
      if (s.paired.length && config.value?.way !== "usb") return { title: t.value.notFoundTitle, body: t.value.notFoundBody };
      if (config.value?.way === "wifi") return { title: t.value.unpairedTitle, body: t.value.unpairedBody, pair: true };
      return { pair: true, title: t.value.plugTitle, body: t.value.plugBody };
    case "unauthorized": return { title: t.value.allowTitle, body: t.value.allowBody };
    case "offline": return { title: t.value.offlineTitle, body: t.value.offlineBody };
    default: return { title: t.value.openingTitle, body: error.value };
  }
});
const KNOWN: Record<string, "silent" | "busy" | "taken" | "stranger" | "mismatch" | "refused"> = {
  "the phone refused every size and frame rate": "refused",
  "the phone stopped answering": "silent",
  "another app is using the camera": "busy",
  "another app took the camera": "taken",
  "this is not the paired phone": "stranger",
  "the phone app and this program do not fit together; update both": "mismatch",
};
const error = computed(() => { const e = state.value?.error ?? ""; return KNOWN[e] ? t.value[KNOWN[e]] : e; });
const lowered = computed(() => {
  const m = live.value ? state.value?.lowered : null;
  const name = (x: Mode) => `${x.width > 1920 ? "4K" : `${x.height}p`} ${x.fps} fps`;
  return m ? t.value.lowered(name(m[0]), name(m[1])) : "";
});

// ---- the phone app, used over Wi-Fi
const older = (a: string, b: string) => {
  const x = a.split(".").map(Number), y = b.split(".").map(Number), i = x.findIndex((n, k) => n !== y[k]);
  return i >= 0 && x[i] < y[i];
};
const appOld = computed(() => {
  const s = state.value;
  return !!s?.app && (s.app === "old" || older(s.app, s.version));
});

// ---- pause and start with Windows
const setPaused = (on: boolean) => backend.setPaused(on).catch((e) => { problem.value = String(e); });
const autostart = ref(false);
async function openSettings() {
  autostart.value = await backend.autostart(); // Task Manager can change it too
  settings.value?.showModal();
}
async function setAutostart() {
  try { await backend.setAutostart(autostart.value); } catch (e) { problem.value = String(e); }
  autostart.value = await backend.autostart();
}

// ---- diagnostics for problem reports
const report = ref("");
const copied = ref(false);
async function copyReport() {
  try { report.value = await backend.report(); } catch (e) { report.value = String(e); }
  try { await navigator.clipboard.writeText(report.value); copied.value = true; } catch { copied.value = false; }
}

const installing = ref(false);
async function install() {
  installing.value = true;
  try { await backend.install(); problem.value = ""; } catch (e) { problem.value = t.value.installFailed + e; }
  installing.value = false;
}

// ---- language, also of the tray menu
watch(() => config.value?.language, (l) => { if (l) language.value = l; });
watch(t, (t) => {
  document.documentElement.lang = htmlLanguage.value;
}, { immediate: true });
const words = computed((): Words | null => config.value && {
  open: t.value.trayOpen, quit: t.value.trayQuit, pause: t.value.pause, profiles: t.value.profiles, lenses: t.value.lens, all_auto: t.value.allAuto,
  used: [...(allAuto.value ? [""] : []), ...matches.value.map((p) => p.name)],
  lens_list: lensList.value.map((l): [string, string] => [l.id, lensName(l)]), lens: lensNow.value,
});
// Also when a profile comes or goes, which the menu lists.
watch(() => JSON.stringify([words.value, config.value?.profiles.map((p) => p.name)]), () => { if (words.value) backend.setTray(words.value); });

// ---- updates
const offer = computed(() => {
  const u = state.value?.update, name = `${t.value.available} ${u?.version}`;
  switch (u?.step) {
    case "available": return { text: state.value!.in_use ? `${name}　${t.value.interrupts}` : name, action: t.value.update };
    case "downloading": return { text: `${t.value.downloading} ${u.version}　${u.percent}%` };
    case "installing": return { text: t.value.installing };
    case "failed": return { text: t.value.updateFailed, action: t.value.retry };
  }
  return null;
});
const checked = computed(() => {
  const u = state.value?.update;
  if (u?.step === "checking") return t.value.checking;
  if (u?.step === "newest") return t.value.newest;
  if (u?.step === "unknown") return t.value.unknown;
  return u?.version ? `${t.value.available} ${u.version}` : "";
});
const canCheck = computed(() => ["none", "newest", "unknown"].includes(state.value?.update.step ?? ""));
const installUpdate = () => { backend.installUpdate().catch(() => { /* the state says that it failed */ }); };

// ---- polling
async function pollState() {
  while (alive) {
    try { state.value = await backend.state(); } catch (e) { problem.value = String(e); }
    await pause(300);
  }
}
async function pollPreview() {
  let seen = 0;
  while (alive) {
    try {
      const b = await backend.preview(seen);
      if (b.byteLength > 16 && canvas.value) {
        const d = new DataView(b), w = d.getUint32(0, true), h = d.getUint32(4, true);
        seen = Number(d.getBigUint64(8, true));
        if (canvas.value.width !== w || canvas.value.height !== h) { canvas.value.width = w; canvas.value.height = h; }
        canvas.value.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(b, 16), w, h), 0, 0);
      }
    } catch { /* the state line already says what is wrong */ }
    await pause(35);
  }
}
onMounted(async () => {
  window.addEventListener("blur", flush);
  await reload();
  backend.onConfig(reload);
  pollState();
  pollPreview();
});
onBeforeUnmount(() => { alive = false; window.removeEventListener("blur", flush); });
</script>

<template>
  <main v-if="config">
    <section class="view">
      <header>
        <span class="badge" :class="badge.tone">{{ badge.text }}</span>
        <span class="phone">{{ state?.phone }}<template v-if="state?.phone">　{{ state.wifi ? "Wi-Fi" : "USB" }}</template></span>
        <span v-if="live" class="format">{{ state!.width }} × {{ state!.height }}　{{ state!.fps.toFixed(0) }} fps　{{ state!.mbps.toFixed(0) }} Mb/s</span>
        <button v-if="state?.installed" class="pause" :aria-pressed="state.paused" @click="setPaused(!state.paused)">{{ state.paused ? t.resume : t.pause }}</button>
        <button class="gear" :aria-label="t.settings" :title="t.settings" @click="openSettings">
          <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3" /><path :d="GEAR" /></svg>
        </button>
      </header>
      <div v-if="offer" class="update" role="status">
        <span>{{ offer.text }}</span>
        <button v-if="offer.action" class="primary" @click="installUpdate">{{ offer.action }}</button>
      </div>
      <div class="frame" :class="{ tall: pairing }">
        <canvas v-show="live && !pairing" ref="canvas" width="640" height="360" :aria-label="t.preview"></canvas>
        <div v-if="pairing" class="pairing">
          <svg v-if="code && pairing === 'waiting'" :viewBox="`-3 -3 ${code.size + 6} ${code.size + 6}`" role="img" :aria-label="t.code"><path :d="code.path" /></svg>
          <div v-if="pairing === 'waiting'">
            <h1>{{ t.scanTitle }}</h1>
            <ol>
              <li>{{ t.scanApp }}
                <button class="text" :disabled="appStep === 'busy'" @click="installApp">{{ appStep === "busy" ? t.puttingApp : appStep === "done" ? t.hasApp : t.putApp }}</button></li>
              <li>{{ t.scanWifi }}</li>
              <li>{{ t.scanCode }}</li>
            </ol>
            <p v-if="appProblem" class="problem" role="alert">{{ appProblem }}</p>
            <button @click="closePairing">{{ t.cancel }}</button>
          </div>
          <div v-else-if="pairing === 'done'"><h1>{{ t.pairedTitle }}</h1><p>{{ t.pairedBody }}</p></div>
          <div v-else><h1>{{ t.expired }}</h1><button class="primary" @click="pair">{{ t.newCode }}</button> <button @click="closePairing">{{ t.cancel }}</button></div>
        </div>
        <div v-else-if="message" class="message">
          <h1>{{ message.title }}</h1>
          <p>{{ message.body }}</p>
          <button v-if="message.install" class="primary" :disabled="installing" @click="install">{{ installing ? t.waitingForWindows : t.install }}</button>
          <button v-if="message.resume" class="primary" @click="setPaused(false)">{{ t.resume }}</button>
          <button v-if="message.pair" class="primary" @click="pair">{{ t.pairInstead }}</button>
        </div>
      </div>
      <dl v-if="live" class="readout" :aria-label="t.readout">
        <div :class="{ held: exposureManual }"><dt>ISO</dt><dd>{{ now.iso ?? "–" }}</dd></div>
        <div :class="{ held: exposureManual }"><dt>{{ t.shutter }}</dt><dd>{{ shutterText(Number(now.shutter_ns)) }}</dd></div>
        <div :class="{ held: isManual('focus') }"><dt>{{ t.focus }}</dt><dd>{{ now.focus && now.focus !== "null" ? focusText(Number(now.focus)) : "–" }}</dd></div>
        <div :class="{ held: wbMode !== 'auto' }"><dt>{{ t.wb }}</dt><dd>{{ wbMode === "manual" ? `${get("wb")} K` : wbMode === "lock" ? t.locked : t.auto }}</dd></div>
        <div><dt>{{ t.zoom }}</dt><dd>{{ Number(now.zoom ?? 1).toFixed(1) }}×</dd></div>
      </dl>
      <div v-if="!pairing && appOld" class="update" role="status">
        <span>{{ appProblem || t.appOld }}</span>
        <button class="primary" :disabled="appStep === 'busy'" @click="installApp">{{ appStep === "busy" ? t.puttingApp : t.putAppButton }}</button>
      </div>
      <p v-if="lowered" class="note" role="status">{{ lowered }}</p>
      <p v-if="live && state?.slow" class="note" role="status">{{ t.slow }}</p>
      <p v-if="problem || (error && !message?.body.includes(error))" class="problem" role="alert">{{ problem || error }}</p>
      <p class="hint">{{ t.hint }}</p>
    </section>

    <aside>
      <div class="group">
        <label v-if="phones.length > 1 || config.phone" class="row"><span>{{ t.phone }}</span>
          <select v-model="config.phone"><option value="">{{ t.auto }}</option><option v-for="p in phones" :key="p" :value="p">{{ p }}</option></select>
        </label>
        <label class="row"><span>{{ t.lens }}</span>
          <select v-model="lensNow"><option v-for="l in lensList" :key="l.id" :value="l.id">{{ lensName(l) }}</option></select>
        </label>
        <label class="row"><span>{{ t.size }}</span>
          <select v-model="config.size">
            <option value="auto">{{ t.byApp }}</option><option v-for="s in sizes" :key="s.id" :value="s.id" :disabled="!s.ok">{{ s.name }}</option>
          </select>
        </label>
        <div class="row"><span>{{ t.fps }}</span>
          <div class="seg" role="group" :aria-label="t.fps">
            <button :aria-pressed="!fast" @click="config.fps = 30">30</button>
            <button :aria-pressed="fast" :disabled="!fast && !fastSize" :title="fastSize ? undefined : t.no60" @click="goFast">60</button>
          </div>
        </div>
        <label class="row"><span>{{ t.bitrate }}</span>
          <select v-model.number="config.mbps">
            <option :value="0">{{ t.auto }}</option><option v-for="m in [8, 12, 20, 35, 50, 80]" :key="m" :value="m">{{ m }} Mb/s</option>
          </select>
        </label>
        <div class="row"><span>{{ t.rotate }}</span>
          <div class="seg" role="group" :aria-label="t.rotate">
            <button v-for="d in [0, 90, 180, 270]" :key="d" :aria-pressed="config.rotate === d" @click="config.rotate = d">{{ d }}°</button>
          </div>
        </div>
        <label class="row"><span>{{ t.mirror }}</span><input v-model="config.mirror" type="checkbox" class="switch" /></label>
      </div>

      <p v-if="otherLens" class="note">{{ t.otherLens }}</p>
      <p v-if="live && !canManual" class="note">{{ t.only30 }}</p>

      <div class="group">
        <Dial label="ISO" :text="iso ? String(iso) : '–'" :manual="exposureManual" :disabled="!canManual" :index="nearest(isos, iso || 400)"
          :max="isos.length - 1" @mode="exposure" @move="(i) => set('iso', isos[i])" />
        <Dial :label="t.shutter" :text="shutterText(shutter)" :manual="exposureManual" :disabled="!canManual" :index="nearest(shutters, shutter || 16666667)"
          :max="shutters.length - 1" @mode="exposure" @move="(i) => set('shutter', shutters[i])" />
        <label v-if="!exposureManual" class="slide"><span>{{ t.ev }}</span><output>{{ ev > 0 ? "+" : "" }}{{ ev.toFixed(1) }}</output>
          <input type="range" :min="evRange[0]" :max="evRange[1]" step="0.1" :value="ev" @input="set('ev', ($event.target as HTMLInputElement).value)" />
        </label>
      </div>

      <div class="group">
        <Dial :label="t.focus" :text="isNaN(focus) ? '–' : focusText(focus)" :manual="isManual('focus')" :disabled="!canManual" :index="focus || 0"
          :max="focusMax" :step="0.05" @mode="focusMode" @move="(v) => set('focus', v)" />
        <Dial :label="t.wb" :text="wbMode === 'manual' ? `${get('wb')} K` : ''" :manual="wbMode === 'manual'" :mode="wbMode" :disabled="!canManual"
          :modes="[{ key: 'auto', label: t.auto }, { key: 'lock', label: t.lock }, { key: 'manual', label: t.manual }]"
          :index="kelvin" :min="2000" :max="10000" :step="100" @mode="whiteBalance" @move="moveKelvin" />
      </div>

      <div class="group">
        <label class="slide"><span>{{ t.zoom }}</span><output>{{ zoom.toFixed(1) }}×</output>
          <input type="range" :min="Math.log2(zoomRange[0])" :max="Math.log2(zoomRange[1])" step="0.01" :value="zoomPos"
            @input="setZoom(Number(($event.target as HTMLInputElement).value))" />
        </label>
        <label class="row"><span>{{ t.torch }}</span><input v-model="torch" type="checkbox" class="switch" :disabled="info.torch === '0'" /></label>
      </div>

      <div class="group">
        <div class="row"><span>{{ t.profiles }}</span><button class="text" @click="naming = !naming">{{ naming ? t.cancel : t.saveAs }}</button></div>
        <form v-if="naming" class="naming" @submit.prevent="saveProfile">
          <input v-model="newName" maxlength="24" :placeholder="t.nameExample" :aria-label="t.name" autofocus />
          <button class="primary" :disabled="!newName.trim()">{{ t.save }}</button>
        </form>
        <ul class="profiles">
          <li><button :aria-pressed="allAuto" @click="useProfile({})">{{ t.allAuto }}</button></li>
          <li v-for="p in config.profiles" :key="p.name">
            <button :aria-pressed="inUse(p)" :title="p.video ? undefined : t.oldProfile" @click="useProfile(p.controls, p.video)">{{ p.name }}</button>
            <button class="remove" :aria-label="`${t.remove} ${p.name}`" @click="removeProfile(p.name)">×</button>
          </li>
        </ul>
      </div>
    </aside>

    <dialog ref="settings" aria-labelledby="settings-title" @close="report = ''" @click.self="settings?.close()">
      <div class="settings">
        <h1 id="settings-title">{{ t.settings }}</h1>
      <div class="group">
        <label class="row"><span>{{ t.way }}</span>
          <select v-model="config.way"><option value="auto">{{ t.auto }}</option><option value="usb">USB</option><option value="wifi">Wi-Fi</option></select>
        </label>
        <div class="row"><span>{{ t.pairing }}</span>
          <span class="actions"><button class="text" @click="settings?.close(); pair()">{{ state?.paired.length ? t.pairMore : t.pair }}</button></span>
        </div>
        <div v-for="p in state?.paired" :key="p" class="row"><span class="checked">{{ p || t.unnamed }}</span>
          <button class="text" :aria-label="`${t.unpair} ${p}`" @click="unpair(p)">{{ t.unpair }}</button>
        </div>
      </div>
      <div class="group">
        <label class="row"><span>{{ t.language }}</span>
          <select v-model="config.language"><option value="auto">{{ t.system }}</option><option value="zh">繁體中文</option><option value="en">English</option></select>
        </label>
        <label class="row"><span>{{ t.autostart }}</span><input v-model="autostart" type="checkbox" class="switch" @change="setAutostart" /></label>
      </div>
      <div class="group">
        <div class="row"><span>{{ t.version }} {{ state?.version }}</span>
          <span class="actions"><span class="checked" role="status">{{ checked }}</span>
            <button v-if="canCheck" class="text" @click="backend.checkUpdate()">{{ t.check }}</button></span>
        </div>
        <label class="row"><span>{{ t.autoCheck }}</span><input v-model="config.updates" type="checkbox" class="switch" /></label>
      </div>
      <div class="group">
        <div class="row"><span>{{ t.report }}</span>
          <span class="actions"><span v-if="report" class="checked" role="status">{{ copied ? t.copied : t.copyYourself }}</span>
            <button class="text" @click="copyReport">{{ t.copyReport }}</button></span>
        </div>
        <template v-if="report">
          <textarea readonly rows="8" :value="report" :aria-label="t.reportText"></textarea>
          <p class="checked">{{ t.reportNote }}</p>
        </template>
      </div>
        <button class="primary" @click="settings?.close()">{{ t.done }}</button>
      </div>
    </dialog>
  </main>
</template>
