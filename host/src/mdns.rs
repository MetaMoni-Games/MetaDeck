use std::ffi::c_void;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Result, bail};
use windows::Win32::Foundation::DNS_REQUEST_PENDING;
use windows::Win32::NetworkManagement::Dns::{
    DNS_QUERY_REQUEST_VERSION1, DNS_SERVICE_INSTANCE, DNS_SERVICE_REGISTER_REQUEST,
    DnsServiceDeRegister, DnsServiceFreeInstance, DnsServiceRegister,
};
use windows::core::PWSTR;

use crate::machine;

pub const SERVICE_TYPE: &str = "_nvstream._tcp";
pub const SERVICE_DOMAIN: &str = "local";
const REGISTER_WAIT: Duration = Duration::from_secs(30);

pub struct Registration {
    instance: *mut DNS_SERVICE_INSTANCE,
}

unsafe impl Send for Registration {}

type Completion = mpsc::Sender<(u32, usize)>;

unsafe extern "system" fn register_cb(
    status: u32,
    context: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    if status != 0 {
        tracing::warn!("register_cb() failed: {status}");
    }
    let sender = unsafe { &*context.cast::<Completion>() };
    let _ = sender.send((status, instance as usize));
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn register(host_name: &str, http_port: u16) -> Result<Registration> {
    let mut name = wide(&format!(
        "{}.{SERVICE_TYPE}.{SERVICE_DOMAIN}",
        machine::mdns_instance_name(host_name)
    ));
    let mut host = wide(&format!("{host_name}.local"));
    let mut keys = [PWSTR::null()];
    let mut values = [PWSTR::null()];
    let mut instance = DNS_SERVICE_INSTANCE {
        pszInstanceName: PWSTR(name.as_mut_ptr()),
        pszHostName: PWSTR(host.as_mut_ptr()),
        wPort: http_port,
        dwPropertyCount: 1,
        keys: keys.as_mut_ptr(),
        values: values.as_mut_ptr(),
        ..Default::default()
    };
    let (sender, receiver) = mpsc::channel();
    let request = request(&sender, &mut instance);
    let status = unsafe { DnsServiceRegister(&request, None) };
    if status != DNS_REQUEST_PENDING as u32 {
        bail!("DnsServiceRegister() failed: {status}");
    }
    let (_, registered) = receiver.recv_timeout(REGISTER_WAIT)?;
    if registered == 0 {
        bail!("Unable to register Sunshine mDNS service");
    }
    tracing::info!("Registered Sunshine mDNS service");
    Ok(Registration {
        instance: registered as *mut DNS_SERVICE_INSTANCE,
    })
}

fn request(
    sender: &Completion,
    instance: *mut DNS_SERVICE_INSTANCE,
) -> DNS_SERVICE_REGISTER_REQUEST {
    DNS_SERVICE_REGISTER_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1.0,
        pServiceInstance: instance,
        pRegisterCompletionCallback: Some(register_cb),
        pQueryContext: std::ptr::from_ref(sender).cast_mut().cast(),
        ..Default::default()
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let (sender, receiver) = mpsc::channel();
        let request = request(&sender, self.instance);
        let status = unsafe { DnsServiceDeRegister(&request, None) };
        if status != DNS_REQUEST_PENDING as u32 {
            tracing::error!("DnsServiceDeRegister() failed: {status}");
            return;
        }
        match receiver.recv_timeout(REGISTER_WAIT) {
            Ok((_, instance)) if instance != 0 => {
                unsafe { DnsServiceFreeInstance(instance as *mut DNS_SERVICE_INSTANCE) };
                tracing::info!("Unregistered Sunshine mDNS service");
            }
            Ok(_) => tracing::error!("Unable to unregister Sunshine mDNS service"),
            Err(e) => tracing::error!("Unable to unregister Sunshine mDNS service: {e}"),
        }
    }
}
