//! Port 0 for `http_listen` and `ws_listen` (the repair of the bind race of the test servers). The test
//! starts the real binary with both ports 0.

mod support;

use support::{pack, parse_listening, spawn_server, test_dir};
use turts_net_protocol::Advertisement;

fn port(address: &str) -> u16 {
    address
        .rsplit(':')
        .next()
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("no port in {address}"))
}

/// A server with both ports 0 binds two different ports that are not 0, names them in its `LISTENING` line,
/// answers on the HTTP port that the line names, and builds the URLs of the advertisement with that port (the
/// `public_url` of the config has port 0 too). Red when the server prints the configured port 0 (the `ws`
/// check), when it does not put the real port into `public_url` (the `lockfile_url` check), or when two
/// servers started at the same time get the same port.
#[test]
fn a_server_with_port_zero_names_the_ports_that_it_bound() {
    let dir = test_dir("port_zero");
    let tar = pack("base", &dir);
    let first = spawn_server(&tar, &[]);
    let second = spawn_server(&tar, &[]);
    for server in [&first, &second] {
        let (http, ws) = parse_listening(&server.log()).expect("the LISTENING line");
        assert_ne!(port(&http), 0, "{http}");
        assert_ne!(
            port(&ws),
            0,
            "the line names the WebSocket port that was bound: {ws}"
        );
        assert_ne!(http, ws);
        assert_eq!(server.http_url, format!("http://{http}"));
        let text = ureq::get(&format!("{}/advertisement.json", server.http_url))
            .call()
            .expect("the HTTP port answers")
            .body_mut()
            .read_to_string()
            .expect("an advertisement");
        let advertisement: Advertisement = serde_json::from_str(&text).expect("an advertisement");
        assert_eq!(
            advertisement.lockfile_url,
            format!("{}/lockfile.json", server.http_url),
            "public_url takes the real port"
        );
    }
    assert_ne!(first.http_url, second.http_url);
    assert_ne!(first.ws_addr, second.ws_addr);
}

/// The line parser reads the first `LISTENING` line and nothing else.
#[test]
fn the_listening_line_is_parsed() {
    assert_eq!(
        parse_listening("turts_server: x\nLISTENING http=127.0.0.1:4000 ws=127.0.0.1:4001\n"),
        Some(("127.0.0.1:4000".to_string(), "127.0.0.1:4001".to_string()))
    );
    assert_eq!(parse_listening("LISTENING http=127.0.0.1:4000\n"), None);
    assert_eq!(parse_listening("nothing\n"), None);
}
