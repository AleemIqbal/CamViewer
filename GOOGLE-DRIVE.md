# Google Drive backup in CamViewer

CamViewer can upload recordings and stream them back without the Google Drive app. Automatic backup and cloud cleanup are off until you choose them. Sign in separately on each device that will upload or play videos.

## Connect

Open **Settings → Cloud backup**, choose **Connect Google Drive** and pick your Google account. Windows opens your usual browser. Android asks through Google Play services. You need no Google Cloud project or JSON file with a build that includes CamViewer's own sign-in.

An account connected earlier with your own JSON file keeps using that Google Cloud project, because Google shows an app only the files made through the same project. To move to CamViewer's own sign-in, choose **Disconnect** and connect again. Backups made through the other project stay in Drive but no longer appear under **Playback → Drive**. CamViewer warns you before you disconnect such an account, because it cannot go back to that project afterwards.

## Setup for people who build CamViewer

1. Open [Google Cloud](https://console.cloud.google.com/), select or create a project and [enable the Google Drive API](https://console.cloud.google.com/apis/library/drive.googleapis.com).
2. In [Google Auth Platform](https://console.cloud.google.com/auth/overview), configure the app name, support address and audience. Add your Google account as a test user if the app is in testing. Under **Data Access**, select the Google Drive scope `https://www.googleapis.com/auth/drive.file`. Google can require a fresh sign-in while the project is in testing.
3. Create the [OAuth clients](https://console.cloud.google.com/auth/clients) for the devices you plan to use. Use **the same Google Cloud project** and Google account to access backups across devices.

**Windows** — Choose **Desktop app**. Give the build its client ID and client secret through two environment variables. In Git Bash, this asks for them without saving them in the shell history:

```bash
read -rp "Client ID: " CAMVIEWER_GOOGLE_CLIENT_ID
read -rsp "Client secret: " CAMVIEWER_GOOGLE_CLIENT_SECRET
export CAMVIEWER_GOOGLE_CLIENT_ID CAMVIEWER_GOOGLE_CLIENT_SECRET
source tools/env.sh && cargo build --release
```

Set both or neither. The build stops if only one is set or the ID is malformed. Keep the values out of Git. They end up inside `CamViewer.exe`, where anyone can read them. Google expects this of [Desktop app clients](https://developers.google.com/identity/protocols/oauth2/native-app) and does not treat that secret as confidential. PKCE and a one-time state value protect each sign-in. Never put a Web application client secret or a service account key here.

A build without these values still works: **Settings → Cloud backup** then asks for a Desktop app JSON file from your own project. CamViewer ignores endpoint addresses in the JSON and contacts Google's fixed sign-in and Drive endpoints. Do not share that file or paste it into chat.

**Android** — Choose **Android** in Google Cloud. Register the package `com.camviewer.app` and the SHA-1 signing fingerprint. The APK needs no client ID, secret or JSON file: Google recognizes it by package and fingerprint. For the supplied 1.9.8 APK, the fingerprint is `31:69:5D:DA:CE:00:26:25:A4:CF:FE:8A:74:4E:CE:42:0F:9E:BF:69`. A build signed with another key has its own fingerprint, shown in **Settings → Cloud backup** after a failed sign-in. On the phone, tap **Connect Google Drive** and choose the account through Google Play services.

## Choose what to back up

- **One clip** — Open **Playback → Device**, select a video and choose **Google Drive → Back up to** followed by your account. For Home PC, SD card or V380 cloud videos, save a device copy first.
- **New clips** — Enable **Automatic backup**, choose categories and press **Save settings**. A match in any selected category qualifies. Turning on **All motion clips** includes motion events without a person or other object. Select only **People** to limit uploads to clips tagged Person. **Possible theft** uses the parking rule for both motorcycles and cars. To capture those clips, set up parking protection in **Live → AI** first.
- **Previous recordings** — Save the category settings and choose **Back up existing clips**. Confirm the account before queuing matching videos. If you enable protected video backups, newly protecting an older recording can also queue it.
- **Snapshots** — Enable this option before taking a snapshot. Photos are available from the CamViewer folder in Drive. Playback lists videos only.
- **Playback → Drive** — Refresh the list, filter by date or event, play, seek or download backed-up videos. Drive files exported using the older folder picker are separate from this library.

The app sends complete files after recording finishes. It checks for finished videos about every 20 seconds and organizes them under **CamViewer / camera / year / month / day / category**. It cannot create a continuous recording or a tamper video by itself. The app needs to have captured a clip first. Make sure the original disk remains available until upload verification finishes. Normal local recording cleanup still applies.

## Bandwidth and background operation

Choose the upload window using local hours. For example, 22 to 6 runs overnight. Identical times allow the whole day. Enter a speed cap in KiB/s or 0 for unlimited. Adaptive mode reduces uploads to at most 64 KiB/s during low live frame rates and some stream interruptions. Limits are averaged over upload blocks, so short bursts can occur. On Android, turn on **Only upload over Wi-Fi** to avoid cellular backups.

Keep CamViewer running in the Windows system tray. On Android keep it open or run background monitoring. Phone battery settings can interrupt background work. A stopped app or a powered-off device resumes the saved queue on the next start. Alerts marked Possible theft are prioritized, followed by protected and manually requested videos. Failed transfers retry automatically. Pause suspends new upload blocks. A block already in flight may finish. A verified upload has the same file length and checksum as the source recording.

## Storage and privacy

**Keep videos** defaults to **Forever**. A shorter duration moves expired, verified video backups from this installation to Drive trash. Protected backups and possible theft events are excluded. The optional video limit stops uploads when the allowance is reached. Trash can still count toward Google storage. Local originals remain subject to CamViewer's normal local recording rules.

CamViewer saves its queue and authorization in `google-drive.bin`, encrypted by Windows for the current user or by Android Keystore. The app requests access to the files it creates or you explicitly authorize. Temporary snapshot copies are removed after verification or when cleared from the queue. **Disconnect** forgets the local sign-in and queue and keeps existing Google Drive files. To also revoke the authorization, use [Google account connections](https://myaccount.google.com/connections).

## Troubleshooting

If sign-in fails in your own build, check the client type, account, project, access scope, Drive API and Android fingerprint. If the Drive list looks empty, check that the devices use the same account and project and that you used direct backup. If a clip remains pending, check the schedule, Wi-Fi setting, available storage and recording drive, then use **Retry failed**.

Google documents [Drive file access](https://developers.google.com/workspace/drive/api/guides/api-specific-auth), [desktop authorization](https://developers.google.com/identity/protocols/oauth2/native-app), [Android authorization](https://developer.android.com/identity/authorization) and [resumable transfers](https://developers.google.com/workspace/drive/api/guides/manage-uploads).
