<p align="center"><img src="docs/title.png" alt="Einbahn: three windows with an hourglass, without VPN, downloading and done"></p>

# Einbahn

A small torrent app for the Mac, written in Rust. It **only downloads**, never sends any file content, and talks **only through a VPN**. "Einbahn" is German for "one way".

- **An hourglass instead of numbers:** the sand shows the progress, the bright line in it shows the speed, and the remaining time is below.
- **VPN always in sight:** the ring of light is green and shows your visible IP address, country and flag. Without a VPN it turns red and everything stops.
- **Resumes on its own** as soon as the VPN is back.
- **The right VPN button:** opens the VPN app you have installed, with a choice if there are several.
- **Choose your files:** if a torrent has several files, you decide beforehand what to download.
- **English and German:** follows the language of your Mac.

<p align="center"><img src="docs/flip.gif" width="320" alt="The hourglass flips when a download starts"></p>

![The four states: ready, downloading, no VPN, done](docs/states.png)

*The pictures show a test environment, and the IP address in them is an example.*

## Install
1. Download the `.dmg` file from [Releases](https://github.com/franknekko/einbahn/releases/latest). It runs on Apple and Intel chips, macOS 12 or newer.
2. Open it and drag Einbahn into the Applications folder.
3. The first time, macOS says it could not verify the app, because it is not registered with Apple. Click "Done", then open
   System Settings > Privacy & Security, scroll down and click "Open Anyway". You only need to do this once.

## How to use it
1. Turn on your VPN. Einbahn does not include one.
2. Open `Einbahn.app` and drop a torrent file on it, or click to choose one.
3. Finished files are in your Downloads folder. You can change the folder at the bottom right.

Only download content you are allowed to download.

## Build it
You need a Mac with Rust and the Xcode Command Line Tools:

```sh
bash mac/build.sh
open dist/Einbahn.app
```

`bash mac/dmg.sh` then packs it into a `.dmg` file. Every new version is built and published by GitHub itself (`.github/workflows/release.yml`).

## What is guaranteed
- **0 bytes of files uploaded.** The program has no function that sends file content (`src/wire.rs`, `Out`), offers nothing and opens no port.
  Requests ("send me piece 5") have to go out for technical reasons, about 0.1 % of the download size.
- **Nothing outside the VPN.** Every socket is bound to the tunnel interface (`src/vpn.rs`). Without a tunnel there is no connection,
  not even a DNS query. IPv6 is not used.

## What it can't do
- Your VPN provider knows your real IP address. Other torrent users and trackers only see the address of the VPN.
- Because nothing is given back, torrents with few complete sources are slow. Private trackers ban this.
- It only connects to peers over plain TCP (no uTP, no forced protocol encryption, no pure v2 torrents).

## Tests
Run `cargo test --lib`. On Linux, as root and with python3-libtorrent, tcpdump and strace, also run `tests/net/check.sh`:
a real swarm in an isolated network, the VPN dropping in the middle of a download, and a capture of all packets.

## Credits
- Font: Inter (SIL Open Font License, `assets/Inter-LICENSE.txt`)
- Flags: flag-icons (MIT, `assets/flag-icons-LICENSE.txt`)
- The app asks Cloudflare for the IP address and country every minute, only through the tunnel.
