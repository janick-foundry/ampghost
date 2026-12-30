# AmpGhost: instructions for coding agents

AmpGhost is a GTK 4 / libadwaita editor for BOSS Katana MK II guitar amps. It talks to the amp over MIDI with Roland SysEx and ships as a Flatpak. Rust workspace, edition 2024. `README.md` describes the application for its users; this file is about changing the code.

## Commands

- `./check.sh` decides whether a change is done. Run it before you say you are finished. It runs `cargo fmt --check`, clippy with `-D warnings` (default features, then `--features dev`), the build, `cargo deny check`, the tests and the project checks listed under Hard rules. It needs `rustup`, `rg`, `cargo-deny` and `python3`.
- `./run-dev.sh` starts the GUI as a development build and copies everything it prints to `target/ampghost-dev.log`; read that file after the owner has tried something in the window. It also compiles the settings schema into `target/gsettings-schemas` and points GSettings at it; a plain `cargo run` skips that, and the window then starts without its remembered layout. The `dev` feature it turns on switches the app id and the data directory to `io.github.janick_foundry.AmpGhost.Devel`, so a development build keeps its presets and backups apart from a release build.
- `cargo run -p ampghost-cli -- --help` lists the diagnostic commands (`detect`, `read-temp`, `param-list`, `tsl-import --dry-run` and others). `--data-dir <DIR>` points it at a scratch data directory.
- One test: `cargo test -p ampghost-protocol --test sysex <name>` or `cargo test -p ampghost-store --test formats <name>`.
- After any change to `Cargo.lock`, run `build-aux/flatpak/update-cargo-sources.sh`. The last step of `check.sh` compares the two.
- `rust-toolchain.toml` names the one Rust version that development, CI and the release build use; rustup installs it together with clippy, rustfmt, rust-analyzer and the standard library sources. Do not edit the file or the version anywhere by hand: `python3 build-aux/rust-toolchain.py update` moves the file to the current stable release and rewrites what follows from it, the minimum in `Cargo.toml` and the compiler archives in the Flatpak manifest. The first step of `check.sh` checks that they agree and that the running `rustc` is that version.

## Hard rules

These are the owner's decisions, and `check.sh` enforces most of them. Follow them even where common Rust practice says otherwise, and do not change `check.sh` or the lint tables to get a change through.

- **No comments in Rust sources.** No `//`, `///`, `//!`, `/* */`, no `#[doc]`. Names and types carry the meaning. A reason that a name cannot carry, such as a delay measured on hardware, goes into the commit message.
- **No new tests unless the owner agrees.** The project is still a prototype: what works is still being found out, and tests would only slow that down. They will be written once the core is stable, to lock its behaviour in. Until then, do not add a test file or a `#[test]`; if you think one is needed now, ask first. The existing tests live in `crates/ampghost-protocol/tests/`, `crates/ampghost-store/tests/`, `crates/ampghost-cli/src/sha256/tests.rs` and `crates/ampghost-engine/src/native/tests.rs`; `check.sh` only checks that no test lives anywhere else. Keep them passing and update them when behaviour changes. Expected values in a test come from captured amp traffic or the official application, never from running the code under test; when a change needs new expected values and you have neither source, ask the owner.
- **No `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `unreachable!`, `dbg!` and no `unsafe`.** Return a `Result`. Do not trade a forbidden `unwrap` for `unwrap_or_default()` or `.ok()` where that hides a real failure: propagate the error or log it.
- **Only `ampghost-gtk` depends on GUI crates** (gtk, glib, libadwaita, gettext). The other crates stay usable without a display.
- **The app id string appears exactly once in the Rust sources**, in `ampghost-engine`.
- **Ask before adding a crate or a lint exception.** A new crate has to pass `deny.toml` and be added to the Flatpak sources. An approved lint exception is written as `#[expect(...)]`, not `#[allow(...)]`.

## Amp safety

A wrong write can overwrite sounds stored in the user's amp. These rules are standing decisions.

- Every data write (a DT1 packet) passes `DeviceProfile::check_write` in `crates/ampghost-protocol/src/profile.rs`. It allows six things: the temporary patch, the Global EQ, the USB levels and the sound of Line Out (single bytes within their official range), the editor-mode switch, the store command for the channel rows of the connected model, a press of the TAP button of Delay or Delay 2, from which the amp works out the tempo itself, and the clear command, which resets the temporary patch to its initial values. Three other kinds of message go to the amp without passing it: the identity request, read requests (RQ1) and the program change that switches the channel. Do not widen the allowlist or send any other kind of message without the owner's explicit decision; a new profile or a new store row widens it too. Writing any other system setting and restoring `.alb` backups to the amp have been decided against.
- Values stay inside the ranges of the official BOSS Tone Studio 2.1.0: `ampghost_params::conform_to_official` checks every address listed in `official_ranges.json` and no other. Every write to the temporary patch is read back and compared: a whole sound in full, an edit of parameters only in the bytes it wrote, because a knob on the amp can be turned meanwhile. A store to a channel is checked by reading the stored patch back. A settings write reads every allowed setting back, compares the bytes it wrote and writes the differing ones once more. A TAP press carries no value and is not read back. A clear is confirmed by the amp's echo; the temporary patch is read afterwards, with nothing to compare it against. A command that writes or clears the temporary patch names the channel it is meant for, and the engine sends nothing more once the amp has announced another one.
- The delays in `crates/ampghost-engine/src/timings.rs` and the order of steps when storing to a channel come from behaviour seen on a real amp; for example, the amp silently drops a store command that follows a large read too closely. Do not shorten or reorder them on reasoning alone.
- An agent cannot test against hardware. The owner has a Katana 50 MK II, the HEAD MK II was tested by an outside contributor, and no other model has a tester. Say plainly which parts of a change were verified only by reading code, and ask the owner to try anything that changes what is sent to the amp.

## Releasing

A release is one commit and one tag, both made by `python3 build-aux/release.py prepare`, and only when the owner asks for a release. Do not change the version, date a release or tag by hand.

1. Offer to move to the current stable Rust first (`python3 build-aux/rust-toolchain.py update`, as its own commit).
2. Write the release as the first `<release>` entry in `crates/ampghost-gtk/data/io.github.janick_foundry.AmpGhost.metainfo.xml`: the new version, any date, and the few most important changes for the user, in `<p>` and `<ul>` elements only. It is not a changelog: write it so that a user wants the update, say what is new and what they can do with it, in plain and inviting words, and leave out small fixes and anything a user cannot see. This is the only text written for a release; the GitHub release text is generated from it. Let the owner read it.
3. Run `prepare` on `main` with nothing uncommitted except that entry. It refuses a version that is not above the newest tag. It sets the date of the entry to today, writes the version into `Cargo.toml` and `Cargo.lock`, runs `./check.sh`, commits "Release X.Y.Z", creates the tag `vX.Y.Z` and prints the GitHub release text. It does not push. When `./check.sh` fails it commits nothing and puts `Cargo.toml` and `Cargo.lock` back, so only the entry stays changed and `prepare` can be run again.
4. When the owner says so, push with the command it printed, which sends the branch and the tag together or not at all. The tag starts the Flatpak workflow, which runs the Check workflow, builds the bundle and creates a draft GitHub release that only the owner can see.
5. The owner installs the bundle from the draft and tries it on the amp. An agent cannot do this step.
6. When the owner says so, publish it: `gh release edit vX.Y.Z --draft=false`. A published release cannot be changed any more.

A candidate that fails is not repaired in place. Delete the draft with `gh release delete vX.Y.Z` (the tag stays), fix the cause on `main`, change the version of the entry to the next patch number and prepare again. A tag is never moved or deleted.

The workflows refer to actions by commit, with the release in a trailing comment. Keep it that way when updating one.

## Architecture

Dependencies point one way: the two front ends, `ampghost-gtk` and `ampghost-cli`, sit on `ampghost-engine`, which uses `ampghost-midi`, `ampghost-store` and `ampghost-params`; the last two build on `ampghost-protocol`. The front ends also use the lower crates directly. `ampghost-tuner` stands alone and only the window uses it.

- `ampghost-protocol`: addresses, SysEx frames (RQ1 reads, DT1 writes), `PatchImage` and its layout, write planning, read-back verification, `PatchFormat` and `DeviceProfile`. A format describes how a patch of one amp family is laid out, in the amp and in files; code that only handles files takes a format and needs no profile. A profile describes one amp model: identity signature, channels (out of the fixed `Channel` enum), store rows, write allowlist. By the owner's decision every model has its own profile: do not derive one profile from another or build them from a shared base profile, even when two differ only in name and model byte. A value that is the same for the whole MK II family is a named constant that each profile refers to, not a copy. An amp is supported when `profile_for` finds its identity reply among `PROFILES`; without a profile, nothing is written to it. A newly supported model also goes into the hardware table in `README.md`.
- `ampghost-params`: `data/params.json`, the parameter table in which every entry records where its definition came from, and `data/official_ranges.json`. The window builds its parameter rows from this table, so a new editable parameter is normally a new entry here and no GUI code. Choice labels are written the way the window shows them: words in title case, abbreviations and model names as BOSS writes them ("Graphic EQ", "Phaser 90E"). The window does not change their case. Read the crate's `NOTICE` before changing a range, and record a change to the derived data there.
- `ampghost-midi`: the `MidiTransport` and `MidiBackend` traits and two backends of the same name. On Linux it is midir + ALSA (`src/native.rs`): it hears of new and lost ports at once and knows which other applications can send to the amp. On other systems it is midir alone (`src/listed.rs`): the engine lists the ports every few seconds, and other applications stay unknown. Create the backend on the main thread of the window: macOS keeps the port list up to date only for the thread that opened MIDI first, and only while that thread runs an event loop. `check.sh` compiles only the Linux side, so say so when a change touches the other one.
- `ampghost-store`: local presets (JSON) and the `.syx`, `.tsl` and `.alb` file formats. A preset file carries its format version, and every reader accepts only the current one, `PRESET_VERSION`; a file of another version is refused and the preset list leaves it out. Older files are converted by the steps in `src/migration.rs`: a step takes a file from version N to N+1, the steps run in order until the file is current, and the file is written once at the end. Only `Command::MigratePresets` in the engine runs them; the window sends it at startup and the CLI has `preset-migrate`. This is the owner's decision: do not teach a reader an old version. A new format version is a higher `PRESET_VERSION` and one new step. A step keeps its own types for the old and the new shape, so a later format change does not alter a step that has shipped.
- `ampghost-tuner`: the guitar tuner. It reads the dry guitar signal from the USB audio input of the Katana through ALSA, on its own thread, and reports the nearest note. On other systems it only says that it does not work there yet (`src/unsupported.rs`). It sends nothing to the amp and does not go through the engine.
- `ampghost-engine`: `Engine` owns a `Session` (one connected amp) and runs on its own thread. A front end sends `Command`s through `EngineHandle` and gets back `Event`s tagged with a `RequestId`. A parameter edit is a full cycle: read the temporary patch, write the changed bytes, wait, read again and compare those bytes.
- `ampghost-gtk`: the window. Read `crates/ampghost-gtk/AGENTS.md` before changing anything in it.
- `ampghost-cli`: the diagnostic tool; it drives the same engine.

## Rust conventions

Clippy `pedantic` is on for the whole workspace. Lints and dependency versions are declared once in the root `Cargo.toml` and inherited by the crates.

- Modules are private; a crate's API is what its `lib.rs` re-exports with `pub use`, so each public item has one path.
- Each library crate has one error enum built with `thiserror`. Only the two binaries use `anyhow`.
- Whatever touches the outside world sits behind a trait, so the engine can run against a fake: MIDI (`MidiTransport`, `MidiBackend`), audio input (`AudioInput`, `AudioBackend`), time (`Clock`), preset files (`PresetStorage`). New I/O follows the same pattern.
- No bare magic values. A protocol byte gets a named constant and a delay gets a field in `Timings`; with comments forbidden, the name has to say what the value is for.
- Log with `tracing` and named fields, as in `tracing::info!(%port, attempts, "write verified")`, not with formatted strings.
- No global mutable state. `static` holds constant tables such as the device profiles, or a `OnceLock` around data parsed once.

Several of these follow Microsoft's Pragmatic Rust Guidelines. Where those guidelines ask for documentation comments or for a panic on a programming bug, the hard rules above win.

## Working agreements

- User-visible text is English.
- Commit only when asked. A commit subject is one English sentence in the imperative that says what changes for the user or the project, without a type prefix: "Store and back up all eight Head channels". Commits are the owner's own: no `Co-Authored-By` trailer and no other line that credits an agent or a tool.
- The owner keeps the backlog and the reasons behind these rules outside this repository. When the reason or the scope of a rule is unclear, ask the owner instead of guessing.
