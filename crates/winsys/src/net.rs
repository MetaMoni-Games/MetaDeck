use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Once;

use tracing::{error, warn};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, GetHostNameW, IN_PKTINFO, IN6_PKTINFO, IP_PKTINFO, IPPROTO_IP,
    IPPROTO_IPV6, IPPROTO_UDP, IPV6_PKTINFO, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKET,
    SOCKET_ERROR, WSABUF, WSADATA, WSAGetLastError, WSAMSG, WSASendMsg, WSAStartup,
};
use windows::core::PSTR;

use crate::qos::{to_sockaddr_v4, to_sockaddr_v6};

const UDP_SEND_MSG_SIZE: i32 = 2;
const DEFAULT_HOST_NAME: &str = "Sunshine";
const UNKNOWN_MAC_ADDRESS: &str = "00:00:00:00:00:00";
const WSA_VERSION_2_2: u16 = 0x0202;
const CMSG_ALIGNMENT: usize = std::mem::align_of::<usize>();
const CMSGHDR_SIZE: usize = 16;

fn ensure_winsock() {
    static STARTUP: Once = Once::new();
    STARTUP.call_once(|| {
        let mut data = WSADATA::default();
        let _ = unsafe { WSAStartup(WSA_VERSION_2_2, &mut data) };
    });
}

pub fn host_name() -> String {
    ensure_winsock();
    let mut buffer = [0u16; 256];
    if unsafe { GetHostNameW(&mut buffer) } == SOCKET_ERROR {
        error!("GetHostNameW() failed: {}", unsafe { WSAGetLastError() }.0);
        return DEFAULT_HOST_NAME.to_string();
    }
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterAddress {
    pub physical_address: Vec<u8>,
    pub unicast_addresses: Vec<IpAddr>,
}

fn sockaddr_to_ip(sockaddr: *const SOCKADDR) -> Option<IpAddr> {
    if sockaddr.is_null() {
        return None;
    }
    let family = unsafe { (*sockaddr).sa_family };
    if family == AF_INET {
        let v4 = unsafe { &*(sockaddr.cast::<SOCKADDR_IN>()) };
        let bytes = unsafe { v4.sin_addr.S_un.S_addr }.to_ne_bytes();
        Some(IpAddr::V4(Ipv4Addr::from(bytes)))
    } else if family == AF_INET6 {
        let v6 = unsafe { &*(sockaddr.cast::<SOCKADDR_IN6>()) };
        Some(IpAddr::V6(Ipv6Addr::from(unsafe { v6.sin6_addr.u.Byte })))
    } else {
        None
    }
}

pub fn adapter_addresses() -> Vec<AdapterAddress> {
    let mut size: u32 = 0;
    let mut buffer: Vec<u64> = Vec::new();
    let flags: GET_ADAPTERS_ADDRESSES_FLAGS = GET_ADAPTERS_ADDRESSES_FLAGS(0);
    loop {
        let pointer = if buffer.is_empty() {
            None
        } else {
            Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>())
        };
        let status =
            unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, pointer, &mut size) };
        if status == ERROR_BUFFER_OVERFLOW.0 {
            buffer = vec![0u64; (size as usize).div_ceil(8)];
            continue;
        }
        if status != ERROR_SUCCESS.0 || buffer.is_empty() {
            return Vec::new();
        }
        break;
    }

    let mut adapters = Vec::new();
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !adapter.is_null() {
        let entry = unsafe { &*adapter };
        let physical_length =
            (entry.PhysicalAddressLength as usize).min(entry.PhysicalAddress.len());
        let mut unicast_addresses = Vec::new();
        let mut unicast = entry.FirstUnicastAddress;
        while !unicast.is_null() {
            let unicast_entry = unsafe { &*unicast };
            if let Some(ip) = sockaddr_to_ip(unicast_entry.Address.lpSockaddr) {
                unicast_addresses.push(ip);
            }
            unicast = unicast_entry.Next;
        }
        adapters.push(AdapterAddress {
            physical_address: entry.PhysicalAddress[..physical_length].to_vec(),
            unicast_addresses,
        });
        adapter = entry.Next;
    }
    adapters
}

pub fn format_mac_address(physical_address: &[u8]) -> String {
    let mut text = String::new();
    for (index, byte) in physical_address.iter().enumerate() {
        if index > 0 {
            text.push(':');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

pub fn mac_address_in(adapters: &[AdapterAddress], address: IpAddr) -> Option<String> {
    for adapter in adapters {
        if adapter.physical_address.is_empty() {
            continue;
        }
        if adapter.unicast_addresses.contains(&address) {
            return Some(format_mac_address(&adapter.physical_address));
        }
    }
    None
}

pub fn mac_address(address: &str) -> String {
    let adapters = adapter_addresses();
    if let Ok(parsed) = address.parse::<IpAddr>()
        && let Some(mac) = mac_address_in(&adapters, parsed)
    {
        return mac;
    }
    warn!("Unable to find MAC address for {}", address);
    UNKNOWN_MAC_ADDRESS.to_string()
}

const fn cmsg_data_align(length: usize) -> usize {
    (length + CMSG_ALIGNMENT - 1) & !(CMSG_ALIGNMENT - 1)
}

const fn cmsg_hdr_align(length: usize) -> usize {
    (length + CMSG_ALIGNMENT - 1) & !(CMSG_ALIGNMENT - 1)
}

pub const fn cmsg_space(length: usize) -> usize {
    cmsg_data_align(CMSGHDR_SIZE + cmsg_hdr_align(length))
}

pub const fn cmsg_len(length: usize) -> usize {
    cmsg_data_align(CMSGHDR_SIZE) + length
}

const fn cmsg_data_offset() -> usize {
    cmsg_data_align(CMSGHDR_SIZE)
}

const PKTINFO_V4_SIZE: usize = std::mem::size_of::<IN_PKTINFO>();
const PKTINFO_V6_SIZE: usize = std::mem::size_of::<IN6_PKTINFO>();
const CONTROL_BUFFER_SINGLE: usize = if cmsg_space(PKTINFO_V6_SIZE) > cmsg_space(PKTINFO_V4_SIZE) {
    cmsg_space(PKTINFO_V6_SIZE)
} else {
    cmsg_space(PKTINFO_V4_SIZE)
};
const CONTROL_BUFFER_BATCH: usize = cmsg_space(std::mem::size_of::<u32>()) + CONTROL_BUFFER_SINGLE;

fn write_cmsg(buffer: &mut [u8], offset: usize, level: i32, kind: i32, data: &[u8]) {
    let length = cmsg_len(data.len());
    buffer[offset..offset + 8].copy_from_slice(&length.to_ne_bytes());
    buffer[offset + 8..offset + 12].copy_from_slice(&level.to_ne_bytes());
    buffer[offset + 12..offset + 16].copy_from_slice(&kind.to_ne_bytes());
    let data_start = offset + cmsg_data_offset();
    buffer[data_start..data_start + data.len()].copy_from_slice(data);
}

fn populate_source_pktinfo(control: &mut [u8], source_address: IpAddr) -> usize {
    if source_address.is_unspecified() {
        return 0;
    }
    match source_address {
        IpAddr::V6(address) => {
            let saddr = to_sockaddr_v6(address, 0);
            let mut info = [0u8; PKTINFO_V6_SIZE];
            info[..16].copy_from_slice(&unsafe { saddr.sin6_addr.u.Byte });
            write_cmsg(control, 0, IPPROTO_IPV6.0, IPV6_PKTINFO, &info);
            cmsg_space(PKTINFO_V6_SIZE)
        }
        IpAddr::V4(address) => {
            let saddr = to_sockaddr_v4(address, 0);
            let mut info = [0u8; PKTINFO_V4_SIZE];
            info[..4].copy_from_slice(&unsafe { saddr.sin_addr.S_un.S_addr }.to_ne_bytes());
            write_cmsg(control, 0, IPPROTO_IP.0, IP_PKTINFO, &info);
            cmsg_space(PKTINFO_V4_SIZE)
        }
    }
}

struct TargetSockaddr {
    v4: SOCKADDR_IN,
    v6: SOCKADDR_IN6,
    is_v6: bool,
}

impl TargetSockaddr {
    fn new(target: SocketAddr) -> Self {
        match target {
            SocketAddr::V4(address) => Self {
                v4: to_sockaddr_v4(*address.ip(), address.port()),
                v6: SOCKADDR_IN6::default(),
                is_v6: false,
            },
            SocketAddr::V6(address) => {
                let mut v6 = to_sockaddr_v6(*address.ip(), address.port());
                v6.Anonymous.sin6_scope_id = address.scope_id();
                Self {
                    v4: SOCKADDR_IN::default(),
                    v6,
                    is_v6: true,
                }
            }
        }
    }

    fn name(&mut self) -> (*mut SOCKADDR, i32) {
        if self.is_v6 {
            (
                (&mut self.v6 as *mut SOCKADDR_IN6).cast::<SOCKADDR>(),
                std::mem::size_of::<SOCKADDR_IN6>() as i32,
            )
        } else {
            (
                (&mut self.v4 as *mut SOCKADDR_IN).cast::<SOCKADDR>(),
                std::mem::size_of::<SOCKADDR_IN>() as i32,
            )
        }
    }
}

fn wsabuf(slice: &[u8]) -> WSABUF {
    WSABUF {
        len: slice.len() as u32,
        buf: PSTR(slice.as_ptr() as *mut u8),
    }
}

fn submit(
    native_socket: usize,
    target: SocketAddr,
    buffers: &mut [WSABUF],
    control: &mut [u8],
    control_length: usize,
) -> bool {
    let mut target_sockaddr = TargetSockaddr::new(target);
    let (name, name_length) = target_sockaddr.name();
    let message = WSAMSG {
        name,
        namelen: name_length,
        lpBuffers: buffers.as_mut_ptr(),
        dwBufferCount: buffers.len() as u32,
        Control: WSABUF {
            len: control_length as u32,
            buf: PSTR(control.as_mut_ptr()),
        },
        dwFlags: 0,
    };
    let mut bytes_sent: u32 = 0;
    unsafe {
        WSASendMsg(
            SOCKET(native_socket),
            &message,
            0,
            Some(&mut bytes_sent),
            None,
            None,
        ) != SOCKET_ERROR
    }
}

pub struct SendInfo<'a> {
    pub header: Option<&'a [u8]>,
    pub payload: &'a [u8],
    pub native_socket: usize,
    pub target_address: IpAddr,
    pub target_port: u16,
    pub source_address: IpAddr,
}

pub fn send(info: &SendInfo<'_>) -> bool {
    let mut buffers: Vec<WSABUF> = Vec::with_capacity(2);
    if let Some(header) = info.header {
        buffers.push(wsabuf(header));
    }
    buffers.push(wsabuf(info.payload));

    let mut control = [0u8; CONTROL_BUFFER_SINGLE];
    let control_length = populate_source_pktinfo(&mut control, info.source_address);

    let ok = submit(
        info.native_socket,
        SocketAddr::new(info.target_address, info.target_port),
        &mut buffers,
        &mut control,
        control_length,
    );
    if !ok {
        let winerr = unsafe { WSAGetLastError() };
        warn!("WSASendMsg() failed: {}", winerr.0);
    }
    ok
}

pub struct BatchedSendInfo<'a> {
    pub headers: Option<&'a [u8]>,
    pub header_size: usize,
    pub payload_buffers: &'a [&'a [u8]],
    pub payload_size: usize,
    pub block_offset: usize,
    pub block_count: usize,
    pub native_socket: usize,
    pub target_address: IpAddr,
    pub target_port: u16,
    pub source_address: IpAddr,
}

impl<'a> BatchedSendInfo<'a> {
    pub fn buffer_for_payload_offset(&self, offset: usize) -> &'a [u8] {
        let mut remaining = offset;
        for buffer in self.payload_buffers {
            if remaining < buffer.len() {
                return &buffer[remaining..];
            }
            remaining -= buffer.len();
        }
        &[]
    }
}

pub fn build_batch_buffers<'a>(info: &BatchedSendInfo<'a>) -> Vec<&'a [u8]> {
    let mut buffers: Vec<&'a [u8]> = Vec::new();
    if let Some(headers) = info.headers {
        for index in 0..info.block_count {
            let header_start = (info.block_offset + index) * info.header_size;
            buffers.push(&headers[header_start..header_start + info.header_size]);
            let payload =
                info.buffer_for_payload_offset((info.block_offset + index) * info.payload_size);
            buffers.push(&payload[..info.payload_size.min(payload.len())]);
        }
    } else {
        let mut payload_offset = info.block_offset * info.payload_size;
        let payload_length = payload_offset + info.block_count * info.payload_size;
        while payload_offset < payload_length {
            let payload = info.buffer_for_payload_offset(payload_offset);
            let length = payload.len().min(payload_length - payload_offset);
            if length == 0 {
                break;
            }
            buffers.push(&payload[..length]);
            payload_offset += length;
        }
    }
    buffers
}

pub fn send_batch(info: &BatchedSendInfo<'_>) -> bool {
    let slices = build_batch_buffers(info);
    let mut buffers: Vec<WSABUF> = slices.iter().map(|slice| wsabuf(slice)).collect();

    let mut control = [0u8; CONTROL_BUFFER_BATCH];
    let mut control_length = populate_source_pktinfo(&mut control, info.source_address);

    if info.block_count > 1 {
        let segment_size = (info.header_size + info.payload_size) as u32;
        let next_offset = if control_length == 0 {
            0
        } else {
            cmsg_hdr_align(cmsg_len(match info.source_address {
                IpAddr::V6(_) => PKTINFO_V6_SIZE,
                IpAddr::V4(_) => PKTINFO_V4_SIZE,
            }))
        };
        write_cmsg(
            &mut control,
            next_offset,
            IPPROTO_UDP.0,
            UDP_SEND_MSG_SIZE,
            &segment_size.to_ne_bytes(),
        );
        control_length += cmsg_space(std::mem::size_of::<u32>());
    }

    submit(
        info.native_socket,
        SocketAddr::new(info.target_address, info.target_port),
        &mut buffers,
        &mut control,
        control_length,
    )
}

#[cfg(test)]
mod tests {
    use std::net::UdpSocket;
    use std::os::windows::io::AsRawSocket;
    use std::time::Duration;

    use super::*;

    #[test]
    fn cmsg_sizes_match_the_sdk_macros_on_x64() {
        assert_eq!(cmsg_data_offset(), 16);
        assert_eq!(cmsg_space(4), 24);
        assert_eq!(cmsg_len(8), 24);
        assert_eq!(cmsg_space(PKTINFO_V4_SIZE), 24);
        assert_eq!(cmsg_space(PKTINFO_V6_SIZE), 40);
        assert_eq!(CONTROL_BUFFER_SINGLE, 40);
        assert_eq!(CONTROL_BUFFER_BATCH, 24 + 40);
    }

    #[test]
    fn mac_address_formatting() {
        assert_eq!(
            format_mac_address(&[0x00, 0x00, 0x5E, 0x00, 0x53, 0x0A]),
            "00:00:5e:00:53:0a"
        );
        assert_eq!(format_mac_address(&[]), "");
    }

    #[test]
    fn mac_lookup_uses_unicast_addresses_and_skips_empty_macs() {
        let adapters = vec![
            AdapterAddress {
                physical_address: vec![],
                unicast_addresses: vec!["127.0.0.1".parse().expect("ip")],
            },
            AdapterAddress {
                physical_address: vec![1, 2, 3, 4, 5, 6],
                unicast_addresses: vec![
                    "192.0.2.5".parse().expect("ip"),
                    "fe80::1".parse().expect("ip"),
                ],
            },
        ];
        assert_eq!(
            mac_address_in(&adapters, "192.0.2.5".parse().expect("ip")),
            Some("01:02:03:04:05:06".to_string())
        );
        assert_eq!(
            mac_address_in(&adapters, "fe80::1".parse().expect("ip")),
            Some("01:02:03:04:05:06".to_string())
        );
        assert_eq!(
            mac_address_in(&adapters, "127.0.0.1".parse().expect("ip")),
            None
        );
        assert_eq!(
            mac_address_in(&adapters, "10.0.0.1".parse().expect("ip")),
            None
        );
    }

    #[test]
    fn unknown_address_gives_zero_mac() {
        assert_eq!(mac_address("203.0.113.77"), "00:00:00:00:00:00");
        assert_eq!(mac_address("not an ip"), "00:00:00:00:00:00");
    }

    #[test]
    fn real_adapter_mac_is_found() {
        let adapters = adapter_addresses();
        let with_mac = adapters.iter().find(|adapter| {
            !adapter.physical_address.is_empty() && !adapter.unicast_addresses.is_empty()
        });
        let adapter = with_mac.expect("an adapter with a MAC and an address");
        let address = adapter.unicast_addresses[0];
        let expected = format_mac_address(&adapter.physical_address);
        assert_eq!(mac_address(&address.to_string()), expected);
    }

    #[test]
    fn host_name_is_not_empty() {
        assert!(!host_name().is_empty());
    }

    #[test]
    fn payload_offset_lookup_walks_buffers() {
        let first = [1u8, 2, 3];
        let second = [4u8, 5, 6, 7];
        let buffers: Vec<&[u8]> = vec![&first, &second];
        let info = BatchedSendInfo {
            headers: None,
            header_size: 0,
            payload_buffers: &buffers,
            payload_size: 2,
            block_offset: 0,
            block_count: 0,
            native_socket: 0,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: 0,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        };
        assert_eq!(info.buffer_for_payload_offset(0), &[1, 2, 3]);
        assert_eq!(info.buffer_for_payload_offset(2), &[3]);
        assert_eq!(info.buffer_for_payload_offset(3), &[4, 5, 6, 7]);
        assert_eq!(info.buffer_for_payload_offset(5), &[6, 7]);
        assert!(info.buffer_for_payload_offset(7).is_empty());
    }

    #[test]
    fn batch_buffers_interleave_headers_and_payloads() {
        let headers = [0xA0u8, 0xA1, 0xB0, 0xB1, 0xC0, 0xC1];
        let payload = [1u8, 2, 3, 4, 5, 6];
        let buffers: Vec<&[u8]> = vec![&payload];
        let info = BatchedSendInfo {
            headers: Some(&headers),
            header_size: 2,
            payload_buffers: &buffers,
            payload_size: 2,
            block_offset: 1,
            block_count: 2,
            native_socket: 0,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: 0,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        };
        let slices = build_batch_buffers(&info);
        assert_eq!(
            slices,
            vec![
                &[0xB0u8, 0xB1][..],
                &[3, 4][..],
                &[0xC0, 0xC1][..],
                &[5, 6][..]
            ]
        );
    }

    #[test]
    fn batch_buffers_without_headers_split_across_descriptors() {
        let first = [1u8, 2, 3];
        let second = [4u8, 5, 6];
        let buffers: Vec<&[u8]> = vec![&first, &second];
        let info = BatchedSendInfo {
            headers: None,
            header_size: 0,
            payload_buffers: &buffers,
            payload_size: 2,
            block_offset: 1,
            block_count: 2,
            native_socket: 0,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: 0,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        };
        let slices = build_batch_buffers(&info);
        assert_eq!(slices, vec![&[3u8][..], &[4, 5, 6][..]]);
    }

    fn loopback_pair() -> (UdpSocket, UdpSocket) {
        let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
        receiver
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("timeout");
        let sender = UdpSocket::bind("127.0.0.1:0").expect("bind sender");
        (sender, receiver)
    }

    #[test]
    fn send_delivers_header_and_payload() {
        let (sender, receiver) = loopback_pair();
        let port = receiver.local_addr().expect("addr").port();
        let ok = send(&SendInfo {
            header: Some(b"HDR:"),
            payload: b"payload",
            native_socket: sender.as_raw_socket() as usize,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: port,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        });
        assert!(ok);
        let mut buffer = [0u8; 64];
        let (length, _) = receiver.recv_from(&mut buffer).expect("recv");
        assert_eq!(&buffer[..length], b"HDR:payload");
    }

    #[test]
    fn send_without_header_delivers_payload_only() {
        let (sender, receiver) = loopback_pair();
        let port = receiver.local_addr().expect("addr").port();
        let ok = send(&SendInfo {
            header: None,
            payload: b"only",
            native_socket: sender.as_raw_socket() as usize,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: port,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        });
        assert!(ok);
        let mut buffer = [0u8; 64];
        let (length, _) = receiver.recv_from(&mut buffer).expect("recv");
        assert_eq!(&buffer[..length], b"only");
    }

    #[test]
    fn send_batch_single_block_is_one_datagram() {
        let (sender, receiver) = loopback_pair();
        let port = receiver.local_addr().expect("addr").port();
        let payload = [7u8; 10];
        let buffers: Vec<&[u8]> = vec![&payload];
        let ok = send_batch(&BatchedSendInfo {
            headers: None,
            header_size: 0,
            payload_buffers: &buffers,
            payload_size: 10,
            block_offset: 0,
            block_count: 1,
            native_socket: sender.as_raw_socket() as usize,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: port,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        });
        assert!(ok);
        let mut buffer = [0u8; 64];
        let (length, _) = receiver.recv_from(&mut buffer).expect("recv");
        assert_eq!(&buffer[..length], &payload);
    }

    #[test]
    fn send_batch_with_an_unspecified_source_segments_on_this_pc() {
        let receiver = UdpSocket::bind("127.0.0.1:0").expect("bind receiver");
        receiver
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("timeout");
        let sender = UdpSocket::bind("0.0.0.0:0").expect("bind sender");
        let port = receiver.local_addr().expect("addr").port();
        let payload: Vec<u8> = (0u8..12).collect();
        let buffers: Vec<&[u8]> = vec![&payload];
        let ok = send_batch(&BatchedSendInfo {
            headers: None,
            header_size: 0,
            payload_buffers: &buffers,
            payload_size: 4,
            block_offset: 0,
            block_count: 3,
            native_socket: sender.as_raw_socket() as usize,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: port,
            source_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        });
        assert!(
            ok,
            "WSASendMsg with UDP_SEND_MSG_SIZE and no IP_PKTINFO failed"
        );
        let mut buffer = [0u8; 64];
        for segment in payload.chunks(4) {
            let (length, _) = receiver.recv_from(&mut buffer).expect("recv segment");
            assert_eq!(&buffer[..length], segment);
        }
    }

    #[test]
    fn send_batch_multi_block_uses_uso_or_reports_failure() {
        let (sender, receiver) = loopback_pair();
        let port = receiver.local_addr().expect("addr").port();
        let payload = [1u8, 2, 3, 4];
        let buffers: Vec<&[u8]> = vec![&payload];
        let ok = send_batch(&BatchedSendInfo {
            headers: Some(&[0xAA, 0xAA, 0xBB, 0xBB]),
            header_size: 2,
            payload_buffers: &buffers,
            payload_size: 2,
            block_offset: 0,
            block_count: 2,
            native_socket: sender.as_raw_socket() as usize,
            target_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port: port,
            source_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        });
        if ok {
            let mut buffer = [0u8; 64];
            let (length, _) = receiver.recv_from(&mut buffer).expect("recv first segment");
            assert_eq!(&buffer[..length], &[0xAA, 0xAA, 1, 2]);
            let (length, _) = receiver
                .recv_from(&mut buffer)
                .expect("recv second segment");
            assert_eq!(&buffer[..length], &[0xBB, 0xBB, 3, 4]);
        }
    }
}
