<div align="center">

<img src="crates/ampghost-gtk/data/icons/hicolor/scalable/apps/io.github.janick_foundry.AmpGhost.svg" width="128" height="128" alt="AmpGhost icon">

# AmpGhost

Control your BOSS Katana MK II amp from Linux

[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/janick-foundry/ampghost)](https://github.com/janick-foundry/ampghost/releases/latest)
[![Flatpak](https://img.shields.io/badge/Flatpak-x86__64-4A86CF?logo=flatpak&logoColor=white)](https://github.com/janick-foundry/ampghost/releases/latest)
[![Made with libadwaita 1.10](https://img.shields.io/badge/made_with-libadwaita_1.10-4A86CF?logo=gnome&logoColor=white)](https://gnome.pages.gitlab.gnome.org/libadwaita/)

<img src="docs/screenshots/main-window.png" alt="AmpGhost with the channels and sounds of a Katana 50 MK II beside its signal chain">

</div>

AmpGhost is a native app for controlling your BOSS Katana MK II amp from your favourite Linux
desktop. The official editor, BOSS Tone Studio, has no Linux version, and with AmpGhost you need
neither Wine nor a Windows machine.

AmpGhost is written in Rust and built with GTK and libadwaita, so it is fast and smooth, looks at
home on GNOME and runs on other Linux desktops too. Just plug and play: it finds the amp on its own
and reconnects whenever you unplug it and plug it back in. Check
[which models it supports](#supported-hardware) before you install it.

## Features

### Pick a channel, pick a sound, play

Play the sound stored in an A or B channel or one of your presets, and save the one you like to that
channel with one click. Changed your mind? Press Undo right after and the previous sound is back.

<div align="center">

<img src="docs/screenshots/channels-and-sounds.png" width="490" alt="The channels of the amp with the names of their sounds, and beside them the stored sound, an unsaved change ready to be saved and the local presets">

</div>

### Bring your own tones

Press Add Presets, download a `.tsl` file from
[BOSS Tone Exchange](https://bosstoneexchange.com/gear/katana_mk2/) or from the community at
[GuitarPatches](https://www.guitarpatches.com/patches.php?unit=KATANAMKII), and import it. You can try
every tone on the amp before you keep it.

<div align="center">

<img src="docs/screenshots/import-preset.png" alt="Add Presets with links to the two websites and a button to choose the file, and the import: pick a tone, try it on the amp, then save it or all of them as presets">

</div>

### Set up the amp itself

Some settings belong to the amp, not to a single sound. Fit all your sounds to the room with the
Global EQ, pick the virtual microphone for your headphones and recordings, and set the USB levels.

<div align="center">

<img src="docs/screenshots/amp-settings.png" width="700" alt="Amp Settings with the Global EQ as ten faders, and pages for USB and the microphone">

</div>

### Tune your guitar

The built-in tuner listens through the amp's USB cable, so you need nothing else.

<div align="center">

<img src="docs/screenshots/tuner.png" width="700" alt="The tuner: the note A six cents flat, and the same note in tune">

</div>

### And more

- Your Katana is safe: a sound is stored to a channel only when you press Save or undo a save, the
  sound you had is backed up before another one replaces it, and every change is read back from the
  amp and checked
- Shape your sound live: see the whole signal chain, switch effects on and off, change their order
  and tune the amp and every effect
- Turn a knob on the amp or press the foot switch, and the window follows
- Choose what your [foot switch](#foot-switches) does: change the channel, change the bank or turn
  the solo on and off
- Set the delay to the tempo of the song: tap it or type the BPM
- Back up the whole amp to one file, with its system settings and all channels
- Save your own sounds as presets on your computer, or export them to a `.tsl` file and share them
- Control the whole app from the keyboard, with shortcuts for the common actions
- Tested on my own Katana 50 MK II before every release

## Supported hardware

| Model | Supported | Real amp |
| --- | --- | --- |
| Katana 50 MK II | ✅ Yes | ✅ Tested |
| Katana HEAD MK II | ✅ Yes | ✅ Tested |
| Katana 100 MK II | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| Katana 100/212 MK II | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| Katana 50 MK II EX | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| Katana Artist MK II | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| Katana Artist HEAD MK II | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |

AmpGhost handles the models that are not tested yet the same way the official BOSS Tone Studio
does, but nobody has tried it on one of them yet. If you own one,
[send a test report](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) and tell us how it went.
The Katana MK III is not supported.

### Foot switches

| Model | Supported | Real pedal |
| --- | --- | --- |
| BOSS FS-7 | ✅ Yes | ✅ Tested |
| BOSS FS-6 | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| BOSS FS-5L | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |
| BOSS FS-5U | ✅ Yes | ❔ Not tested yet, [can you help?](https://github.com/janick-foundry/ampghost/issues/new?template=test-report.md) |

## Install

AmpGhost comes as one Flatpak file. If your distribution does not have Flatpak yet,
[set it up first](https://flatpak.org/setup/).

1. Download `ampghost-<version>-x86_64.flatpak` from the
   [latest release](https://github.com/janick-foundry/ampghost/releases/latest).
2. Install it:

   ```sh
   flatpak install --user ampghost-<version>-x86_64.flatpak
   ```

   If Flatpak asks to add Flathub, say yes. AmpGhost needs the GNOME runtime from there.
3. Plug in your Katana and start AmpGhost from your app menu.

### Update

Download the newer file and install it over the old one. Your presets and backups stay.

```sh
flatpak install --user --reinstall ampghost-<version>-x86_64.flatpak
```

### Uninstall

```sh
flatpak uninstall --user io.github.janick_foundry.AmpGhost
```

Your presets and backups stay in `~/.var/app/io.github.janick_foundry.AmpGhost/`. Add
`--delete-data` to the command to remove them too.

## Built with AI

The idea behind AmpGhost is mine. I design how the app looks and works, I laid out its
architecture and I make every decision about it. The code and the texts are written by my AI
agents. They work under strict rules, most of them there to protect your amp, and I try every
release on my own Katana before it is published.

<details>
<summary>For developers</summary>

### Build the Flatpak

This works on any distribution with Flatpak and builds the same app that a release ships.

```sh
git clone https://github.com/janick-foundry/ampghost.git
cd ampghost
flatpak install --user flathub org.flatpak.Builder
flatpak run org.flatpak.Builder --user --install --install-deps-from=flathub --force-clean \
    build-dir build-aux/flatpak/io.github.janick_foundry.AmpGhost.json
flatpak run io.github.janick_foundry.AmpGhost
```

The build replaces an installed release of AmpGhost.

### Run from source

This is faster while you change the code, but your distribution needs GTK 4.22 and libadwaita 1.9
or newer. Install [rustup](https://rustup.rs) and the development files:

```sh
sudo dnf install gcc alsa-lib-devel gtk4-devel libadwaita-devel                 # Fedora
sudo apt install build-essential libasound2-dev libgtk-4-dev libadwaita-1-dev  # Debian, Ubuntu
sudo pacman -S base-devel alsa-lib gtk4 libadwaita                              # Arch
```

Then start a development build. It keeps its presets and backups apart from the installed app,
and rustup fetches the right Rust version on the first build:

```sh
./run-dev.sh
```

Before you send a change, run `./check.sh` and read [AGENTS.md](AGENTS.md) for the rules of the
code.

</details>

## License

AmpGhost is free software under the GNU General Public License, version 3 or later. See
[LICENSE](LICENSE).

The parameter maps are derived from Katana Mk2 FxFloorBoard by Colin Willcocks (gumtown), and some
icons come from Lucide, Phosphor Icons and the Adwaita icon theme. [NOTICE](NOTICE) has the full
credits.

BOSS and KATANA are trademarks of Roland Corporation. AmpGhost is not affiliated with or endorsed
by Roland Corporation.
