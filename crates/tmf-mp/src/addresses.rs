//! This computer's own IPv4 addresses, the one friends in the same network can reach first. Asks the system only,
//! nothing is sent.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub ip: Ipv4Addr,
    /// The adapter as the system names it; empty: not known.
    pub adapter: String,
    /// Of a VPN or a virtual machine: only reachable for those who are in it too.
    pub private_only: bool,
    /// Its standard gateway, where the system tells: at home the router.
    pub gateway: Option<Ipv4Addr>,
}

/// On the internet, and not only in a home network, behind a provider's shared address or in a VPN.
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            let shared = x == 100 && (64..128).contains(&y);
            !(shared || x == 0 || x >= 224 || a.is_private() || a.is_loopback() || a.is_link_local() || a.is_documentation())
        }
        // 2000::/3 is all there is of it.
        IpAddr::V6(a) => a.segments()[0] >> 13 == 1,
    }
}

/// An adapter as the system describes it.
#[derive(Clone, Debug, Default)]
struct Adapter {
    ip: Option<Ipv4Addr>,
    name: String,
    /// Longer description, where there is one.
    about: String,
    /// The system says it is a tunnel or a dial-up line.
    tunnel: bool,
    gateway: Option<Ipv4Addr>,
}

/// Words in the names of adapters that lead into another network or only to a virtual machine.
const VIRTUAL: [&str; 20] = [
    "vpn", "wireguard", "wintun", "tailscale", "zerotier", "hamachi", "radmin", "openvpn", "tap-windows", "nordlynx", "cisco", "fortinet", "virtual", "hyper-v", "vethernet", "vmware", "vmnet", "virtualbox", "docker", "bluetooth",
];
/// Beginnings of interface names on Linux, Android and macOS.
const VIRTUAL_START: [&str; 14] = ["tun", "tap", "wg", "utun", "ppp", "docker", "br-", "veth", "virbr", "vmnet", "zt", "tailscale", "ipsec", "rmnet"];

fn is_virtual(a: &Adapter) -> bool {
    let (name, about) = (a.name.to_lowercase(), a.about.to_lowercase());
    a.tunnel || VIRTUAL.iter().any(|w| name.contains(w) || about.contains(w)) || VIRTUAL_START.iter().any(|w| name.starts_with(w))
}

/// Best first: a real adapter with a router behind it, then other real ones, then VPNs. `route`: where the system sends
/// packets to the internet, which decides between equals.
fn ranked(adapters: Vec<Adapter>, route: Option<Ipv4Addr>) -> Vec<Address> {
    let mut all: Vec<(bool, bool, bool, bool, Address)> = Vec::new();
    for a in adapters {
        let Some(ip) = a.ip.filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local()) else { continue };
        if all.iter().any(|x| x.4.ip == ip) {
            continue;
        }
        let far = is_virtual(&a);
        all.push((far, !ip.is_private(), a.gateway.is_none(), Some(ip) != route, Address { ip, adapter: a.name, private_only: far, gateway: a.gateway }));
    }
    if let Some(ip) = route.filter(|ip| !ip.is_loopback() && !ip.is_unspecified() && all.iter().all(|x| x.4.ip != *ip)) {
        all.push((false, !ip.is_private(), true, false, Address { ip, adapter: String::new(), private_only: false, gateway: None }));
    }
    all.sort_by_key(|x| (x.0, x.1, x.2, x.3));
    all.into_iter().map(|x| x.4).collect()
}

/// Connecting a UDP socket only picks the route; the target is a documentation address (RFC 5737) nobody has.
fn route() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(a) => Some(a),
        IpAddr::V6(_) => None,
    }
}

pub fn own() -> Vec<Address> {
    ranked(adapters(), route())
}

#[cfg(windows)]
fn adapters() -> Vec<Adapter> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR, SOCKADDR_IN};

    /// # Safety
    /// `s` is null or an address as long as its family says.
    unsafe fn v4(s: *const SOCKADDR) -> Option<Ipv4Addr> {
        // SAFETY: checked for its family before it is read as IPv4.
        unsafe {
            s.as_ref().filter(|s| s.sa_family == AF_INET).map(|s| {
                let v4 = std::ptr::from_ref(s).cast::<SOCKADDR_IN>().read_unaligned();
                Ipv4Addr::from(u32::from_be(v4.sin_addr.S_un.S_addr))
            })
        }
    }

    /// # Safety
    /// `p` is null or a text with a zero at its end.
    unsafe fn text(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0;
        // SAFETY: up to the zero.
        while n < 256 && unsafe { *p.add(n) } != 0 {
            n += 1;
        }
        // SAFETY: as counted.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
    }

    const FLAGS: u32 = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_MULTICAST;
    let mut out = Vec::new();
    let mut bytes: u32 = 32 * 1024;
    // The list may grow between two calls.
    for _ in 0..4 {
        // Aligned for the structures in it.
        let mut room = vec![0u64; (bytes as usize).div_ceil(8)];
        let first = room.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `room` has `bytes` bytes.
        let code = unsafe { GetAdaptersAddresses(u32::from(AF_INET), FLAGS, std::ptr::null(), first, &mut bytes) };
        if code == 111 {
            // ERROR_BUFFER_OVERFLOW: `bytes` says how much it takes.
            continue;
        }
        if code != 0 {
            return out;
        }
        let mut at: *const IP_ADAPTER_ADDRESSES_LH = first;
        // SAFETY: a list of the system inside `room`, which lives until the end of the loop.
        while let Some(a) = unsafe { at.as_ref() } {
            at = a.Next;
            if a.OperStatus != IfOperStatusUp {
                continue;
            }
            // SAFETY: as above.
            let (name, about) = unsafe { (text(a.FriendlyName), text(a.Description)) };
            // SAFETY: as above.
            let gateway = unsafe { a.FirstGatewayAddress.as_ref().and_then(|g| v4(g.Address.lpSockaddr)) };
            let mut unicast = a.FirstUnicastAddress as *const windows_sys::Win32::NetworkManagement::IpHelper::IP_ADAPTER_UNICAST_ADDRESS_LH;
            // SAFETY: as above.
            while let Some(u) = unsafe { unicast.as_ref() } {
                unicast = u.Next;
                // SAFETY: as above.
                let ip = unsafe { v4(u.Address.lpSockaddr) };
                out.push(Adapter {
                    ip,
                    name: name.clone(),
                    about: about.clone(),
                    tunnel: [IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL].contains(&a.IfType),
                    gateway,
                });
            }
        }
        return out;
    }
    out
}

/// Interface and gateway of every default route in Linux's `/proc/net/route`.
#[cfg(any(unix, test))]
fn gateways(table: &str) -> Vec<(String, Ipv4Addr)> {
    let row = |l: &str| {
        let mut w = l.split_whitespace();
        let (name, to, by) = (w.next()?, w.next()?, u32::from_str_radix(w.next()?, 16).ok()?);
        (to == "00000000" && by != 0).then(|| (name.to_string(), Ipv4Addr::from(by.to_le_bytes())))
    };
    table.lines().skip(1).filter_map(row).collect()
}

#[cfg(unix)]
fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    let routes = std::fs::read_to_string("/proc/net/route").map(|t| gateways(&t)).unwrap_or_default();
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: fills in a list that is given back below.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return out;
    }
    let mut at: *const libc::ifaddrs = first;
    // SAFETY: a list of the system, valid until `freeifaddrs`.
    while let Some(a) = unsafe { at.as_ref() } {
        at = a.ifa_next;
        if a.ifa_flags as i32 & libc::IFF_UP == 0 {
            continue;
        }
        // SAFETY: checked for its family before it is read as IPv4; the name ends with a zero.
        let (ip, name) = unsafe {
            let ip = a.ifa_addr.as_ref().filter(|s| i32::from(s.sa_family) == libc::AF_INET).map(|s| {
                let v4 = std::ptr::from_ref(s).cast::<libc::sockaddr_in>().read_unaligned();
                Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr))
            });
            (ip, std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned())
        };
        let gateway = routes.iter().find(|r| r.0 == name).map(|r| r.1);
        out.push(Adapter { ip, name, gateway, tunnel: a.ifa_flags as i32 & libc::IFF_POINTOPOINT != 0, ..Default::default() });
    }
    // SAFETY: the list of above, used no more.
    unsafe { libc::freeifaddrs(first) };
    out
}

#[cfg(not(any(windows, unix)))]
fn adapters() -> Vec<Adapter> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(ip: [u8; 4], name: &str, about: &str, gateway: bool) -> Adapter {
        Adapter { ip: Some(ip.into()), name: name.into(), about: about.into(), gateway: gateway.then_some(Ipv4Addr::new(ip[0], ip[1], ip[2], 1)), tunnel: false }
    }

    #[test]
    fn the_home_network_comes_before_vpns_and_virtual_machines() {
        let list = vec![
            adapter([127, 0, 0, 1], "Loopback", "", false),
            adapter([169, 254, 3, 4], "Ethernet 3", "", false),
            adapter([172, 20, 0, 1], "vEthernet (Default Switch)", "Hyper-V Virtual Ethernet Adapter", false),
            adapter([10, 8, 0, 2], "Office", "TAP-Windows Adapter V9", true),
            Adapter { tunnel: true, ..adapter([10, 7, 0, 2], "home", "", false) },
            adapter([192, 168, 56, 2], "Ethernet 2", "", false),
            adapter([192, 168, 178, 20], "WLAN", "Intel(R) Wi-Fi", true),
        ];
        // All traffic goes through the VPN.
        let all = ranked(list, Some([10, 8, 0, 2].into()));
        assert_eq!(all.iter().map(|a| a.ip.octets()[..2].to_vec()).collect::<Vec<_>>(), [[192, 168], [192, 168], [10, 8], [172, 20], [10, 7]]);
        assert_eq!((all[0].adapter.as_str(), all[0].private_only), ("WLAN", false));
        assert!(all[2..].iter().all(|a| a.private_only));
        assert_eq!((all[0].gateway, all[1].gateway), (Some([192, 168, 178, 1].into()), None));
    }

    #[test]
    fn the_default_route_names_the_gateway() {
        let t = "Iface\tDestination\tGateway\tFlags\nwlan0\t00000000\t01B2A8C0\t0003\nwlan0\t0000A8C0\t00000000\t0001\nbroken\n";
        assert_eq!(gateways(t), [("wlan0".to_string(), Ipv4Addr::new(192, 168, 178, 1))]);
    }

    #[test]
    fn the_internet_is_told_from_everything_else() {
        for yes in ["93.184.215.14", "8.8.8.8", "100.63.0.1", "100.128.0.1", "172.32.0.1", "2a00:1450::1", "::ffff:8.8.8.8"] {
            assert!(is_public(yes.parse().unwrap()), "{yes}");
        }
        for no in ["100.64.0.1", "100.127.9.9", "10.0.0.1", "172.16.0.1", "192.168.1.1", "127.0.0.1", "169.254.1.1", "0.0.0.0", "239.1.1.1", "::1", "fe80::1", "fd00::1", "::ffff:192.168.1.1"] {
            assert!(!is_public(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn the_route_decides_between_equals_and_serves_alone() {
        let two = || vec![adapter([192, 168, 1, 2], "eth0", "", false), adapter([192, 168, 2, 2], "wlan0", "", false)];
        assert_eq!(ranked(two(), Some([192, 168, 2, 2].into()))[0].adapter, "wlan0");
        assert_eq!(ranked(two(), None).len(), 2);
        let alone = ranked(Vec::new(), Some([192, 168, 1, 5].into()));
        assert_eq!((alone.len(), alone[0].adapter.as_str()), (1, ""));
        assert!(ranked(Vec::new(), Some(Ipv4Addr::LOCALHOST)).is_empty());
    }

    #[test]
    fn this_computer_can_be_asked() {
        assert!(own().iter().all(|a| !a.ip.is_loopback()));
    }
}
