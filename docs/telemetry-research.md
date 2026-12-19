# Star Citizen telemetry: research for an MFD

Research notes for building a multi-function display (MFD) on the game's Telemetry API.
Written December 2026 from the official SDK for Star Citizen 5.0.0 (SDK release 5.0.4) and the
community projects that came before it. Nothing here has been tried against a running game yet.

## In short

- The game client runs a **gRPC server on `127.0.0.1:2942`**. You turn it on in the game's options
  or in `user.cfg`. Several programs can connect at once.
- One call, `TelemetryStream`, sends a **full snapshot of game state 20 times a second** (adjustable).
  Each snapshot only has the parts that apply right now: in the pilot seat you get flight
  instruments, ship systems, shields, quantum drive and weapons; on foot you get vitals, location,
  CrimeStat and your tracked contract.
- Two more calls let a program **trigger game actions by name** (landing gear, lights, flight
  assists, power, doors, master mode, quantum drive, mining and salvage modes, emotes and so on).
  The player has to allow this separately in the game. Combat actions are not on the list.
- Every call needs a **passphrase**. The game shows it in its options and also saves it in the
  player profile (`attributes.xml`), where this tool can already read it.
- CIG publishes the protobuf files, **Rust crates** (client, mock server, field formatting) and an
  open-source Telemetry Viewer. The crates use the same language as this repository.
- The SDK's licence is **source-available, free and non-commercial only**, with rules on what an
  app may do. That doesn't sit easily with this repository's GPL-3.0. See
  [Licence and rules](#licence-and-rules) before copying any SDK code in.
- The stream has **no position, radar contacts, targets, scan results, ammunition, component heat or
  power distribution**. See [What is not available](#what-is-not-available).

## Sources

| Source | What it is |
|---|---|
| [Telemetry API](https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/telemetry/) | The official overview. |
| [API reference](https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/api/) | Every message, field and enum for 5.0.0. |
| [Downloads](https://developers.robertsspaceindustries.com/sc/sdk/5.0.0/download/) | `starcitizen-sdk-sc-5.0.4.zip` from [cig-oss/starcitizen-sdk releases](https://github.com/cig-oss/starcitizen-sdk/releases). |
| [StarDeck](https://developers.robertsspaceindustries.com/resources/streamdeck/) | CIG's own Stream Deck plugin, [source on GitHub](https://github.com/cig-oss/sc-stardeck-plugin). A complete working app and the best example to read. |
| [sc-telemetry on PyPI](https://pypi.org/project/sc-telemetry/) | An unofficial Python client (MIT) from before the official SDK. Written against 4.10 LIVE; useful for its notes on quirks. |

| Version | Value |
|---|---|
| Game | Star Citizen Alpha 5.0.0 |
| SDK release | 5.0.4 (the only release so far) |
| Schema package | `sc.game.telemetry.v1` |
| SDK Rust crates | 0.2.0, Rust 1.88+, `tonic` 0.14 / `prost` 0.14 |

The API is not stable: CIG says there is no guarantee of backward compatibility between game
releases. Fields can be added or removed in a patch; a breaking change gets a new package (`v2`).
Plan to regenerate from each release's protos.

## How it works

- Transport: gRPC over plain HTTP/2 (no TLS) on TCP. Default address `127.0.0.1:2942`.
- Format: Protocol Buffers (proto3). The SDK ships `api.proto` and `types.proto`.
- Service: `sc.game.telemetry.v1.GameTelemetryService`, with three methods:

| Method | Kind | What it does |
|---|---|---|
| `TelemetryStream` | server streaming | Sends a `TelemetryStreamResponse` every 50 ms (about 20 Hz) while the connection is open. The request is empty. |
| `ListTriggerableActions` | unary | Lists the actions a client may trigger, each with a category and whether it can be held. |
| `TriggerGameAction` | unary | Presses one action by name, or holds it for `hold_ms` (10 s at most). |

- Frames are **full snapshots, not changes**, so an app can draw from the latest frame alone. The
  one exception is the tracked contract's details, which come once per revision.
- According to CIG, frames come in the menus too (`game` is always filled). The 4.10 community
  client saw nothing until the player spawned.
  A frame without `actor` means there is no player yet, not that the connection is lost.
- `header.sequence` goes up by one for each frame. If it stops while the connection is open, the
  stream is frozen: treat the data as stale.
- On Linux the game runs under Wine, which uses the host's network, so a native Linux program can
  connect to `127.0.0.1:2942` (the community client was tested this way on 4.10).

### Turning it on

In the game: **Options > Comms, FOIP, VR & Head Tracking**, at the end of the list.

| Option | Console variable | Default | Effect |
|---|---|---|---|
| Game Telemetry | `server.game.telemetry.enabled` | 0 | Starts the service. |
| Game Telemetry Actions | `server.game.telemetry.trigger.actions.enabled` | 0 | Lets clients trigger game actions. |
| Game Telemetry Debug Info | `server.game.telemetry.debug.displayinfo` | 0 | Adds frame rate, thread and GPU times, VRAM, network and server statistics and the shard to every frame, refreshed once a second. |
| Game Telemetry Passphrase | `server.game.telemetry.passphrase` | empty | Up to 128 printable ASCII characters. If empty when telemetry turns on, the game makes one and saves it in the profile. |
| New Game Telemetry Passphrase | (button) | | Makes a new passphrase and closes every open stream. |
| Local Services Access | `grpc.client.server.external` | 0 | 0 = this computer only. 1 = every network interface (`0.0.0.0`). |
| (none) | `server.game.telemetry.stream.interval.ms` | 50 | Time between frames to each client. |
| (none) | `grpc.client.server.port` | 2942 | TCP port, 1024 to 65535. |

The same lines work in `user.cfg` in the channel folder (`StarCitizen\LIVE\user.cfg`), as
`server.game.telemetry.enabled = 1`, or in the game console without the `=`. This tool already
edits `user.cfg` for profiles, so it could offer a "turn on telemetry" button.

Before 5.0 (4.10 LIVE) there was an earlier, unofficial way: an environment variable
`GRPC_CLIENT_SERVER_ENABLED=true` for the launcher, a fixed port, no passphrase and no actions. It
doesn't matter for 5.0 but explains older community tools.

### Passphrase

Every call must carry the gRPC metadata `authorization: Bearer <passphrase>` (`Bearer` is
case-sensitive).

| Status | Cause |
|---|---|
| `UNAUTHENTICATED` | Missing or wrong passphrase. Also sent to every open stream when the player makes a new passphrase. Don't retry with the same one. |
| `RESOURCE_EXHAUSTED` | A burst of wrong passphrases. For up to one second every call fails, even with the right one. |
| `UNAVAILABLE` | The game has no passphrase yet. |

**Where the game keeps it:** `<channel>\USER\Client\<n>\Profiles\default\attributes.xml`, as
`<Attr name="GameTelemetryPassphrase" value="..."/>`. StarDeck reads it from there by default
(newest profile first) so players don't have to paste it. This tool already finds the game folders
and parses that file (`crates/sc-core/src/attributes.rs`), so it can do the same.

The SDK asks apps not to log the passphrase or store it in clear text.

## What a frame contains

| Part | Filled when | Main contents |
|---|---|---|
| `header` | Always | Sequence number, game time |
| `game` | Always, also in menus | Session state (menu, loading, in game), pause menu, game mode, optional debug statistics |
| `actor` | A local player exists | Vitals, locomotion, seat, crew role, operator mode, aUEC balance, location and jurisdiction, armistice zone, CrimeStat, player handle, tracked contract, environment |
| `vehicle` | Seated at a vehicle's controls | Identity, hull health, shields, doors, warning lights, power, master mode, quantum drive, landing gear and VTOL, flight-assist settings, flight instruments |
| `weapons` | Weapon controls are available | Active weapon group, each weapon's status, weapon HUD settings, countermeasures |
| `turret` | Operating a manned turret | Light amplification |
| `events` | Something happened since the last frame | Spawn, death, downed, respawn, enter seat, leave seat |
| `force_feedback` | **Not filled yet** (per CIG) | Per-axis resistance and damping, recoil, stick shaker |

Fields marked *optional* below can be missing, which is different from zero. Show "no data" for them
rather than 0. Plain numbers and booleans read as 0 or false when the game leaves them out.

### Flight instruments: `vehicle.state.flight.instruments`

| Field | Type | Unit / range | Notes |
|---|---|---|---|
| `speed` | float | m/s | |
| `hydrogen_fuel` | float | 0–1 | |
| `quantum_fuel` | optional float | 0–1 | Missing when the ship has no quantum fuel. |
| `g_meter` | optional Gauge | g | `current` and session peak `max`; `v_ifcs_reset_gmeter_max` resets the peak. |
| `boost.engaged` | bool | | Afterburner in use. |
| `boost.output` | float | 0–1 | |
| `boost.reserves` | float | 0–1 | |
| `boost.critical` | bool | | Reserves too low; boost cuts out until they refill. |
| `altitude` | optional float | m above sea level | Only near a planet. Older builds sent a huge number (FLT_MAX) instead; treat ≥ 1,000,000 as "in space". |
| `radar_altitude` | float | m above terrain | |
| `vertical_speed_indicator` | float | m/s | |
| `atmospheric_density` | float | kg/m³ | 0 in vacuum. |
| `heading` | float | degrees 0–360 | 4.10 was seen sending 360 for north; normalise. |

### Flight state and settings: `vehicle.state.flight`

| Field | Type | Notes |
|---|---|---|
| `state.is_landed` | bool | |
| `state.gear` | optional deployment state | Retracted, deploying, deployed, retracting. |
| `state.vtol` | optional deployment state | |
| `state.transformation` | optional deployment state | Ships that change shape. |
| `settings.ifcs_coupled` | Availability | `enabled` = the pilot can toggle it, `active` = on now. Coupled vs decoupled. |
| `settings.ifcs_esp` | Availability | Enhanced Stick Precision. |
| `settings.ifcs_gravity_compensation` | Availability | |
| `settings.ifcs_g_safe` | Availability | |
| `settings.ifcs_cruise_mode` | Availability | Cruise control. |
| `settings.ifcs_speed_limiter` | Availability | |
| `settings.ifcs_proximity_assist` | Availability | |
| `settings.ifcs_proximity_assist_landing` | Availability | |
| `settings.ifcs_stability` | Availability | |
| `settings.ifcs_core` | Availability | |
| `settings.ifcs_wind_compensation` | Availability | |
| `settings.ifcs_command_behaviour` | Availability | Aerodynamic control surfaces. |
| `settings.ifcs_spacebreak_enables_boost` | bool | |
| `settings.ifcs_g_safe_disabled_by_boost` | bool | |
| `settings.advanced_hud_enabled_scm` / `_nav` | bool | |
| `settings.advanced_hud_labels` | bool | |
| `settings.course_prediction` | bool | Larger ships only. |
| `settings.flight_light_amplification` | bool | Night vision on the canopy. |

### Ship: `vehicle.state`

| Field | Type | Notes |
|---|---|---|
| `name` | string | Localised display name, e.g. "RSI Aurora Mk I MR". |
| `class_name` | string | Internal name, e.g. `RSI_Aurora_MR`. Good key for per-ship layouts. |
| `manufacturer` | string | Localised. |
| `type` | enum | Spaceship, ground, gravlev, boat. |
| `lights_enabled` | bool | |
| `health` | optional float | Hull, 0–1 over all items and damage. |
| `shields.level` | float | 0–1 overall. |
| `shields.faces` | repeated float | 0–1 each, in the order front, back, left, right. 1 face (bubble), 2 (front/back) or 4 (quadrants). |
| `doors.open_state` / `lock_state` | enum | Opened/closed, unlocked/locked. |
| `power.powerplants`, `engines`, `weapons`, `coolers`, `life_support`, `gravity_generators`, `sensors`, `shield_generators`, `shield_emitters` | bool | On/off per system group. On/off only, no power levels. |
| `master_mode.mode` | enum | NAV, SCM, stealth. |
| `master_mode.spooled` | bool | False while switching. |
| `quantum_travel.state` | enum | Off, idle, aligning, traveling, cooldown. |
| `quantum_travel.spool_ratio` | float | 0–1. |
| `quantum_travel.calibration_ratio` | float | 0–1. |
| `quantum_travel.destination` | optional LocationName | Only while aligning or traveling to a visible named place. |
| `quantum_travel.eta_seconds` | optional float | Only while traveling. |
| `quantum_travel.remaining_distance_m` | optional double | Only while traveling. |

### Warning lights: `vehicle.state.annunciators`

Ten lights: `pwr`, `wpn`, `thr` (thrusters), `shld`, `cool`, `qdrv`, `radr`, `prox` (proximity),
`hit` (incoming hits), `misl` (incoming missile). Each is nominal, off, minor flashing, minor
steady, major flashing or major steady. `prox` flickered a lot in 4.10, so hold a light on for a
moment (about 0.2 s) before drawing a change.

### Weapons: `weapons`

| Field | Type | Notes |
|---|---|---|
| `preset_index` / `preset_name` | uint32 / string | Active weapon group, e.g. "All Weapons". |
| `weapons[]` | name, `is_powered`, `ready_to_fire`, `contained_in_preset` | One per weapon. No ammunition, heat or damage. |
| `countermeasures[]` | type (decoy / noise), `amount` | Charges left per type. |
| `settings` | bools | `gimbals_locked`, `staggered_fire`, `precision_lines`, `use_lag_pips`, `use_single_pips`, `use_fading_pips`, `magnified_ui`, `fallback_convergence_distance`. |

### Player: `actor`

| Field | Type | Notes |
|---|---|---|
| `vitals.health`, `oxygen`, `hunger`, `thirst` | Gauge | `current` and `max`. |
| `vitals.body_temperature` | Gauge | °C. |
| `vitals.heart_rate` | float | bpm. |
| `vitals.gravity` | float | g. |
| `vitals.pressure` | float | atm. |
| `vitals.intoxication_level` | int | 0 sober to 3 overdosed. |
| `state.locomotion` | enum | On foot, EVA, seated. Lagged about 5 s after leaving a seat in 4.10; use the leave-seat event or `vehicle` disappearing. |
| `state.crew_role` | enum | Pilot, gunner, crew. |
| `state.seat_name` | string | |
| `state.operator_mode` | optional enum | Inactive, flight, combat, turret, missile, scanning, mining, quantum navigation, refuel, salvage. Good for switching MFD pages, as StarDeck does. |
| `state.uec_balance` | int64 | aUEC. Personal data; don't send it anywhere. |
| `state.location.hierarchy` | LocationName list | Outermost first: system, planet, moon, local place. Each has a stable `id` and a localised `display_name`. Stops at the first place hidden from the star map. |
| `state.location.jurisdiction` | optional LocationName | As the HUD names it. |
| `state.location.armistice_zone` | bool | |
| `state.crime_stat` | uint32 | In the current jurisdiction. |
| `state.player_name` | string | Handle. Empty until the server sends it. |
| `state.tracked_contract.revision` | uint32 | Changes when any detail changes. |
| `state.tracked_contract.details` | optional | **Sent once per revision**: keep the last one until the revision changes. Title, giver, contract id, current objective text (e.g. "Deliver 3/5 boxes to Area18"), objectives done/total, deadline (`ends_at_unix_ms`). |
| `environment.external_temperature` | float | °C. |
| `environment.ambient_radiation_rate` | float | |
| `environment.breathable_atmosphere` | bool | |

### Game: `game`

| Field | Type | Notes |
|---|---|---|
| `state` | enum | Front end (menus), loading, in game. |
| `menu_open` | bool | Pause menu. |
| `game_mode` | string | e.g. `SC_Default`, `EA_Duel` (Arena Commander). |
| `debug` | optional | Only with Debug Info on: `fps`, `frame_time_ms`, `main_thread_ms`, `render_thread_ms`, `gpu_ms`, VRAM used/budget, ping, packet loss, bandwidth in/out, server fps/min/max frame time/hitches, universe time, shard id and name. |

### Events: `events.events[]`

Spawn, dead, enter seat, leave seat, respawn, downed. Each comes once, in the next frame, so a
client that keeps only the latest frame (as the SDK's `frames` channel does) can miss one. The SDK
client tracks death and revive separately for that reason.

## Game actions

- Only work while **Game Telemetry Actions** is on.
- Only names that `ListTriggerableActions` returns are accepted. CIG's Telemetry Viewer and
  StarDeck both read the list at runtime rather than hard-coding it.
- An action runs **whatever the player's key bindings are**, so an MFD button works even if the
  player never bound a key to it.
- **Rate limits:** the same action again within 200 ms, or while a hold of it is running, returns
  `RATE_LIMITED`. CIG: trigger an action because the player did something, never in a loop or on a
  timer.
- Holding: set `hold_ms` (up to 10 s) on actions marked `holdable`, e.g. a charged `v_invoke_ping`.
- Results: `OK`, `UNKNOWN_ACTION`, `MAP_INACTIVE` (not available in this situation, e.g. a ship
  action on foot), `RATE_LIMITED`, `FAILED`, `HOLD_NOT_ALLOWED`, `FILTERED` (blocked for now:
  cutscene, menu, pilot incapacitated).

Categories CIG lists: lights, mobiGlas and other player actions, emotes, seat and operator modes,
doors, ship power, and flight controls such as landing gear, VTOL and flight assists. Nothing used
for combat.

**Is there a full list?** CIG doesn't publish one: the docs name only the categories and a few
examples, and the game's answer to `ListTriggerableActions` is the authority. The closest is
CIG's own snapshot in the StarDeck plugin,
[`actions.toml`](https://github.com/cig-oss/sc-stardeck-plugin/blob/main/actions.toml)
(StarDeck v1.0.1, December 2026): **193 actions in 17 categories, 7 holdable**. Its `category`
values are the strings the game returns:

| Category | Actions | Category | Actions |
|---|---|---|---|
| `spaceship_movement` | 51 | `lights_controller` | 3 |
| `player_emotes` | 34 | `spaceship_scanning` | 3 |
| `seat_general` | 26 | `spaceship_general` | 2 |
| `spaceship_weapons` | 21 | `player_choice` | 1 |
| `spaceship_salvage` | 16 | `spaceship_docking` | 1 |
| `spaceship_power` | 12 | `spaceship_quantum` | 1 |
| `player_input_optical_tracking` | 9 | `spaceship_radar` | 1 |
| `spaceship_mining` | 6 | `spaceship_target_hailing` | 1 |
| `player` | 5 | | |

Holdable: `foip_pushtotalk`, `foip_pushtotalk_proximity`, `foip_viewownplayer`,
`v_ifcs_speed_limiter_up`, `v_ifcs_speed_limiter_down`, `v_invoke_ping`, `v_scanning_trigger_scan`.

To log the live list from the game, the MFD has `sc-watch-mfd --list-actions`: it asks once,
prints the actions by category and saves them to a Markdown or CSV file. Running it after each
game release shows what changed.

**The live game, December 2026.** The first list from the live game (19 December 2026, on Linux,
with Game Telemetry Actions on) had **191 actions in 17 categories, 5 holdable**: StarDeck's 193
less `foip_pushtotalk` and `foip_pushtotalk_proximity`, both holdable, so
`player_input_optical_tracking` had 7. Every other name, category and holdable flag matched. Why
those two were missing isn't known: the game may not offer push-to-talk to apps, or may leave it
out while voice chat isn't set up. The full list is in the MFD repository,
[`docs/actions/live-2026-12-19.md`](https://github.com/SC-Watch/sc-watch-mfd/blob/main/docs/actions/live-2026-12-19.md).

Action names StarDeck's source knows about (the real list comes from the game):

- **Flight:** `v_toggle_landing_system`, `v_deploy_landing_system`, `v_retract_landing_system`,
  `v_vtol_toggle`/`_on`/`_off`, `v_transform_deploy`/`_retract`/`_cycle`, `v_ifcs_vector_decoupling_toggle`,
  `v_ifcs_toggle_esp`, `v_ifcs_gravity_compensation_toggle`, `v_ifcs_toggle_gforce_safety`,
  `v_ifcs_throttle_swap_mode` (cruise), `v_ifcs_speed_limiter_toggle`/`_up`/`_down`,
  `v_ifcs_proximity_assist_toggle`, `v_ifcs_stability_toggle`, `v_ifcs_core_toggle`,
  `v_ifcs_wind_compensation_toggle`, `v_ifcs_command_toggle`, `v_ifcs_reset_gmeter_max`,
  `v_flight_advanced_hud_toggle`, `v_light_amplification_toggle`, most with `_on`/`_off` forms.
- **Power and systems:** `v_power_toggle`, `v_power_toggle_thrusters`, `v_power_toggle_shields`,
  `v_power_toggle_weapons`, `v_power_toggle_coolers`, `v_power_set_*_on`/`_off`, `v_flightready`,
  `v_lights`/`_on`/`_off`.
- **Modes and quantum:** `v_master_mode_set_nav`, `v_master_mode_set_scm`, `v_master_mode_cycle`,
  `v_operator_mode_cycle_forward`/`_back`, `v_set_flight_mode`, `v_set_guns_mode`,
  `v_set_quantum_mode`, `v_set_scan_mode`, `v_set_mining_mode`, `v_set_salvage_mode`,
  `v_set_refuel_mode`, `v_toggle_qdrive`, `v_toggle_qdrive_engagement`, `v_toggle_quantum_mode`.
- **Doors and docking:** `v_toggle_all_doors`, `v_open_all_doors`, `v_close_all_doors`,
  `v_toggle_all_doorlocks`, `v_lock_all_doors`, `v_unlock_all_doors`, port locks,
  `v_toggle_docking_request`, `v_atc_request`, `v_atc_loading_area_request`.
- **Weapon HUD settings:** gimbal lock, staggered fire, pip modes, precision lines, magnified UI.
- **Scanning, mining, salvage:** `v_invoke_ping`, `v_scanning_trigger_scan`, scan focus up/down,
  mining consumables and laser type, salvage head focus, modifiers, beam spacing, gimbal.
- **Other:** `v_starmap`, `v_target_hail`, `v_eject`, `v_emergency_exit`, `v_self_destruct`,
  `v_jettison_volatile_cargo`, remote turret seats, FOIP (push to talk, channel), about 35
  `emote_*` actions.

**Toggle buttons with a state light.** For these, a field in the frame shows the state the action
changes, so a button can light up to match the ship (StarDeck's field catalog pairs them):

| Field | Action |
|---|---|
| `flight.state.gear` | `v_toggle_landing_system` |
| `flight.state.vtol` | `v_vtol_toggle` |
| `flight.state.transformation` | `v_transform_deploy` / `v_transform_retract` |
| `settings.ifcs_coupled` | `v_ifcs_vector_decoupling_toggle` (inverted: active = coupled) |
| `settings.ifcs_esp` | `v_ifcs_toggle_esp` |
| `settings.ifcs_gravity_compensation` | `v_ifcs_gravity_compensation_toggle` |
| `settings.ifcs_g_safe` | `v_ifcs_toggle_gforce_safety` |
| `settings.ifcs_cruise_mode` | `v_ifcs_throttle_swap_mode` |
| `settings.ifcs_speed_limiter` | `v_ifcs_speed_limiter_toggle` |
| `settings.ifcs_proximity_assist` | `v_ifcs_proximity_assist_toggle` |
| `settings.ifcs_stability` | `v_ifcs_stability_toggle` |
| `settings.ifcs_core` | `v_ifcs_core_toggle` |
| `settings.ifcs_wind_compensation` | `v_ifcs_wind_compensation_toggle` |
| `settings.ifcs_command_behaviour` | `v_ifcs_command_toggle` |
| `settings.flight_light_amplification`, or `turret.light_amplification` in a turret | `v_light_amplification_toggle` |
| `power.engines` / `weapons` / `shield_generators` | `v_power_toggle_thrusters` / `_weapons` / `_shields` |
| (all power) | `v_power_toggle` |
| `lights_enabled` | `v_lights` |
| `doors.open_state` / `lock_state` | `v_toggle_all_doors` / `v_toggle_all_doorlocks` |
| `master_mode.mode` | `v_master_mode_set_nav` / `v_master_mode_set_scm` (the API reference also names `v_master_mode_set_stealth`) |
| `weapons.settings.*` | the matching `v_weapon_*_toggle` |

## What is not available

Not in the 5.0.0 stream, so an MFD can't show it:

- Position, coordinates, velocity vector, attitude (pitch/roll), or anything else for a map or an
  artificial horizon (heading, altitude and vertical speed are there).
- Radar contacts, targets, target health, missile locks, scan results, mining rock data.
- Ammunition, missiles left, weapon heat, component temperatures, component health, power
  distribution (pips), capacitors, IR/EM signatures.
- Cargo, inventory, absolute fuel amounts (fractions only).
- Comms, chat, party members, other players' data (and the licence forbids collecting it).
- Force feedback is in the schema but CIG says it isn't filled yet.

There is also no way to set a quantum destination, change power levels, or do anything not on the
action list.

## Licence and rules

The SDK (crates, protos, viewer, docs) is under the **Star Citizen Developer Terms and Licence**,
not an open-source licence. The points that matter:

1. **Free and non-commercial only.** No fees, ads, sponsorship or paywalls. Donations are allowed
   with conditions.
2. **Star Citizen only**; not other games or general-purpose products.
3. **Keep the licence with every copy, mark your changes, and don't sublicense or add conflicting
   restrictions.**
4. **Use your own name and branding**, and say the project is unofficial and independent of RSI and
   CIG. No game art or logos.
5. **The player controls every action.** Only send documented commands that the player starts on
   purpose (a button, a dial, an accessible input). A display may update automatically from
   telemetry, but **a telemetry update must never trigger a gameplay action**. So no
   "lower the gear below 50 m" automation.
6. **No automating gameplay, bots or macros**, and no hidden data or other players' information.
7. **Player data stays on the player's device and connected local peripherals**, unless the docs
   expressly permit a transfer and the player turns it on. No selling, pooling, tracking or
   profiling.
8. **Before installation, explain what the tool does, its limits and how it uses data**, and give a
   support and privacy contact.
9. Developers who connect a tool to the game must be **18 or older** and accept the terms.
10. CIG may change or remove parts of the API, especially parts that are abused.

The Telemetry API page adds: use it for hardware integration and companion apps and devices; not to
automate gameplay, gain an unfair advantage, abuse the game or players, or hack the game.

### This repository is GPL-3.0

This is the biggest decision before writing code. The GPL requires that anyone who gets the program
can use it for any purpose, commercial use included, under the GPL. The SDK licence forbids
commercial use and sublicensing. So **putting SDK crates or protos into a GPL program and
distributing it looks like a conflict** (not legal advice). Options:

1. **Build the MFD as a separate program, like SC Watch and the Mining overlay**, in its own
   repository under licence terms that fit the SDK's, and install and run it through the existing
   **Modules** page. SC All-In-One stays GPL and only starts it. This fits how the tool already
   works.
2. **Write a client from scratch without SDK code.** You still need the field numbers, which are
   only in the protos (the web reference doesn't show them) or in community reverse-engineering
   such as the MIT-licensed `sc-telemetry` Python package, which covers the 4.10 fields but not the
   5.0 additions. Whether the field list itself can be reused is a legal question.
3. **Ask CIG** (legal@cloudimperiumgames.com) whether a GPL project may use the SDK or the protos.

**Decided (December 2026): option 1.** The MFD is its own program in its own repository,
[SC-Watch/sc-watch-mfd](https://github.com/SC-Watch/sc-watch-mfd), and SC All-In-One installs and
starts it as the **SC Watch MFD** module (`modules/mfd`). Rules 5 to 8 above apply to the MFD. See
[Plan for the MFD program](#plan-for-the-mfd-program).

## Building it in Rust

What the SDK gives a Rust app:

- `sc-telemetry-client`: connects with the passphrase, streams frames, reconnects with backoff,
  publishes the latest frame, the connection status, the action list, death/revive events and the
  tracked contract on `tokio::sync::watch` channels, and triggers actions. Connect timeout 5 s.
- `sc-field-catalog`: 138 field definitions (`fields.toml`) with short labels (8 characters), units,
  warning/danger/critical thresholds, "no data" rules and formatting for full, touch and key-sized
  displays. Same output as the viewer and StarDeck.
- `sc-telemetry-mock`: a fake game server for tests: sample frames, capture-file replay, passphrase
  checks, and simulated failures (stream end, hang, freeze, corrupt frames, failing actions).
- `sc-telemetry-proto`: the generated types and gRPC client.

They are git dependencies pinned to a release tag (`tag = "sc-5.0.0"` in the docs; the published
release is `sc-5.0.4`), not on crates.io. Building needs `protoc` on the `PATH` (not installed in
this container), and they need `tokio`. This repository is synchronous today (`ureq`), so telemetry
would run on its own tokio runtime thread and hand frames to the egui window.

What this repository already has that helps:

- **Game folder discovery** and `attributes.xml` parsing: read the passphrase automatically.
- **`user.cfg` handling**: offer to turn telemetry on (enabled, actions, debug info).
- **Joystick button reading** (Raw Input on Windows, evdev on Linux) for key mapping: physical
  buttons, such as an MFD bezel or a button box, could trigger telemetry actions. That counts as
  the player starting the action.
- **egui** for drawing gauges and pages, and the **Modules** system for a separate MFD program.

### Display options

| Display | Notes |
|---|---|
| A window on a second monitor or small screen | Simplest with egui. Pair with Thrustmaster Cougar MFD bezels or a button box for real buttons. |
| A microcontroller display (ESP32 and similar) over USB serial | A "connected local peripheral" under the licence. The PC app reads telemetry and sends a compact state over serial at a lower rate. |
| A phone or tablet over Wi-Fi | Telemetry leaves the PC, so check rule 7 first. Don't use "Local Services Access: External" to do it: it sends the passphrase unencrypted across the network. |
| Stream Deck | StarDeck already does this, free and from CIG. |

### Things to handle

- Show "no data" for missing optional fields, not 0. Plain proto3 fields read as 0 or false when the
  game leaves them out.
- Keep the last contract details until `revision` changes.
- Treat the stream as stale when `header.sequence` stops increasing, and grey out the display.
- On `UNAUTHENTICATED`, stop retrying and ask for the new passphrase (or read `attributes.xml`
  again). After wrong passphrases, wait one second before trying again.
- Check the game version and warn when the SDK schema doesn't match.
- Smooth flickering warning lights before drawing.
- Pick MFD pages from `operator_mode` and `locomotion`, and per-ship layouts from `class_name`.

## Found in this repository

The Profiles feature saves `attributes.xml` and restores it by group. The game keeps the telemetry
passphrase in that file as `GameTelemetryPassphrase`, and `group_of` in
`crates/sc-core/src/attributes.rs` puts any unknown name in **Flight, HUD & gameplay**. So today a
profile:

- keeps the passphrase in plain text in `data/profiles`, and
- puts an old passphrase back when its gameplay settings are restored, so telemetry apps that use
  the current one are refused.

The game's other telemetry options probably sit in the same file, so a restore could also turn
telemetry or actions on or off. Worth keeping these attributes out of profiles before releasing
any telemetry feature.

## Plan for the MFD program

**What goes where**

| | SC All-In-One (GPL-3.0) | MFD program (own repository) |
|---|---|---|
| SDK code | None | SDK crates as git dependencies, under CIG's terms |
| Its own code | GPL as today | A permissive licence such as MIT, which adds no restrictions to the SDK parts |
| Jobs | Install, update and start the MFD (a `Spec` entry in `crates/sc-core/src/modules.rs`); optionally turn the telemetry options on in `user.cfg` | Connect, read the passphrase, draw the pages, send actions |

**Rules the MFD has to follow** (SDK licence sections 3 to 5):

- Free, no ads or paywalls. Its own name, with no CIG names or art.
- Its README says it is unofficial and independent of RSI and CIG, explains what it does, its limits
  and its data use before installation, and gives a support and privacy contact.
- Actions only from a deliberate player press. Telemetry never triggers an action. Data stays on
  the PC and connected devices.

**Code it can reuse**

- The SDK crates: client, mock server and field catalog.
- StarDeck's `game_install.rs`, which reads the passphrase from `attributes.xml`. It is under the
  SDK licence, so the MFD can adapt it, keeping the notices and marking changes.
- Not `sc-core`, which is GPL. If the MFD needs this tool's joystick reading for physical buttons,
  you can put those files under a permissive licence as well, since you hold their copyright.

**Building**

- `protoc` must be installed on the CI runners for Windows and Linux, or supplied by a crate such as
  `protoc-bin-vendored` through the `PROTOC` environment variable.
- The SDK crates need `tokio`; with egui, run the client on its own runtime thread and read the
  latest frame from the `watch` channel each repaint.

**Two ways to start**

| | egui, like SC All-In-One | Fork of CIG's Telemetry Viewer |
|---|---|---|
| Stack | Rust only | Tauri 2: Rust backend, TypeScript, Vite and Tailwind front end |
| Already done | Connection and formatting (SDK crates) | Also about 5,400 lines of dashboard panels and gauges: altitude tape, heading, arc dials, shields, quantum, power, warning lights, weapons, flight assists, vitals, contract; and an Actions tab |
| Platforms | Windows and Linux, one small program | CIG ships it for Windows (WebView2). Linux would need WebKitGTK and is untested. |
| Fork rules | None | New name, marked unofficial, the README line from `TRADEMARKS.md` |
| Look | Matches SC All-In-One | A web dashboard of panels, to be reworked into MFD pages |

**First milestone (read-only)**

1. Connect to the mock server, then the game, with the passphrase read from the profile.
2. Show the connection state and grey everything out when the stream goes stale.
3. A flight page (speed, altitudes, vertical speed, heading, fuel, boost, gear) and a ship page
   (shields, hull, power, warning lights, quantum drive).
4. Switch pages from `operator_mode` and seat changes.

Then on-screen buttons for actions, then physical buttons.

## Open questions

- Which display: a monitor window, a microcontroller screen, a tablet, or several?
- Start in egui or from a fork of the Telemetry Viewer?
- The MFD's name and its repository.
