<p align="center">
  <img src="assets/logo.png" alt="Media Donkey" width="480">
</p>

**Media Donkey** finds the music and video files on your drives, lets you fix their tags,
play them, move them and clean up duplicates – in a dark look inspired by PowerShell's blue and yellow.

<!-- Screenshot: docs/screenshots/main.png -->

## Features

- **Find media** on whole drives or chosen folders (MP3, FLAC, M4A, OGG, WAV, MP4, MKV, AVI, MOV …), skipping system folders if you like.
- **Edit tags** – title, artist, album and genre – for one file or many at once. Can read “Artist - Title” from file names.
- **Filter** by text or by missing tags, to find music with incomplete information.
- **Find duplicates** three ways: byte-for-byte identical files, same title and artist (also in another quality or format), or same file name. Keep the best one automatically.
- **Move** files into a tidy folder structure, **delete** to the recycle bin or permanently (for NAS drives).
- **Built-in player** with queue, shuffle, repeat and a 10-band equalizer.
- German and English, following your system language.

<!-- Screenshots: put them in docs/screenshots/ and show them here, for example
| Player | Duplicates | Tag filter |
|---|---|---|
| ![](docs/screenshots/player.png) | ![](docs/screenshots/duplicates.png) | ![](docs/screenshots/filter.png) |
-->

## Install

Download the file for your system from the [latest release](https://github.com/Spikesme/media_donkey/releases/latest), unpack it and start `media-donkey`.

| System | File |
|---|---|
| Windows | `…-x86_64-pc-windows-msvc.zip` |
| macOS (Apple Silicon) | `…-aarch64-apple-darwin.tar.gz` |
| macOS (Intel) | `…-x86_64-apple-darwin.tar.gz` |
| Linux | `…-x86_64-unknown-linux-gnu.tar.gz` |

The programs are not signed yet, so Windows SmartScreen or macOS Gatekeeper may ask before the first start.

## Build it yourself

You need [Rust](https://rustup.rs) (stable).

```
cargo build --release
```

On Linux you also need `libasound2-dev`, `libxkbcommon-dev` and `libwayland-dev`.

## Command line

```
media-donkey --scan <folder>   start with a search of this folder
media-donkey --play <file>     start playing this music file
media-donkey --lang de|en      force the language
media-donkey --help | --version
```

## License

[GPL-3.0](LICENSE)
