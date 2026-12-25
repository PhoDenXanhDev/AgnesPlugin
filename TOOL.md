# Developer tools

The debug build of AgnesPlugin contains a set of tools for inspecting and testing the game while it runs. This document lists each tool, its functions and what it is used for. It also covers the [standalone scripts](#standalone-scripts) in the `tools` folder, which run outside the game.

> [!CAUTION]
> The in-game tools exist only in the **debug build**. All tools in this document are intended **for developers only**. Do not use the debug build as a regular version of the plugin and do not distribute it to players. It opens a local server without a password that exposes account session data, which an attacker could use to take over an account. For normal use, build the release version. See [Security](#security).

## Contents

- [Security](#security)
- [Getting started](#getting-started)
- [Tool overview](#tool-overview)
- [Dashboard](#dashboard)
- [Agnes Mouse](#agnes-mouse-with-guinea-pig)
- [Tools without a page](#tools-without-a-page)
- [Plugin API](#plugin-api)
- [Standalone scripts](#standalone-scripts)
- [Output files](#output-files)

## Security

### Risks of the debug build

| Risk | Explanation |
| --- | --- |
| No authentication | The server has no password or token. Every program running on the same PC can connect to it. |
| Exposed session data | Network Trace keeps decoded requests and responses in memory without masking them. They can contain account IDs, the session ID (SID), the Steam session ticket and device information. Anyone who obtains this data may be able to use the account. |
| Control of the game | Several tools press buttons or send requests in the name of the logged-in account. A malicious program could use them to spend items or change account data. |
| Limited protection against websites | Commands that change something are generally accepted only as JSON sent to a loopback address. Read requests do not have this check. |

The server listens on `127.0.0.1` only, so other devices cannot reach it directly. This does not protect against malware or other users on the same PC.

### Rules for developers

- Use a test account whenever possible.
- Never expose the port through port forwarding, a tunnel, a reverse proxy or remote access software.
- Do not run untrusted programs or open untrusted websites while the debug build is running.
- Do not publish `AgnesPlugin.dll` from `target\debug`. Share release builds only.
- Do not share traces, copied JSON, logs or screenshots before removing account IDs, SIDs, tickets and tokens.
- Close the game and go back to the release build when you have finished.

The release build does not contain the HTTP server or the tools described here.

## Getting started

1. Build the debug version, as described in [README.md](README.md#building-from-source):

   ```powershell
   cargo build --release --features debug-api --target-dir target\debug
   ```

2. Close the game, copy `target\debug\release\AgnesPlugin.dll` to the game folder and start the game.
3. Open one of these pages in a browser on the same PC:

| Page | Address |
| --- | --- |
| Dashboard | `http://127.0.0.1:2016/html` |
| Agnes Mouse | `http://127.0.0.1:2016/html/mouse` |

If port 2016 is in use, the plugin tries the ports that follow it. The port in use is written to `hachimi\AgnesPlugin.log` in the game folder.

These settings in `Documents\AgnesPlugin\config.json` control the tools:

| Setting | Default | Description |
| --- | --- | --- |
| `backend` | `true` | Set to `false` to keep the HTTP server off |
| `bind_port` | `2016` | First port to try |
| `transport_trace` | `"enable"` | `"enable"` records from the start, `"pause"` starts paused, `"disable"` turns recording off until the setting is changed and the game is restarted |

The in-game tools are available on Windows only.

## Tool overview

| Tool | Purpose | Effect on the game |
| --- | --- | --- |
| [Network Trace](#network-trace) | Inspect requests and responses | Read only, except Replay |
| [Agnes Requester](#agnes-requester) | Decode, pack and send requests | Sending is a real request |
| [Dialog Trace](#dialog-trace) | Inspect the structure of dialogs | Read only, except actions on an open dialog |
| [Controller](#controller) | View and operate the current screen | Presses are real |
| [Click Log](#click-log) | Record buttons and their effects | Read only |
| [UI Map](#ui-map) | Map screens and the buttons that connect them | Read only |
| [System](#system) | Measure memory, CPU and plugin cost | Read only |
| [Photo](#photo) | Add a picture to the in-game photo library | Saves a picture in the game |
| [Agnes Mouse](#agnes-mouse-with-guinea-pig) | Find the code behind each button | Read only |
| [Camera, shader and rendering tools](#tools-without-a-page) | Study and adjust rendering | Rendering switches change the display |
| [Plugin API](#plugin-api) | Test the plugin's own operations | `POST` operations are real |
| [broke_lock.py](#broke_lockpy) | Decrypt a copy of the game's `meta` database | None, runs outside the game |

> [!WARNING]
> "Real" means that the action is carried out on the logged-in account, exactly as if you had done it in the game. It cannot be undone.

## Dashboard

The dashboard at `/html` groups eight tools in tabs. Two elements are shared by all of them:

- **Pause recording** pauses or resumes Network Trace and Dialog Trace.
- **Popups open in the game** lists the dialogs that are open at the moment.

### Network Trace

Shows the traffic between the game and its server in readable form. Use it to learn which endpoint a feature calls, which data it sends and what it receives.

| Function | Description |
| --- | --- |
| Outgoing requests | Time, method, endpoint, status, headers and body of each request |
| Incoming responses | Endpoint, duration, status and decoded body of each response |
| Pack / encrypt / decrypt | The game's packing and encryption calls in order, with the input and output of each call |
| Request/response details | Full content of the selected record |
| Replay | Sends a recorded request again, through the game engine or directly from the plugin |
| Use the current session | Repacks a replayed request with the current SID |
| Sync the new SID | Gives the SID from the response back to the game, so that its session stays valid |
| Clear | Deletes all records or one type of record |

The last 500 records are kept in memory and are lost when the game closes. Recording is suspended while the plugin switches accounts.

### Agnes Requester

Works with the game's own request format. Use it to read a captured body or to test an endpoint with your own data.

| Function | Description |
| --- | --- |
| Decode a response | Turns a response body (Base64 or hex) into JSON with the game's `DecompressResponse` |
| Pack a request | Turns JSON or MessagePack into a request body with the game's `CompressRequest` |
| MessagePack only | Converts between JSON and MessagePack without calling the game |
| Load from trace | Fills in the URL, headers and body from a recorded request |
| Send | Sends the request through the game engine with the current SID and decodes the response |

### Dialog Trace

Captures the full structure of each dialog that the game opens, about 0.6 seconds after it appears. Use it to find the components, texts and buttons that a feature needs.

| Function | Description |
| --- | --- |
| Captured dialogs | List of dialogs with class, title, text, buttons, node count and size |
| Real layout | Draws the dialog with its elements in their real positions |
| Tree | Shows the parent and child objects with their components |
| Raw JSON | Shows the captured data, which can be copied or downloaded |
| Actions | Presses a button, changes a toggle, enters text or sets a value while the dialog is still open |

### Controller

Shows the current screen as a live layout and lets you operate it from the browser. Use it to check what the plugin sees and to test button paths.

| Function | Description |
| --- | --- |
| Screen, input state and overlays | Current scene, view and career step, whether the game accepts input, and open popups |
| Snapshot UI | Captures the visible interface once |
| Snapshot when the UI changes, Realtime | Updates the layout automatically |
| Press an element | Presses the button or toggle in the game |
| Swipe left, Swipe right | Moves between the pages of the Home screen |
| Show text, Show frames | Changes how the layout is drawn |
| Copy HTML | Copies the layout as a standalone HTML file |
| Change log | Lists screen, popup and loading changes in order |

The endpoint `POST /html/controller/action` also accepts text input, slider values and scrolling.

### Click Log

Records every button press while you play and what it caused. Use it to document a sequence of steps before automating it.

| Function | Description |
| --- | --- |
| Start recording | Records presses. Stops after 30 minutes without the page open |
| Button data | Canvas, path, class and text, in the format used by Controller |
| Effect | Popups, screen changes, career steps, toasts, loading and requests that follow the press. Requests appear only while Network Trace is recording |
| User clicks only | Hides presses made by the plugin |
| Copy all, Copy JSON | Copies the log |

### UI Map

Collects the screens you visit into a map. Use it to find out where each button leads and which elements can be pressed on a screen.

| Function | Description |
| --- | --- |
| Start recording | Captures each new screen once it has settled. Shares its recording state with Click Log |
| Snapshot current screen | Adds the current screen by hand |
| Screens | Screens seen so far, grouped by scene, view, career step and open popups |
| Pressable paths | Numbered list of the elements that can be pressed on the selected screen |
| Leads to | Buttons that were pressed on the screen, the screen they opened and how often |
| Copy all, Copy JSON | Copies the map |

The map is saved on disk and remains available after a restart.

### System

Measures the game process. Use it to find memory leaks and to check how much time the plugin takes from each frame.

| Function | Description |
| --- | --- |
| Memory | Working set, private memory, IL2CPP heap size and garbage collections over the last 5 minutes |
| CPU | CPU usage of the whole process |
| Plugin on the main thread | Calls and time spent in each hook and job of the plugin |
| Thread | CPU usage, priority and name of each thread |
| Loaded DLLs | Name, size, address and path of each module in the process |

### Photo

Adds a PNG or JPG file from the PC to the in-game photo library through the game's own screenshot function. The game names and registers the file as it does for its own screenshots. Use it to test the photo library.

| Function | Description |
| --- | --- |
| Picture | Selects a file of up to about 10 MB |
| Place label | Category of the picture: Story, Live, Race, Training, Outing or Walking |
| Inject picture | Saves the picture in the game and shows the resulting path |

## Agnes Mouse (with Guinea pig)

Agnes Mouse, at `/html/mouse`, finds the code behind each button. It reads the game's memory and machine code and does not press anything. Use it to find the method to call or hook for a feature. Its addresses (RVAs) match those in an IL2CPP dump (`dump.cs`) of the same game version.

| Function | Description |
| --- | --- |
| Scan current screen | Lists the buttons on every canvas, including inactive ones |
| Owner | Component and field that hold the button, written as `owner.field` |
| Handler | Method that runs when the button is pressed |
| Effects | What the handler leads to: a screen change, a popup, a request or a sequence step |
| Rescan when the screen or popup changes | Keeps the list up to date |
| Filters | Active buttons only, buttons with a handler only, buttons with effects only |
| Copy, Copy JSON | Copies the result |

The first scan after the game starts takes a few seconds, because the plugin has to build an index of the game's methods.

These functions are available through HTTP only:

| Endpoint | Description |
| --- | --- |
| `GET /api/v1/mouse/classes?q=` | Searches for game classes by name |
| `GET /api/v1/mouse/trace?class=&method=` | Shows the calls made by a class or one of its methods |
| `GET /api/v1/mouse/graph?start=&max=&depth=` | Builds a graph of the screens and dialogs that can be reached from a class |
| `GET /api/v1/mouse/atlas?action=` | Builds that graph for the whole game. `action` is `start`, `status` or `stop` |
| `GET /api/v1/mouse/slots?rva=` | Resolves metadata addresses to method and class names |
| `GET /api/v1/mouse/scan` | Scans the current screen and saves the result to a file |

## Tools without a page

| Endpoint | Purpose |
| --- | --- |
| `GET /html/render/cameras` | Cameras recorded on each screen visited. Used to decide which cameras can be turned off safely |
| `POST /html/render/low` | Switches Low render, hollow models and skipped textures, and returns their counters. Used to measure the effect of each option |
| `POST /html/shaders/capture` | Captures the materials, shaders and lights in use |
| `GET /html/shaders?q=` | Returns the last capture, filtered by name. Used when creating custom character models |
| `GET /html/dialogs` | Titles and texts of the dialogs seen so far. Used to write rules that recognize a dialog |

## Plugin API

The endpoints under `/api/v1` run the plugin's own operations. Use them to test an operation without the companion applications. AgnesControl and MihonoTrainer are the intended users of these operations and reach them through their own authenticated connections, not through this server.

### Reading data

`GET` requests return data. For data that belongs to the open screen, add `?refresh=true` to read it from the game again.

| Group | Endpoints |
| --- | --- |
| State | `health`, `screen`, `setup/status`, `resources`, `account` |
| Career and race | `career`, `career/state`, `career/fans`, `race` |
| Career setup | `scenarios`, `trainees`, `veterans`, `support/decks`, `support/cards`, `support/friends`, `final/info`, `campaigns` |
| Daily tasks | `missions/daily`, `daily/status` |
| Catalogs | `catalog/scenarios`, `catalog/trainees`, `catalog/veterans`, `catalog/support/cards`, `catalog/support/decks`, `catalog/agendas`, `catalog/skills` |
| Other | `trainer/profile`, `veterans/data`, `ui/find-field`, `account/tp-dialog` |

### Running operations

`POST` requests act on the game. They require the header `Content-Type: application/json`.

| Group | Endpoints |
| --- | --- |
| Navigation | `screen/force-homehub`, `screen/goto-career-start`, `screen/test-home-career-click` |
| Interface | `ui/click-field`, `ui/click-dialog` |
| Trainee and scenario | `career/select-trainee`, `scenarios/switch`, `trainees/refresh`, `scenarios/refresh` |
| Veterans | `veterans/select`, `veterans/refresh` |
| Support cards | `support/deck/switch`, `support/deck/cards`, `support/card/select`, `support/friend/select`, `support/friend/refresh`, `support/refresh`, `support/refresh-silent` |
| Final confirmation | `final/strategy`, `final/focus`, `final/agenda/load`, `final/agenda/set`, `final/skill/add`, `final/skill/picker` |
| Account | `account/recover-tp`, `daily/relogin` |
| Daily tasks | `daily/mission-index`, `daily/race-index`, `daily/race-skip`, `daily/legend-race-index`, `daily/legend-race`, `daily/team-trial` |

Example:

```powershell
Invoke-RestMethod http://127.0.0.1:2016/api/v1/health
```

## Standalone scripts

### broke_lock.py

`tools\windows\broke_lock.py` creates a decrypted copy of the game's `meta` database, the index of the game's asset files. Use it to look up asset names and entries in a normal SQLite viewer. It does not need the plugin or a running game.

| Step | Description |
| --- | --- |
| Copy | Copies the database first. The original file is never changed |
| Decrypt | Opens the copy with the ChaCha20 cipher and removes its encryption |
| Verify | Checks the SQLite file header and runs an integrity check on the result |
| Clean up | Deletes the copy if any step fails |

Requirements:

- Python 3
- The package `apsw-sqlite3mc`. The standard `apsw` package cannot open encrypted databases

  ```powershell
  pip install apsw-sqlite3mc
  ```

Close the game, then run the script from the repository folder:

```powershell
python tools\windows\broke_lock.py "$env:USERPROFILE\AppData\LocalLow\Cygames\Umamusume\meta" "$env:USERPROFILE\Documents\meta_unlocked.db"
```

If the second path is left out, the result is saved next to the source file with `_unlocked.db` added to its name. The script stops if the output file already exists.

Notes:

- `master.mdb` is not encrypted and can be opened directly, without this script.
- A game update may change the encryption. The script then stops with an error and leaves no output file.
- Use the result for local research only. Do not put it back into the game folder, and do not publish it, because it contains game data that belongs to its owners.
- Key is hidden, find the key in [UmaViewer](https://github.com/katboi01/UmaViewer)

## Output files

Some tools write files to the PC. They can contain account data, so check them before sharing.

| Location | Content |
| --- | --- |
| `Documents\AgnesPlugin\mouse\` | Agnes Mouse scans, traces, graphs and the atlas |
| `Documents\AgnesPlugin\render_cameras.json` | Cameras recorded on each screen |
| `Documents\AgnesPlugin\shaders.json` | Last shader capture |
| `Documents\AgnesPlugin\dialogs.jsonl`, `dialogs.txt` | Titles and texts of the dialogs seen so far |
| The output path given to `broke_lock.py` | Decrypted copy of the `meta` database |
| `hachimi\ui_map\` in the game folder | Saved UI Map |
| `hachimi\AgnesPlugin.log` in the game folder | Plugin log |

Network Trace, Dialog Trace and Click Log are not saved to a file.
