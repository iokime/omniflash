use std::mem::zeroed;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION};

use super::disks::{from_wide_nul, to_wide};

const DISALLOWED_USERNAMES: &[&str] = &[
    "Administrator",
    "Administrateur",
    "Administrador",
    "Guest",
    "DefaultAccount",
    "WDAGUtilityAccount",
    "HelpAssistant",
    "KRBTGT",
    "Local",
    "NONE",
    "SYSTEM",
];

/// Faithful implementation of all 9 Rufus 2026 Windows 11/10 Extended Installation options.
#[derive(Debug, Clone)]
pub struct UnattendOptions {
    /// 1. Bypass TPM 2.0, Secure Boot, RAM (4GB+), CPU & Storage checks (`LabConfig`)
    pub bypass_hw_checks: bool,
    /// 2. Bypass mandatory online Microsoft Account (`BypassNRO=1`)
    pub bypass_online_account: bool,
    /// 3. Pre-create a local Administrator account (empty password, optional change at next logon)
    pub create_local_account: bool,
    pub local_username: String,
    pub force_password_change: bool,
    /// 4. Duplicate current user's regional options (keyboard, locale, timezone)
    pub duplicate_regional: bool,
    /// 5. Disable data collection / skip OOBE privacy questions (`ProtectYourPC=3`)
    pub disable_data_collection: bool,
    /// 6. Disable BitLocker automatic device encryption
    pub disable_bitlocker: bool,
    /// 7. Rufus QoL enhancements (disable Fast Startup, Copilot, Start ads, Bing search, OneDrive/Teams/Outlook, classic right-click menu)
    pub qol_enhancements: bool,
    /// 8. Set internal drives offline (`SanPolicy=4` for Windows To Go)
    pub offline_internal_drives: bool,
    /// 9. Apply `Windows UEFI CA 2023` signed bootloader policy (`SkuSiPolicy.p7b` on first logon)
    pub apply_ca2023_policy: bool,
    /// Target architecture: `"amd64"`, `"arm64"`, or `"x86"`
    pub arch: String,
}

impl Default for UnattendOptions {
    fn default() -> Self {
        Self {
            bypass_hw_checks: true,
            bypass_online_account: true,
            create_local_account: false,
            local_username: "User".to_string(),
            force_password_change: true,
            duplicate_regional: true,
            disable_data_collection: true,
            disable_bitlocker: true,
            qol_enhancements: true,
            offline_internal_drives: false,
            apply_ca2023_policy: false,
            arch: "amd64".to_string(),
        }
    }
}

pub fn sanitize_username(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Local username cannot be empty.".to_string());
    }
    if DISALLOWED_USERNAMES
        .iter()
        .any(|&bad| bad.eq_ignore_ascii_case(trimmed))
    {
        return Err(format!("'{}' is a reserved Windows account name.", trimmed));
    }
    let sanitized: String = trimmed
        .chars()
        .map(|c| {
            if "\"/\\[]:|<>+=;,?*@".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(20)
        .collect();
    Ok(sanitized)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn current_timezone_key_name() -> String {
    unsafe {
        let mut info: DYNAMIC_TIME_ZONE_INFORMATION = zeroed();
        let res = GetDynamicTimeZoneInformation(&mut info);
        if res == u32::MAX {
            return "Central European Standard Time".to_string();
        }
        let s = from_wide_nul(&info.TimeZoneKeyName);
        if s.is_empty() {
            "UTC".to_string()
        } else {
            s
        }
    }
}

fn current_input_locale() -> String {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let sub = to_wide(r"Keyboard Layout\Preload");
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
            let val_name = to_wide("1");
            let mut buf = [0u16; 64];
            let mut byte_len = (buf.len() * 2) as u32;
            let ok = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut u8,
                &mut byte_len,
            );
            RegCloseKey(hkey);
            if ok == 0 {
                let s = from_wide_nul(&buf);
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    "0415:00000415".to_string()
}

fn current_ui_locale() -> String {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    match lang_id & 0x03FF {
        0x15 => "pl-PL".to_string(),
        0x09 => "en-US".to_string(),
        0x07 => "de-DE".to_string(),
        0x0C => "fr-FR".to_string(),
        0x0A => "es-ES".to_string(),
        0x10 => "it-IT".to_string(),
        _ => "en-US".to_string(),
    }
}

/// Generate a complete, Windows Setup–compliant `autounattend.xml` string.
pub fn generate_autounattend_xml(opts: &UnattendOptions) -> Result<String, String> {
    let arch = match opts.arch.as_str() {
        "x86" | "amd64" | "arm64" => opts.arch.as_str(),
        _ => "amd64",
    };

    let mut xml = String::with_capacity(8192);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str("<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">\n");

    // 1. windowsPE pass (LabConfig hardware bypasses)
    if opts.bypass_hw_checks {
        xml.push_str("  <settings pass=\"windowsPE\">\n");
        xml.push_str(&format!(
            "    <component name=\"Microsoft-Windows-Setup\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n",
            arch
        ));
        xml.push_str("      <UserData>\n");
        xml.push_str("        <AcceptEula>true</AcceptEula>\n");
        xml.push_str("        <ProductKey>\n          <Key />\n        </ProductKey>\n");
        xml.push_str("      </UserData>\n");
        xml.push_str("      <RunSynchronous>\n");
        let keys = [
            "BypassTPMCheck",
            "BypassSecureBootCheck",
            "BypassRAMCheck",
            "BypassCPUCheck",
            "BypassStorageCheck",
        ];
        for (idx, k) in keys.iter().enumerate() {
            xml.push_str(&format!(
                "        <RunSynchronousCommand wcm:action=\"add\">\n          <Order>{}</Order>\n          <Path>reg add HKLM\\SYSTEM\\Setup\\LabConfig /v {} /t REG_DWORD /d 1 /f</Path>\n        </RunSynchronousCommand>\n",
                idx + 1,
                k
            ));
        }
        xml.push_str("      </RunSynchronous>\n");
        xml.push_str("    </component>\n");
        xml.push_str("  </settings>\n");
    }

    // 2. offlineServicing pass (SanPolicy=4 for Windows To Go)
    if opts.offline_internal_drives {
        xml.push_str("  <settings pass=\"offlineServicing\">\n");
        xml.push_str(&format!(
            "    <component name=\"Microsoft-Windows-PartitionManager\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n",
            arch
        ));
        xml.push_str("      <SanPolicy>4</SanPolicy>\n");
        xml.push_str("    </component>\n");
        xml.push_str("  </settings>\n");
    }

    // 3. specialize pass (BypassNRO + remove OneDrive/Outlook/Teams)
    let mut spec_cmds: Vec<String> = Vec::new();
    if opts.bypass_online_account {
        spec_cmds.push(
            r#"reg add "HKLM\Software\Microsoft\Windows\CurrentVersion\OOBE" /v BypassNRO /t REG_DWORD /d 1 /f"#.to_string(),
        );
    }
    if opts.qol_enhancements {
        spec_cmds.push(
            r#"reg add "HKLM\Software\Policies\Microsoft\Windows\OneDrive" /v DisableFileSyncNGSC /t REG_DWORD /d 1 /f"#.to_string(),
        );
        spec_cmds.push(
            r#"PowerShell -NonInteractive -WindowStyle Hidden -Command "Remove-Item -Path $env:SystemRoot\System32\OneDriveSetup.exe -Force -ErrorAction SilentlyContinue""#.to_string(),
        );
        spec_cmds.push(
            r#"PowerShell -NonInteractive -WindowStyle Hidden -Command "Get-AppxProvisionedPackage -Online | Where-Object {$_.PackageName -like '*Outlook*' -or $_.PackageName -like '*Teams*'} | Remove-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue""#.to_string(),
        );
    }
    if !spec_cmds.is_empty() {
        xml.push_str("  <settings pass=\"specialize\">\n");
        xml.push_str(&format!(
            "    <component name=\"Microsoft-Windows-Deployment\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n",
            arch
        ));
        xml.push_str("      <RunSynchronous>\n");
        for (i, c) in spec_cmds.iter().enumerate() {
            xml.push_str(&format!(
                "        <RunSynchronousCommand wcm:action=\"add\">\n          <Order>{}</Order>\n          <Path>{}</Path>\n        </RunSynchronousCommand>\n",
                i + 1,
                xml_escape(c)
            ));
        }
        xml.push_str("      </RunSynchronous>\n");
        xml.push_str("    </component>\n");
        xml.push_str("  </settings>\n");
    }

    // 4. oobeSystem pass
    let need_oobe = opts.disable_data_collection
        || opts.create_local_account
        || opts.duplicate_regional
        || opts.disable_bitlocker
        || opts.qol_enhancements
        || opts.apply_ca2023_policy;

    if need_oobe {
        xml.push_str("  <settings pass=\"oobeSystem\">\n");
        xml.push_str(&format!(
            "    <component name=\"Microsoft-Windows-Shell-Setup\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n",
            arch
        ));

        if opts.disable_data_collection || opts.bypass_online_account {
            xml.push_str("      <OOBE>\n");
            if opts.disable_data_collection {
                xml.push_str("        <HideEULAPage>true</HideEULAPage>\n");
                xml.push_str("        <ProtectYourPC>3</ProtectYourPC>\n");
            }
            if opts.bypass_online_account {
                xml.push_str("        <HideOnlineAccountScreens>true</HideOnlineAccountScreens>\n");
                xml.push_str("        <HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>\n");
            }
            xml.push_str("      </OOBE>\n");
        }

        if opts.duplicate_regional {
            let tz = current_timezone_key_name();
            xml.push_str(&format!("      <TimeZone>{}</TimeZone>\n", xml_escape(&tz)));
        }

        let mut first_logon: Vec<String> = Vec::new();
        if opts.create_local_account {
            let safe_name = sanitize_username(&opts.local_username)?;
            let esc_name = xml_escape(&safe_name);
            xml.push_str("      <UserAccounts>\n        <LocalAccounts>\n          <LocalAccount wcm:action=\"add\">\n");
            xml.push_str(&format!("            <Name>{}</Name>\n", esc_name));
            xml.push_str(&format!("            <DisplayName>{}</DisplayName>\n", esc_name));
            xml.push_str("            <Group>Administrators;Power Users</Group>\n");
            // Rufus/Microsoft convention: Base64 UTF-16LE "Password" creates empty-password logon
            xml.push_str("            <Password>\n              <Value>UABhAHMAcwB3AG8AcgBkAA==</Value>\n              <PlainText>false</PlainText>\n            </Password>\n");
            xml.push_str("          </LocalAccount>\n        </LocalAccounts>\n      </UserAccounts>\n");
            if opts.force_password_change {
                first_logon.push(format!(r#"net user "{}" /logonpasswordchg:yes"#, safe_name));
            }
            first_logon.push("net accounts /maxpwage:unlimited".to_string());
        }

        if opts.apply_ca2023_policy {
            first_logon.push(
                r#"cmd /c mountvol S: /S && copy %WINDIR%\system32\SecureBootUpdates\SkuSiPolicy.p7b S:\EFI\Microsoft\Boot && mountvol S: /D"#.to_string(),
            );
        }

        if opts.qol_enhancements {
            first_logon.push(r#"reg add "HKLM\System\CurrentControlSet\Control\Session Manager\Power" /v HiberbootEnabled /t REG_DWORD /d 0 /f"#.to_string());
            first_logon.push(r#"reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced" /v ShowCopilotButton /t REG_DWORD /d 0 /f"#.to_string());
            first_logon.push(r#"reg add "HKLM\Software\Policies\Microsoft\Windows\WindowsCopilot" /v TurnOffWindowsCopilot /t REG_DWORD /d 1 /f"#.to_string());
            first_logon.push(r#"reg add "HKCU\Software\Microsoft\Windows\CurrentVersion\Search" /v BingSearchEnabled /t REG_DWORD /d 0 /f"#.to_string());
            first_logon.push(r#"reg add "HKLM\Software\Policies\Microsoft\Windows\CloudContent" /v DisableWindowsConsumerFeatures /t REG_DWORD /d 1 /f"#.to_string());
            first_logon.push(r#"reg add "HKLM\Software\Policies\Microsoft\Dsh" /v AllowNewsAndInterests /t REG_DWORD /d 0 /f"#.to_string());
            first_logon.push(r#"reg add "HKLM\Software\Policies\Microsoft\Edge" /v HideFirstRunExperience /t REG_DWORD /d 1 /f"#.to_string());
            first_logon.push(r#"reg add "HKCU\Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32" /ve /t REG_SZ /d "" /f"#.to_string());
        }

        if !first_logon.is_empty() {
            xml.push_str("      <FirstLogonCommands>\n");
            for (i, cmd) in first_logon.iter().enumerate() {
                xml.push_str(&format!(
                    "        <SynchronousCommand wcm:action=\"add\">\n          <Order>{}</Order>\n          <CommandLine>{}</CommandLine>\n        </SynchronousCommand>\n",
                    i + 1,
                    xml_escape(cmd)
                ));
            }
            xml.push_str("      </FirstLogonCommands>\n");
        }
        xml.push_str("    </component>\n");

        if opts.duplicate_regional {
            let input_loc = current_input_locale();
            let ui_loc = current_ui_locale();
            xml.push_str(&format!(
                "    <component name=\"Microsoft-Windows-International-Core\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n",
                arch
            ));
            xml.push_str(&format!("      <InputLocale>{}</InputLocale>\n", xml_escape(&input_loc)));
            xml.push_str(&format!("      <SystemLocale>{}</SystemLocale>\n", ui_loc));
            xml.push_str(&format!("      <UserLocale>{}</UserLocale>\n", ui_loc));
            xml.push_str(&format!("      <UILanguage>{}</UILanguage>\n", ui_loc));
            xml.push_str("    </component>\n");
        }

        if opts.disable_bitlocker {
            xml.push_str(&format!(
                "    <component name=\"Microsoft-Windows-SecureStartup-FilterDriver\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n      <PreventDeviceEncryption>true</PreventDeviceEncryption>\n    </component>\n",
                arch
            ));
            xml.push_str(&format!(
                "    <component name=\"Microsoft-Windows-EnhancedStorage-Adm\" processorArchitecture=\"{}\" language=\"neutral\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" publicKeyToken=\"31bf3856ad364e35\" versionScope=\"nonSxS\">\n      <TCGSecurityActivationDisabled>1</TCGSecurityActivationDisabled>\n    </component>\n",
                arch
            ));
        }

        xml.push_str("  </settings>\n");
    }

    xml.push_str("</unattend>\n");
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win11_unattend_xml_contains_all_selected_passes() {
        let mut opts = UnattendOptions::default();
        opts.create_local_account = true;
        opts.local_username = "Tomek".to_string();
        opts.offline_internal_drives = true;
        opts.apply_ca2023_policy = true;

        let xml = generate_autounattend_xml(&opts).expect("generate xml");
        assert!(xml.contains("BypassTPMCheck"));
        assert!(xml.contains("BypassSecureBootCheck"));
        assert!(xml.contains("BypassRAMCheck"));
        assert!(xml.contains("BypassNRO"));
        assert!(xml.contains("<Name>Tomek</Name>"));
        assert!(xml.contains("<ProtectYourPC>3</ProtectYourPC>"));
        assert!(xml.contains("<PreventDeviceEncryption>true</PreventDeviceEncryption>"));
        assert!(xml.contains("<SanPolicy>4</SanPolicy>"));
        assert!(xml.contains("SkuSiPolicy.p7b"));
        assert!(xml.contains("86ca1aa0-34aa-4e8b-a509-50c905bae2a2"));
        assert!(sanitize_username("Administrator").is_err());
    }
}
