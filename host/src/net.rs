use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
};

const UNKNOWN_MAC: &str = "00:00:00:00:00:00";

pub fn mac_address(address: IpAddr) -> String {
    let buffer = adapter_addresses();
    let mut adapter = buffer.as_ref().map_or(std::ptr::null(), |b| {
        b.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()
    });
    while !adapter.is_null() {
        let current = unsafe { &*adapter };
        let mut unicast = current.FirstUnicastAddress;
        while !unicast.is_null() {
            let entry = unsafe { &*unicast };
            let matches = current.PhysicalAddressLength != 0
                && from_sockaddr(entry.Address.lpSockaddr) == Some(address);
            if matches {
                let len = usize::try_from(current.PhysicalAddressLength)
                    .expect("u32 fits in usize")
                    .min(current.PhysicalAddress.len());
                return format_mac(&current.PhysicalAddress[..len]);
            }
            unicast = entry.Next;
        }
        adapter = current.Next;
    }
    tracing::warn!("Unable to find MAC address for {address}");
    UNKNOWN_MAC.to_owned()
}

fn adapter_addresses() -> Option<Vec<u64>> {
    let mut size = 0u32;
    let mut buffer: Vec<u64> = Vec::new();
    loop {
        let pointer = if buffer.is_empty() {
            None
        } else {
            Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>())
        };
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                GET_ADAPTERS_ADDRESSES_FLAGS(0),
                None,
                pointer,
                &mut size,
            )
        };
        if status == ERROR_BUFFER_OVERFLOW.0 {
            let words = usize::try_from(size)
                .expect("u32 fits in usize")
                .div_ceil(8);
            buffer = vec![0u64; words];
            continue;
        }
        if status == ERROR_SUCCESS.0 && !buffer.is_empty() {
            return Some(buffer);
        }
        if status != ERROR_SUCCESS.0 {
            tracing::warn!("GetAdaptersAddresses() failed: {status}");
        }
        return None;
    }
}

fn from_sockaddr(sockaddr: *const SOCKADDR) -> Option<IpAddr> {
    if sockaddr.is_null() {
        return None;
    }
    let family = unsafe { (*sockaddr).sa_family };
    if family == AF_INET {
        let v4 = unsafe { &*sockaddr.cast::<SOCKADDR_IN>() };
        let octets = unsafe { v4.sin_addr.S_un.S_addr }.to_ne_bytes();
        return Some(IpAddr::V4(Ipv4Addr::from(octets)));
    }
    if family == AF_INET6 {
        let v6 = unsafe { &*sockaddr.cast::<SOCKADDR_IN6>() };
        let bytes = unsafe { v6.sin6_addr.u.Byte };
        let address = Ipv6Addr::from(bytes);
        return Some(match address.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(address),
        });
    }
    None
}

fn format_mac(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_is_lowercase_colon_separated() {
        assert_eq!(
            format_mac(&[0x00, 0x00, 0x5E, 0x00, 0x53, 0xAF]),
            "00:00:5e:00:53:af"
        );
    }

    #[test]
    fn unknown_address_gives_the_sunshine_fallback() {
        assert_eq!(
            mac_address(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))),
            UNKNOWN_MAC
        );
    }

    #[test]
    fn loopback_or_lan_lookup_does_not_panic() {
        let _ = mac_address(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
}
