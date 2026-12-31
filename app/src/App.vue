<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { backend, type Code, type Config, type Profile, type State, type Video } from "./backend";
import Dial from "./Dial.vue";
import { focusText, isoStops, lenses, nearest, pairs, range, shutterStops, shutterText } from "./lens";

const state = ref<State | null>(null);
const config = ref<Config | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const problem = ref("");
const naming = ref(false);
const newName = ref("");
let alive = true;
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

const info = computed(() => pairs(state.value?.info ?? ""));
const now = computed(() => pairs(state.value?.status ?? ""));
const live = computed(() => state.value?.phase === "live");
const canManual = computed(() => !!range(info.value, "iso"));
const fast = computed(() => (config.value?.fps ?? 30) > 30);

// ---- keeping the Rust side up to date: at most every 60 ms while dragging, saved when it settles
let sendTimer = 0, saveTimer = 0, dirty = false;
async function push(save: boolean) {
  try {
    await backend.setConfig(JSON.parse(JSON.stringify(config.value)), save);
    problem.value = "";
  } catch (e) {
    problem.value = String(e);
  }
}
watch(config, (_, old) => {
  if (!old) return;
  dirty = true;
  sendTimer ||= window.setTimeout(() => { sendTimer = 0; push(false); }, 60);
  clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => { dirty = false; push(true); }, 600);
}, { deep: true });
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

// ---- lenses
const lensList = computed(() => {
  const l = lenses(info.value.lenses || config.value?.lenses || "");
  return l.length ? l : [{ id: config.value?.camera ?? "0", front: false, mm: 0 }];
});
const lensName = (l: { id: string; front: boolean; mm: number }) =>
  !l.mm ? `鏡頭 ${l.id}` : `${l.front ? "前鏡頭" : "後鏡頭"} ${l.mm} mm${!l.front && l.mm < 18 ? "（超廣角）" : ""}`;
watch(() => info.value.lenses, (l) => { if (l && config.value && config.value.lenses !== l) config.value.lenses = l; });

// ---- profiles
const videoNow = (): Video => ({ camera: config.value!.camera, size: config.value!.size, fps: config.value!.fps, mbps: config.value!.mbps });
const sameVideo = (v?: Video) => !v || (Object.keys(v) as (keyof Video)[]).every((k) => v[k] === config.value![k]);
// Several can match; one that also names the lens and format says more than the others.
const matches = computed(() => { const m = config.value!.profiles.filter(fits); const full = m.filter((p) => p.video); return full.length ? full : m; });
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
function useProfile(c: Record<string, string>, video?: Video) {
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
async function installApp() {
  appStep.value = "busy";
  appProblem.value = "";
  try { await backend.installApp(); appStep.value = "done"; } catch (e) {
    appStep.value = "";
    appProblem.value = String(e).includes("no phone on USB") ? "請先用 USB 線接上手機，並開啟 USB 偵錯。" : `安裝沒有完成：${e}`;
  }
}

// ---- what to tell the user
const badge = computed(() => {
  const s = state.value;
  if (!s) return { tone: "", text: "啟動中" };
  if (!s.installed) return { tone: "warn", text: "尚未安裝" };
  if (s.phase === "live") return s.in_use ? { tone: "on", text: "使用中" } : { tone: "ok", text: "預覽中" };
  if (s.phase === "idle" || s.phase === "opening") return { tone: "ok", text: "待命" };
  return { tone: "warn", text: "未連線" };
});
const message = computed((): { title: string; body: string; install?: boolean; pair?: boolean } | null => {
  const s = state.value;
  if (!s || live.value) return null;
  if (!s.installed) return { title: "安裝虛擬攝影機", body: "只需要一次。Windows 會詢問是否允許變更，請按「是」。", install: true };
  switch (s.phase) {
    case "no_phone": if (s.paired && config.value?.way !== "usb") return { title: "找不到手機", body: "在手機上開啟 Vioptra，並確認手機和電腦在同一個 Wi-Fi。也可以改用 USB 線。" };
      if (config.value?.way === "wifi") return { title: "還沒有配對手機", body: "配對一次之後，手機不用接線就能使用。", pair: true };
      return { pair: true, title: "用 USB 線接上手機", body: "第一次使用：到手機「設定 → 關於手機 → 軟體資訊」連按七次「版本號碼」，再到「開發人員選項」開啟「USB 偵錯」。" };
    case "unauthorized": return { title: "請看手機螢幕", body: "手機正在詢問是否允許這台電腦偵錯。勾選「一律允許」後按「允許」。" };
    case "offline": return { title: "手機沒有回應", body: "拔掉 USB 線再插回去。" };
    default: return { title: "正在開啟鏡頭", body: error.value };
  }
});
const KNOWN: Record<string, string> = {
  "the phone stopped answering": "手機沒有回應，正在重新連線…",
  "another app is using the camera": "手機上的其他 App 正在使用鏡頭。請先關閉它。",
  "another app took the camera": "手機上的其他 App 取用了鏡頭。請先關閉它。",
  "this is not the paired phone": "這支手機的配對已失效，請重新配對。",
  "the phone app and this program do not fit together; update both": "手機 App 和電腦程式的版本不合，請更新手機 App。",
};
const error = computed(() => { const e = state.value?.error ?? ""; return KNOWN[e] ?? e; });
const installing = ref(false);
async function install() {
  installing.value = true;
  try { await backend.install(); problem.value = ""; } catch (e) { problem.value = `安裝沒有完成：${e}`; }
  installing.value = false;
}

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
  config.value = await backend.loadConfig();
  if (isManual("wb")) kelvin.value = Number(get("wb"));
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
        <span v-if="live" class="format">{{ state!.width }} × {{ state!.height }}　{{ state!.fps.toFixed(0) }} fps</span>
      </header>
      <div class="frame" :class="{ tall: pairing }">
        <canvas v-show="live && !pairing" ref="canvas" width="640" height="360" aria-label="手機鏡頭預覽"></canvas>
        <div v-if="pairing" class="pairing">
          <svg v-if="code && pairing === 'waiting'" :viewBox="`-3 -3 ${code.size + 6} ${code.size + 6}`" role="img" aria-label="配對用的 QR Code"><path :d="code.path" /></svg>
          <div v-if="pairing === 'waiting'">
            <h1>用手機掃描</h1>
            <ol>
              <li>手機還沒有 Vioptra App：接上 USB 線，
                <button class="text" :disabled="appStep === 'busy'" @click="installApp">{{ appStep === "busy" ? "安裝中…" : appStep === "done" ? "已安裝" : "安裝到手機" }}</button>。</li>
              <li>手機和電腦連到同一個 Wi-Fi。</li>
              <li>在手機開啟 Vioptra，按「掃描 QR Code」。</li>
            </ol>
            <p v-if="appProblem" class="problem" role="alert">{{ appProblem }}</p>
            <button @click="closePairing">取消</button>
          </div>
          <div v-else-if="pairing === 'done'"><h1>配對完成</h1><p>之後在手機開啟 Vioptra 就會自動連線。</p></div>
          <div v-else><h1>QR Code 已過期</h1><button class="primary" @click="pair">重新產生</button> <button @click="closePairing">取消</button></div>
        </div>
        <div v-else-if="message" class="message">
          <h1>{{ message.title }}</h1>
          <p>{{ message.body }}</p>
          <button v-if="message.install" class="primary" :disabled="installing" @click="install">{{ installing ? "等待確認…" : "安裝" }}</button>
          <button v-if="message.pair" class="primary" @click="pair">改用 Wi-Fi，配對手機</button>
        </div>
      </div>
      <dl v-if="live" class="readout" aria-label="手機目前使用的值">
        <div :class="{ held: exposureManual }"><dt>ISO</dt><dd>{{ now.iso ?? "–" }}</dd></div>
        <div :class="{ held: exposureManual }"><dt>快門</dt><dd>{{ shutterText(Number(now.shutter_ns)) }}</dd></div>
        <div :class="{ held: isManual('focus') }"><dt>對焦</dt><dd>{{ now.focus && now.focus !== "null" ? focusText(Number(now.focus)) : "–" }}</dd></div>
        <div :class="{ held: wbMode !== 'auto' }"><dt>白平衡</dt><dd>{{ wbMode === "manual" ? `${get("wb")} K` : wbMode === "lock" ? "鎖定" : "自動" }}</dd></div>
        <div><dt>變焦</dt><dd>{{ Number(now.zoom ?? 1).toFixed(1) }}×</dd></div>
      </dl>
      <p v-if="problem || (error && !message?.body.includes(error))" class="problem" role="alert">{{ problem || error }}</p>
      <p class="hint">在 Zoom、Teams 或瀏覽器的鏡頭清單選擇「Vioptra」。關閉視窗後會留在系統匣繼續運作。</p>
    </section>

    <aside>
      <div class="group">
        <label class="row"><span>連線方式</span>
          <select v-model="config.way"><option value="auto">自動</option><option value="usb">USB</option><option value="wifi">Wi-Fi</option></select>
        </label>
        <div class="row"><span>Wi-Fi 配對</span>
          <span class="actions"><button v-if="state?.paired" class="text" @click="backend.unpair()">解除</button>
            <button class="text" @click="pair">{{ state?.paired ? "重新配對" : "配對手機" }}</button></span>
        </div>
      </div>
      <div class="group">
        <label class="row"><span>鏡頭</span>
          <select v-model="config.camera"><option v-for="l in lensList" :key="l.id" :value="l.id">{{ lensName(l) }}</option></select>
        </label>
        <label class="row"><span>解析度</span>
          <select v-model="config.size">
            <option value="auto">依使用的程式</option><option value="3840x2160" :disabled="fast">4K</option>
            <option value="1920x1080">1080p</option><option value="1280x720">720p</option>
          </select>
        </label>
        <div class="row"><span>幀率</span>
          <div class="seg" role="group" aria-label="幀率">
            <button :aria-pressed="!fast" @click="config.fps = 30">30</button>
            <button :aria-pressed="fast" @click="config.fps = 60; if (config.size !== '1280x720') config.size = '1920x1080'">60</button>
          </div>
        </div>
        <label class="row"><span>位元率</span>
          <select v-model.number="config.mbps">
            <option :value="0">自動</option><option v-for="m in [8, 12, 20, 35, 50, 80]" :key="m" :value="m">{{ m }} Mb/s</option>
          </select>
        </label>
      </div>

      <p v-if="live && !canManual" class="note">這支手機在 60 fps 只能自動曝光、對焦和白平衡。切回 30 fps 就能手動調整。</p>

      <div class="group">
        <Dial label="ISO" :text="iso ? String(iso) : '–'" :manual="exposureManual" :disabled="!canManual" :index="nearest(isos, iso || 400)"
          :max="isos.length - 1" @mode="exposure" @move="(i) => set('iso', isos[i])" />
        <Dial label="快門" :text="shutterText(shutter)" :manual="exposureManual" :disabled="!canManual" :index="nearest(shutters, shutter || 16666667)"
          :max="shutters.length - 1" @mode="exposure" @move="(i) => set('shutter', shutters[i])" />
        <label v-if="!exposureManual" class="slide"><span>亮度補償</span><output>{{ ev > 0 ? "+" : "" }}{{ ev.toFixed(1) }}</output>
          <input type="range" :min="evRange[0]" :max="evRange[1]" step="0.1" :value="ev" @input="set('ev', ($event.target as HTMLInputElement).value)" />
        </label>
      </div>

      <div class="group">
        <Dial label="對焦" :text="isNaN(focus) ? '–' : focusText(focus)" :manual="isManual('focus')" :disabled="!canManual" :index="focus || 0"
          :max="focusMax" :step="0.05" @mode="focusMode" @move="(v) => set('focus', v)" />
        <Dial label="白平衡" :text="wbMode === 'manual' ? `${get('wb')} K` : ''" :manual="wbMode === 'manual'" :mode="wbMode" :disabled="!canManual"
          :modes="[{ key: 'auto', label: '自動' }, { key: 'lock', label: '鎖定' }, { key: 'manual', label: '手動' }]"
          :index="kelvin" :min="2000" :max="10000" :step="100" @mode="whiteBalance" @move="moveKelvin" />
      </div>

      <div class="group">
        <label class="slide"><span>變焦</span><output>{{ zoom.toFixed(1) }}×</output>
          <input type="range" :min="Math.log2(zoomRange[0])" :max="Math.log2(zoomRange[1])" step="0.01" :value="zoomPos"
            @input="setZoom(Number(($event.target as HTMLInputElement).value))" />
        </label>
        <label class="row"><span>補光燈</span><input v-model="torch" type="checkbox" class="switch" :disabled="info.torch === '0'" /></label>
      </div>

      <div class="group">
        <div class="row"><span>設定檔</span><button class="text" @click="naming = !naming">{{ naming ? "取消" : "儲存目前設定" }}</button></div>
        <form v-if="naming" class="naming" @submit.prevent="saveProfile">
          <input v-model="newName" maxlength="24" placeholder="名稱，例如：會議" aria-label="設定檔名稱" autofocus />
          <button class="primary" :disabled="!newName.trim()">儲存</button>
        </form>
        <ul class="profiles">
          <li><button :aria-pressed="!matches.length && same({}, config.controls)" @click="useProfile({})">全自動</button></li>
          <li v-for="p in config.profiles" :key="p.name">
            <button :aria-pressed="inUse(p)" :title="p.video ? undefined : '舊的設定檔，沒有記錄鏡頭與幀率。用同樣的名稱再存一次即可補上。'" @click="useProfile(p.controls, p.video)">{{ p.name }}</button>
            <button class="remove" :aria-label="`刪除設定檔 ${p.name}`" @click="removeProfile(p.name)">×</button>
          </li>
        </ul>
      </div>
    </aside>
  </main>
</template>
