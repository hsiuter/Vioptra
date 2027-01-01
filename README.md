# Vioptra

**English** · [繁體中文](README.zh-TW.md)

Use your Android phone as a webcam on Windows 11, over USB or Wi-Fi. Free and open source, with no
watermark, ads or account.

![The Vioptra window: preview on the left, camera controls on the right](docs/images/window-en.png)

<sub>Shown with a test picture.</sub>

- **Up to 4K at 30 fps, or 1080p at 60 fps**, where the phone allows it.
- **Appears as an ordinary camera** called “Vioptra” in Zoom, Teams, browsers and other apps. OBS is not needed.
- **Manual ISO, shutter, focus and white balance**, set from the computer and saved in profiles. Or click the
  preview to focus there.
- **Rotate and mirror** the picture, for example with the phone upright in a stand. An upright picture can fill the frame.
- **Pause** shows others a pause sign and turns the phone's camera off. Lenses and profiles can also be switched from the tray.
- **USB or encrypted Wi-Fi.** It reconnects by itself, and lowers the picture quality for a while when Wi-Fi is slow.
- **Works with the phone locked.** The phone's camera is on only while an app or the preview uses it.

> [!NOTE]
> Vioptra is new, and so far tested on one phone (Samsung Galaxy S23+) and one computer. Reports about
> other phones are very welcome in the [issues](https://github.com/hsiuter/Vioptra/issues).

## You need

- Windows 11
- A phone with Android 12 or later
- A USB data cable, or Wi-Fi that both devices use

## Install

1. Download the file ending in `_x64-setup.exe` from [Releases](https://github.com/hsiuter/Vioptra/releases) and run it.
   It is not signed, so Windows may show “Windows protected your PC”; choose **More info → Run anyway**.
   To check the download first, compare `Get-FileHash` in PowerShell with the SHA-256 on the release page.
2. Open Vioptra. If it offers to install the virtual camera, choose **Install** and allow the change.

### Connect by USB

Nothing gets installed as an app on the phone.

1. On the phone, open **Settings → About phone** and tap **Build number** seven times. On Samsung phones it is
   under **Software information**.
2. In **Developer options**, turn on **USB debugging**.
3. Plug in the cable. When the phone asks, tick **Always allow** and tap **Allow**.
4. In Zoom, Teams or your browser, choose **Vioptra** as the camera.

### Connect by Wi-Fi

1. Put the app on the phone, in one of two ways:
   - On the phone, download the file ending in `_android.apk` from [Releases](https://github.com/hsiuter/Vioptra/releases)
     and open it. Android asks you to allow installs from your browser. No cable or USB debugging is needed.
   - Or set up USB as above, and click **install it** on the pairing screen of the next step.
2. In Vioptra on the computer, open the settings with the gear button and choose **Pair phone**.
3. With both devices on the same network, open Vioptra on the phone, tap **Scan code** and scan the code.
4. From now on, open Vioptra on the phone whenever you want to use it.

### Updates

**Computer.** Vioptra tells you when there is a new version, and installs it when you click **Update**. Version
0.1.0 cannot do this yet: download the new installer once and run it over the old version. Your settings and
pairing stay.

**Phone app** (only for Wi-Fi). Update the computer first. Vioptra there then tells you if the phone app is
older: connect the phone by USB, with USB debugging on, and click **Install on phone**. Without a cable, download the `_android.apk`
file on the phone again and open it. From version 0.3.0 on, **Settings** in the phone app shows both versions and can check for a
new one.

## Compared with DroidCam

DroidCam is mature and runs on more systems. Vioptra gives you more picture quality and control for free.

| As a webcam on Windows | Vioptra | DroidCam |
|---|---|---|
| Price | Free, open source | Free with limits; Pro is paid |
| Best picture without watermark | 4K | 480p free, 1080p with Pro |
| Manual ISO, shutter, focus, white balance | Yes | Pro |
| Saved camera settings | Yes, in profiles | Pro |
| Ads | None | In the free version |
| Microphone | **No** | Yes |
| Rotate and mirror | Yes | Yes |
| Phones | Android 12+ | Android and iPhone |
| Computers | Windows 11 | Windows 10 and 11, Linux |

<sub>From DroidCam's own pages on 1 January 2027: [Pro features](https://droidcam.app/pro-info.html),
[help](https://droidcam.app/help/), [Google Play](https://play.google.com/store/apps/details?id=com.dev47apps.obsdroidcam).
DroidCam also offers 4K with Pro through its OBS plugin.</sub>

## Known limits

- There is no sound. Use the computer's microphone or a headset.
- Phones decide what they allow. The Galaxy S23+ does 60 fps only with automatic exposure, focus and white balance.
- A picture turned by 90° or 270° has black bars at the sides, because programs expect a wide camera. **Fill** removes
  them by enlarging the middle, which makes the picture a little softer.
- HEVC, which needs less data, is off at first. It needs “HEVC Video Extensions” from the Microsoft Store on the computer.
- You can pair several phones, but not tell apart two of the same model.
- If the phone cannot do the chosen resolution or frame rate, Vioptra uses the next lower one and tells you.
- 4K needs an app that asks for it, or **Resolution** set to 4K. Most video calls send much less.

## If something does not work

| Problem | Try |
|---|---|
| Phone not found by USB | Unlock the phone and look for the USB debugging question. Some cables only charge; try another. |
| Phone not found by Wi-Fi | Open Vioptra on the phone. Guest and office networks often keep devices apart; use USB there. |
| “Vioptra” is not in an app's camera list | Restart that app. |
| Wi-Fi is slow | In the settings, set **Video format** to HEVC, or lower **Resolution**. |
| Another app is using the camera | Close the camera app on the phone. |

Still stuck? Open the settings, choose **Copy diagnostics** and paste the text into a
[problem report](https://github.com/hsiuter/Vioptra/issues/new/choose). It leaves out pictures, the phone's serial
number, network addresses and profile names, and you can read it first.

## Privacy

Video goes straight from the phone to your computer and never through a server. Over Wi-Fi it is
encrypted, and only a phone and computer you have paired can connect.
[How that works](docs/development.md#how-wi-fi-works).

To look for new versions, Vioptra contacts GitHub when it starts and once a day. As with any website, GitHub
sees your IP address. You can turn this off in the settings under **Check for updates automatically**.
The phone app contacts GitHub only when you tap **Check for a new version**.

## Contributing

[docs/development.md](docs/development.md) explains the code and how to build it.

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for the parts that come from other projects.
Vioptra is not affiliated with DroidCam.
