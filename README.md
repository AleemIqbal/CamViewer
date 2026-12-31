<p align="center"><img src="assets/icon192.png" width="120" alt="CamViewer app icon"></p>

<h1 align="center">CamViewer - V380 Alternative</h1>
<p align="center">V380 &amp; ONVIF camera viewer for Windows and Android</p>
<p align="center"><img src="https://img.shields.io/badge/Windows-Android-E7AD55" alt="Windows and Android"> <img src="https://img.shields.io/badge/V380-ONVIF-292929" alt="V380 and ONVIF"></p>

## Features

Local viewing · People and animal labels · Parking protection · Camera health · PC pairing · SD card and V380 cloud playback · Camera grid

## Screenshots

**Live view**

![CamViewer live view on Windows](assets/camviewer-live.png)

**Playback**

![CamViewer playback on Windows](assets/camviewer-playback.png)

**Camera health with simulated streams**

![CamViewer showing live bitrate, recording status and camera uptime](assets/camviewer-health.png)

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

Grid (`ui/grid.js`, `/api/grid`) shows all cameras at once in one connection: saved cameras with their small picture (`ch00_1`), and V380 cameras that are not matched with a saved one. Choose **Edit layout** to drag cameras or resize them from a corner. Layouts are saved separately for narrow and wide screens. With the keyboard, use arrows to reorder tiles and Shift + arrows to resize them.

### Direct Google Drive backup

Open **Settings → Cloud backup** to connect a Google account without a Drive sync app, choose events, set an upload schedule and monitor the queue. **Playback → Drive** lets you search, play and download video backups. Automatic backup is opt-in. Sign in with your Google account. If you build CamViewer yourself, register its Google OAuth clients first. Follow the [setup and backup guide](GOOGLE-DRIVE.md).

![Direct backup settings with simulated readings](assets/cloud-backup.png)

Use `cargo test --lib drive::` for the local server and queue tests. Run `DRIVE_TEST=1 node test_features.cjs` with the integration setup below to check the sign-in screen, settings, upload controls and cloud playback using local fixtures.

### Save a recording with the folder picker

Select a video in **Playback** and choose **Google Drive** beside **Download**. On smaller windows look for the cloud with an up arrow. The app copies the selected MP4 and leaves the original in place, even if **Auto-next** starts another clip.

![Google Drive beside Download in the playback controls](assets/playback-drive.png)

- On Windows, install and sign in to Google Drive for desktop. Click **Choose folder** and select a folder under **Google Drive → My Drive**. Choosing an ordinary folder saves a local copy only.
- On Android, install Google Drive and sign in. Tap **Choose location**, open the file picker's location menu, select your Drive account and folder, then tap **Save**.

Wait for the copy to finish. Check Google Drive for upload progress and available space. Drive handles sign-in and syncing. CamViewer exports one selected recording at a time and never needs your Google password.

### Playback sound

Open **Playback** and select a recording. Use the speaker button next to the playback volume slider to mute or restore sound. Drag the slider from 0% to 100%, or focus it and use the arrow keys. The app remembers the level and mute setting for this player, including when **Auto-next** starts another clip. This works with audio tracks in device, Home PC, SD card and cloud recordings. Playback volume leaves the saved files, live audio and camera speaker unchanged.

![Playback volume and speaker control beside the playback speed selector](assets/playback-audio.png)

With the integration test tools below installed, run `PLAYBACK_AUDIO_TEST=1 node test_features.cjs` to check the player with a generated audio track and simulated recording sources.

### Recording location and custom sirens

CamViewer remembers **Local volume** on this device across camera switches and app restarts, including 0% for mute. It starts at 65% on a new installation. This slider controls **Listen** and **Local test**. To change the camera speaker itself, open **Settings → Sound → Speaker volume** on a supported camera.

In **Settings → Recording → Change folder**, Windows users can browse to an existing folder or enter its full path. On Android choose an available app storage volume and optionally enter a subfolder name. Check the destination and free space, then select **Save location**. CamViewer tests write access before switching. It creates a dedicated **CamViewer Recordings** folder for manual recordings, motion clips from all cameras, thumbnails, event details and local copies saved from the camera. On Android these files are in app storage and may be removed when uninstalling. The camera's own SD recording settings are separate.

A recording in progress finishes in its original folder. Older folders remain in Playback when connected, including when you select **Use default**. If you have enabled **Share PC recordings**, paired devices can see clips from those folders too. No existing videos are moved. The automatic 5 GB motion clip limit applies within each folder. Keep at least 1 GB free for new motion clips. If the recording drive is missing, reconnect it or select a different location.

Open **Settings → Siren** for the current camera. **Camera default** uses its built-in siren. Use the play icons to preview the five tones, the Urdu warning or your saved recordings on this device. Select a sound by its name. The highlighted selection applies to the next manual Siren or automatic person alarm on this camera. Selecting a sound does not arm an alarm or change the camera's separate motion alarm.

**Urdu · موٹر سائیکلیں اور گاڑیاں** is an 8.48-second spoken warning for parked vehicles. It works offline on Windows and Android. The message repeats with a half-second pause.

> خبردار! ہوشیار! یہاں کھڑی موٹر سائیکلیں اور گاڑیاں کیمرے کی نگرانی میں ہیں۔

Use **Record voice**, allow microphone access, record 0.5 to 15 seconds, then press **Stop recording**. Preview, name and save the recording. Select it from the list to use it. Saved voice recordings stay in the local app's sirens folder and are available to other cameras on this device. Switch any camera using a recording to a different siren before deleting it.

Custom alarms repeat over the Speak channel. A compatible two-way camera and a running CamViewer connection are required. The live Siren button still stops a manual alarm, which otherwise ends after 30 seconds. The automatic person alarm follows person detection until you stop it or the person leaves view.

### Automatic picture-in-picture

On Windows, **Settings → App** has two switches: **Picture-in-picture when minimized** and **Picture-in-picture when covered**, for when another app covers CamViewer. Use either or both. On Android, there is one: **Automatic picture-in-picture**. All are off by default. If you turned on the single Windows switch of an earlier version, both start on.

With **Picture-in-picture when covered** on, leave **Live** open and bring another app over the viewer. The camera glides into its saved position and size over 220 ms while the new app keeps focus. Turning off animation effects in Windows skips the glide. A window beside CamViewer or on another monitor won't trigger it, nor will Windows' own pop-ups such as Start, hidden icons or quick settings. With the other switch, minimizing CamViewer opens the small window. To return, click **Full app**, double-click the picture, or press **Esc** with the small window focused.

On Android, allow picture-in-picture for CamViewer in system settings, then switch apps or go Home from **Live**. CamViewer gives Android the location of the video to start the transition. Use the phone's expand control to return.

Automatic picture-in-picture pauses during instant replay, on other pages and while a dialog is open. You can still start the small window manually with the automatic setting off.

Run `cargo test --bin CamViewer` on Windows to check overlap, timing, focus and window size. With the browser tools below installed, `node test_pip.cjs` checks both platform bridges and the setting with simulated native callbacks. The loopback test in `test_features.cjs` checks that resizing preserves live playback.

### Camera health

Open **Health** and choose a camera. The dashboard refreshes every two seconds and leaves idle cameras disconnected. The score starts at 100 and falls when the app detects problems. Open **Diagnostics** for likely causes and checks to try. The camera list below includes **Needs attention** and an arrow to open Live. A stall means no new video frame has arrived for at least five seconds.

![Camera health dashboard with simulated readings](assets/advanced-health.png)

Compare the three frame rates under **History**. Low incoming FPS can point to camera settings, poor lighting or a weak connection. If incoming FPS stays steady while displayed FPS falls, check decoder and graphics load. If recording FPS falls, check the recording drive. Recording gaps count interruptions during recording, including write failures. The time between separate motion clips is expected.

Choose **1h**, **24h**, **7d** or **30d** to see readings grouped by minute, 15 minutes, hour or six hours respectively. Choose a metric and tap or point to a time on the chart, or focus the chart and use the left and right arrows. CamViewer samples active streams every five seconds and keeps up to 30 days of local summaries in `camera-health`. History starts when monitoring begins. Uptime measures the percentage of observed samples with live video. Idle cameras and time with the app closed contribute no samples.

Some readings need an active feature. Leave **Live** visible for a few seconds to measure displayed FPS, skipped frames and video delay. Delay estimates the player's buffered video. Recording FPS counts frames successfully written during a recording. AI time appears after a detection run. On RTSP streams, latency includes the camera's response time and packet loss estimates missing video sequence numbers after network recovery. A dash means no measurement is available. Storage remaining projects continuous video at the combined current bitrate, reserving 1 GB and excluding audio and file overhead.

**Image health** learns a small 40 × 28 grayscale reference locally after four suitable samples. It checks for persistent blur or a dirty lens, movement, obstruction, darkness, a frozen picture, glare and unusual changes. A still scene or changing light can trigger a warning. Inspect **Live** before acting. If you intentionally re-aimed the camera, check the parking box in **Live → AI** and use **Health → Update reference → Save current view**. A detected shift in the background pauses parking verification to reduce false departure alarms. Check the box and saved parked view again before relying on alerts.

The combined bandwidth graph shows video data received each second over the last minute. Per-camera bitrate averages up to five recent seconds. **24-hour estimate** projects the combined live video rate over a day. For example, a steady 2 Mbps stream uses about 21.6 GB per day. The estimate does not start a recording. The app currently saves manual recordings and event clips on the PC. A camera's SD card settings are separate.

### Labels, heatmap and parking

On Windows open **Live → AI**. On Android open **Live → Controls → AI**. Choose **Person & animal labels** to identify moving subjects on the live video. This does not enable recording, change snapshots or sound the siren. **Highlight people** controls the person boxes separately.

Turn on **Activity heatmap**, then leave the live picture open while someone moves in view. Cooler colors mark fewer detections, warmer colors mark more. The heatmap is relative to the busiest area in the current session. It is hidden in instant replay. Use **Clear heatmap** to start over. Switching cameras also clears it.

1. Choose **Motorcycle & car theft detection** on a fixed camera. Turn off patrol and automatic camera movement. Drag the box or its corners around one parking space in the unzoomed preview. Keyboard users can move the box with arrows and resize it with Shift plus arrows.
2. Let the app confirm a stationary car or motorcycle. If a cover hides the vehicle, choose **Save parked view** with the vehicle in place. This stores a 16 × 12 brightness pattern for that zone in the local settings and compares future views with it. Moving the box, turning off protection or selecting **Use vehicle detection** clears the reference.
3. Wait for **Armed**. Set **Missing for (seconds)** between 3 and 20. When the vehicle leaves its position or the saved view changes for that long, the app saves a protected clip under **Events → Possible theft**. Up to 20 MB of compressed video is buffered per armed camera to help capture the departure. Review and unprotect old clips to reclaim space. The detector can rearm once a parked vehicle or the saved view is confirmed again.
4. Turn on **Background alerts** for notifications on the device doing the monitoring. Select **Monitor this camera** for continued monitoring while viewing other cameras on Local Network or PC Pair. Keep CamViewer running. Changing streams or reconnecting requires a fresh confirmation. A blocked view, lighting changes and legitimate departures can trigger alerts. A missed detection or a gap in coverage can hide a departure. The rule cannot establish theft or identify the owner. It does not activate the siren.

Run `node test_diagnostics.cjs` to check the dashboard with sample history across six screen sizes. Use `HEALTH_TEST=1 node test_features.cjs` in the integration setup below to check frame rates, connection recovery, obstruction, labels, heatmap controls and a simulated change to a saved parking view. The test checks the protected event and decodes its video with FFmpeg.

### AI, recording and playback

Open **Live → Controls → AI** on a phone, or the **AI** tab next to View on a PC. Camera-specific rules run locally. Drag either endpoint of the tripwire, then choose both directions or the side marked + or −. Loitering times a continuously tracked person in view. A possible abandoned object is a stationary change near a place someone just left. Use a fixed viewpoint and check the clip, as a change in scenery can also trigger this rule. Vehicle and animal labels come from the quick detector. Auto-zoom crops the displayed video only. The activity heatmap accumulates moving people during the current session and resets on camera changes.

Each enabled recording rule can save a clip even if general motion recording is off. Turn on **Monitor this camera** on each saved camera that should keep detecting people and recording rule events when another view is selected. This uses Local Network or PC Pair. The extra streams prefer the smaller picture. Each additional camera uses CPU, memory and network bandwidth. General motion recording, the automatic siren and highlighting apply to the selected camera.

**Settings → App** has three opt-in controls.

- **Record camera audio** includes the camera microphone in manual and motion recordings. AAC is kept as received. Decoded PCM, G.711 and ADPCM are stored as mono FLAC in the MP4. Player support varies. Listen is independent and temporarily muted during Speak and instant replay.
- **Background alerts** reports new events. On Windows, keep CamViewer running in the tray. On Android, allow notifications and leave the monitoring service running. Stop it from its notification. Start it again after a force-stop or restart. Picture previews are suppressed with app lock. Alerts are generated on the device doing the monitoring.
- **Share PC recordings** lets all paired devices read the PC’s local recordings. Enable it on the Windows host, then open **Playback → Home PC** on the paired device. Both installations need the updated app. Removing a paired device revokes its connection.

**Settings → Recording → Quality** controls the camera’s SD recording resolution. The modes are SD, HD and Full HD. The app checks the saved value after a change. Camera support varies.

**Replay** rewinds the current live stream up to 60 seconds as video accumulates. Switching cameras, reconnecting or entering Grid resets the buffer. **Playback** has a per-camera timeline for the selected source. Zoom from a day down to 15 minutes, click a recording to seek, and enable Auto-next to skip gaps. Protect excludes a local clip from automatic cleanup. Event search filters by camera, event, day, time, peak person count, duration and protection status. Older clips have no AI metadata. Keep each recording’s adjacent metadata and protection files with the MP4 when moving the library.

The optional integration test uses three simulated cameras. Install test tools with `npm install --prefix target/browser playwright-core @ffmpeg-installer/win32-x64 @ffprobe-installer/win32-x64`, build `cargo build --release --example serve` in the build environment below, then run `node test_features.cjs` and `SOUND=pcm node test_features.cjs` in Git Bash. Run `PREFERENCES_TEST=1 node test_features.cjs` to test saving sounds from a simulated microphone, changing folders while recording and playing clips from both locations. The test writes temporary media and screenshots under `target/browser`.

To test person detection, run `CAMVIEWER_PERSON_CLIP="path/to/clip.mp4" node test_features.cjs` with a local video that starts on an empty scene and shows a person walking into view within 35 seconds. A loopback camera replays the clip. The test checks the live highlight, automatic siren request, heatmap, playable person recording and thumbnail. It leaves the camera address empty so no physical siren can sound. This mode removes its temporary media on exit.

People only (`src/person.rs`, Settings, App) saves a motion clip only when a person moves in the picture. A small model built into the app looks at the part of the picture that changed, and a bigger one has to agree before anyone counts as a person. CamViewer also learns the usual scene: what was there all along, such as a covered motorcycle in the wind, is not a person, and neither is a shadow or a light that falls on it. Inference runs on this device. It is off by default and kept as `motion_people` in `config.json`.

The same check has two more uses in Settings, App, both off by default. Highlight people (`person_highlight`) draws a box around each person in the live picture; recordings keep the plain picture. Siren while a person is in view (`person_siren`) sounds the camera's own siren over V380's local service or V380 route, and switches it off about three seconds after the person has gone, when it is stopped by hand, or when CamViewer closes. A person has to move to be noticed, and is let go after a minute without any movement. Stopped by hand, the siren stays quiet until nobody has been in view for ten seconds.

The Windows app stays next to the clock after its window closes, and starts with Windows (`--background`, `src/startup.rs`). Both can be turned off in Settings, App, and are kept as `keep_running` and `start_with_windows` in `config.json`. The Android app lock (`MainActivity.java`) lets the phone check the fingerprint, face or screen lock; CamViewer stores no PIN.

For checks, debug builds act as if the camera is on another network with `CAMVIEWER_AWAY=1`, or `CAMVIEWER_AWAY=relay` to allow only a relay. `CAMVIEWER_V380=<port>` sends the V380 route to pretend servers on this device; the `serve_real` test in `src/cloud.rs` runs them in front of a real camera. The `real_route` test runs the route against V380's real servers with the saved sign-in.

Build from this folder in Git Bash:

- Tests: `source tools/env.sh && cargo test --lib && node test_audio.cjs`
- Windows: `source tools/env.sh && cargo build --release` gives `target/release/CamViewer.exe`
- Android: `bash build-android.sh` gives `target/apk/CamViewer.apk`

Local builds need Rust (GNU toolchain), the Android tools in `~/android-sdk`, and a JDK. The Android build was tested on JDK 25 with Android SDK 36. The first run downloads and verifies Gradle 9.1.0 under `target` and resolves Google Play services for authorization. Keep the APK signing key to install updates and retain the registered Android OAuth fingerprint.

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

CamViewer is licensed under the MIT License; see LICENSE. Third-party dependencies and the bundled Microsoft WebView2Loader.dll are subject to their own licenses, and so are the YOLOX models in `assets/` (Apache License 2.0, see `assets/people.txt`).
