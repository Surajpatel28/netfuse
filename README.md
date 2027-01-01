<img src="assets/icon.png" width="72" alt="">

# DownDelta

Download one file over all your internet connections at once. Like the channels of a river delta run backwards, they join into one. On Windows, DownDelta adds your home Wi-Fi, a USB-tethered phone and a network cable together. On Android, it adds the phone's own Wi-Fi and mobile data. It is written in Rust.

![DownDelta downloading over a phone and Wi-Fi](docs/dark.png)

Each stream is one connection, and a faster one runs wider. They meet and fill the vessel as the file arrives, and the colours in it show how much came from each.

In a test with a 35 MB file, Wi-Fi alone averaged 25 Mbps, an iPhone alone 22 Mbps, and both together 43.5 Mbps. Your result depends on your connections and on the server.

## Features

- Splits each file across every connection you switch on. A faster connection does more of the work, and if one drops, the others finish.
- Pause and resume, even after closing the app.
- Continue with a fresh link when an old one expires.
- See how much of each file came from the phone and from Wi-Fi.
- Download list, speed test, folder choice, and [light](docs/light.png) and dark themes.
- Speeds in MB/s or Mbps, whichever you prefer.
- Optional sharing of browser traffic across connections.

## Install

**Windows:** download `downdelta.exe` from the [Releases page](https://github.com/Surajpatel28/downdelta/releases) and open it. There is no installer. The app isn't code-signed, so Windows may show a warning the first time.

**Android:** see [below](#android).

## Use two connections

A PC can only join one Wi-Fi network at a time, so connect the phone by cable.

1. Install Apple Devices or iTunes, which provides the iPhone driver. Android phones usually need nothing extra.
2. Plug the phone in and turn on Personal Hotspot (iPhone) or USB tethering (Android).
3. Join your home Wi-Fi on the PC.
4. Open DownDelta, press **Paste** to add a copied link to a file, then **Download**.

This uses your phone's mobile data.

## Android

<img src="docs/android.png" width="260" alt="DownDelta on Android, downloading over mobile data and Wi-Fi">

The Android app uses the phone's own Wi-Fi and mobile data together, with no cable. It needs Android 7 or newer.

1. Install `downdelta.apk` from the [Releases page](https://github.com/Surajpatel28/downdelta/releases). Android asks you to allow installs from the app you opened it with.
2. Turn on both Wi-Fi and mobile data.
3. Open DownDelta and paste a direct link, or share a link to it from your browser.

Files go to the Downloads folder. Downloads continue when you leave the app. Mobile data is only held while the app is open or downloading, and the switch turns it off at once. Browser sharing and choosing a folder are only in the Windows app.

## Good to know

- DownDelta was called NetFuse until version 0.5.0. Your settings and download list come along by themselves.
- The server has to support partial downloads. If it doesn't, DownDelta uses one connection.
- Only direct `http` and `https` links work. Links that need a browser login will fail.
- Browser sharing spreads separate requests across connections, so a single video or browser download won't get faster. It changes the Windows proxy setting while it is on and restores it afterwards. If the app is force-closed, open it again to repair the setting.
- Links of unfinished downloads are stored unencrypted in `%LOCALAPPDATA%\DownDelta\state.json`. They are removed when the download finishes.
- The Windows app uses IPv4 only.

## Command line

```
downdelta-cli links
downdelta-cli speed
downdelta-cli get URL [FOLDER] [CONNECTIONS_PER_LINK] [ONLY_THIS_CONNECTION]
downdelta-cli proxy [PORT]
```

## Build

With [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools:

```
cargo build --release
cargo test --release
```

For Android, install a JDK 17 and the Android SDK (platform 35, build tools 35.0.1, NDK), add the Rust targets and run:

```
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
bash android/build.sh
```

The tests simulate two connections on your own PC and don't need the internet.

## Credits

The typeface is [Instrument Sans](https://fonts.google.com/specimen/Instrument+Sans), under the [SIL Open Font License](assets/OFL.txt). The interface uses [egui](https://github.com/emilk/egui).

The liquid is one shader, [liquid.frag](assets/liquid.frag), shared by both apps. Its simplex noise comes from [webgl-noise](https://github.com/ashima/webgl-noise) by Ashima Arts and Stefan Gustavson, under the [MIT licence](assets/webgl-noise-LICENSE.txt). If Windows or Android animations are turned off, the liquid stays still.

## Licence

[MIT](LICENSE)
