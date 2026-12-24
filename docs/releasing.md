# Making a release

`.github/workflows/release.yml` builds everything on GitHub. Nothing is built or signed on your own PC.

| File | What it is |
| --- | --- |
| `OpenHarness-Setup-x64.exe` | Desktop app, installed for the current user, no administrator rights |
| `open-harness-cli-windows-x64.zip` | CLI |
| `open-harness-server-windows-x64.zip`, `open-harness-server-linux-x64.tar.gz` | [Server](server.md) with the phone client in `web/` |
| `OpenHarness-Android.apk` | Phone app. Without a release keystore it is `OpenHarness-Android-debug-signed.apk` instead |
| `SHA256SUMS.txt` | Checksums of the files above |

## Steps

1. Set the same version `X.Y.Z` in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `crates/harness-cli/Cargo.toml` and `crates/harness-server/Cargo.toml`. Update the lock files (`cargo update -p <package> --offline` in each of the three crates, or any `cargo build` there), because the workflow builds with `--locked`. Merge to `main`.
2. Try it without a release: **Actions → Release → Run workflow**. The files are at the bottom of the run, in `OpenHarness-X.Y.Z`.
3. Test them (see below).
4. Tag the commit: `git tag vX.Y.Z` and `git push origin vX.Y.Z`. A tag that does not match the version stops the workflow at once. Only numbers are allowed, so no `-rc.1`.
5. The workflow makes a **draft**. Read it, edit the notes, then press **Publish**. Until then only people with write access see it.

If the last job fails because a release for the tag exists, delete that release on GitHub and run the job again.

## Secrets

Only the Android app needs any. Without them the workflow still works.

| Repository secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | The keystore file, base64 |
| `ANDROID_KEYSTORE_PASSWORD` | Its password (also the key's: a PKCS12 keystore has one) |
| `ANDROID_KEY_ALIAS` | `openharness` in the commands below |

### Why the Android app needs your own key

Android installs an update only when it is signed with the same key as the installed app. Without a keystore each run makes a new debug key, so every APK is a stranger to the one before: people must uninstall, which signs them out, and then install again. That is good enough to test, not to hand out.

Make the key **once**, yourself. Nobody else should, and it must never be in the repository. With a JDK (17 or later):

```powershell
keytool -genkeypair -v -keystore openharness.p12 -storetype PKCS12 -alias openharness -keyalg RSA -keysize 4096 -validity 10000
```

Then put it in the repository's secrets with the GitHub CLI, which asks for the last two values without showing them:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\openharness.p12")) | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEYSTORE_PASSWORD
gh secret set ANDROID_KEY_ALIAS
```

Keep `openharness.p12` and its password in two safe places outside this repository. **If you lose the key you can never update the installed apps again**; if someone else gets it, they can make updates that phones accept. Anyone who can change workflows in this repository can use the secrets, so keep write access small.

## What is not signed

- **The Windows files have no code-signing certificate.** SmartScreen shows "Windows protected your PC"; people choose **More info → Run anyway**, and on some company PCs policy blocks them. A certificate costs money every year; it can be added later without changing how the app installs.
- **`SHA256SUMS.txt` is not signed.** It catches a broken or swapped download. It does not help if someone takes over the GitHub account, because they could replace both.

## Checking a download

Put `SHA256SUMS.txt` in the same folder.

```powershell
Get-FileHash .\OpenHarness-Setup-x64.exe -Algorithm SHA256   # compare with the line in SHA256SUMS.txt
```

```bash
sha256sum --check --ignore-missing SHA256SUMS.txt
```

With the Android build tools, `apksigner verify --print-certs OpenHarness-Android.apk` shows the signing key. It must be the same in every release.

## Testing each file by hand

The workflow itself checks that the installer installs, that the CLI starts, that the packaged server answers and serves its page, that the APK is signed and not debuggable, and that no Windows program needs the Visual C++ redistributable. The rest needs a person.

**Desktop app**, best on a PC or Windows Sandbox without the developer tools:

1. Install. There must be no administrator prompt. The app is in the Start menu and in `%LOCALAPPDATA%\Open Harness`.
2. Open it, chat with a local Ollama model, close it, open it again: the chat is still there.
3. Open **Plugins → Install base plugins**, draw a diagram, and set up the browser extension.
4. Install the next version over it: chats and settings stay.
5. Uninstall. Chats stay in `%APPDATA%\dev.lim.harness` unless "Delete the application data" is ticked.

**CLI**: unzip on a clean PC, run `open-harness --version`, then `open-harness` in a project.

**Server**: unpack, `user add NAME`, start it on loopback, open `http://127.0.0.1:8740`, join with the code, ask something. Then again with a certificate from a phone. On Linux also restart the machine and check that the chats still open.

**Android app**, on a real phone:

1. Refused addresses: `http://…`, `https://name:password@…`, something with a space.
2. A right address opens the sign-in page. Close the app from the recent apps list and open it: still signed in.
3. Attach a photo from the camera and from the library; cancel both once and try again.
4. Rotate while typing: the draft stays. The keyboard never covers the message box.
5. Tap a link in an answer: it opens in the browser, and Back returns to the app.
6. Back goes back inside the app, then leaves it.
7. Switch the phone to dark mode. The page is loaded again, so an unsent draft may be lost.
8. A server with a wrong or expired certificate shows an error and no way past it.
9. **Menu (⋮) → Change server**: the old server asks for a sign-in when you return to it.

## How the parts are built

**Desktop installer.** Tauri's NSIS installer in `currentUser` mode, in English and Vietnamese. The WebView2 bootstrapper is embedded (about 1.8 MB). Windows 11 and current Windows 10 already have WebView2, so it is normally not used. When it is missing, the bootstrapper downloads it from Microsoft. An offline copy would add about 127 MB to every download for a rare case; on a PC without internet and without WebView2, install Microsoft's Evergreen Standalone Installer first.

The bundled plugins, the browser extension, the model catalogue and the helper scripts are compiled into the program, so the installer carries no other files. Not included, as before: Ollama and its models, the name recognition (NER) model with `onnxruntime.dll`, and Python for AirLLM. People add those from the app.

> [!WARNING]
> Installing the local web search (SearXNG) does not work in an installed app yet. `src-tauri/src/searxng.rs` looks for `scripts/setup-searxng.ps1` and `.local/` in the source folder of the PC that built the app. Until that changes, use a SearXNG that is already running on `127.0.0.1:8888`, or set `LIM_SEARXNG_URL`.

**Linux server.** Built on Ubuntu 22.04, so it needs glibc 2.35 or later (Ubuntu 22.04, Debian 12, RHEL 10).

**Android app** (`android/`). A small Kotlin app around the server's own web page. It asks only for internet access, has no analytics, and its one library is `androidx.core`.

- *HTTPS only.* Plain HTTP is refused, and a certificate error always ends the connection.
- *A company's own certificate authority works* when its certificate is installed on the phone (**Settings → Security → Encryption & credentials → Install a certificate → CA certificate**; names differ by phone, and managed phones get it from the company). This also means that whoever can install a certificate on the phone can read the app's traffic. That is the company's choice to make on a work phone.
- *One server.* The page cannot leave the server's address; links a person taps open in the browser. The page has no bridge into the app and cannot read files; it only receives photos the person picks.
- *No backup.* The sign-in cookie is not copied to Google Drive or to a new phone.
- *Android 8 or later* (`minSdk 26`). `targetSdk 36` is what Google Play requires since 31 August 2026. With 37, reaching a server on the local network needs an extra permission from the person, so moving up means adding that request.
- *No Gradle wrapper.* Its jar is a binary, so the workflow installs a fixed Gradle version instead. To build at home, use Gradle 9.6 or later with JDK 17 and the Android SDK: `gradle -p android testDebugUnitTest assembleRelease`.
