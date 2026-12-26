//! One request for one map picture.
//!
//! No text of an error and no address leaves this module: an error of `ureq`
//! can hold the whole address, and [`Answer`] has no text to carry it.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;

/// Longest time to open a connection.
const CONNECT_TIME_LIMIT: Duration = Duration::from_secs(10);
/// Longest time of one request, from the start to the last byte of the body.
const REQUEST_TIME_LIMIT: Duration = Duration::from_secs(20);
/// Open connections that are kept for the next request, in total and per host.
const IDLE_CONNECTIONS: usize = 6;
/// Largest body of an answer that is read, in bytes.
const BODY_BYTE_LIMIT: u64 = 2 * 1024 * 1024;
/// Most bytes that are read of the body of an answer for a missing tile. A body
/// that is read to its end leaves the connection open for the next request.
const MISSING_BODY_BYTE_LIMIT: u64 = 4 * 1024;
/// Width and height of a map picture (a tile), in pixels.
const TILE_SIDE: u32 = 256;
/// Most memory that the decoder of one picture may take, in bytes.
const DECODE_BYTE_LIMIT: u64 = 4 * 1024 * 1024;
/// Name and version of the program, all that it says about itself.
const USER_AGENT: &str = concat!("rtklib2-gui/", env!("CARGO_PKG_VERSION"));

/// The environment variables that can name a proxy, in the order in which
/// `ureq` reads them.
const PROXY_VARIABLES: [&str; 6] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
];

/// What a request for one map picture gave.
#[derive(Debug, PartialEq)]
#[expect(
    clippy::enum_variant_names,
    reason = "\"no answer\" is one of the outcomes"
)]
pub(crate) enum Answer {
    Picture(egui::ColorImage),
    /// The service has no picture for this tile.
    Missing,
    /// The answer is no usable picture.
    Bad,
    /// The service does not serve this program.
    Refused,
    /// The service asks for a pause, with its length when it names one.
    Busy(Option<Duration>),
    /// No answer came.
    NoAnswer,
}

/// The client for requests to a map service. It takes a proxy from the usual
/// environment variables, as `ureq` does by default. There is none when a
/// proxy is set and no text of it can be read: a request without the proxy
/// would show the service the address of this computer next to the place that
/// is viewed.
pub(crate) fn client() -> Option<ureq::Agent> {
    let proxy = ureq::Proxy::try_from_env();
    // An empty variable counts as not set.
    let set = PROXY_VARIABLES
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|text| !text.is_empty()));
    if proxy.is_none() && set {
        return None;
    }
    Some(build_client(true, proxy, REQUEST_TIME_LIMIT))
}

// "ring" is marked deprecated because it has no post-quantum key exchange: a
// future quantum computer could read a recorded request. The other provider,
// aws-lc-rs, is a much larger C library.
#[expect(deprecated, reason = "the other provider is a much larger C library")]
fn build_client(https_only: bool, proxy: Option<ureq::Proxy>, time_limit: Duration) -> ureq::Agent {
    // The client has no TLS provider of its own: without this line it panics
    // at the first HTTPS request.
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .https_only(https_only)
        // A redirect is not followed: another host never gets the request.
        .max_redirects(0)
        // The status says what to do next, so it is not an error.
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_connect(Some(CONNECT_TIME_LIMIT))
        .timeout_global(Some(time_limit))
        .max_idle_connections(IDLE_CONNECTIONS)
        .max_idle_connections_per_host(IDLE_CONNECTIONS)
        .proxy(proxy)
        .tls_config(tls)
        .build()
        .new_agent()
}

/// Asks for the picture at `address` and waits for the answer.
pub(crate) fn fetch(client: &ureq::Agent, address: &str) -> Answer {
    // No test may reach a real service, also not by mistake.
    #[cfg(test)]
    assert!(
        address.starts_with("http://127.0.0.1:") || address.starts_with("https://127.0.0.1:"),
        "a test asked for an address outside this computer"
    );
    let Ok(mut response) = client.get(address).call() else {
        return Answer::NoAnswer;
    };
    match response.status().as_u16() {
        200 => {}
        404 | 410 => {
            let body = response.body_mut().with_config();
            drop(body.limit(MISSING_BODY_BYTE_LIMIT).read_to_vec());
            return Answer::Missing;
        }
        429 | 500..=599 => return Answer::Busy(pause(response.headers())),
        _ => return Answer::Refused,
    }
    // A page of a hotel network answers 200 with HTML. Its body is not read.
    let kind = response.body().mime_type().unwrap_or_default();
    if !["image/jpeg", "image/png"]
        .iter()
        .any(|picture| kind.eq_ignore_ascii_case(picture))
    {
        return Answer::Refused;
    }
    let body = response.body_mut().with_config().limit(BODY_BYTE_LIMIT);
    match body.read_to_vec() {
        Ok(bytes) => picture(&bytes).map_or(Answer::Bad, Answer::Picture),
        Err(ureq::Error::BodyExceedsLimit(_)) => Answer::Bad,
        Err(_) => Answer::NoAnswer,
    }
}

/// The pause that `Retry-After` names in seconds. Its date form gives none.
fn pause(headers: &ureq::http::HeaderMap) -> Option<Duration> {
    let seconds = headers.get("retry-after")?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// A JPEG or PNG picture of the size of a tile.
fn picture(bytes: &[u8]) -> Option<egui::ColorImage> {
    let decoded = decode(bytes).ok()?;
    if (decoded.width(), decoded.height()) != (TILE_SIDE, TILE_SIDE) {
        return None;
    }
    let side = TILE_SIDE as usize;
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [side, side],
        decoded.into_rgba8().as_raw(),
    ))
}

/// Decodes a JPEG or PNG picture within the limits of a tile.
fn decode(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    // The first bytes name the format, whatever the answer calls it.
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
    ) {
        let other = image::error::ImageFormatHint::Unknown;
        return Err(image::ImageError::Unsupported(other.into()));
    }
    // A few bytes can name a huge picture, so the limits hold before decoding.
    let mut limits = image::Limits::no_limits();
    limits.max_image_width = Some(TILE_SIDE);
    limits.max_image_height = Some(TILE_SIDE);
    limits.max_alloc = Some(DECODE_BYTE_LIMIT);
    reader.limits(limits);
    reader.decode()
}

/// A server on this computer that gives made answers, for tests.
#[cfg(test)]
pub(crate) mod test_server {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;

    /// What the server does with a request.
    #[derive(Clone)]
    pub(crate) enum Reply {
        /// Writes these bytes and closes.
        Bytes(Vec<u8>),
        /// Writes these bytes for each request of a connection and keeps it
        /// open.
        Kept(Vec<u8>),
        /// Writes nothing and waits for the client to give up.
        Silence,
    }

    pub(crate) struct Server {
        port: u16,
        heads: mpsc::Receiver<String>,
        matched: mpsc::Receiver<()>,
        accepted: Arc<AtomicUsize>,
    }

    /// Bytes that the server expects, and the bytes that it answers.
    pub(crate) type Step = (Vec<u8>, Vec<u8>);

    impl Server {
        /// Serves each connection with `reply` until the test process ends.
        pub(crate) fn start(reply: Reply) -> Self {
            Self::start_behind(Vec::new(), reply)
        }

        /// Like [`Server::start`], but each connection first goes through
        /// `steps`, as to a SOCKS proxy (RFC 1928, sections 3, 4 and 6, for
        /// version 5; version 4 has no RFC). Bytes other than expected close
        /// it.
        pub(crate) fn start_behind(steps: Vec<Step>, reply: Reply) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = listener.local_addr().expect("address").port();
            let (sender, heads) = mpsc::channel();
            let (reached, matched) = mpsc::channel();
            let accepted = Arc::new(AtomicUsize::new(0));
            let counted = accepted.clone();
            thread::spawn(move || {
                for mut stream in listener.incoming().map_while(Result::ok) {
                    counted.fetch_add(1, Ordering::SeqCst);
                    if pass(&mut stream, &steps, &reached) {
                        // A kept connection must not hold back the next one.
                        let (reply, sender) = (reply.clone(), sender.clone());
                        thread::spawn(move || serve(stream, &reply, &sender));
                    }
                }
            });
            Self {
                port,
                heads,
                matched,
                accepted,
            }
        }

        pub(crate) fn port(&self) -> u16 {
            self.port
        }

        /// The connections that were taken until now.
        pub(crate) fn accepted(&self) -> usize {
            self.accepted.load(Ordering::SeqCst)
        }

        /// How often a client went through all steps until now.
        pub(crate) fn matched(&self) -> usize {
            self.matched.try_iter().count()
        }

        pub(crate) fn address(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        /// The request heads that came in until now.
        pub(crate) fn heads(&self) -> Vec<String> {
            self.heads.try_iter().collect()
        }
    }

    /// Whether the client sent what `steps` expect. The report goes out before
    /// the last answer, so the test sees it when the client has that answer.
    fn pass(stream: &mut TcpStream, steps: &[Step], reached: &mpsc::Sender<()>) -> bool {
        for (number, (expected, answer)) in steps.iter().enumerate() {
            let mut got = vec![0; expected.len()];
            if stream.read_exact(&mut got).is_err() || got != *expected {
                return false;
            }
            if number + 1 == steps.len() {
                let _ = reached.send(());
            }
            if stream.write_all(answer).is_err() {
                return false;
            }
        }
        true
    }

    fn serve(mut stream: TcpStream, reply: &Reply, heads: &mpsc::Sender<String>) {
        let mut byte = [0];
        loop {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") && stream.read_exact(&mut byte).is_ok() {
                head.push(byte[0]);
            }
            // A kept connection ends when the client closes it.
            if matches!(reply, Reply::Kept(_)) && head.is_empty() {
                return;
            }
            // Before the answer, so the test sees the head when the client has
            // it.
            let _ = heads.send(String::from_utf8_lossy(&head).into_owned());
            match reply {
                // The client may close before it has read all.
                Reply::Bytes(bytes) => drop(stream.write_all(bytes)),
                Reply::Kept(bytes) if stream.write_all(bytes).is_ok() => continue,
                Reply::Kept(_) => {}
                Reply::Silence => drop(stream.read(&mut byte)),
            }
            return;
        }
    }

    /// The client of the program for plain HTTP, no proxy and `time_limit`.
    pub(crate) fn client(time_limit: std::time::Duration) -> ureq::Agent {
        super::build_client(false, None, time_limit)
    }

    /// An answer with this status line, these header lines and this body.
    pub(crate) fn answer(status: &str, headers: &[&str], body: &[u8]) -> Reply {
        let mut bytes = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
        for header in headers {
            bytes += &format!("{header}\r\n");
        }
        bytes += &format!("Content-Length: {}\r\n\r\n", body.len());
        Reply::Bytes([bytes.as_bytes(), body].concat())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};
    use std::net::TcpStream;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use eframe::egui::Color32;
    use image::error::LimitErrorKind;
    use image::{DynamicImage, ImageError, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

    use super::test_server::{Reply, Server, Step, answer};
    use super::{
        Answer, PROXY_VARIABLES, TILE_SIDE, USER_AGENT, build_client, client, decode, fetch,
    };

    const JPEG: &str = "Content-Type: image/jpeg";
    const PNG: &str = "Content-Type: image/png";
    /// Total time of a request of the test client.
    const TEST_TIME_LIMIT: Duration = Duration::from_secs(2);
    /// Red, green, blue and grey, one for each quarter of a picture.
    const QUARTERS: [[u8; 3]; 4] = [[200, 30, 30], [30, 200, 30], [30, 30, 200], [90, 90, 90]];

    /// The settings of the program, but for plain HTTP, no proxy and less time.
    fn test_client() -> ureq::Agent {
        build_client(false, None, TEST_TIME_LIMIT)
    }

    fn ask(reply: Reply) -> Answer {
        fetch(&test_client(), &Server::start(reply).address("/tile"))
    }

    fn bytes_of(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.into().write_to(&mut bytes, format).expect("encode");
        bytes.into_inner()
    }

    fn plain_png(side: u32) -> Vec<u8> {
        bytes_of(RgbImage::new(side, side), ImageFormat::Png)
    }

    fn picture_of(answer: Answer) -> eframe::egui::ColorImage {
        let Answer::Picture(picture) = answer else {
            panic!("no picture: {answer:?}");
        };
        assert_eq!(picture.resolution(), [TILE_SIDE as usize; 2]);
        picture
    }

    /// The steps of a SOCKS proxy of version 5 that is asked for 127.0.0.1 and
    /// `port` and answers with `reply` (0 is success).
    fn socks5_steps(port: u16, reply: u8) -> Vec<Step> {
        let mut connect = vec![5, 1, 0, 1, 127, 0, 0, 1];
        connect.extend(port.to_be_bytes());
        vec![
            (vec![5, 1, 0], vec![5, 0]),
            (connect, vec![5, reply, 0, 1, 0, 0, 0, 0, 0, 0]),
        ]
    }

    #[test]
    fn a_request_goes_through_a_socks_proxy() {
        let version4 = vec![(
            vec![4, 1, 0, 1, 127, 0, 0, 1, 0],
            vec![0, 90, 0, 0, 0, 0, 0, 0],
        )];
        for (kind, steps) in [("socks5", socks5_steps(1, 0)), ("socks4", version4)] {
            let server = Server::start_behind(steps, answer("404 Not Found", &[], b""));
            let proxy = format!("{kind}://127.0.0.1:{}", server.port());
            let proxy = ureq::Proxy::new(&proxy).expect("proxy");
            let client = build_client(false, Some(proxy), TEST_TIME_LIMIT);
            // Nobody listens at port 1: only the proxy can give this answer.
            let got = fetch(&client, "http://127.0.0.1:1/tile");
            assert_eq!(got, Answer::Missing, "{kind}");
            assert_eq!(server.matched(), 1, "{kind}");
            assert!(server.heads()[0].starts_with("GET /tile HTTP/1.1\r\n"));
        }
    }

    /// With `socks4` and `socks5` this computer looks up the name of a map
    /// service, with the others the proxy does, as the user guide says.
    #[test]
    fn the_kind_of_a_proxy_says_who_looks_up_the_name() {
        for (kind, here) in [
            ("socks4", true),
            ("socks5", true),
            ("socks4a", false),
            ("socks5h", false),
            ("http", false),
            ("https", false),
        ] {
            let proxy = ureq::Proxy::new(&format!("{kind}://127.0.0.1:1")).expect("proxy");
            assert_eq!(proxy.resolve_target(), here, "{kind}");
        }
    }

    /// Says to a child of a test what it is to check.
    const PROXY_CHILD: &str = "RTKLIB2_GUI_PROXY_CHILD";

    /// What the child of [`the_environment_names_the_proxy_of_the_client`]
    /// checks: there is no client, there is one, or a request for this port of
    /// 127.0.0.1 gets no answer.
    fn proxy_child(wanted: &str) {
        let client = client();
        match wanted {
            "none" => assert!(client.is_none()),
            "some" => assert!(client.is_some()),
            port => {
                let address = format!("https://127.0.0.1:{port}/tile");
                assert_eq!(fetch(&client.expect("client"), &address), Answer::NoAnswer);
            }
        }
    }

    /// Runs the test `test` of this module once more, in a program of its own
    /// with only `variables` as proxy settings. `wanted` tells it that it is
    /// the child.
    fn run_child(test: &str, wanted: &str, variables: &[(&str, &str)]) {
        let (_, module) = module_path!().split_once("::").expect("module");
        let name = format!("{module}::{test}");
        let mut child = Command::new(std::env::current_exe().expect("this program"));
        child.args(["--exact", &name, "--test-threads=1"]);
        for name in PROXY_VARIABLES.iter().chain(&["NO_PROXY", "no_proxy"]) {
            child.env_remove(name);
        }
        child.envs(variables.iter().copied());
        let output = child.env(PROXY_CHILD, wanted).output().expect("child");
        let text = String::from_utf8_lossy(&output.stdout);
        // A wrong name would pass with no test.
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{variables:?}: {text}"
        );
    }

    /// The environment of a running test cannot be changed safely, so the test
    /// starts its own program for each case.
    #[test]
    fn the_environment_names_the_proxy_of_the_client() {
        if let Ok(wanted) = std::env::var(PROXY_CHILD) {
            return proxy_child(&wanted);
        }
        let test = "the_environment_names_the_proxy_of_the_client";
        let http = "http://127.0.0.1:1";
        let unreadable = "socks5//127.0.0.1:1";
        run_child(test, "none", &[("ALL_PROXY", unreadable)]);
        run_child(test, "none", &[("https_proxy", "ftp://127.0.0.1:1")]);
        run_child(test, "some", &[("ALL_PROXY", "")]);
        run_child(
            test,
            "some",
            &[("ALL_PROXY", unreadable), ("HTTPS_PROXY", http)],
        );

        // The whole way: the client of the program asks the proxy, the proxy
        // refuses, and nobody goes to the target without it.
        let target = Server::start(Reply::Silence);
        // 5: connection refused.
        let steps = socks5_steps(target.port(), 5);
        let proxy = Server::start_behind(steps, Reply::Silence);
        let text = format!("socks5://127.0.0.1:{}", proxy.port());
        run_child(test, &target.port().to_string(), &[("ALL_PROXY", &text)]);
        assert_eq!(proxy.matched(), 1);
        // The server takes connections in order. So when the head of this one
        // is there, every connection before it is counted.
        let mut own = TcpStream::connect(("127.0.0.1", target.port())).expect("connect");
        own.write_all(b"own\r\n\r\n").expect("write");
        let start = Instant::now();
        let mut heads = Vec::new();
        while !heads.iter().any(|head| head == "own\r\n\r\n") {
            assert!(start.elapsed() < Duration::from_secs(5), "{heads:?}");
            std::thread::sleep(Duration::from_millis(10));
            heads.extend(target.heads());
        }
        assert_eq!(target.accepted(), 1);
    }

    #[test]
    fn a_jpeg_picture_keeps_its_colours() {
        let half = TILE_SIDE / 2;
        let made = RgbImage::from_fn(TILE_SIDE, TILE_SIDE, |x, y| {
            Rgb(QUARTERS[(x / half + 2 * (y / half)) as usize])
        });
        let body = bytes_of(made, ImageFormat::Jpeg);
        let picture = picture_of(ask(answer("200 OK", &[JPEG], &body)));
        for (quarter, colour) in QUARTERS.iter().enumerate() {
            let middle = |step: usize| (step as u32 * half + half / 2) as usize;
            let pixel = picture[(middle(quarter % 2), middle(quarter / 2))];
            for (got, wanted) in pixel.to_array().into_iter().zip(*colour) {
                assert!(got.abs_diff(wanted) <= 8, "{quarter}: {pixel:?}");
            }
        }
    }

    #[test]
    fn a_png_picture_keeps_colours_and_transparency() {
        let alpha = [0, 128, 255];
        let made = RgbaImage::from_fn(TILE_SIDE, TILE_SIDE, |x, _| {
            Rgba([10, 120, 250, alpha[x as usize % 3]])
        });
        let body = bytes_of(made, ImageFormat::Png);
        // The case of the letters in a type name does not count.
        let reply = answer("200 OK", &["Content-Type: Image/PNG"], &body);
        let picture = picture_of(ask(reply));
        for (x, alpha) in alpha.into_iter().enumerate() {
            let wanted = Color32::from_rgba_unmultiplied(10, 120, 250, alpha);
            assert_eq!(picture[(x, 7)], wanted);
        }
    }

    #[test]
    fn a_request_says_only_path_host_and_program() {
        let server = Server::start(answer("404 Not Found", &[], b""));
        let address = server.address("/tile/3/2/1?blankTile=false");
        fetch(&test_client(), &address);
        let heads = server.heads();
        assert_eq!(heads.len(), 1);
        let mut lines = heads[0].trim_end().split("\r\n");
        assert_eq!(
            lines.next(),
            Some("GET /tile/3/2/1?blankTile=false HTTP/1.1")
        );
        let headers: Vec<(String, &str)> = lines
            .map(|line| line.split_once(": ").expect("header"))
            .map(|(name, value)| (name.to_ascii_lowercase(), value))
            .collect();
        let agent = format!("rtklib2-gui/{}", env!("CARGO_PKG_VERSION"));
        assert!(headers.contains(&("user-agent".into(), agent.as_str())));
        assert_eq!(USER_AGENT, agent);
        for (name, _) in &headers {
            assert!(["host", "user-agent", "accept"].contains(&name.as_str()));
        }
    }

    #[test]
    fn a_tile_that_the_service_lacks_is_missing() {
        let page = &["Content-Type: text/html"];
        let not_found = answer("404 Not Found", page, b"<html></html>");
        assert_eq!(ask(not_found), Answer::Missing);
        assert_eq!(ask(answer("410 Gone", &[], b"")), Answer::Missing);
    }

    #[test]
    fn missing_tiles_share_a_connection_when_their_body_is_short() {
        // The overlays of the service answer 404 with 236 bytes at sea.
        for (status, length, connections) in [
            ("404 Not Found", 236, 1),
            ("410 Gone", 4096, 1),
            ("404 Not Found", 8192, 2),
        ] {
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n");
            let reply = Reply::Kept([head.into_bytes(), vec![b'a'; length]].concat());
            let server = Server::start(reply);
            let client = test_client();
            for _ in 0..2 {
                assert_eq!(fetch(&client, &server.address("/tile")), Answer::Missing);
            }
            assert_eq!(server.heads().len(), 2, "{length}");
            assert_eq!(server.accepted(), connections, "{length}");
        }
    }

    #[test]
    fn a_refusal_or_a_redirect_is_not_followed() {
        for status in ["403 Forbidden", "401 Unauthorized", "204 No Content"] {
            assert_eq!(ask(answer(status, &[], b"")), Answer::Refused);
        }
        let other = Server::start(answer("404 Not Found", &[], b""));
        let location = format!("Location: {}", other.address("/tile"));
        let moved = answer("302 Found", &[&location], b"");
        assert_eq!(ask(moved), Answer::Refused);
        assert_eq!(other.heads(), Vec::<String>::new());
    }

    #[test]
    fn a_busy_service_names_a_pause_or_none() {
        let limited = answer("429 Too Many Requests", &["Retry-After: 7"], b"");
        assert_eq!(ask(limited), Answer::Busy(Some(Duration::from_secs(7))));
        let date = "Retry-After: Wed, 21 Oct 2015 07:28:00 GMT";
        for reply in [
            answer("429 Too Many Requests", &[date], b""),
            answer("500 Internal Server Error", &[], b""),
            answer("503 Service Unavailable", &[], b""),
        ] {
            assert_eq!(ask(reply), Answer::Busy(None));
        }
    }

    #[test]
    fn a_page_in_place_of_a_picture_is_a_refusal() {
        // The body is shorter than announced: reading it would give no answer.
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 99\r\n\r\n<html>";
        assert_eq!(ask(Reply::Bytes(page.into())), Answer::Refused);
        assert_eq!(ask(answer("200 OK", &[], b"")), Answer::Refused);
    }

    #[test]
    fn an_unusable_picture_is_bad() {
        // A good picture with 3 MiB behind it: only the limit refuses it.
        let mut long = plain_png(TILE_SIDE);
        long.resize(3 * 1024 * 1024, 0);
        let gif = b"GIF89a\x00\x01\x00\x01\x00\x00\x00;";
        for (kind, body) in [
            (PNG, long),
            (PNG, plain_png(TILE_SIDE / 2)),
            (PNG, plain_png(TILE_SIDE * 2)),
            (JPEG, b"no picture at all".to_vec()),
            (PNG, gif.to_vec()),
        ] {
            assert_eq!(ask(answer("200 OK", &[kind], &body)), Answer::Bad);
        }
    }

    fn limit_of(bytes: &[u8]) -> LimitErrorKind {
        match decode(bytes) {
            Err(ImageError::Limits(error)) => error.kind(),
            other => panic!("no limit: {:?}", other.map(|picture| picture.width())),
        }
    }

    /// CRC-32 of a PNG chunk (PNG specification, annex D).
    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
            })
        })
    }

    #[test]
    fn a_small_file_cannot_make_the_program_take_much_memory() {
        // A 1 x 1 PNG whose header then names 20,000 x 20,000 pixels. After
        // the 8 bytes of the signature and 4 of the length, the header chunk
        // has its type at 12, width at 16, height at 20 and checksum at 29.
        let mut huge = bytes_of(image::GrayImage::new(1, 1), ImageFormat::Png);
        huge[16..20].copy_from_slice(&20_000_u32.to_be_bytes());
        huge[20..24].copy_from_slice(&20_000_u32.to_be_bytes());
        let checksum = crc32(&huge[12..29]);
        huge[29..33].copy_from_slice(&checksum.to_be_bytes());
        assert!(huge.len() < 100);
        assert!(matches!(limit_of(&huge), LimitErrorKind::DimensionError));

        // A picture of the right size with 3 MiB of text before its pixels.
        // The decoder keeps a text twice while it reads it, so this passes
        // the memory limit. The pixels of a tile alone cannot reach it.
        let mut text = b"tEXtComment\0".to_vec();
        text.resize(text.len() + 3 * 1024 * 1024, b'a');
        let length = u32::try_from(text.len() - 4).expect("short chunk");
        let mut chunk = length.to_be_bytes().to_vec();
        chunk.extend_from_slice(&text);
        chunk.extend_from_slice(&crc32(&text).to_be_bytes());
        let mut wordy = plain_png(TILE_SIDE);
        // The text goes behind the header chunk, which ends at byte 33.
        wordy.splice(33..33, chunk);
        assert!(matches!(
            limit_of(&wordy),
            LimitErrorKind::InsufficientMemory
        ));
    }

    #[test]
    fn a_broken_or_absent_answer_is_no_answer() {
        let body = plain_png(TILE_SIDE);
        let Reply::Bytes(mut cut) = answer("200 OK", &[PNG], &body) else {
            unreachable!("answer gives bytes");
        };
        cut.truncate(cut.len() - body.len() / 2);
        assert_eq!(ask(Reply::Bytes(cut)), Answer::NoAnswer);
        assert_eq!(ask(Reply::Bytes(Vec::new())), Answer::NoAnswer);

        // Port 1 is never given to a server that binds port 0.
        let nobody = "http://127.0.0.1:1/tile";
        assert_eq!(fetch(&test_client(), nobody), Answer::NoAnswer);

        let start = Instant::now();
        assert_eq!(ask(Reply::Silence), Answer::NoAnswer);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_https_request_has_a_tls_provider() {
        // A client without a provider panics here.
        let server = Server::start(Reply::Silence);
        let address = server.address("/tile").replacen("http", "https", 1);
        assert_eq!(fetch(&test_client(), &address), Answer::NoAnswer);
    }

    #[test]
    fn the_client_of_the_program_sends_nothing_over_plain_http() {
        // A child, as the proxy settings of this computer must not count.
        if std::env::var_os(PROXY_CHILD).is_none() {
            let test = "the_client_of_the_program_sends_nothing_over_plain_http";
            return run_child(test, "plain", &[]);
        }
        let server = Server::start(answer("404 Not Found", &[], b""));
        let address = server.address("/tile");
        let client = client().expect("no proxy, or one that can be read");
        assert_eq!(fetch(&client, &address), Answer::NoAnswer);
        assert_eq!(server.heads(), Vec::<String>::new());
    }
}
