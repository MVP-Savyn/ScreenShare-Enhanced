//! Zero-cost NAT traversal helpers: global IPv6 detection, dual-stack UDP helpers,
//! and best-effort NAT-PMP (RFC 6886) + UPnP IGD port mapping with fast timeouts.
//! Reduces fallbacks to HTTPS Relay on home routers and CGNAT IPv4 networks (often with public IPv6).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::time::Duration;
use tokio::net::UdpSocket;
use tracing::{debug, info};

/// Detects a global (non-loopback, non-link-local, non-ULA) IPv6 address suitable for direct P2P.
pub fn detect_global_ipv6() -> Option<Ipv6Addr> {
    let sock = StdUdpSocket::bind("[::]:0").ok()?;
    sock.connect("[2606:4700:4700::1111]:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V6(v6) => {
            if is_usable_global_ipv6(v6) {
                Some(v6)
            } else {
                None
            }
        }
        IpAddr::V4(_) => None,
    }
}

/// Returns true only for globally routable public IPv4 addresses (rejects RFC1918, loopback,
/// link-local, multicast, and RFC 6598 CGNAT `100.64.0.0/10` often assigned by ISP routers).
pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast() {
        return false;
    }
    let o = ip.octets();
    // Reject RFC 6598 Carrier-Grade NAT (100.64.0.0/10)
    if o[0] == 100 && (64..=127).contains(&o[1]) {
        return false;
    }
    // Reject 192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24 TEST-NET
    if (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
    {
        return false;
    }
    true
}

pub fn is_usable_global_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    let segs = ip.segments();
    let seg0 = segs[0];
    // Reject link-local fe80::/10
    if (seg0 & 0xffc0) == 0xfe80 {
        return false;
    }
    // Reject unique-local fc00::/7 (includes Radmin VPN fdfd::)
    if (seg0 & 0xfe00) == 0xfc00 {
        return false;
    }
    // Reject Teredo transition tunnel 2001:0000::/32 (unroutable Windows pseudo-interface)
    if seg0 == 0x2001 && segs[1] == 0x0000 {
        return false;
    }
    // Reject 6to4 transition tunnel 2002::/16
    if seg0 == 0x2002 {
        return false;
    }
    // Reject IPv4-mapped ::ffff:0:0/96
    if ip.to_ipv4_mapped().is_some() {
        return false;
    }
    true
}

/// Attempts to create a dedicated IPv6-only UDP socket bound to `[::]:0` when global IPv6 exists.
pub async fn bind_ipv6_socket() -> Option<(UdpSocket, Ipv6Addr, u16)> {
    let global_ip = detect_global_ipv6()?;
    let sock = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
    .ok()?;
    let _ = sock.set_only_v6(true);
    let _ = sock.set_nonblocking(true);
    let bind_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
    sock.bind(&bind_addr.into()).ok()?;
    let std_sock: StdUdpSocket = sock.into();
    let local_port = std_sock.local_addr().ok()?.port();
    let tokio_sock = UdpSocket::from_std(std_sock).ok()?;
    info!("[net] IPv6 direct P2P socket ready: [{global_ip}]:{local_port}");
    Some((tokio_sock, global_ip, local_port))
}

/// Best-effort RFC 6886 NAT-PMP UDP port mapping using common RFC1918 default gateway candidates
/// derived from our LAN IP (e.g. `x.y.z.1`). Times out in ~250ms if unsupported.
pub async fn try_nat_pmp_map_udp(lan_ip: Ipv4Addr, internal_port: u16, lease_secs: u32) -> Option<SocketAddr> {
    let octets = lan_ip.octets();
    let gateway_ip = if (octets[0] == 192 && octets[1] == 168)
        || octets[0] == 10
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
    {
        Ipv4Addr::new(octets[0], octets[1], octets[2], 1)
    } else {
        return None;
    };

    let gw_addr = SocketAddr::new(IpAddr::V4(gateway_ip), 5351);
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;

    // 1. Ask NAT-PMP for external IPv4 address (version=0, opcode=0)
    let ext_req = [0u8, 0u8];
    if sock.send_to(&ext_req, gw_addr).await.is_err() {
        return None;
    }
    let mut buf = [0u8; 64];
    let ext_ip = match tokio::time::timeout(Duration::from_millis(200), sock.recv_from(&mut buf)).await {
        Ok(Ok((n, _))) if n >= 12 && buf[0] == 0 && buf[1] == 128 => {
            let result_code = u16::from_be_bytes([buf[2], buf[3]]);
            if result_code != 0 {
                return None;
            }
            Ipv4Addr::new(buf[8], buf[9], buf[10], buf[11])
        }
        _ => return None,
    };

    // 2. Request UDP port mapping (version=0, opcode=1)
    let mut map_req = [0u8; 12];
    map_req[0] = 0; // version
    map_req[1] = 1; // UDP
    map_req[4..6].copy_from_slice(&internal_port.to_be_bytes());
    map_req[6..8].copy_from_slice(&internal_port.to_be_bytes());
    map_req[8..12].copy_from_slice(&lease_secs.to_be_bytes());
    if sock.send_to(&map_req, gw_addr).await.is_err() {
        return None;
    }

    match tokio::time::timeout(Duration::from_millis(250), sock.recv_from(&mut buf)).await {
        Ok(Ok((n, _))) if n >= 16 && buf[0] == 0 && buf[1] == 129 => {
            let result_code = u16::from_be_bytes([buf[2], buf[3]]);
            if result_code != 0 {
                return None;
            }
            let ext_port = u16::from_be_bytes([buf[10], buf[11]]);
            if ext_port > 0 && is_public_ipv4(ext_ip) {
                let mapped = SocketAddr::new(IpAddr::V4(ext_ip), ext_port);
                info!("[nat-pmp] Mapped UDP {internal_port} -> {mapped} (lease={lease_secs}s)");
                return Some(mapped);
            }
            if !is_public_ipv4(ext_ip) {
                info!("[nat-pmp] Router WAN IP {ext_ip} is non-public (CGNAT/double-NAT); skipping srflx override");
            }
            None
        }
        _ => {
            debug!("[nat-pmp] No mapping response from {gw_addr}");
            None
        }
    }
}

/// Best-effort SSDP discovery + UPnP IGD `AddPortMapping` for UDP.
/// Fast timeout (~700ms total) so routers without UPnP never delay stream startup.
pub async fn try_upnp_map_udp(lan_ip: Ipv4Addr, internal_port: u16, lease_secs: u32) -> Option<SocketAddr> {
    let ssdp_addr: SocketAddr = "239.255.255.250:1900".parse().ok()?;
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    let search_targets = [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ];
    for st in search_targets {
        let msg = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
        );
        let _ = sock.send_to(msg.as_bytes(), ssdp_addr).await;
    }

    let mut buf = [0u8; 2048];
    let location = match tokio::time::timeout(Duration::from_millis(350), sock.recv_from(&mut buf)).await {
        Ok(Ok((n, _))) => {
            let txt = String::from_utf8_lossy(&buf[..n]);
            txt.lines()
                .find_map(|l| {
                    let lower = l.to_ascii_lowercase();
                    if lower.starts_with("location:") {
                        Some(l[9..].trim().to_string())
                    } else {
                        None
                    }
                })?
        }
        _ => return None,
    };

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(450))
        .build()
        .ok()?;
    let desc_xml = client.get(&location).send().await.ok()?.text().await.ok()?;
    let (service_type, control_path) = parse_upnp_wan_service(&desc_xml)?;
    let control_url = resolve_upnp_url(&location, &control_path)?;

    let ext_soap = format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:GetExternalIPAddress xmlns:u="{service_type}"/></s:Body></s:Envelope>"#
    );
    let ext_resp = client
        .post(&control_url)
        .header("CONTENT-TYPE", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{service_type}#GetExternalIPAddress\""))
        .body(ext_soap)
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;
    let ext_ip: Ipv4Addr = extract_xml_tag(&ext_resp, "NewExternalIPAddress")?.parse().ok()?;
    if !is_public_ipv4(ext_ip) {
        info!("[upnp] Router WAN IP {ext_ip} is non-public (CGNAT/double-NAT); skipping UPnP srflx candidate");
        return None;
    }

    let add_soap = format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:AddPortMapping xmlns:u="{service_type}"><NewRemoteHost></NewRemoteHost><NewExternalPort>{internal_port}</NewExternalPort><NewProtocol>UDP</NewProtocol><NewInternalPort>{internal_port}</NewInternalPort><NewInternalClient>{lan_ip}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>ScreenShareEnhanced</NewPortMappingDescription><NewLeaseDuration>{lease_secs}</NewLeaseDuration></u:AddPortMapping></s:Body></s:Envelope>"#
    );
    let add_resp = client
        .post(&control_url)
        .header("CONTENT-TYPE", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{service_type}#AddPortMapping\""))
        .body(add_soap)
        .send()
        .await
        .ok()?;
    if add_resp.status().is_success() {
        let mapped = SocketAddr::new(IpAddr::V4(ext_ip), internal_port);
        info!("[upnp] Mapped UDP {internal_port} -> {mapped} (lease={lease_secs}s)");
        return Some(mapped);
    }
    None
}

fn parse_upnp_wan_service(xml: &str) -> Option<(String, String)> {
    for target in [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANIPConnection:2",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ] {
        if let Some(idx) = xml.find(target) {
            let slice = &xml[idx..];
            if let Some(end) = slice.find("</service>") {
                if let Some(ctrl) = extract_xml_tag(&slice[..end], "controlURL") {
                    return Some((target.to_string(), ctrl));
                }
            }
        }
    }
    None
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let val = xml[start..start + end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn resolve_upnp_url(base_location: &str, path: &str) -> Option<String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    let after_scheme = base_location.find("://")? + 3;
    let origin_end = base_location[after_scheme..]
        .find('/')
        .map(|i| after_scheme + i)
        .unwrap_or(base_location.len());
    let origin = &base_location[..origin_end];
    if path.starts_with('/') {
        Some(format!("{origin}{path}"))
    } else {
        Some(format!("{origin}/{path}"))
    }
}

/// Attempts NAT-PMP first (fast ~200ms), then UPnP IGD (~700ms). Never fails the caller.
pub async fn try_auto_port_map_udp(lan_ip: Option<Ipv4Addr>, internal_port: u16) -> Option<SocketAddr> {
    let ip = lan_ip?;
    if let Some(addr) = try_nat_pmp_map_udp(ip, internal_port, 1800).await {
        return Some(addr);
    }
    try_upnp_map_udp(ip, internal_port, 1800).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_non_global_ipv6() {
        assert!(!is_usable_global_ipv6(Ipv6Addr::LOCALHOST));
        assert!(!is_usable_global_ipv6("fe80::1".parse().unwrap()));
        assert!(!is_usable_global_ipv6("fd12:3456::1".parse().unwrap()));
        assert!(!is_usable_global_ipv6("2001:0:4625:9800:880:24d6:b08a:2244".parse().unwrap()));
        assert!(!is_usable_global_ipv6("2002:c000:0204::1".parse().unwrap()));
        assert!(!is_usable_global_ipv6("::ffff:192.168.1.5".parse().unwrap()));
        assert!(is_usable_global_ipv6("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn rejects_cgnat_and_private_ipv4() {
        assert!(!is_public_ipv4("100.67.83.222".parse().unwrap()));
        assert!(!is_public_ipv4("100.127.255.254".parse().unwrap()));
        assert!(!is_public_ipv4("192.168.1.1".parse().unwrap()));
        assert!(!is_public_ipv4("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ipv4("127.0.0.1".parse().unwrap()));
        assert!(is_public_ipv4("79.117.221.187".parse().unwrap()));
        assert!(is_public_ipv4("100.63.255.255".parse().unwrap()));
    }

    #[test]
    fn parses_upnp_wan_service_and_url() {
        let sample = r#"<root><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ipc</controlURL></service></root>"#;
        let (st, ctrl) = parse_upnp_wan_service(sample).unwrap();
        assert!(st.ends_with("WANIPConnection:1"));
        assert_eq!(ctrl, "/ipc");
        assert_eq!(
            resolve_upnp_url("http://192.168.1.1:5000/rootDesc.xml", &ctrl).unwrap(),
            "http://192.168.1.1:5000/ipc"
        );
    }
}
