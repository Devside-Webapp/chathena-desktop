# chAthena desktop

The chAthena app for macOS and Windows: one window on
[app.chathena.com](https://app.chathena.com), built with Tauri 2. Nothing of
the site is bundled; every feature ships with the site.

The shell only does what a webview cannot:

- Google, GitHub and Apple sign in through the system browser, which hands a
  one-time code back on `127.0.0.1` (RFC 8252 loopback with a proof key).
- Links to other sites, and links asking for a new window, open in the system
  browser; the site's own pages stay in the window.
- Files the site offers are saved to the Downloads folder.
- A newer signed release is offered in a native dialog, read from this
  repository's latest release (`src-tauri/src/update.rs`).

## Download

- macOS: [chAthena.dmg](https://github.com/Devside-Webapp/chathena-desktop/releases/latest/download/chAthena.dmg)
- Windows: [chAthena-setup.exe](https://github.com/Devside-Webapp/chathena-desktop/releases/latest/download/chAthena-setup.exe)

## Development

```sh
npm ci
npm run tauri dev
```

A debug build shows `CHATHENA_DESKTOP_URL` when set (a local server, for
instance) and checks for updates only at `CHATHENA_DESKTOP_UPDATE_URL`.

## Release

Bump `version` in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and
`package.json`, then push a `v<version>` tag. `.github/workflows/release.yml`
builds both apps, signs and notarises the macOS one, signs the Windows
installers through Azure Artifact Signing, and publishes the release with the
updater's `latest.json`. A tag holding `-rc` is published as
a prerelease, which installed apps never take.
