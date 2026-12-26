//! Opens a page the user is about to send, to make the card under its link.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ureq::Agent;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::link::Card;
use crate::text::pages;

const LARGEST_PAGE: u64 = 700_000;
const LARGEST_PICTURE: u64 = 4_000_000;

/// Gives up addresses inside the home or office network, so no link can make
/// this computer knock on the router's door. Being part of the connection
/// itself, it also covers every redirect.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut allowed = self.empty();
        found.iter().filter(|address| is_public(address.ip())).for_each(|address| allowed.push(*address));
        if allowed.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(allowed) }
    }
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(address) => is_public_v4(address),
            None => is_public_v6(address),
        },
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_documentation()
        || first == 0
        || first >= 240
        // Shared by providers, and set aside for tests.
        || (first == 100 && (64..128).contains(&second))
        || (first == 198 && (18..20).contains(&second)))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    // Only this block is handed out for the internet. The rest includes
    // home networks and ways of wrapping older addresses.
    let first = address.segments()[0];
    (0x2000..0x4000).contains(&first) && first != 0x2002 && address.segments()[..2] != [0x2001, 0]
}

pub fn fetch(address: &str) -> Option<Card> {
    let config = Agent::config_builder()
        .https_only(true)
        .max_redirects(4)
        .timeout_global(Some(Duration::from_secs(8)))
        // Says nothing about who is asking.
        .user_agent("Mozilla/5.0 (compatible; LinkPreview/1.0)")
        .build();
    let agent = Agent::with_parts(config, DefaultConnector::default(), PublicOnly::default());
    let mut response = agent.get(address).header("accept", "text/html").call().ok()?;
    let is_page = response.headers().get("content-type").and_then(|kind| kind.to_str().ok()).is_some_and(|kind| {
        kind.trim_start().to_ascii_lowercase().starts_with("text/html")
    });
    if !is_page {
        return None;
    }
    // A long page is read only up to the limit; its description comes first.
    let mut page = Vec::new();
    let mut reader = std::io::Read::take(response.body_mut().as_reader(), LARGEST_PAGE);
    std::io::Read::read_to_end(&mut reader, &mut page).ok()?;
    let about = pages::about(&String::from_utf8_lossy(&page))?;
    let picture = about.picture.and_then(|found| pages::full_address(address, &found)).and_then(|picture| {
        let mut response = agent.get(&picture).call().ok()?;
        response.body_mut().with_config().limit(LARGEST_PICTURE).read_to_vec().ok()
    });
    Some(Card { title: about.title, detail: about.detail, picture })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_inside_the_network_are_refused() {
        for address in [
            "127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.5.4", "169.254.169.254", "100.64.0.1", "0.0.0.0",
            "224.0.0.1", "255.255.255.255", "::1", "fe80::1", "fc00::1", "::ffff:192.168.1.1", "2002:c0a8:101::",
            "2001:0:1::", "64:ff9b::a00:1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in ["8.8.8.8", "93.184.216.34", "2606:4700::1111"] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }

    /// Needs the internet: `cargo test --lib preview -- --ignored`.
    #[test]
    #[ignore]
    fn real_pages_make_cards() {
        assert_eq!(fetch("https://example.com/").unwrap().title, "Example Domain");
        let card = fetch("https://www.rust-lang.org/").unwrap();
        assert!(card.title.contains("Rust") && !card.detail.is_empty());
        assert!(card.picture.is_some_and(|picture| picture.len() > 1_000));
        assert!(fetch("https://no-such-place.invalid/").is_none());
    }

    #[test]
    fn a_server_on_this_computer_is_never_reached() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let port = server.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost", "[::1]"] {
            assert!(fetch(&format!("https://{host}:{port}/")).is_none());
        }
        assert!(fetch("http://example.com/").is_none(), "only https");
        assert!(server.accept().is_err(), "nobody knocked");
    }
}
