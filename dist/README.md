`mirage.sha256` is the SHA-256 of the exact `mirage.exe` that ships with Sivix OS.
`apps/sivix-shell/build.rs` bakes it into the binary and, when `dist/mirage.exe` is
present, embeds that file in `SivixOS.exe`. Setup unpacks it to
`%LOCALAPPDATA%\SivixOS\mirage\mirage.exe` and Sivix OS refuses to launch any other file.
Mirage is the only taskbar. Update both files whenever you ship a new Mirage:

    copy mirage.exe dist\mirage.exe
    (Get-FileHash mirage.exe -Algorithm SHA256).Hash.ToLower() > dist\mirage.sha256

Current value: the Mirage 0.1.8 release build (16366080 bytes).
`dist/mirage.exe` is not in the source zip (16 MB): copy it in before building.

`SivixFiles.exe`, `SivixStorage.exe` and `SivixSettings.exe` are built elsewhere. Copy them here before
building `-p sivix-shell`; each must match its `.sha256` file, so update both when you ship a new one.
The Settings that ships is newer than `apps/sivix-settings` in this repository. It was built as 0.3.6; the version in
the file was changed to 1.0.0, because it compares that with the latest release to decide whether there is an update.
