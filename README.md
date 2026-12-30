# OmniFlash

Program przenośny dla Windows 10/11 (x64) łączący **balenaEtcher**, **Ventoy (`v1.1.19`)** i **Rufus** w jednym pliku wykonywalnym (`omniflash.exe`, ~19.8 MiB, bez instalacji, bez `.NET`, bez Electrona/WebView2).

[![Release](https://img.shields.io/badge/Release-v1.3.3-059669?style=flat-square)](https://github.com/iokime/omniflash/releases/latest)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0284C7?style=flat-square)](https://github.com/iokime/omniflash/releases/latest)
[![License](https://img.shields.io/badge/License-GPL--3.0-4F46E5?style=flat-square)](LICENSE)

**[Pobierz omniflash.exe v1.3.3](https://github.com/iokime/omniflash/releases/latest/download/omniflash.exe)** · **[Wydania](https://github.com/iokime/omniflash/releases/latest)** · **[Funkcje](#funkcje)** · **[Zrzuty ekranu](#zrzuty-ekranu)** · **[CLI](#cli)**

---

## Funkcje

Interfejs jest podzielony na 6 zakładek prowadzących krok po kroku (`PL | EN` na żywo, skalowanie HiDPI Per-Monitor-V2):

1. **Obraz → USB (balenaEtcher)**
   - Zapis plików `.iso`, `.img`, `.raw`, `.bin` oraz archiwów `.gz`, `.xz`, `.lzma`, `.bz2`, `.zst`, `.zip` (dekompresja strumieniowa w locie).
   - Zapis bezpośrednio z adresu HTTP/HTTPS (opcjonalne logowanie Basic Auth / Bearer).
   - Zapis równoległy na wszystkie podłączone nośniki USB oraz weryfikacja SHA-256 po zapisie (`FILE_FLAG_NO_BUFFERING`).
   - Klonowanie dysk→dysk oraz kopia zapasowa nośnika do `.img` / `.img.gz`.
2. **Multi-Boot (Ventoy `v1.1.19`)**
   - Instalacja, aktualizacja bez usuwania ISO (`/U`) i instalacja bez formatowania (`/NonDest`), `exFAT`/`NTFS`/`FAT32`/`UDF`, GPT/MBR, Secure Boot, rezerwa przestrzeni, własna etykieta.
   - Menedżer obrazów na pendrive'ie (kopiowanie z weryfikacją SHA-256, usuwanie, tworzenie plików `.dat` `ext4` — `512 MB`–`4 GB`, `persistence` lub `casper-rw`).
   - Konfigurator `/ventoy/ventoy.json` (zachowuje nieznane klucze), podpinanie `autounattend.xml`, uruchamianie `VentoyPlugson` i `VentoyVlnk`, aktualizacja Ventoy z GitHuba (+ SHA-256).
3. **Instalator OS (Rufus)**
   - Analiza ISO-9660 / UDF / El Torito (BIOS & UEFI) / ISOHybrid / WIM.
   - Instalator Windows (`NTFS + UEFI:NTFS` lub `FAT32` z dzieleniem `install.wim >4 GB` przez DISM).
   - Windows To Go (`DISM /Apply-Image` + `BCDBoot`), Linux Live ISO (`Syslinux 6.03` + partycja `ext4`), tryb DD, Large FAT32 (>32 GB do 2 TiB).
   - Samodzielne bootloadery: `FreeDOS`, `Syslinux 6.03`, `GRUB2`, `Grub4DOS`, `UEFI:NTFS`, `ReactOS MBR`.
4. **Windows 11/10 (`autounattend.xml`)**
   - 9 opcji konfiguracji: obejście TPM/SB/RAM/CPU/Storage, obejście konta Microsoft (`BypassNRO`), lokalne konto Administratora, kopiowanie ustawień regionalnych, wyłączenie telemetrii i BitLockera, wyłączenie Copilot/Fast Startup/OneDrive/Teams + klasyczne menu, `SanPolicy=4`, polityka `UEFI CA 2023`.
   - Podgląd XML na żywo, zapis na dysk, kopiowanie do schowka lub wgranie wprost na wybrany pendrive USB.
5. **Pobierz ISO**
   - Wbudowany `Fido.ps1` (oficjalne linki Windows 11/10 oraz UEFI Shell 2.2).
   - Katalog oficjalnych obrazów Linux/Rescue/Boot z dynamicznym rozwiązywaniem najnowszych wersji i sum SHA-256 z `SHA256SUMS` (Ubuntu 24.04 LTS Desktop/Server, Debian Live GNOME/Cinnamon, Linux Mint, Arch Linux, SystemRescue, GParted Live, Clonezilla Live, UEFI Shell).
   - Pobieranie lokalnie lub prosto na USB Ventoy z automatycznym ładowaniem do zakładek 1, 3 i 6 oraz ochroną przed stronami HTML zamiast pliku ISO.
6. **Diagnostyka** (3 podwidoki w jednej zakładce)
   - **S.M.A.R.T. i Info o Dysku** (klasa CrystalDiskInfo): odczyt NVMe Identify + Log `02h`, ATA SMART (`SMART_RCV_DRIVE_DATA` / `PredictFailure`), temperatura, zdrowie `%`, TBW, suma odczytów, czas pracy, włączenia, błędy nośnika, czujniki i tabela wszystkich atrybutów.
   - **Benchmark Prędkości (I/O)** (klasa CrystalDiskMark 8): prawdziwe asynchroniczne Overlapped Direct I/O (`FILE_FLAG_NO_BUFFERING` + Windows IOCP), profile `Default`, `NVMe Peak`, `Real World` oraz `Custom (Blok/Q/T)`, rozmiar pliku `64 MiB–8 GiB`, cykle `1–9`, czas `1–10 s`, dane `Losowe / Zero`, tryb `R+W / Mix 70/30 / Read / Write`, wyniki `MB/s`, `MiB/s`, `IOPS`, `Avg µs`, `P99 µs`, wykres porównawczy na osi nieliniowej z zaznaczonymi maksimami **HDD (200 MB/s)**, **SATA SSD (560 MB/s)**, **NVMe 3.0 (3500 MB/s)** i **NVMe 4.0/5.0 (7400/14500 MB/s)** oraz temperaturą dysku przed/po teście.
   - **Sumy Hash i Test Nośnika**: kalkulator `MD5`, `SHA-1`, `SHA-256`, `SHA-512` z porównywaniem na żywo, skan odczytu, test błędów/podróbek USB i przywracanie pełnej pojemności.

**Bezpieczeństwo:** program blokuje zapis na dyski systemowe (`%SystemDrive%`, `%SystemRoot%`, `C:` oraz dysk z którego go uruchomiono). Wszystkie operacje destrukcyjne wymagają potwierdzenia z nazwą i pojemnością nośnika.

---

## Zrzuty ekranu

| Zakładka | Podgląd |
|---|---|
| `1. Obraz → USB` | ![Obraz na USB](docs/screenshots/tab0_etcher_pl.png) |
| `2. Multi-Boot (Ventoy)` | ![Multi-Boot](docs/screenshots/tab1_ventoy_pl.png) |
| `3. Instalator OS (PL)` | ![Instalator OS PL](docs/screenshots/tab2_rufus_pl.png) |
| `3. OS Installer (EN)` | ![OS Installer EN](docs/screenshots/tab2_rufus_en.png) |
| `4. Windows 11/10` | ![Windows 11/10](docs/screenshots/tab3_win11_bypass_pl.png) |
| `5. Pobierz ISO` | ![Pobierz ISO](docs/screenshots/tab4_downloader_pl.png) |
| `6. Diagnostyka — S.M.A.R.T.` | ![Diagnostyka SMART](docs/screenshots/tab5_smart_pl.png) |
| `6. Diagnostyka — Benchmark` | ![Diagnostyka Benchmark](docs/screenshots/tab5_diskmark_pl.png) |
| `6. Diagnostyka — Hash i USB` | ![Diagnostyka Hash](docs/screenshots/tab5_tools_pl.png) |

---

## CLI

```powershell
.\omniflash.exe --no-elevate                  # start bez UAC (tryb odczytu)
.\omniflash.exe --lang en                     # start po angielsku
.\omniflash.exe --self-test                   # weryfikacja wbudowanych bootloaderów
.\omniflash.exe --test-ui                     # testy E2E interfejsu (10/10)
.\omniflash.exe --disk-info [nr_dysku]        # raport S.M.A.R.T. / NVMe dysków
.\omniflash.exe --benchmark E:\ --size-mb 256 # benchmark Direct I/O + IOCP
.\omniflash.exe --inspect-iso Windows11.iso   # analiza obrazu ISO/WIM
.\omniflash.exe --hash obraz.iso              # MD5, SHA-1, SHA-256, SHA-512
.\omniflash.exe --generate-unattend out.xml   # generowanie autounattend.xml
```

---

## Kompilacja

Wymagania: Windows 10/11 x64, Rust stable (`x86_64-pc-windows-msvc`), Windows SDK (`rc.exe`). Skrypt `build.rs` pobiera i weryfikuje SHA-256 komponentów upstream (`target/bootloader-cache/`).

```powershell
cargo test
cargo build --release
.\target\release\omniflash.exe --self-test
.\target\release\omniflash.exe --no-elevate --test-ui
```

---

## Licencja

[GNU GPL v3.0](LICENSE)
