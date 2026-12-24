# Phone client

A web app served by Open Harness Server at `/`. It can be added to the home screen and works on tablets and computers too. It talks to `/api` as described in [server.md](server.md).

## Use

1. Open the server's address on the phone and choose **I have a join code**. Enter the code from the administrator and pick a password. The app then shows the user name for later sign-ins and says where chats are kept.
2. To install: iPhone, Safari → Share → **Add to Home Screen**; Android, Chrome → menu → **Install app**. On iPhone the installed app keeps its own sign-in, so sign in once more there.
3. **Account** lists signed-in devices, creates keys for the desktop app and CLI, changes the password, deletes all chats and signs out.

Installing and working offline need HTTPS (or `localhost`).

## What it does

- An answer runs on the server. The phone may sleep or lose its network; the app asks for the events after the last one it saw and goes on.
- Web search is off for each opened chat. When on, the line under the message box says that the search words leave the company network.
- Photos are shrunk to at most 1600 px and written again as JPEG on the phone, which drops place, time and camera data. The button appears only for models that read images.
- Images in answers are never loaded, raw HTML is dropped and only `http(s)` links work.
- On the device: language, theme, whether the notice was read, and unsent text with its writer's name. Signing out removes the last two. No chat, title or key is stored. The service worker keeps the app's own files only and never handles `/api` or `/v1`.

## What the server must do for it

- Serve the contents of `dist-mobile/` as the `web` folder, `index.html` at `/`. Screens are after `#`, so no other path has to answer with the page.
- `Cache-Control: no-cache` for everything outside `/assets/`; files in `/assets/` have their hash in the name and may be cached for good.
- Types: `text/javascript` for `.js`, `application/manifest+json` for `.webmanifest`, `font/woff2` for `.woff2`.
- This policy is enough: `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`.
- Event streams must not be buffered or compressed by a proxy in front of the server.

## Develop

```
npm run dev:mobile      # http://127.0.0.1:1430 with a scripted server; see mobile/dev-server.mjs for its sign-in and commands
npm run test:mobile     # event parser, reconnecting, languages
npm run build:mobile    # writes dist-mobile/
node mobile/check-browser.mjs BROWSER.exe OUTPUT_FOLDER   # whole app in a hidden Edge or Chrome, with screenshots
node mobile/make-icons.mjs BROWSER.exe                    # only when docs/images/logo.svg changes
```

Colours and fonts come from `src/tokens.css`. Texts are in `mobile/src/strings.ts`.

## Limits

- Checked in Edge with a phone-sized screen, not yet on a real iPhone or Android phone: on-screen keyboard, camera, HEIC photos, installing and waking from sleep need a hand check.
- After a chat is opened again, sent photos show only as a number, because the server does not give them back.
