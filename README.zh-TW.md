# Vioptra

[English](README.md) · **繁體中文**

把 Android 手機變成 Windows 11 的網路攝影機，可用 USB 或 Wi-Fi 連線。免費、開放原始碼，沒有浮水印和廣告，也不用註冊帳號。

![Vioptra 視窗：左側是預覽，右側是鏡頭控制](docs/images/window-zh.png)

<sub>圖中使用測試畫面。</sub>

- **最高 4K 30 fps 或 1080p 60 fps**，實際依手機支援而定。
- **就像一般的攝影機**：在 Zoom、Teams、瀏覽器等程式選擇「Vioptra」即可，不需要 OBS。
- **手動調整 ISO、快門、對焦和白平衡**：直接在電腦上操作，還能存成設定檔。也可以點一下預覽畫面，對焦在那個位置。
- **旋轉和翻轉**：例如把手機直立放在支架上時，可以把畫面轉正。直式畫面也能填滿整個畫面。
- **暫停畫面**：對方只會看到暫停圖示，手機鏡頭也會關閉。在系統匣就能切換鏡頭和設定檔。
- **USB 或加密的 Wi-Fi**：斷線後會自動重新連線；Wi-Fi 較慢時會暫時降低畫質。
- **手機鎖定時也能用**：只有在程式或預覽需要畫面時，才會開啟手機鏡頭。

> [!NOTE]
> Vioptra 還很新，目前只在一支手機（Samsung Galaxy S23+）和一台電腦上測試過。歡迎到
> [Issues](https://github.com/hsiuter/Vioptra/issues) 回報其他手機的使用情況。

## 使用需求

- Windows 11
- Android 12 以上的手機
- 可傳輸資料的 USB 線，或手機和電腦共用的 Wi-Fi

## 安裝

1. 到 [Releases](https://github.com/hsiuter/Vioptra/releases) 下載檔名結尾是 `_x64-setup.exe` 的檔案並執行。
   安裝檔沒有數位簽章，Windows 可能會顯示「Windows 已保護您的電腦」，請按「**其他資訊 → 仍要執行**」。
   想先確認檔案完整，可以在 PowerShell 用 `Get-FileHash` 算出 SHA-256，和發佈頁上的值比對。
2. 開啟 Vioptra。如果畫面提示安裝虛擬攝影機，請按「**安裝**」並允許變更。

### 用 USB 連線

手機上不會安裝任何 App。

1. 在手機開啟「**設定 → 關於手機**」，連按七次「**版本號碼**」。Samsung 手機的版本號碼在「**軟體資訊**」裡。
2. 到「**開發人員選項**」開啟「**USB 偵錯**」。
3. 接上 USB 線。手機詢問時，勾選「**一律允許**」，再按「**允許**」。
4. 在 Zoom、Teams 或瀏覽器的攝影機清單選擇「**Vioptra**」。

### 用 Wi-Fi 連線

1. 用以下任一種方式把 App 裝到手機：
   - 用手機到 [Releases](https://github.com/hsiuter/Vioptra/releases) 下載檔名結尾是 `_android.apk` 的檔案並開啟。
     Android 會請您允許瀏覽器安裝 App。這種方式不必接線，也不必開啟 USB 偵錯。
   - 或先照上面的步驟設定 USB，再到下一步的配對畫面按「**安裝到手機**」。
2. 在電腦的 Vioptra 按齒輪開啟設定，選「**配對手機**」。
3. 確認手機和電腦在同一個網路，在手機開啟 Vioptra，按「**掃描 QR Code**」並掃描電腦畫面。
4. 之後要使用時，在手機開啟 Vioptra 就會自動連線。

### 更新

**電腦**：有新版本時，Vioptra 會在視窗中通知您，按「**更新**」才會安裝。0.1.0 還沒有這個功能，請下載一次新的安裝檔，
直接安裝在舊版上，原本的設定和配對都會保留。

**手機 App**（只有 Wi-Fi 連線需要）：請先更新電腦。手機 App 較舊時，電腦上的 Vioptra 會提醒您；開啟 USB 偵錯並用 USB 線接上手機，
再按「**安裝到手機**」即可。不想接線的話，用手機重新下載 `_android.apk` 檔案並開啟。0.3.0 以後，手機 App 的
「**設定**」會顯示手機和電腦的版本，也能檢查有沒有新版本。

## 和 DroidCam 比較

DroidCam 發展較久，支援的系統也較多。Vioptra 則免費提供更高的畫質和更完整的手動控制。

| 在 Windows 當網路攝影機 | Vioptra | DroidCam |
|---|---|---|
| 價格 | 免費、開放原始碼 | 免費版有限制，Pro 需付費 |
| 無浮水印的最高畫質 | 4K | 免費版 480p，Pro 1080p |
| 手動 ISO、快門、對焦、白平衡 | 有 | Pro |
| 儲存鏡頭設定 | 有，可存成設定檔 | Pro |
| 廣告 | 無 | 免費版有 |
| 麥克風 | **不支援** | 支援 |
| 旋轉與鏡像 | 支援 | 支援 |
| 手機 | Android 12 以上 | Android 和 iPhone |
| 電腦 | Windows 11 | Windows 10、11 和 Linux |

<sub>DroidCam 的資料來自其官方頁面（2027 年 1 月 1 日查閱）：[Pro 功能](https://droidcam.app/pro-info.html)、
[說明](https://droidcam.app/help/)、[Google Play](https://play.google.com/store/apps/details?id=com.dev47apps.obsdroidcam)。
DroidCam Pro 搭配 OBS 外掛時也支援 4K。</sub>

## 目前的限制

- 不會傳送聲音，請使用電腦的麥克風或耳機。
- 可用的功能由手機決定。例如 Galaxy S23+ 在 60 fps 時，曝光、對焦和白平衡只能自動調整。
- 畫面旋轉 90° 或 270° 時，兩側會有黑邊，因為一般程式都預期攝影機是橫向的。按「**填滿**」會放大中間的部分來去除黑邊，畫面會稍微柔和一點。
- HEVC 編碼的資料量較少，預設關閉。電腦需要先從 Microsoft Store 安裝「HEVC 視訊延伸模組」。
- 可以配對多支手機，但無法分辨兩支相同型號的手機。
- 手機不支援所選的解析度或幀率時，Vioptra 會自動改用較低的格式，並告訴您。
- 要使用 4K，程式本身必須要求 4K，或把「**解析度**」設為 4K。大多數視訊會議實際傳送的畫質低得多。

## 遇到問題時

| 問題 | 可以試試 |
|---|---|
| USB 找不到手機 | 解鎖手機，看看是否正在詢問 USB 偵錯。有些線只能充電，請換一條。 |
| Wi-Fi 找不到手機 | 在手機開啟 Vioptra。訪客或公司網路常會阻擋裝置互連，請改用 USB。 |
| 程式的攝影機清單沒有「Vioptra」 | 重新啟動該程式。 |
| Wi-Fi 速度較慢 | 在設定把「**影片編碼**」改成 HEVC，或降低「**解析度**」。 |
| 顯示其他 App 正在使用鏡頭 | 關閉手機上的相機 App。 |

還是無法解決的話，請到設定按「**複製診斷資訊**」，貼到[問題回報](https://github.com/hsiuter/Vioptra/issues/new/choose)。
內容不含影像、手機序號、網路位址和設定檔名稱，貼上前也可以先看過。

## 隱私

影像直接從手機傳到電腦，不會經過任何伺服器。使用 Wi-Fi 時全程加密，只有配對過的手機和電腦才能連線。
[運作方式](docs/development.md#how-wi-fi-works)（英文）。

Vioptra 啟動時和之後每天會連到 GitHub 檢查一次新版本。和瀏覽一般網站一樣，GitHub 會看到您的 IP 位址。
不需要的話，可以在設定中關閉「**自動檢查更新**」。手機 App 只有在您按「**檢查新版本**」時才會連到 GitHub。

## 參與開發

程式架構和編譯方式請見 [docs/development.md](docs/development.md)（英文）。

## 授權

[Apache-2.0](LICENSE)。來自其他專案的部分列在 [NOTICE](NOTICE)。Vioptra 與 DroidCam 沒有任何關係。
