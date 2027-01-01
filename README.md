<p align="center">
  <img src="assets/logo.png" alt="Media Donkey" width="480">
</p>

[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/media-donkey/)
[![Release](https://github.com/Spikesme/media_donkey/actions/workflows/release.yml/badge.svg)](https://github.com/Spikesme/media_donkey/actions/workflows/release.yml)

**Media Donkey** finds the music and video files on your drives, lets you fix their tags,
play them, move them and clean up duplicates. It can also rip audio CDs and play web radio – thousands of stations
to search, filter by genre and keep as favourites – all in a dark look inspired by PowerShell's blue.

![Media Donkey library](docs/screenshots/library.png)

## Features

- **Find media** on whole drives or chosen folders (MP3, FLAC, M4A, OGG, WAV, MP4, MKV, AVI, MOV …), skipping system folders if you like.
- **Edit tags** – title, artist, album and genre – for one file or many at once. Can read “Artist - Title” from file names.
- **Filter** by text or by missing tags, to find music with incomplete information.
- **Look up tags online** from Deezer, Apple Music and MusicBrainz (free, no account). You review every suggestion before it is saved, and can choose to fill empty fields only.
- **Find duplicates** three ways: byte-for-byte identical files, same title and artist (also in another quality or format), or same file name. Keep the best one automatically.
- **Move** files into a tidy folder structure, **delete** to the recycle bin or permanently (for NAS drives).
- **Rip audio CDs** (Windows) to MP3, FLAC or WAV with tags. The CD is recognised via MusicBrainz.
- **Built-in player** with queue, shuffle, repeat and a 10-band equalizer.
- **Web radio** – search thousands of stations from the free [Radio Browser](https://www.radio-browser.info) directory, filter by genre, country and format, keep favourites and listen in the built-in player (MP3, AAC and OGG streams), with the current song shown when the station sends it.
- German and English, following your system language.

| Duplicates | Audio CD |
|---|---|
| ![](docs/screenshots/duplicates.png) | ![](docs/screenshots/audio-cd.png) |

## Privacy

Media Donkey only goes online when you ask it to look up tags or a CD, or when you use the web radio. For tags and CDs it sends the artist, title or album (or the CD's disc ID) to Deezer, Apple Music and MusicBrainz.

The web radio asks the [Radio Browser](https://www.radio-browser.info) directory for stations, genres and countries when you open the *Web radio* tab or search there, and sends your search words and filters. When you play a station, the app connects to that station's own server, and tells Radio Browser which station was played (Radio Browser asks apps to do this for its popularity list; no personal data is sent). Favourites are stored only on your computer.

Nothing else leaves your computer.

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
media-donkey --play <file|url> start playing this music file or radio stream
media-donkey --lang de|en      force the language
media-donkey --tab radio|dups|cd   open the web radio, duplicates or audio CD area
media-donkey --help | --version
```

## License

[GPL-3.0](LICENSE)
