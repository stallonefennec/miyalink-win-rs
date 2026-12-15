#[derive(Debug, Clone, Default)]
pub struct SysProxySnapshot {
    pub enable: u32,
    pub server: Option<String>,
    pub override_list: Option<String>,
}

#[derive(Debug, Default)]
pub struct SysProxyManager {
    snapshot: Option<SysProxySnapshot>,
    active: bool,
}

impl SysProxyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn enable(&mut self, host: &str, port: u16) -> Result<(), String> {
        #[cfg(windows)]
        {
            use winreg::enums::*;
            use winreg::RegKey;

            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let subkey = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
            let (key, _) = hkcu
                .create_subkey(subkey)
                .map_err(|e| format!("打开注册表失败: {}", e))?;

            if self.snapshot.is_none() {
                let orig_enable: u32 = key.get_value("ProxyEnable").unwrap_or(0);
                let orig_server: Option<String> = key.get_value("ProxyServer").ok();
                let orig_override: Option<String> = key.get_value("ProxyOverride").ok();
                self.snapshot = Some(SysProxySnapshot {
                    enable: orig_enable,
                    server: orig_server,
                    override_list: orig_override,
                });
            }

            let addr = format!("{}:{}", host, port);
            let bypass = "localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;192.168.*;<local>";
            key.set_value("ProxyEnable", &1u32)
                .map_err(|e| format!("写入 ProxyEnable 失败: {}", e))?;
            key.set_value("ProxyServer", &addr)
                .map_err(|e| format!("写入 ProxyServer 失败: {}", e))?;
            key.set_value("ProxyOverride", &bypass)
                .map_err(|e| format!("写入 ProxyOverride 失败: {}", e))?;

            notify_wininet_refresh();
            self.active = true;
            Ok(())
        }

        #[cfg(not(windows))]
        {
            let _ = (host, port);
            self.active = true;
            Ok(())
        }
    }

    pub fn restore(&mut self) -> Result<(), String> {
        if !self.active && self.snapshot.is_none() {
            return Ok(());
        }

        #[cfg(windows)]
        {
            use winreg::enums::*;
            use winreg::RegKey;

            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let subkey = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
            if let Ok((key, _)) = hkcu.create_subkey(subkey) {
                if let Some(snap) = self.snapshot.take() {
                    let _ = key.set_value("ProxyEnable", &snap.enable);
                    match snap.server {
                        Some(s) => {
                            let _ = key.set_value("ProxyServer", &s);
                        }
                        None => {
                            let _ = key.delete_value("ProxyServer");
                        }
                    }
                    match snap.override_list {
                        Some(o) => {
                            let _ = key.set_value("ProxyOverride", &o);
                        }
                        None => {
                            let _ = key.delete_value("ProxyOverride");
                        }
                    }
                } else {
                    let _ = key.set_value("ProxyEnable", &0u32);
                }
                notify_wininet_refresh();
            }
            self.active = false;
            Ok(())
        }

        #[cfg(not(windows))]
        {
            self.snapshot = None;
            self.active = false;
            Ok(())
        }
    }
}

#[cfg(windows)]
fn notify_wininet_refresh() {
    use windows_sys::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    unsafe {
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null(),
            0,
        );
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null(),
            0,
        );
    }
}
