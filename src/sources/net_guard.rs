//! Keeps every outgoing HTTP request off loopback, private, and other non-public addresses.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use reqwest::{
    ClientBuilder,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect,
};
use url::{Host, Url};

// why: reqwest's default limit, which a custom policy replaces
const MAX_REDIRECTS: usize = 10;

/// Applies the guards to a client.
// why: `/play` accepts any http(s) URL, so no request may reach the host's own network
pub(super) fn guarded(builder: ClientBuilder) -> ClientBuilder {
    builder
        .dns_resolver(Arc::new(PublicResolver))
        .redirect(redirect_policy())
}

/// Resolves names with the system resolver, keeping only public addresses.
// why: checking at resolve time also covers redirects and names that point at private IPs
#[derive(Debug)]
struct PublicResolver;

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|addr| is_public(addr.ip()))
                .collect();
            if addrs.is_empty() {
                return Err("host has no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

/// Follows redirects like reqwest's default, but never to a non-public IP literal.
fn redirect_policy() -> redirect::Policy {
    redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if host_allowed(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirect to a non-public address")
        }
    })
}

/// Whether `url` may be fetched. Domain names are checked later, by [`PublicResolver`].
// why: reqwest connects to IP literals directly, without asking the resolver
pub(super) fn host_allowed(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(_)) => true,
        Some(Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
        None => false,
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map_or_else(|| is_public_v6(ip), is_public_v4),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    let this_network = a == 0;
    let shared_cgnat = a == 100 && (64..128).contains(&b);
    let benchmarking = a == 198 && (b == 18 || b == 19);
    let reserved = a >= 240;
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.is_multicast()
        || this_network
        || shared_cgnat
        || benchmarking
        || reserved)
}

// why: only 2000::/3 is global unicast; within it, Teredo (2001::/32) and 6to4 (2002::/16)
// can tunnel to IPv4 addresses, and 2001:db8::/32 is for documentation
fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [a, b, ..] = ip.segments();
    (0x2000..0x4000).contains(&a) && a != 0x2002 && !(a == 0x2001 && (b == 0 || b == 0x0db8))
}

#[cfg(test)]
mod tests {
    use reqwest::Client;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    /// Answers `/hop` with a redirect to `/` on `location_host`, and anything else with 200.
    async fn serve_redirects(listener: TcpListener, location_host: String) {
        let port = listener.local_addr().unwrap().port();
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let read = socket.read(&mut request).await.unwrap();
            let response = if request[..read].starts_with(b"GET /hop ") {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{location_host}:{port}/\r\nContent-Length: 0\r\n\r\n"
                )
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned()
            };
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    }

    async fn follow_hop(location_host: &str) -> Result<reqwest::Response, reqwest::Error> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve_redirects(listener, location_host.to_owned()));
        // why: `resolve` pins this one name, standing in for a public host that redirects
        let client = guarded(Client::builder().no_proxy().resolve("radio.test", addr))
            .build()
            .unwrap();
        client
            .get(format!("http://radio.test:{}/hop", addr.port()))
            .send()
            .await
    }

    #[tokio::test]
    async fn redirects_to_private_ip_literals_are_refused() {
        let error = follow_hop("127.0.0.1").await.unwrap_err();
        assert!(error.is_redirect(), "{error:?}");
    }

    #[tokio::test]
    async fn redirects_to_allowed_hosts_are_followed() {
        let response = follow_hop("radio.test").await.unwrap();
        assert_eq!(response.status(), 200);
    }

    #[test]
    fn local_and_private_addresses_are_not_public() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn internet_addresses_are_public() {
        for ip in [
            "1.1.1.1",
            "185.82.20.1",
            "2606:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn ip_literal_urls_are_checked_and_domains_left_to_the_resolver() {
        let allowed = |url: &str| host_allowed(&Url::parse(url).unwrap());
        assert!(!allowed("http://127.0.0.1:8080/stream"));
        assert!(!allowed("http://[::1]/stream"));
        assert!(!allowed("http://2130706433/stream"));
        assert!(allowed("http://1.1.1.1/stream"));
        assert!(allowed("http://localhost/stream"));
    }
}
