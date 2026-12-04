use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;

use tracing::{debug, error, warn};
use windows::Win32::Foundation::{GetLastError, HANDLE};
use windows::Win32::NetworkManagement::QoS::{
    QOS_NON_ADAPTIVE_FLOW, QOS_TRAFFIC_TYPE, QOS_VERSION, QOSTrafficTypeAudioVideo,
    QOSTrafficTypeVoice,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, IN_ADDR, IN6_ADDR, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6, SOCKET,
    WSAGetLastError, connect,
};
use windows::core::BOOL;

use crate::dynlib::Library;

type QosCreateHandle = unsafe extern "system" fn(*const QOS_VERSION, *mut HANDLE) -> BOOL;
type QosAddSocketToFlow = unsafe extern "system" fn(
    HANDLE,
    SOCKET,
    *const SOCKADDR,
    QOS_TRAFFIC_TYPE,
    u32,
    *mut u32,
) -> BOOL;
type QosRemoveSocketFromFlow = unsafe extern "system" fn(HANDLE, SOCKET, u32, u32) -> BOOL;

struct QosApi {
    _library: Library,
    add_socket_to_flow: QosAddSocketToFlow,
    remove_socket_from_flow: QosRemoveSocketFromFlow,
    handle: isize,
}

static QOS_API: OnceLock<Option<QosApi>> = OnceLock::new();

fn load_qos_api() -> Option<QosApi> {
    let Some(library) = Library::load_system("qwave.dll") else {
        debug!("qwave.dll is not available on this OS");
        return None;
    };

    let create_handle: Option<QosCreateHandle> = unsafe { library.function("QOSCreateHandle") };
    let add_socket_to_flow: Option<QosAddSocketToFlow> =
        unsafe { library.function("QOSAddSocketToFlow") };
    let remove_socket_from_flow: Option<QosRemoveSocketFromFlow> =
        unsafe { library.function("QOSRemoveSocketFromFlow") };

    let (Some(create_handle), Some(add_socket_to_flow), Some(remove_socket_from_flow)) =
        (create_handle, add_socket_to_flow, remove_socket_from_flow)
    else {
        error!("qwave.dll is missing exports?");
        return None;
    };

    let version = QOS_VERSION {
        MajorVersion: 1,
        MinorVersion: 0,
    };
    let mut handle = HANDLE::default();
    if !unsafe { create_handle(&version, &mut handle) }.as_bool() {
        let winerr = unsafe { GetLastError() };
        warn!("QOSCreateHandle() failed: {}", winerr.0);
        return None;
    }

    Some(QosApi {
        _library: library,
        add_socket_to_flow,
        remove_socket_from_flow,
        handle: handle.0 as isize,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QosDataType {
    Audio,
    Video,
}

impl QosDataType {
    pub fn traffic_type(self) -> QOS_TRAFFIC_TYPE {
        match self {
            Self::Audio => QOSTrafficTypeVoice,
            Self::Video => QOSTrafficTypeAudioVideo,
        }
    }
}

#[derive(Debug)]
pub struct SocketQos {
    flow_id: u32,
}

impl SocketQos {
    pub fn flow_id(&self) -> u32 {
        self.flow_id
    }
}

impl Drop for SocketQos {
    fn drop(&mut self) {
        let Some(Some(api)) = QOS_API.get() else {
            return;
        };
        let removed = unsafe {
            (api.remove_socket_from_flow)(
                HANDLE(api.handle as *mut c_void),
                SOCKET(0),
                self.flow_id,
                0,
            )
        };
        if !removed.as_bool() {
            let winerr = unsafe { GetLastError() };
            warn!("QOSRemoveSocketFromFlow() failed: {}", winerr.0);
        }
    }
}

pub fn to_sockaddr_v4(address: Ipv4Addr, port: u16) -> SOCKADDR_IN {
    let mut saddr = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: port.to_be(),
        ..Default::default()
    };
    saddr.sin_addr = IN_ADDR::default();
    saddr.sin_addr.S_un.S_addr = u32::from_ne_bytes(address.octets());
    saddr
}

pub fn to_sockaddr_v6(address: Ipv6Addr, port: u16) -> SOCKADDR_IN6 {
    let mut saddr = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_port: port.to_be(),
        ..Default::default()
    };
    saddr.sin6_addr = IN6_ADDR::default();
    saddr.sin6_addr.u.Byte = address.octets();
    saddr
}

struct ConnectHackGuard {
    socket: SOCKET,
    active: bool,
}

impl Drop for ConnectHackGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let empty = SOCKADDR_IN6 {
            sin6_family: AF_INET6,
            ..Default::default()
        };
        let result = unsafe {
            connect(
                self.socket,
                (&empty as *const SOCKADDR_IN6).cast::<SOCKADDR>(),
                std::mem::size_of::<SOCKADDR_IN6>() as i32,
            )
        };
        if result < 0 {
            let wsaerr = unsafe { WSAGetLastError() };
            error!("qWAVE dual-stack workaround failed: {}", wsaerr.0);
        }
    }
}

pub fn enable_socket_qos(
    native_socket: usize,
    address: IpAddr,
    port: u16,
    data_type: QosDataType,
    dscp_tagging: bool,
) -> Option<SocketQos> {
    if !dscp_tagging {
        return None;
    }

    let api = QOS_API.get_or_init(load_qos_api).as_ref()?;
    let socket = SOCKET(native_socket);
    let mut disconnect_guard = ConnectHackGuard {
        socket,
        active: false,
    };

    let saddr_v4: SOCKADDR_IN;
    let saddr_v6: SOCKADDR_IN6;
    let mut dest_addr: *const SOCKADDR;

    match address {
        IpAddr::V6(address_v6) => {
            saddr_v6 = to_sockaddr_v6(address_v6, port);
            dest_addr = (&saddr_v6 as *const SOCKADDR_IN6).cast::<SOCKADDR>();

            if address_v6.to_ipv4_mapped().is_some() {
                let result = unsafe {
                    connect(
                        socket,
                        (&saddr_v6 as *const SOCKADDR_IN6).cast::<SOCKADDR>(),
                        std::mem::size_of::<SOCKADDR_IN6>() as i32,
                    )
                };
                if result < 0 {
                    let wsaerr = unsafe { WSAGetLastError() };
                    error!("qWAVE dual-stack workaround failed: {}", wsaerr.0);
                } else {
                    debug!("Using qWAVE connect() workaround for QoS tagging");
                    disconnect_guard.active = true;
                    dest_addr = std::ptr::null();
                }
            }
        }
        IpAddr::V4(address_v4) => {
            saddr_v4 = to_sockaddr_v4(address_v4, port);
            dest_addr = (&saddr_v4 as *const SOCKADDR_IN).cast::<SOCKADDR>();
        }
    }

    let mut flow_id: u32 = 0;
    let added = unsafe {
        (api.add_socket_to_flow)(
            HANDLE(api.handle as *mut c_void),
            socket,
            dest_addr,
            data_type.traffic_type(),
            QOS_NON_ADAPTIVE_FLOW,
            &mut flow_id,
        )
    };
    if !added.as_bool() {
        let winerr = unsafe { GetLastError() };
        warn!("QOSAddSocketToFlow() failed: {}", winerr.0);
        return None;
    }

    Some(SocketQos { flow_id })
}

#[cfg(test)]
mod tests {
    use std::net::UdpSocket;
    use std::os::windows::io::AsRawSocket;

    use super::*;

    #[test]
    fn traffic_types_follow_sunshine() {
        assert_eq!(QosDataType::Audio.traffic_type(), QOSTrafficTypeVoice);
        assert_eq!(QosDataType::Video.traffic_type(), QOSTrafficTypeAudioVideo);
    }

    #[test]
    fn sockaddr_v4_is_network_order() {
        let saddr = to_sockaddr_v4(Ipv4Addr::new(192, 0, 2, 10), 47998);
        assert_eq!(saddr.sin_family, AF_INET);
        assert_eq!(u16::from_be(saddr.sin_port), 47998);
        let bytes = unsafe { saddr.sin_addr.S_un.S_addr }.to_ne_bytes();
        assert_eq!(bytes, [192, 0, 2, 10]);
    }

    #[test]
    fn sockaddr_v6_carries_octets() {
        let address = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
        let saddr = to_sockaddr_v6(address, 48000);
        assert_eq!(saddr.sin6_family, AF_INET6);
        assert_eq!(u16::from_be(saddr.sin6_port), 48000);
        assert_eq!(unsafe { saddr.sin6_addr.u.Byte }, address.octets());
    }

    #[test]
    fn disabled_dscp_tagging_returns_none() {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("bind");
        let flow = enable_socket_qos(
            socket.as_raw_socket() as usize,
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            47998,
            QosDataType::Video,
            false,
        );
        assert!(flow.is_none());
    }

    #[test]
    fn loopback_flow_is_created_or_gracefully_refused() {
        let socket = UdpSocket::bind("0.0.0.0:0").expect("bind");
        for data_type in [QosDataType::Video, QosDataType::Audio] {
            let flow = enable_socket_qos(
                socket.as_raw_socket() as usize,
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
                47998,
                data_type,
                true,
            );
            drop(flow);
        }
    }
}
