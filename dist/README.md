`mirage.sha256` is the SHA-256 of the exact `mirage.exe` that ships with Sivix OS.
`apps/sivix-shell/build.rs` bakes it into the binary and, when `dist/mirage.exe` is
present, embeds that file in `SivixOS.exe`. Setup unpacks it to
`%LOCALAPPDATA%\SivixOS\mirage\mirage.exe` and Sivix OS refuses to launch any other file.
Mirage is the only taskbar. Update both files whenever you ship a new Mirage:

    copy mirage.exe dist\mirage.exe
    (Get-FileHash mirage.exe -Algorithm SHA256).Hash.ToLower() > dist\mirage.sha256

Current value: the Mirage 0.1.5 release build (mirage_6.exe, 16,425,984 bytes).
`dist/mirage.exe` is not in the source zip (16 MB): copy it in before building.

`dist/SivixFiles.exe` is the same idea for the Sivix Files app: build `-p sivix-files`, copy
the result here, then build `-p sivix-shell` so it is embedded (it is not in the source zip).

`dist/SivixSettings.exe` likewise: build `-p sivix-settings`, copy the result here, then build
`-p sivix-shell` (it is not in the source zip).
