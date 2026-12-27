//! Who is at the other end of a connection: for the list of sessions, and for the log of failed sign-ins, which tools such as
//! fail2ban read to shut out addresses.
use axum::{
    extract::ConnectInfo,
    http::{Extensions, HeaderMap},
};
use std::net::{IpAddr, SocketAddr};

/// The address of a client; empty if it is not known, as inside of a connection with a phone.
#[derive(Clone, Default, Debug)]
pub struct Client(pub String);

/// Whether an address is one of a home or a data centre's own network, where a reverse proxy may be.
fn near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

impl Client {
    pub fn of(ext: &Extensions, headers: &HeaderMap) -> Client {
        match ext.get::<ConnectInfo<SocketAddr>>() {
            Some(ConnectInfo(a)) => Client(address(a.ip(), headers).to_string()),
            None => Client::default(),
        }
    }
}

/// A reverse proxy says in `X-Forwarded-For` who it speaks for, but anyone can send that. It counts only from a proxy nearby,
/// and of its list only the end: each proxy adds the address it sees itself, and what stands before may be made up.
fn address(peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    let peer = peer.to_canonical();
    if !near(peer) {
        return peer;
    }
    let listed: Vec<IpAddr> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map_while(|a| {
            let a = a.trim();
            // some add the port
            a.parse()
                .or_else(|_| a.parse::<SocketAddr>().map(|a| a.ip()))
                .ok()
        })
        .collect();
    let far = listed.iter().rev().find(|a| !near(**a));
    far.or(listed.last()).copied().unwrap_or(peer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_can_pass_for_another_address() {
        let from = |peer: &str, forwarded: &[&str]| {
            let mut h = HeaderMap::new();
            for f in forwarded {
                h.append("x-forwarded-for", f.parse().unwrap());
            }
            address(peer.parse().unwrap(), &h).to_string()
        };
        assert_eq!(from("203.0.113.9", &[]), "203.0.113.9");
        // straight from the internet, what it says about itself is worth nothing
        assert_eq!(from("203.0.113.9", &["198.51.100.1"]), "203.0.113.9");
        assert_eq!(from("172.18.0.2", &["203.0.113.9"]), "203.0.113.9");
        assert_eq!(from("::ffff:172.18.0.2", &["2001:db8::7"]), "2001:db8::7");
        // the client made up the first one, the proxy added the second
        assert_eq!(from("172.18.0.2", &["1.2.3.4, 203.0.113.9"]), "203.0.113.9");
        assert_eq!(
            from("172.18.0.2", &["1.2.3.4", "203.0.113.9, 10.0.0.3"]),
            "203.0.113.9"
        );
        // at home there is nobody from far away
        assert_eq!(from("172.18.0.2", &["192.168.1.20"]), "192.168.1.20");
        assert_eq!(from("192.168.1.20", &[]), "192.168.1.20");
        assert_eq!(from("172.18.0.2", &["203.0.113.9:4711"]), "203.0.113.9");
        assert_eq!(from("172.18.0.2", &["nonsense"]), "172.18.0.2");
    }
}
