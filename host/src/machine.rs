use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE,
};
use windows::Win32::Networking::WinSock::{GetHostNameW, WSADATA, WSAStartup};
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::core::HSTRING;

const FALLBACK_HOST_NAME: &str = "Sunshine";
const SERVE_MUTEX_PREFIX: &str = r"Local\meta-deck-host-serve-";
const SERVE_MUTEX_HEX_LEN: usize = 16;

pub fn serve_mutex_name(state_dir: &std::path::Path) -> String {
    let canonical = std::fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
    let key = canonical.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(key.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{SERVE_MUTEX_PREFIX}{}", &hex[..SERVE_MUTEX_HEX_LEN])
}

pub fn init_winsock() -> Result<()> {
    let mut data = WSADATA::default();
    let status = unsafe { WSAStartup(0x0202, &mut data) };
    if status != 0 {
        bail!("WSAStartup failed: {status}");
    }
    Ok(())
}

pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Err(e) = unsafe { CloseHandle(self.0) } {
            tracing::warn!("CloseHandle(instance mutex) failed: {e}");
        }
    }
}

pub fn single_instance(name: &str) -> Result<InstanceGuard> {
    let handle = unsafe { CreateMutexW(None, true, &HSTRING::from(name)) }
        .with_context(|| format!("CreateMutexW({name})"))?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let guard = InstanceGuard(handle);
        drop(guard);
        bail!("another meta-deck-host serve is already running ({name})");
    }
    Ok(InstanceGuard(handle))
}

pub fn instance_running(name: &str) -> bool {
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(name)) } {
        Ok(handle) => {
            drop(InstanceGuard(handle));
            true
        }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

pub fn host_name() -> String {
    let mut buffer = [0u16; 256];
    let status = unsafe { GetHostNameW(&mut buffer) };
    if status != 0 {
        tracing::error!("GetHostNameW() failed: {status}");
        return FALLBACK_HOST_NAME.to_owned();
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub fn mdns_instance_name(host_name: &str) -> String {
    let mut name = String::new();
    for c in host_name.chars().take(63) {
        if c == ' ' {
            name.push('-');
        } else if c.is_ascii_alphanumeric() || c == '-' {
            name.push(c);
        } else {
            break;
        }
    }
    if name.is_empty() {
        FALLBACK_HOST_NAME.to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdns_instance_name_follows_sunshine() {
        assert_eq!(mdns_instance_name("example-host"), "example-host");
        assert_eq!(mdns_instance_name("my pc"), "my-pc");
        assert_eq!(mdns_instance_name("host.local"), "host");
        assert_eq!(mdns_instance_name("_x"), "Sunshine");
        assert_eq!(mdns_instance_name(&"a".repeat(70)).len(), 63);
    }

    #[test]
    fn second_instance_is_refused() {
        let name = format!(r"Local\meta-deck-host-test-{}", std::process::id());
        assert!(!instance_running(&name));
        let first = single_instance(&name).expect("first instance");
        assert!(instance_running(&name));
        assert!(single_instance(&name).is_err());
        drop(first);
        assert!(!instance_running(&name));
        single_instance(&name).expect("free again");
    }

    #[test]
    fn serve_mutex_is_per_state_dir() {
        let first = tempfile::tempdir().expect("tempdir");
        let second = tempfile::tempdir().expect("tempdir");
        let name = serve_mutex_name(first.path());
        assert!(name.starts_with(r"Local\meta-deck-host-serve-"));
        assert_eq!(name.len(), SERVE_MUTEX_PREFIX.len() + SERVE_MUTEX_HEX_LEN);
        assert_eq!(name, serve_mutex_name(first.path()));
        let upper = std::path::PathBuf::from(first.path().to_string_lossy().to_uppercase());
        assert_eq!(name, serve_mutex_name(&upper));
        assert_ne!(name, serve_mutex_name(second.path()));
    }

    #[test]
    fn the_host_name_is_readable() {
        init_winsock().expect("winsock");
        assert!(!host_name().is_empty());
    }
}
