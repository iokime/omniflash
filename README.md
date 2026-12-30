# OmniFlash — Portable 3-w-1 (balenaEtcher + Ventoy + Rufus)

> **Jeden lekki, przenośny plik `.exe` (~19.7 MiB, bez instalacji, 100% offline po pobraniu) łączący pełną funkcjonalność [balenaEtcher](https://etcher.balena.io/), [Ventoy](https://www.ventoy.net/) (`v1.1.19`) i [Rufus](https://rufus.ie/) dla systemu Windows 10 / 11 (x64).**

[![Release](https://img.shields.io/badge/Release-v1.0.0-2ECC84?style=flat-square)](https://github.com/iokime/omniflash/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20(x64)-0078D6?style=flat-square)](https://github.com/iokime/omniflash/releases/latest)
[![Architecture](https://img.shields.io/badge/Rust-Native%20Win32%20GUI-orange?style=flat-square)](#budowanie-ze-źródeł)
[![Dependencies](https://img.shields.io/badge/Runtime%20Deps-0%20(no%20.NET%20%2F%20WebView2)-brightgreen?style=flat-square)](#dlaczego-omniflash)
[![License](https://img.shields.io/badge/License-GPL--3.0-blue?style=flat-square)](LICENSE)
[![UI Language](https://img.shields.io/badge/UI-PL%20%7C%20EN%20Live%20Switch-2EC4EE?style=flat-square)](#english-overview)

**[⬇ Pobierz `omniflash.exe` v1.0.0 (Portable, 1 kliknięcie)](https://github.com/iokime/omniflash/releases/latest/download/omniflash.exe)** · **[Wszystkie wydania](https://github.com/iokime/omniflash/releases/latest)** · **[Przegląd funkcji](#co-zawiera-omniflash-3-w-1)** · **[Zrzuty ekranu](#zrzuty-ekranu)** · **[Tryb CLI](#tryb-wiersza-poleceń-cli)** · **[English overview](#english-overview)**

---

## Dlaczego OmniFlash?

Zamiast pobierać i utrzymywać trzy osobne programy (w tym ponad 200 MB Electrona dla balenaEtcher), **OmniFlash** pakuje wszystkie trzy silniki oraz oficjalne bootloadery open-source (Ventoy `v1.1.19`, Syslinux `6.03`, `UEFI:NTFS`, `GRUB2`, `Grub4DOS`, `FreeDOS`, `ms-sys` oraz `Fido.ps1`) do **jednego natywnego pliku `omniflash.exe` (~19.7 MiB)** w języku Rust + Win32 API:

- **Zero instalacji** — działa prosto z dysku, folderu `Downloads` lub innego pendrive'a.
- **Zero zależności zewnętrznych** — bez `.NET`, bez WebView2, bez Electrona/Chromium, bez OpenSSL (tylko systemowe biblioteki Windows).
- **100% offline po pobraniu** — wszystkie bootloadery są wbudowane w plik `.exe` (zweryfikowane sumami SHA-256 podczas kompilacji).
- **Ochrona dysków systemowych** — twarda blokada zapisu (`ensure_safe_target_disk`) automatycznie blokuje dysk z `%SystemDrive%`, `%SystemRoot%`, `C:` oraz dysk z którego uruchomiono aplikację.
- **Dwujęzyczny interfejs `PL | EN`** — przełączanie języka w locie bez restartu programu (domyślnie polski).
- **Pełne wsparcie HiDPI (Per-Monitor-V2)** — ostry tekst i skalowanie na monitorach 1080p, 1440p oraz 4K (125%–200%).

---

## Co zawiera OmniFlash (3-w-1)?

| Obszar | balenaEtcher | Ventoy | Rufus | **OmniFlash** |
|---|:---:|:---:|:---:|:---:|
| Zapis `.iso/.img/.raw/.bin` | ✅ | — | ✅ | ✅ |
| Dekompresja w locie `.gz`, `.xz`, `.lzma`, `.bz2`, `.zst`, `.zip` | ✅ | — | częściowo | ✅ |
| Flash bezpośrednio z URL (HTTP/HTTPS + Basic/Bearer Auth) | ✅ | — | — | ✅ |
| Zapis równoległy na wiele pendrive'ów (1→N) | ✅ | — | — | ✅ |
| Weryfikacja SHA-256 po zapisie (`FILE_FLAG_NO_BUFFERING`) | ✅ | — | — | ✅ |
| Klonowanie dysk→dysk oraz backup dysku do `.img` / `.img.gz` | ✅ | — | — | ✅ |
| Multi-Boot USB (instalacja `/I`, aktualizacja `/U`, bez utraty danych `/NonDest`) | — | ✅ | — | ✅ |
| `exFAT` / `NTFS` / `FAT32` / `UDF`, GPT/MBR, Secure Boot, rezerwa przestrzeni | — | ✅ | — | ✅ |
| Menedżer ISO na USB Ventoy (+ kopia z SHA-256, usuwanie, pliki `.dat` persistence) | — | częściowo | — | ✅ |
| Wbudowany konfigurator `/ventoy/ventoy.json` (`VTOY_WIN11_BYPASS_*`, `auto_install`) | — | osobny Plugson | — | ✅ + Plugson + Vlnk |
| Sprawdzanie aktualizacji Ventoy z GitHub Releases (+ SHA-256) | — | ✅ | — | ✅ |
| Instalator Windows 11/10 (`NTFS + UEFI:NTFS` lub `FAT32 + dzielenie install.wim`) | — | — | ✅ | ✅ |
| **Windows To Go** (`DISM /Apply-Image` + `BCDBoot`) | — | — | ✅ | ✅ |
| **9 opcji Windows 11/10 Bypass** (`autounattend.xml` + podgląd XML) | — | — | ✅ | ✅ |
| Linux Live ISO (`Syslinux 6.03` + partycja persistence `ext4`) | — | — | ✅ | ✅ |
| Tryb **DD Image** (surowy zapis sektor po sektorze) | ✅ | — | ✅ | ✅ |
| Formatowanie **Large FAT32 (> 32 GB do 2 TiB)** | — | — | ✅ | ✅ |
| Samodzielne bootloadery (`FreeDOS`, `Syslinux`, `GRUB2`, `Grub4DOS`, `UEFI:NTFS`, `ReactOS MBR`) | — | — | ✅ | ✅ |
| Pobieranie oficjalnego Windows 11/10 ISO (`Fido.ps1`) + katalog Linux/Rescue | — | — | ✅ | ✅ |
| Sumy kontrolne w jednym przebiegu (`MD5 + SHA-1 + SHA-256 + SHA-512`) | — | — | ✅ | ✅ |
| Test Bad Blocks + wykrywanie podróbek USB (*fake capacity wrap detector*) | — | — | ✅ | ✅ |
| Przywracanie pełnej pojemności USB 1 kliknięciem | — | — | częściowo | ✅ |

---

## Zrzuty ekranu

### 1. Zakładka Etcher (Flash z pliku / URL / równoległy / klonowanie)
![OmniFlash — Etcher](docs/screenshots/tab0_etcher_pl.png)

### 2. Zakładka Ventoy (Multi-Boot v1.1.19 + Menedżer ISO + `ventoy.json`)
![OmniFlash — Ventoy](docs/screenshots/tab1_ventoy_pl.png)

### 3. Zakładka Rufus (Bootowalny USB, ISO-9660/UDF/WIM Inspector, UEFI:NTFS, FAT32, Linux)
![OmniFlash — Rufus PL](docs/screenshots/tab2_rufus_pl.png)

### 4. Zakładka Windows 11/10 Bypass (9 opcji Rufus 2026 + podgląd `autounattend.xml`)
![OmniFlash — Windows 11 Bypass](docs/screenshots/tab3_win11_bypass_pl.png)

### 5. Zakładka Pobieranie ISO (Microsoft Fido.ps1 + katalog Linux / Rescue / UEFI Shell)
![OmniFlash — Downloader](docs/screenshots/tab4_downloader_pl.png)

### 6. Zakładka Narzędzia i Hash (MD5/SHA-1/SHA-256/SHA-512, Bad Blocks, Fake USB, Restorer)
![OmniFlash — Tools](docs/screenshots/tab5_tools_pl.png)

### Live switch `PL | EN` (przykład widoku angielskiego)
![OmniFlash — Rufus EN](docs/screenshots/tab2_rufus_en.png)

---

## Tryb wiersza poleceń (CLI)

```powershell
# Uruchomienie bez promptu UAC (tryb odczytu: analiza ISO, hashe, pobieranie, XML)
.\omniflash.exe --no-elevate

# Start w języku angielskim
.\omniflash.exe --lang en

# Weryfikacja wszystkich wbudowanych bootloaderów i ochrony dysków systemowych
.\omniflash.exe --self-test

# Inspekcja obrazu ISO (ISO-9660 / UDF / El Torito BIOS & UEFI / ISOHybrid / WIM)
.\omniflash.exe --inspect-iso C:\Sciezka\Windows11.iso

# Obliczenie MD5 / SHA-1 / SHA-256 / SHA-512 w jednym przebiegu
.\omniflash.exe --hash C:\Sciezka\obraz.iso

# Wygenerowanie domyślnego autounattend.xml (obejście TPM/SB/RAM/NRO + QoL)
.\omniflash.exe --generate-unattend .\autounattend.xml
```

---

## Budowanie ze źródeł

Wymagania: Windows 10/11 x64, Rust stable (`x86_64-pc-windows-msvc`), Windows SDK (`rc.exe`). Skrypt `build.rs` automatycznie pobiera i weryfikuje hashe SHA-256 upstreamowych bootloaderów (zapisując cache w `target/bootloader-cache/`).

```powershell
cargo test
cargo build --release
.\target\release\omniflash.exe --self-test
```

Wynikowy pojedynczy plik znajduje się w `target\release\omniflash.exe`.

---

## English Overview

**OmniFlash** combines the full feature sets of **balenaEtcher**, **Ventoy (`v1.1.19`)**, and **Rufus** into a single **~19.7 MiB portable Windows x64 executable** built in pure **Rust + native Win32** (zero `.NET`, zero Electron, zero WebView2, 100% offline-ready after downloading the single `.exe`).

- **Download:** [Latest Portable `omniflash.exe` (GitHub Releases)](https://github.com/iokime/omniflash/releases/latest/download/omniflash.exe)
- **Etcher engine:** Streaming on-the-fly decompression (`.gz`, `.xz`, `.lzma`, `.bz2`, `.zst`, `.zip`), HTTP/HTTPS flashing with optional Basic/Bearer Auth, parallel `1→N` multi-drive flashing, cache-bypassed SHA-256 readback verification, drive-to-drive cloning, and `.img`/`.img.gz` backup.
- **Ventoy engine:** Embedded official `Ventoy v1.1.19` x64 (`Ventoy2Disk VTOYCLI` `/I`, `/U`, `/NonDest`, `VentoyPlugson`, `VentoyVlnk`), ISO manager with SHA-256 copy verify, `ext4` persistence `.dat` creator, non-destructive `/ventoy/ventoy.json` studio, and SHA-256-verified online Ventoy updater.
- **Rufus engine:** ISO-9660 + UDF + El Torito + WIM inspector, Windows Standard (`NTFS + UEFI:NTFS` or `FAT32 + DISM WIM split`), **Windows To Go** (`DISM` + `BCDBoot`), Linux Live USB (`Syslinux 6.03` + `ext4` persistence partition), DD mode, **Large FAT32 (>32 GB to 2 TiB)**, standalone `FreeDOS` / `Syslinux` / `GRUB2` / `Grub4DOS` / `UEFI:NTFS` / `ReactOS MBR`, all 9 Windows 11/10 `autounattend.xml` bypass & QoL tweaks, `Fido.ps1` official Windows ISO URL resolver + curated Linux/Rescue catalog, single-pass `MD5/SHA-1/SHA-256/SHA-512` hasher, LBA-watermarked fake-USB capacity wrap detector, and 1-click full capacity restorer.
- **Safety:** Unconditionally blocks writes to `%SystemDrive%`, `%SystemRoot%`, `C:`, and the fixed drive hosting the executable.

---

## Licencja

Projekt udostępniany na licencji **[GNU GPL v3.0](LICENSE)** (zgodnej z komponentami Ventoy, Rufus, UEFI:NTFS, Syslinux, FreeDOS i Fido).
