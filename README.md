# T2Drive

T2Drive shows your private Telegram storage as a normal Windows drive. Copy a file to `T:` and it is
uploaded to a private channel in your own account. Open it, and it is read back from there.

It is a Tauri v2 app with a Rust core and a React window. Windows 10 and 11, 64-bit.

## Set up

1. Download the installer from [Releases](https://github.com/porhong/T2Drive/releases) and run it.
   Windows asks for permission to add WinFsp, the driver that makes drive letters possible.
2. Create a free API key at https://my.telegram.org/apps and paste it into T2Drive.
3. Scan the QR code with Telegram on your phone, or sign in with your phone number.

T2Drive is in beta, and its installer is not signed. If Windows says that it protected your PC, check
that the file comes from the page above, then choose "More info" and "Run anyway".

The drive is mounted as `T:`. Closing the window keeps it mounted; quit from the tray icon.

## Good to know

- **You choose which channels are on the drive.** The Channels page lists your private channels.
  Channels you leave out stay in Telegram, and come back the way you left them.
- **Organize in File Explorer.** Make folders inside folders and drag channel folders into them. A
  channel folder stays connected to its channel wherever it is.
- **Deleting is permanent.** There is no recycle bin: deleting a file you copied to the drive also
  deletes it from Telegram. Files you posted in Telegram yourself only leave the drive.
- **Do not keep your only copy here.** Telegram does not promise to store files forever, and it can
  limit or close accounts. Its terms apply to what you store.
- **Keep the T2Drive channel.** It holds the list of your files. Do not rename it or delete its
  messages.
- **Encryption is optional** and protects the contents of files, not their names. A forgotten
  encryption password cannot be recovered.
- **Settings can clean up after T2Drive.** "Clear log" empties the log. "Clear all app data" signs
  out and removes everything T2Drive keeps on this computer. Neither deletes files from Telegram.
- By default, files go straight to Telegram. Programs that edit files in place need "Use this
  computer's disk while uploading" in Settings.
- Do not change the same file on two computers at once. The latest change wins.
- T2Drive's channels use their own format. Drives made with Tele2Drive cannot be opened.

## Develop

You need Node 22 or later, Rust (stable, MSVC) and the Microsoft C++ Build Tools with a Windows SDK.
AnantUI comes from GitHub Packages, which asks for a GitHub token with `read:packages`:
`npm login --scope=@anantbot-com --registry=https://npm.pkg.github.com`.

```sh
npm install
npm run fetch:binaries   # rclone and WinFsp, checked against pinned SHA-256 hashes
npm run app              # run the app
npm run dev              # only the window, with sample data, at http://localhost:5173
npm test                 # every test, including one with the real rclone
npm run lint
npm run licenses         # after changing dependencies
npm run installer        # target/release/bundle/nsis
```

Tests use an in-memory Telegram, so they need no account.

## How it works

```
Explorer -> drive letter (WinFsp + rclone) -> WebDAV on 127.0.0.1 -> index, encryption -> Telegram
```

| Where | What |
| --- | --- |
| `crates/core` | All logic, without Tauri. Telegram sits behind the `Remote` trait. |
| `src-tauri` | The app: commands, tray, installer. |
| `src` | The window. |

- The local server listens only on this computer, on a random port, and refuses requests without a
  random token that is passed to rclone out of sight of the process list.
- The sign-in, API key and encryption key are stored encrypted for the current Windows user (DPAPI).
- The index records when each entry changed, so copies from several computers merge without losing
  additions. It is always merged before it is uploaded.
- With encryption on, every part of a file has its own key (HKDF-SHA256) and is sealed with
  AES-256-GCM in 64 KiB blocks. The password protects the master key with Argon2id.
- The window can only call the commands listed in `src-tauri/capabilities/main.json`.

## Credits

The idea comes from [Tele2Drive](https://github.com/dimzfrantic/Tele2Drive), which is based on
Xerife TeleDisco by Xerife Tech. T2Drive is a separate implementation and shares no code with them.

T2Drive includes WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
(https://github.com/winfsp/winfsp), and rclone. See [THIRD-PARTY.md](THIRD-PARTY.md).

## Licence

Copyright (C) 2026 porhong. T2Drive is free software under the
[GNU General Public License, version 3](LICENSE). It comes without any warranty.

T2Drive is not made by or connected with Telegram.
