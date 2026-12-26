<img src="assets/icon.png" width="72" alt="">

# NetFuse

Download one file over two internet connections at once. NetFuse is a small Windows app, written in Rust, that adds your home Wi-Fi and a USB-tethered phone together.

![NetFuse downloading over an iPhone and Wi-Fi](docs/dark.png)

In a test with a 35 MB file, Wi-Fi alone averaged 25 Mbps, an iPhone alone 22 Mbps, and both together 43.5 Mbps. Your result depends on your connections and on the server.

## Features

- Splits each file across every connection you switch on. A faster connection does more of the work, and if one drops, the others finish.
- Pause and resume, even after closing the app.
- Continue with a fresh link when an old one expires.
- Download list, speed test, folder choice, and light and dark themes.
- Optional sharing of browser traffic across connections.

## Install

Download `netfuse.exe` from the [Releases page](https://github.com/Surajpatel28/netfuse/releases) and open it. There is no installer. The app isn't code-signed, so Windows may show a warning the first time.

## Use two connections

A PC can only join one Wi-Fi network at a time, so connect the phone by cable.

1. Install Apple Devices or iTunes, which provides the iPhone driver. Android phones usually need nothing extra.
2. Plug the phone in and turn on Personal Hotspot (iPhone) or USB tethering (Android).
3. Join your home Wi-Fi on the PC.
4. Open NetFuse, paste a direct link to a file and press **Download**.

This uses your phone's mobile data.

## Good to know

- The server has to support partial downloads. If it doesn't, NetFuse uses one connection.
- Only direct `http` and `https` links work. Links that need a browser login will fail.
- Browser sharing spreads separate requests across connections, so a single video or browser download won't get faster. It changes the Windows proxy setting while it is on and restores it afterwards. If the app is force-closed, open it again to repair the setting.
- Links of unfinished downloads are stored unencrypted in `%LOCALAPPDATA%\NetFuse\state.json`. They are removed when the download finishes.
- IPv4 only.

## Command line

```
netfuse-cli links
netfuse-cli speed
netfuse-cli get URL [FOLDER] [CONNECTIONS_PER_LINK] [ONLY_THIS_CONNECTION]
netfuse-cli proxy [PORT]
```

## Build

With [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools:

```
cargo build --release
cargo test --release
```

The tests simulate two connections on your own PC and don't need the internet.

## Credits

The typeface is [Varela Round](https://fonts.google.com/specimen/Varela+Round), under the [SIL Open Font License](assets/OFL.txt). The interface uses [egui](https://github.com/emilk/egui).

## Licence

[MIT](LICENSE)
