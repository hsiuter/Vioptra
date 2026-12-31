// Every text the window shows, in each language.
import { computed, ref } from "vue";

const zh = {
  starting: "啟動中", notInstalled: "尚未安裝", inUse: "使用中", previewing: "預覽中", standby: "待命", notConnected: "未連線",
  installTitle: "安裝虛擬攝影機", installBody: "只需要一次。Windows 會詢問是否允許變更，請按「是」。",
  install: "安裝", waitingForWindows: "等待確認…", installFailed: "安裝沒有完成：",
  notFoundTitle: "找不到手機", notFoundBody: "在手機上開啟 Vioptra，並確認手機和電腦在同一個 Wi-Fi。也可以改用 USB 線。",
  unpairedTitle: "還沒有配對手機", unpairedBody: "配對一次之後，手機不用接線就能使用。",
  plugTitle: "用 USB 線接上手機",
  plugBody: "第一次使用：到手機「設定 → 關於手機 → 軟體資訊」連按七次「版本號碼」，再到「開發人員選項」開啟「USB 偵錯」。",
  allowTitle: "請看手機螢幕", allowBody: "手機正在詢問是否允許這台電腦偵錯。勾選「一律允許」後按「允許」。",
  offlineTitle: "手機沒有回應", offlineBody: "拔掉 USB 線再插回去。", openingTitle: "正在開啟鏡頭",
  pairInstead: "改用 Wi-Fi，配對手機",
  silent: "手機沒有回應，正在重新連線…", busy: "手機上的其他 App 正在使用鏡頭。請先關閉它。", taken: "手機上的其他 App 取用了鏡頭。請先關閉它。",
  stranger: "這支手機的配對已失效，請重新配對。", mismatch: "手機 App 和電腦程式的版本不合，請更新手機 App。",
  scanTitle: "用手機掃描", scanApp: "手機還沒有 Vioptra App：接上 USB 線，再按", putApp: "安裝到手機", puttingApp: "安裝中…", hasApp: "已安裝",
  scanWifi: "手機和電腦連到同一個 Wi-Fi。", scanCode: "在手機開啟 Vioptra，按「掃描 QR Code」。",
  needCable: "請先用 USB 線接上手機，並開啟 USB 偵錯。",
  cancel: "取消", pairedTitle: "配對完成", pairedBody: "之後在手機開啟 Vioptra 就會自動連線。", expired: "QR Code 已過期", newCode: "重新產生",
  code: "配對用的 QR Code", preview: "手機鏡頭預覽", readout: "手機目前使用的值",
  slow: "Wi-Fi 較慢，已暫時降低畫質。",
  hint: "在 Zoom、Teams 或瀏覽器的鏡頭清單選擇「Vioptra」。關閉視窗後會留在系統匣繼續運作。",
  way: "連線方式", auto: "自動", manual: "手動", lock: "鎖定", locked: "鎖定",
  pairing: "Wi-Fi 配對", pair: "配對手機", pairAgain: "重新配對", unpair: "解除",
  lens: "鏡頭", front: "前鏡頭", back: "後鏡頭", ultrawide: "（超廣角）", size: "解析度", byApp: "依使用的程式", fps: "幀率", bitrate: "位元率", rotate: "旋轉", mirror: "左右翻轉",
  only30: "這支手機在 60 fps 只能自動曝光、對焦和白平衡。切回 30 fps 就能手動調整。",
  shutter: "快門", ev: "亮度補償", focus: "對焦", wb: "白平衡", zoom: "變焦", torch: "補光燈",
  profiles: "設定檔", save: "儲存", saveAs: "儲存目前設定", name: "設定檔名稱", nameExample: "名稱，例如：會議", allAuto: "全自動",
  oldProfile: "舊的設定檔，沒有記錄鏡頭與幀率。用同樣的名稱再存一次即可補上。", remove: "刪除設定檔",
  settings: "設定", done: "完成", language: "語言", system: "跟隨 Windows",
  trayOpen: "開啟 Vioptra", trayQuit: "結束（關閉攝影機）",
};

const en: typeof zh = {
  starting: "Starting", notInstalled: "Not installed", inUse: "In use", previewing: "Preview", standby: "Ready", notConnected: "Not connected",
  installTitle: "Install the virtual camera", installBody: "This is needed once. Windows will ask whether to allow changes; choose Yes.",
  install: "Install", waitingForWindows: "Waiting for you…", installFailed: "Installation did not finish: ",
  notFoundTitle: "Phone not found", notFoundBody: "Open Vioptra on the phone and check that it uses the same Wi-Fi as this computer. A USB cable works too.",
  unpairedTitle: "No phone paired yet", unpairedBody: "Pair once, then use the phone without a cable.",
  plugTitle: "Connect the phone by USB",
  plugBody: "First time: on the phone, open Settings → About phone and tap “Build number” seven times. Then turn on “USB debugging” in Developer options.",
  allowTitle: "Look at your phone", allowBody: "It asks whether to allow debugging from this computer. Tick “Always allow”, then tap “Allow”.",
  offlineTitle: "The phone is not answering", offlineBody: "Unplug the USB cable and plug it in again.", openingTitle: "Opening the camera",
  pairInstead: "Use Wi-Fi: pair phone",
  silent: "The phone stopped answering. Reconnecting…", busy: "Another app on the phone is using the camera. Close it first.",
  taken: "Another app on the phone took the camera. Close it first.",
  stranger: "The pairing with this phone is no longer valid. Pair it again.", mismatch: "The phone app does not match this version. Update the phone app.",
  scanTitle: "Scan with your phone", scanApp: "No Vioptra app on the phone yet? Connect it by USB, then", putApp: "install it", puttingApp: "installing…", hasApp: "installed",
  scanWifi: "Connect the phone to the same Wi-Fi as this computer.", scanCode: "Open Vioptra on the phone and tap “Scan code”.",
  needCable: "Connect the phone by USB first, with USB debugging turned on.",
  cancel: "Cancel", pairedTitle: "Paired", pairedBody: "From now on, just open Vioptra on the phone to connect.", expired: "This code has expired", newCode: "New code",
  code: "QR code for pairing", preview: "Phone camera preview", readout: "Values the phone is using",
  slow: "Wi-Fi is slow, so picture quality is reduced for now.",
  hint: "Choose “Vioptra” as the camera in Zoom, Teams or your browser. Closing this window keeps it running in the system tray.",
  way: "Connection", auto: "Auto", manual: "Manual", lock: "Lock", locked: "Locked",
  pairing: "Wi-Fi pairing", pair: "Pair phone", pairAgain: "Pair again", unpair: "Unpair",
  lens: "Lens", front: "Front", back: "Back", ultrawide: " (ultrawide)", size: "Resolution", byApp: "As the app asks", fps: "Frame rate", bitrate: "Bitrate", rotate: "Rotate", mirror: "Mirror",
  only30: "At 60 fps this phone sets exposure, focus and white balance by itself. Switch to 30 fps to adjust them.",
  shutter: "Shutter", ev: "Brightness", focus: "Focus", wb: "White bal.", zoom: "Zoom", torch: "Light",
  profiles: "Profiles", save: "Save", saveAs: "Save current settings", name: "Profile name", nameExample: "Name, such as Meeting", allAuto: "All automatic",
  oldProfile: "An older profile without lens and frame rate. Save it again under the same name to add them.", remove: "Delete profile",
  settings: "Settings", done: "Done", language: "Language", system: "Same as Windows",
  trayOpen: "Open Vioptra", trayQuit: "Quit (turns the camera off)",
};

export type Language = "auto" | "zh" | "en";
export const language = ref<Language>("auto");
const chosen = computed(() => (language.value !== "auto" ? language.value : navigator.language.startsWith("zh") ? "zh" : "en"));
export const htmlLanguage = computed(() => (chosen.value === "zh" ? "zh-Hant" : "en"));
export const t = computed(() => (chosen.value === "zh" ? zh : en));
