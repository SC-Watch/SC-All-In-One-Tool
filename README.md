# SC All-In-One

A small, free tool for Star Citizen pilots, for Windows and Linux. It does five things:

- **Joysticks.** Star Citizen numbers your sticks, throttles and pedals (js1, js2, …) in the order Windows
  lists them, and that order can change after switching USB ports or replugging a device. Your bindings stay
  on the old numbers, so they end up on the wrong device. SC All-In-One remembers which device each set of
  bindings belongs to, spots when the numbers change, and moves the bindings back to the right devices in one
  click.
- **Profiles.** Save your settings under a name and restore them after a patch, a reinstall, or onto another
  game version (LIVE, PTU, …). A profile holds your bindings with each device's saturation, deadzones,
  curves and inverts; your graphics, display and other settings; and `user.cfg`. Restore only the parts you
  want: graphics without audio, say. Bindings are moved to whatever numbers your devices have today.
  Profiles leave out the game's telemetry passphrase and other Telemetry API settings, so a restore never
  changes them and apps such as StarDeck stay connected.
- **Key mapping.** Make stick buttons hold keys or move the mouse, like JoyToKey, so you need one program
  fewer. Mostly used to hold a modifier such as Right Ctrl from a stick button, for bindings like
  `js3_rctrl+button21`. Import your JoyToKey profiles to start from your existing setup.
- **Launch with.** Start TrackIR, JoyToKey, OBS, the RSI Launcher, the modules below or anything else
  together, with one click.
- **Modules.** Install, update and run the other SC-Watch tools from the same window: **SC Watch**, the
  **Mining overlay** and **SC Watch MFD**. Each gets its own page and lives in its own folder inside this one,
  with its own data.
- **StarStrings.** Install and keep up to date [MrKraken's StarStrings](https://github.com/MrKraken/StarStrings),
  community text for the game: contracts name the blueprints they can award, components show their size and
  grade, and more.

It works with any device the game sees: VKB, Virpil, Thrustmaster, Winwing, Logitech and the rest.

> Not affiliated with Cloud Imperium Games or Roberts Space Industries. It only edits the settings files that
> the game's own options menus write.

## Download and run

Nothing to install. Download the latest release, unpack it anywhere, and run it:

- **Windows:** `sc-aio-<version>-windows-x86_64.zip`, then run `sc-aio.exe`.
- **Linux:** `sc-aio-<version>-linux-x86_64.tar.gz`, then run `./sc-aio`. Works as-is on Bazzite and other
  immutable distros; nothing is installed. An AppImage is planned.

On Linux, **Settings → App menu and desktop icon** puts it in the app menu, on the desktop, or both: see
[below](#app-menu-and-desktop-icon-linux).

Everything the tool saves (settings, profiles, remembered joysticks and backups) goes in a `data` folder
next to it, so the whole tool is one folder you can move or copy. Delete `portable.txt` to keep that data in
your user profile instead.

Windows may warn about an unrecognised publisher, because the build is not code-signed. Choose *More info*,
then *Run anyway*.

## First steps

1. **Star Citizen is found automatically** in the usual places: on Windows, `Roberts Space Industries\StarCitizen`
   on any drive; on Linux, Wine prefixes such as `~/Games/star-citizen` (LUG helper, Lutris) and Bottles. If it
   is somewhere else, add the folder under **Settings**.
2. On **Joysticks**, press **Remember current setup** while your bindings work.
3. On **Profiles**, save your current settings.

From then on, if a device's number changes, the Joysticks page says so and **Fix joysticks** moves the
bindings. Close the game first: it rewrites these files when it exits.

## How the joystick fix works

The game decides the numbers, so the tool cannot change them. Instead it moves each device's bindings to the
number the device has now.

To know whose bindings are whose, it compares contents rather than trusting numbers: when you remember your
setup, it notes which actions each device has bound, and later finds those bindings wherever they are in the
game's file. The number each device has *now* comes from the game's file too. If that looks wrong, you can
set it by hand on the Joysticks page; to check, bind any button in the game's keybinding screen and see which
`jsN` it shows.

Devices that are not connected keep their bindings, moved out of the way if another device now has their
number. Two identical devices with the same name and hardware ID cannot be told apart and are left alone; give
one of them its own ID in its maker's configuration tool (VKBDevCfg, VPC Configuration Tool, …).

Sometimes the game lists one device several times over: under Wine it has listed every stick three times,
used up its eight numbers on the copies and left a stick with no number. Its numbers then say nothing about
where your devices are, so the Joysticks page shows a red warning, **Fix joysticks** changes nothing, and
restoring a profile keeps the profile's own numbers. Restarting the computer and the game has cleared it.

Every change is checked against the game running and backed up first. The newest 40 backups are kept in
`data/backups`.

## Key mapping

On the **Key mapping** page, **Import JoyToKey profile…** reads a JoyToKey `.cfg`: keys (up to four at once,
such as Right Ctrl + R), mouse movement and scrolling. Anything else, such as launching a program, is listed
as not imported.

JoyToKey numbers sticks in its own order and its profiles do not say which stick is which, so match each one
to its device: press **Identify…** on a stick and then any button on it. Then press **Start**, and keep the app
open while you play. The sticks are only read, never taken over, so the game still sees every button press,
just as with JoyToKey.

**What the tool reads** shows each press with its button number. These should match the game's: binding a
button in Star Citizen shows the same number (`js3_button21` is button 21).

**Mouse speed** and **Scroll speed** set how fast held mouse and scroll mappings go. A tap on a scroll
mapping turns the wheel one click; held, it keeps scrolling at that speed (on Linux in fine steps too, for
programs that scroll smoothly).

On Windows the sticks are read with Raw Input, which works while the game has the focus, and keys are sent
as scan codes. On Linux the keys and mouse movement go through a virtual keyboard and mouse, which needs
permission to use `/dev/uinput`. If the app says it does not have it, it shows a one-line command to fix
that; run it in a terminal and restart the computer.

## Modules

SC All-In-One can install and run the other SC-Watch tools for you:

- **SC Watch** ([sc-watch-tool](https://github.com/SC-Watch/sc-watch-tool)): reads player handles off the
  flight HUD after a ping, looks them up and shows them in a page in your browser.
- **Mining overlay** ([sc-watch-mining-overlay](https://github.com/SC-Watch/sc-watch-mining-overlay)):
  IRIS's mining overlay on its own.
- **SC Watch MFD** ([sc-watch-mfd](https://github.com/SC-Watch/sc-watch-mfd)): a multi-function display
  for a second screen or a touchscreen, from the game's own telemetry (Game Telemetry on in the game's
  options): your ship with buttons for its controls, navigation, your character, mining, blueprints and where
  things are sold. The buttons need Game Telemetry Actions on as well: each press sends the game that one
  action, and nothing else in it acts in the game. It reads your gear, injuries and blueprints from the
  game's log (`Game.log`). Only its SHOPS page goes online, to look things up on
  [finder.cstone.space](https://finder.cstone.space). It is built on CIG's Star Citizen SDK, which
  has its own licence, so it is a program of its own and comes with that licence. An early prototype.

Turn one on under **Settings → Modules** and it gets its own page in the sidebar. There you install it from
its own GitHub releases (each download is checked against GitHub's sha256 of it), update it, start and stop
it, and read what it prints. Each module lives in its own folder next to the program, `modules/sc-watch`,
`modules/mining-overlay` or `modules/mfd`, with its own `data` folder, so the whole tool stays one folder.
Only the MFD keeps its data (your lasers, targets, hold, refinery jobs and hunts) in your user profile, in
`~/.local/share/sc-watch-mfd` (Windows: `%APPDATA%\sc-watch-mfd`), where every copy of it finds them.
Updating or removing a module never touches its data, or ship models you put in the MFD's folder. Used SC Watch
on its own before? **Copy in from another copy…** on its page brings that copy's data over.

Started from here, a module runs without a window of its own and stops when SC All-In-One closes (SC Watch
finishes its session first, as on Ctrl+C; on Windows that needs SC Watch 0.4.1 or newer). Tick
**Start it when SC All-In-One opens** to have it running whenever the app is, or turn on its switch on the
**Launch with** page to have **Launch all** start it along with your programs. An update stops a running
module, swaps its files and starts it again. The MFD is told which Star Citizen folders this app knows, so it
finds its passphrase wherever the game is installed.

To see whether the game or a module is running, the app reads the names in the system's list of programs. It
never opens the game's process.

SC Watch has the same mining overlay built in (turn on **Mining overlay** in SC Watch's own settings), so
while SC Watch runs, started from here or anywhere else, the Mining overlay module is closed and cannot be
started. For the same reason only one of the two is in **Launch all**: turning one on turns the other off.

## StarStrings

[StarStrings](https://github.com/MrKraken/StarStrings) is MrKraken's community text for the game: contracts
name the blueprints they can award, the reputation they give and the ships to expect, components show their
size and grade, mining names are shorter, and more. It is not made or endorsed by Cloud Imperium; use it at
your own discretion.

It is built in: turn it on under **Settings → Modules** and it gets its own page, which works on the game
version picked at the top (LIVE gets MrKraken's LIVE pack, PTU and EPTU get his PTU pack). **Install** downloads
the newest pack from his GitHub releases, checks it against GitHub's sha256 of it, and puts its
`Data/Localization/english/global.ini` into the game version's folder. The game reads it when it starts.

The game only uses that text when `user.cfg` chooses English, so installing also sees to that line:

- If your `user.cfg` chooses another language (`g_language = german`), that line is changed to
  `g_language = english`.
- If it chooses none, `g_language = english` is added to the end.
- If there is no `user.cfg`, StarStrings' own is copied in.

Everything else in `user.cfg`, such as your telemetry passphrase, stays as it is, and `user.cfg` is backed up
first (to `backups` in the data folder), as is any other `global.ini` that was there. **Remove** deletes the
text and undoes the `user.cfg` change: your old language comes back, the added line is taken out, or the copied
file is deleted.

MrKraken puts out a new pack after each game patch, and with an older one new text can show blank. With
**Update it when SC All-In-One opens** on, the app checks for a newer pack when it opens and installs it,
once the game is not running. An update replaces only the text; it leaves `user.cfg` alone. The page also
says when the text has gone from the game's folder, has been replaced by another pack, or when `user.cfg`
chooses another language again.

## App menu and desktop icon (Linux)

Nothing is installed, so at first there is no entry in the app menu, and the taskbar shows a stand-in logo:
on Wayland a program cannot bring its own icon, the desktop takes it from the app menu's entry. Two switches
under **Settings → App menu and desktop icon** change that:

- **Show in the app menu** adds SC All-In-One under *Games*.
- **Icon on the desktop** puts an icon there to start it.

With either one on, SC All-In-One and the MFD have their own icons in the taskbar too, from the next time
each opens. It writes a few small files to `~/.local/share/applications` and `~/.local/share/icons`,
plus the one on your desktop, and turning both off removes them again. If you move the folder, open
SC All-In-One from its new place once and they follow.

## Updates

When the app starts it asks GitHub whether there is a newer release (switch this off under **Settings →
Updates**). If there is, a banner offers **Update now**: the app downloads the new version, checks it against
the release's checksums, and replaces its program files in place. Your `data` folder (settings, profiles,
key mappings, backups) and `portable.txt` are never touched, and if anything goes wrong part-way the old
files are put back. Then **Restart now**. Closing the banner skips that version until the next one.

From a terminal: `sc-aio-cli update`, or `sc-aio-cli update --check` to only look.

## Command line

`sc-aio-cli` does the same from a terminal or a desktop shortcut:

```
sc-aio-cli status                        what was found and how your joysticks look
sc-aio-cli remember                      remember the current joystick setup
sc-aio-cli fix [--dry-run]               move bindings to the devices' current numbers
sc-aio-cli profile list
sc-aio-cli profile save "Gunfighters"
sc-aio-cli profile restore "Gunfighters" --parts controls,graphics,display
sc-aio-cli launch                        start every enabled "Launch with" program (not the modules)
sc-aio-cli keys import Gunfighter.cfg    import a JoyToKey profile
sc-aio-cli keys list
sc-aio-cli keys watch                    show button and hat presses as the tool reads them
sc-aio-cli keys run ["name"]             run a key mapping until Ctrl+C
sc-aio-cli update [--check]              update to the newest release, keeping your data
sc-aio-cli module list [--check]         the modules and what is installed
sc-aio-cli module install sc-watch       install a module, or update it, keeping its data
sc-aio-cli module remove mining-overlay  remove a module's programs; its data is kept
sc-aio-cli strings status                where StarStrings is installed, and whether a newer pack is out
sc-aio-cli strings install               install StarStrings, or update it to the newest pack
sc-aio-cli strings remove                take StarStrings out and undo its user.cfg change
```

Add `--channel PTU` to work on another game version, `--install <folder>` if the game is not found, and
`--pause` to keep the window open when run from a shortcut (`sc-aio-cli fix --pause`).

## Building from source

Install [Rust](https://rustup.rs), then:

```
cargo build --release
```

The programs are `target/release/sc-aio` (the app) and `target/release/sc-aio-cli`. On Linux no extra
system packages are needed to build. `cargo test` runs the tests, which use real Star Citizen files from
`crates/sc-core/tests/fixtures`.

The icons are in `assets/icons`: the `.svg` files are the originals, the `.png` files the same at 256 pixels,
and `sc-aio.ico` is for Windows.

The code is in three parts: `sc-core` (everything the tool does, with no user interface), `sc-cli` and
`sc-gui` (the app, built with [egui](https://github.com/emilk/egui)).

## Releasing

1. Set the new version in `Cargo.toml` (`[workspace.package] version`) and merge to `main`.
   Release notes go in `.github/release-notes/v<version>.md`; without one they are generated from the
   merged pull requests.
2. On GitHub: **Actions → release → Run workflow**, on `main`, with **Make a draft release** ticked.
   It builds both systems (about 15 minutes) and makes a draft release of that version with the
   packages and `sha256sums.txt` attached.
3. Check the draft on the **Releases** page and press **Publish**. Publishing creates the tag. The app's
   updater only offers published releases.

Pushing a tag (`git tag v0.2.0 origin/main && git push origin v0.2.0`), or making the release on the
Releases page yourself, works too: the workflow builds and attaches the files to it.

## Licence

Free software under the GNU General Public License, version 3 or later: see [LICENSE](LICENSE). The app
includes the [Inter](https://rsms.me/inter/) font under the SIL Open Font License; release downloads list
the licences of every library they are built from in `licenses/`.
