<p align="center"><img src="assets/icon192.png" width="120" alt="CamViewer app icon"></p>

<h1 align="center">CamViewer - V380 Alternative</h1>
<p align="center">V380 &amp; ONVIF camera viewer for Windows and Android</p>
<p align="center"><img src="https://img.shields.io/badge/Windows-Android-E7AD55" alt="Windows and Android"> <img src="https://img.shields.io/badge/V380-ONVIF-292929" alt="V380 and ONVIF"></p>

## Features

Local viewing · People detection · PC pairing · SD card and V380 cloud playback · Camera grid

## Screenshots

**Live view**

![CamViewer live view on Windows](assets/camviewer-live.png)

**Playback**

![CamViewer playback on Windows](assets/camviewer-playback.png)

## How it works


CamViewer is a Windows and Android camera viewer for V380 and ONVIF cameras. It supports local viewing, PC pairing, cloud playback and a camera grid.

One engine (`src/`) and interface (`ui/`) for both apps. It talks only to the camera on your own network, unless you set up one of the two routes in PC Pair and V380 Servers.

The Server button next to the camera name picks the route: Local Network (the default: this network first, then the routes you allowed), PC Pair (only through the home PC) or V380 Servers (only through V380, with the camera list of the V380 account). It is saved as `server` in `config.json`.

The home PC route (`src/link.rs`) lets a paired phone or laptop reach the saved cameras through the Windows app at home. Devices pair once with a code, find each other by public key through the servers of the open-source iroh project (n0.computer), and encrypt everything end to end. If no direct path works, an iroh relay passes the encrypted data on. No V380 server is involved. The pairing is kept in `link.json`, which holds this device's private key: do not share it.

The V380 route (`src/cloud.rs`) is off until you sign in to V380 in the app. With Local Network picked it is used only when the camera answers neither on this network nor through the home PC, and CamViewer leaves it again once either one works. V380's servers then see when you connect and to which camera. The password goes to V380 over HTTPS. If you tick Remember, the email and password are kept in `v380.json`, encrypted (`src/vault.rs`) for your Windows account (DPAPI) or with a key in the phone's key store, and CamViewer signs in again by itself, at most once in five minutes, when V380 ends the session. V380 offers no HTTPS for the key exchange and call steps, so the access token can be read on the network in use. Video, sound and commands are encrypted with a key agreed with the camera, but the camera's public key comes from V380's list, so V380 has to be trusted for that. The token and camera list are kept in `v380.json`: do not share it. Old-platform cameras take another way, described below; the newest (`pver` 5) may refuse this route. Pan and tilt, settings, Speak and Alarm use V380's own commands on this route; the Home button and other ONVIF controls do not work on it, and the picture is the small one because the relays are slow. CamViewer renews the camera's public key when the camera has changed it. The phone widget does not use this route.

Cloud videos (`src/replay.rs`, Playback, V380 cloud) lists and plays what the cameras saved on V380's cloud. V380 serves these over plain HTTP, so the access token and the videos can be read on the way. The last 40 watched are kept in `cloud-videos/`; Save to this device copies one into `recordings/`.

Memory card (`src/card.rs`, Playback, SD card) lists and plays what the camera in view recorded on its own card, at home or through V380. It only reads. Long recordings are shown in parts of five minutes; the last 10 watched are kept in `card-videos/`. It needs V380's current service on the camera (port 8089), so the first V380 cameras are left out.

Finding cameras (`src/scan.rs`) asks over ONVIF and V380's own search call, and looks at ports 8089, 554, 8899 and 8800 on each private /24 network this device is on. When a camera's RTSP service is off, the picture and sound come over V380's local service on port 8089 (`v380::beside`), with the LAN password. Cameras that only offer port 8800 (V380's first protocol) are listed as older cameras and need their V380 number, username and password in Connection.

V380's servers reach every camera of platform type 2 and up. Its own app does the same for `pver` below 5, and uses it as the second choice from 5 on, where a message service comes first. A key missing from the camera list is asked for with `renew-public-key`.

Older cameras (`src/old.rs`, platform type 0 and 1) speak V380's earlier protocols. Away from home, `dispa1.av380.net:8000` names relays, CamViewer signs in to the camera there (port 8089, else 8800) and asks the same relay for the video, always on port 8800. If the relay gives none, it looks for the camera on this network. At home the camera itself answers on port 8800. When none of those relays has the camera, CamViewer asks the server V380's list names for the camera's region (`sub_server`), then V380's other lookup, then looks for the camera on this network. The login comes from V380's list, including cameras other people share with the account (`data_share`). If the camera's V380 number, username and password are entered in Settings, Connection, those are tried first. V380's camera list includes each older camera's username and password: CamViewer keeps them in `v380.json`, encrypted like the V380 login, and never shows them. They get video, sound (PCM and ADPCM) and pan and tilt; settings, Speak and Alarm are not available. V380 protects these cameras poorly: the password crosses the internet wrapped with a key that travels next to it, and the video is unencrypted on early firmware and readable by V380's relays on all of it. The dispatch and relay sign-in were checked against V380's servers with an unused camera number, the rest against pretend cameras (`cargo test --lib old::`). One real older camera, with H.265 video, has been seen working through the V380 server setting.

V380's own routes play H.264 and H.265 (`src/mp4.rs`) without re-encoding; over RTSP only H.264 works. H.265 needs a device that can decode it: on Windows that takes "HEVC Video Extensions" from the Microsoft Store, on Android a phone whose WebView supports it.

Grid (`ui/grid.js`, `/api/grid`) shows all cameras at once in one connection: saved cameras with their small picture (`ch00_1`), and V380 cameras that are not matched with a saved one. Only the camera in view records motion clips.

People only (`src/person.rs`, Settings, App) saves a motion clip only when a person moves in the picture. A small model built into the app looks at the part of the picture that changed, on this device; no picture is sent anywhere. It is off by default and kept as `motion_people` in `config.json`.

The same check has two more uses in Settings, App, both off by default. Highlight people (`person_highlight`) draws a box around each person in the live picture; recordings keep the plain picture. Siren while a person is in view (`person_siren`) sounds the camera's own siren over V380's local service or V380 route, and switches it off about three seconds after the person has gone, when it is stopped by hand, or when CamViewer closes. A person has to move to be noticed, and is let go after a minute without any movement. Stopped by hand, the siren stays quiet until nobody has been in view for ten seconds.

The Windows app stays next to the clock after its window closes, and starts with Windows (`--background`, `src/startup.rs`). Both can be turned off in Settings, App, and are kept as `keep_running` and `start_with_windows` in `config.json`. The Android app lock (`MainActivity.java`) lets the phone check the fingerprint, face or screen lock; CamViewer stores no PIN.

For checks, debug builds act as if the camera is on another network with `CAMVIEWER_AWAY=1`, or `CAMVIEWER_AWAY=relay` to allow only a relay. `CAMVIEWER_V380=<port>` sends the V380 route to pretend servers on this device; the `serve_real` test in `src/cloud.rs` runs them in front of a real camera. The `real_route` test runs the route against V380's real servers with the saved sign-in.

Build from this folder in Git Bash:

- Tests: `source tools/env.sh && cargo test --lib && node test_audio.cjs`
- Windows: `source tools/env.sh && cargo build --release` gives `target/release/CamViewer.exe`
- Android: `bash build-android.sh` gives `target/apk/CamViewer.apk`

Local builds need Rust (GNU toolchain), the Android tools in `~/android-sdk`, and a JDK.

Keep `android/signing.keystore` and `android/signing.pass` private and backed up. Phones accept an update only when it is signed with the same key.

## Signed Windows releases

Local Cargo builds are unsigned. To publish a new Windows version, configure these settings once.

1. Create a [Microsoft Artifact Signing](https://github.com/Azure/artifact-signing-action) account and a **Public Trust** certificate profile after identity validation. The verified publisher name will be public on the executable.
2. Create the GitHub Actions environment `windows-release`. Restrict deployments to the `main` branch and configure a required reviewer where available.
3. Configure an Azure app registration with a GitHub Actions federated credential for this repository and environment. Use issuer `https://token.actions.githubusercontent.com`, audience `api://AzureADTokenExchange` and subject `repo:AleemIqbal/CamViewer:environment:windows-release` (adjust for forks). Grant its service principal **Artifact Signing Certificate Profile Signer** on the profile.
4. In that GitHub environment, add secrets `AZURE_CLIENT_ID`, `AZURE_TENANT_ID` and `AZURE_SUBSCRIPTION_ID`. Set variables `SIGNING_ENDPOINT` (regional service URL), `SIGNING_ACCOUNT` (account name), `SIGNING_PROFILE` (profile name) and `SIGNING_PUBLISHER` (certificate subject common name). No signing key or Azure password goes in Git.

Keep the versions in `Cargo.toml`, `Cargo.lock` and `assets/app.rc` aligned. From GitHub Actions, run **Publish signed Windows release** on `main` for a new version. The workflow creates a new tag such as `v1.6.0` and publishes `CamViewer.exe` and `SHA256SUMS.txt` together after signature, timestamp and publisher checks. It skips existing tags and leaves previous releases unchanged.

To check a download, save both assets from the same release in one folder and open PowerShell there.

```powershell
$sig = Get-AuthenticodeSignature .\CamViewer.exe
if ($sig.Status -ne 'Valid') { throw 'Invalid signature' }
$sig.SignerCertificate.Subject
$hash = (Get-FileHash .\CamViewer.exe -Algorithm SHA256).Hash
if ((Get-Content .\SHA256SUMS.txt -Raw).Trim() -ne "$hash  CamViewer.exe") { throw 'Checksum mismatch' }
```

Confirm the displayed publisher matches the one you expect before running the app.

## License

CamViewer is licensed under the MIT License; see LICENSE. Third-party dependencies and the bundled Microsoft WebView2Loader.dll are subject to their own licenses, and so is the YOLOX model in `assets/people.onnx` (Apache License 2.0, see `assets/people.txt`).
