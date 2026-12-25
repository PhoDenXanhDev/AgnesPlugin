# AgnesPlugin

AgnesPlugin is a native plugin for Umamusume: Pretty Derby (Global), written in Rust. On Windows it is loaded by [Hachimi-Edge](https://github.com/kairusds/Hachimi-Edge). On Android it runs on its own inside a patched copy of the game.

The project is in beta. Some features depend on two companion applications, AgnesControl and MihonoTrainer, which have not been released yet.

| Version          | Supported |
|------------------|-----------|
| JP (All)         | ❌        |
| KR (All)         | ❌        |
| Global (iOS)     | ❌        |
| Global (Steam)   | ✅        |
| Global (Android) | ✅        |

## Contents

- [How it works](#how-it-works)
- [Features](#features)
- [Installation](#installation)
- [Building from source](#building-from-source)
- [Disclaimer](#disclaimer)
- [Reporting issues](#reporting-issues)
- [Special thanks](#special-thanks)
- [License](#license)

## How it works

### Role of the plugin

AgnesPlugin runs inside the game process and is the only part of the project that touches the game directly. It has three jobs:

1. **Read** the game state: current screen, dialogs, career, race and account data.
2. **Act** on the game: press interface buttons, fill in setup screens, and change graphics, camera and character models.
3. **Connect** the game to the companion applications, which never access the game memory themselves.

### Working with AgnesControl and MihonoTrainer

| Component | Runs on | Responsibility |
| --- | --- | --- |
| AgnesPlugin | Inside the game | Reads the game and carries out actions |
| MihonoTrainer | The same PC | Automation: decides what to do and in which order |
| AgnesControl | A server, used from a browser | Remote dashboard: shows data and starts or stops jobs |

```mermaid
flowchart LR
    Browser["Browser"] <-->|HTTPS| Control["AgnesControl"]
    Control <-->|"Encrypted WebSocket (wss)"| Plugin

    subgraph PC["Windows PC"]
        Mihono["MihonoTrainer"] <-->|"Local WebSocket (127.0.0.1)"| Plugin
        subgraph Game["Game process"]
            Hachimi["Hachimi-Edge"] <-->|Plugin API| Plugin["AgnesPlugin"]
            Plugin <-->|"Read and act"| Uma["Umamusume"]
        end
    end
```

AgnesControl and MihonoTrainer do not talk to each other directly. The plugin relays messages between them, as in this example of a job started from the dashboard:

```mermaid
sequenceDiagram
    actor User
    participant Control as AgnesControl
    participant Plugin as AgnesPlugin
    participant Mihono as MihonoTrainer
    participant Game as Umamusume

    User->>Control: Start a job
    Control->>Plugin: Job request
    Plugin->>Mihono: Forward the request
    loop Until the job is done
        Mihono->>Plugin: Read state or run an action
        Plugin->>Game: Execute on the main thread
        Game-->>Plugin: Result
        Plugin-->>Mihono: Result
    end
    Mihono-->>Plugin: Progress and final status
    Plugin-->>Control: Relay the status
    Control-->>User: Update the dashboard
```

- The MihonoTrainer link listens on `127.0.0.1` only and requires a token that is generated on each start.
- The AgnesControl link is optional and stays off until it is configured. It is paired with a code and only accepts `wss://` for remote servers.

### Working with Hachimi-Edge

Hachimi-Edge loads `AgnesPlugin.dll` when the game starts and calls its entry point, `hachimi_init_v3`. The plugin then uses the Hachimi-Edge plugin API to:

- look up game classes and methods,
- install function hooks,
- run code on the game's main thread,
- draw its own window and add an **Agnes Plugin** button to the Hachimi-Edge menu.

AgnesPlugin does not modify Hachimi-Edge or its settings. The Android build does not need Hachimi-Edge: it contains its own loader and hook layer, derived from the Hachimi-Edge source code.

## Features

### Works with the plugin alone

| Feature | Description | Windows | Android |
| --- | --- | :---: | :---: |
| Graphics settings | Override resolution scale, MSAA, shadows, textures, level of detail and more, each with its own switch | Yes | Yes |
| Reduced rendering | Low render, hollow models and skipped textures to lower the load on the GPU and CPU | Yes | Yes |
| Low graphics when unfocused | Drops to the lowest settings while the game is in the background | Yes | No |
| Frame rate | Choose the target frame rate | No | Yes |
| Free camera | Move the camera freely in 3D scenes, with adjustable speed and field of view | Yes | No |
| First-person camera | See a race through the eyes of a character | Yes | Yes |
| Change skin | Load custom character models from a folder, several at once, with switches for head, body, tail and ears | Yes | No |
| Skin creation tools | Export a character skeleton for Blender and measure facial movement | Yes | No |
| Account manager | Store accounts in an encrypted vault and switch between them | Requires MihonoTrainer | Yes |
| Data export | Save career, race, veteran, support card and agenda data as JSON files | Yes | No |

Custom skins are visible only on your own screen. No game file is changed.

On Windows, settings and exported data are stored in `Documents\AgnesPlugin`.

### Requires MihonoTrainer

- Career automation, including trainee, scenario, support deck, skill and agenda setup
- Daily tasks: missions, daily races, legend races and team trials
- Macros and other automated sequences
- Account manager on Windows

### Requires AgnesControl

- Remote view of the game interface, with remote button presses
- Live race data and race replay
- Veteran, support card and trainer profile pages
- System monitor for the PC that runs the game

Starting career and daily jobs from the dashboard requires both AgnesControl and MihonoTrainer.

## Installation

### Windows

Requirements:

- Umamusume: Pretty Derby (Global) on Steam
- A [Hachimi-Edge](https://github.com/kairusds/Hachimi-Edge) version that supports plugin API version 3

Steps:

1. Get `AgnesPlugin.dll` by [building it from source](#building-from-source).
2. Close the game and copy `AgnesPlugin.dll` to the game folder, next to `UmamusumePrettyDerby.exe`.
3. Open `hachimi\config.json` in the game folder and add the file name to `load_libraries`:

   ```json
   {
     "load_libraries": [
       "AgnesPlugin.dll"
     ]
   }
   ```

   Keep all other settings in the file. If `load_libraries` already lists other plugins, add this entry to the list.

4. Start the game, open the Hachimi-Edge menu and select **Agnes Plugin**.

> [!NOTE]
> Features that depend on AgnesControl or MihonoTrainer cannot be used yet, because these applications have not been published. A complete Windows installer will be released soon.

### Android

The Android version will support **Umamusume Global only**. It will be installed with a dedicated version of UmaPatcher-Edge, adapted by the me for Umamusume Global.

> [!NOTE]
> This patcher has not been published yet. It will be made available soon. Please stay tuned.

Features that depend on AgnesControl or MihonoTrainer are not part of the Android version.

## Building from source

### Requirements

| Tool | Windows build | Android build |
| --- | --- | --- |
| Windows 10 or 11 (64-bit) | Required | Required |
| [Rust](https://rustup.rs) stable, `x86_64-pc-windows-msvc` toolchain | Required | Required |
| Visual Studio Build Tools with **Desktop development with C++** | Required | Required |
| [Git](https://git-scm.com) | Required | Required |
| Rust target `aarch64-linux-android` | Not needed | Required |
| [Android NDK](https://developer.android.com/ndk/downloads) | Not needed | Required |
| Android SDK Platform-Tools (`adb`) | Not needed | Only to copy the build to a phone |

The project is developed with Rust 1.92 and Android NDK r29.

### Get the source

```powershell
git clone https://github.com/PhoDenXanhDev/AgnesPlugin.git
cd AgnesPlugin
```

### Windows

Release build:

```powershell
cargo build --release
```

Output: `target\release\AgnesPlugin.dll`

Debug build, with the developer tools:

```powershell
cargo build --release --features debug-api --target-dir target\debug
```

Output: `target\debug\release\AgnesPlugin.dll`

The debug build opens a local HTTP server on `http://127.0.0.1:2016/html` with tools for inspecting the game interface, network traffic and rendering. It accepts connections from the same PC only and has no authentication, so use it for development only. The port can be changed with `bind_port` in `Documents\AgnesPlugin\config.json`.

### Android

Install the Rust target once:

```powershell
rustup target add aarch64-linux-android
```

Then build the library:

```powershell
powershell -ExecutionPolicy Bypass -File tools\android\build.ps1
```

Output: `target\debug\aarch64-linux-android\release\libAgnesPlugin.so`

The script uses the NDK from `ANDROID_NDK_ROOT` or `ANDROID_NDK_HOME`. If neither is set, it uses the newest version in `%LOCALAPPDATA%\Android\Sdk\ndk`.

To build and copy the library to the `Download` folder of a connected phone, run `android-build.bat`. USB debugging must be enabled on the phone.

The `debug-api` feature is available on Windows only.

### Tests

```powershell
cargo test --release --features debug-api --target-dir target\debug
```

## Disclaimer

> [!WARNING]
> Use this software at your own risk.

- AgnesPlugin is an unofficial fan project. It is not affiliated with, endorsed by or supported by Cygames or any other rights holder.
- Modifying the game or automating actions may violate its terms of service and may lead to the suspension or loss of your account.
- The software is provided "as is", without warranty of any kind. The authors are not liable for any damage, data loss or account action that results from its use.
- All game names, characters and assets belong to their respective owners.

### Sharing this project

If you want to share this project with others, please do not post or link this repository on public websites, such as forums, social networks or video descriptions. This is a request to help keep the project available. It does not limit the rights granted by the license.

## Reporting issues

Game updates can break existing features. If something stops working after an update, [open an issue](https://github.com/PhoDenXanhDev/AgnesPlugin/issues) in this repository and include:

- the platform (Windows or Android) and the game version,
- the plugin version and build type, shown on the **Status** tab (Windows) or the **Home** tab (Android),
- the Hachimi-Edge version (Windows only),
- the log from Windows Logs in "Event viewer" (Windows only)
- the steps that lead to the problem, and what you expected to happen,
- the relevant part of the log. On Windows it is `hachimi\AgnesPlugin.log` in the game folder.

Before posting a log or a screenshot, remove personal information such as account IDs, trainer IDs and tokens.

## Special thanks

The projects below helped me develop the plugin and many other interesting features, thanks to these projects made this plugin possible today
- [Hachimi-Edge](https://github.com/kairusds/Hachimi-Edge)
- [UmaPatcher-Edge](https://github.com/kairusds/UmaPatcher-Edge)
- [frida-il2cpp-bridge](https://github.com/vfsfitvnm/frida-il2cpp-bridge)
- [Ghidra](https://github.com/NationalSecurityAgency/ghidra)

## License

AgnesPlugin is free software, licensed under the [GNU General Public License v3.0](LICENSE).
