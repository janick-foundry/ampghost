# ampghost-gtk: instructions for coding agents

These add to the `AGENTS.md` in the repository root.

## How the window works

- Widgets are built in Rust code; there are no Blueprint or `.ui` templates. Styling is in `data/style.css` and the icons are SVGs under `data/icons`; both are listed in `data/resources.gresource.xml`.
- All state is in one `Ui` struct (`src/window/mod.rs`) shared as `Rc<Ui>`. Its methods are split by feature across `src/window/*.rs`. What the screen shows comes from `Model` (`src/window/model.rs`), held in a `RefCell`.
- The window never talks to the amp itself. It calls `ui.send(Command, Job)`; the engine thread answers with events that arrive in `handle_event`. The `Job` records why the command was sent and is matched to the answer by `RequestId`.
- An event changes the model, then `refresh_all()` redraws from it. A refresh function can run any number of times with the same result.
- `model.image` is the sound last read back from the amp. `model.baseline` is the state counted as saved; "Edited" means the two differ in editable bytes or an edit is still unsent. `set_clean_image` replaces both. `set_image` replaces the image and sets the baseline only when there is none.
- The parameter rows are generated from the parameter table (`src/blocks.rs`, `src/params_view.rs`); an edit leaves through `edit_param` in `src/window/detail.rs`.
- The window remembers its size, maximisation, whether the preset panel is open and the selected block in GSettings: the schema is `data/io.github.janick_foundry.AmpGhost.gschema.xml`, the code `src/window/layout.rs`. They are read once when the window is built and written in `on_close_request`, which every way of closing passes. A new key goes into the schema, `KEYS` and `Layout`. Without the schema, or with one that lacks a key, the window starts from the defaults in `Layout` instead of failing.
- A parameter edit moves through three places: `pending` (staged; slider movement is held back for 500 ms), `in_flight` (sent, not yet verified), `model.image` (verified). One write is in flight at a time.

## Rules

- A programmatic widget update must not look like user input. Set the `updating` guard around it (in `params_view.rs` it arrives as the `guard` argument), and check the guard first in every change handler.
- Do not hold a `borrow_mut()` of `model`, `pending`, `in_flight` or `jobs` across `send` or across a GTK call that can emit a signal. Take what you need out of the borrow first.
- Closures stored on widgets, actions and timers capture `Rc::downgrade(self)`, not a strong `Rc<Ui>`.
- Redrawing must not overwrite a value the user set that the amp has not confirmed yet: `pending` and `in_flight` are newer than `model.image`.
- Every `Job` that writes to the amp has its own arm in `on_failed`, or in `on_store_failed` for the Save to Channel jobs. The arm tells the user what failed and sends `Command::ReadTemp`, because a failed write can leave the amp different from what the window shows. The default arm only shows a toast.
- Whatever starts an amp operation checks `can_write()` and `is_busy()` first, and its button or action is enabled in `refresh_sensitivity`.
- Code that replaces the temporary patch decides deliberately what `baseline` becomes. Getting this wrong either hides unsaved edits or warns about edits that do not exist.
- The window is for controlling a connected amp. Without a usable one (none connected, an unsupported model, or the first read not finished) it shows only the status page: `set_library_open` closes the preset sidebar and `refresh_sensitivity` disables the library actions.
- Channels, store targets and the signal-chain choices come from the connected amp's `DeviceProfile`, never from a fixed list or from a particular model. When `profile()` is `None`, show nothing rather than assume a model.
- User-visible text goes through `tr()` or `trf()` with named `{placeholders}`. Headings and buttons use Title Case, toasts and body text use sentence case. An error is shown inside a translated sentence with `report::chain(error)`: a toast when the user can carry on, `dialogs::show_error` when they have to read it.
