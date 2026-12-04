//! GameBanana (apiv11) integration: browsing, caching, downloads and updates.

use std::sync::LazyLock;

pub mod cache;
pub mod client;
pub mod commands;
pub mod description;
pub mod download;
pub mod gamebanana;
pub mod model;

/// GameBanana game ID for Zenless Zone Zero.
pub const GAME_ID: u64 = 19567;

/// Public project/contact page included in the User-Agent so GameBanana can
/// reach the maintainer instead of silently blocking the app. Replace this with
/// the repository or support page if it changes.
pub const CONTACT_URL: &str = "https://github.com/loaf684/zzmm";

/// GameBanana asks API users to identify themselves; a stable UA also lets them
/// contact us instead of blocking the app outright.
pub static USER_AGENT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "ZZMM/{} (ZZMI mod manager; +{})",
        env!("CARGO_PKG_VERSION"),
        CONTACT_URL
    )
});

#[cfg(test)]
pub(crate) mod test_http {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    /// Serve one HTTP/1.1 response on 127.0.0.1 and hand back its URL.
    ///
    /// With `content_length: None` the body is delimited only by the connection
    /// closing, which is exactly the "server that omits the length" case the
    /// streaming caps must handle.
    ///
    /// The join handle yields how many body bytes were actually written before
    /// the client stopped reading. A capped client gives up early, so the count
    /// stays far below the body length; an unbounded one drains the whole body.
    pub fn serve_once(body: Vec<u8>, content_length: Option<usize>) -> (String, JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let url = format!("http://{}/", listener.local_addr().expect("local address"));

        let handle = std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return 0;
            };
            // Read the request head so the client is not still writing when the
            // response arrives. The request body is always empty for a GET.
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request);

            let mut head = String::from("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n");
            if let Some(length) = content_length {
                head.push_str(&format!("Content-Length: {length}\r\n"));
            }
            head.push_str("Connection: close\r\n\r\n");

            if socket.write_all(head.as_bytes()).is_err() {
                return 0;
            }

            // Write in slices so a client that stops reading is noticed instead
            // of the whole body landing in the socket buffer.
            let mut written = 0usize;
            for chunk in body.chunks(8 * 1024) {
                if socket.write_all(chunk).is_err() {
                    break;
                }
                written += chunk.len();
            }
            written
        });

        (url, handle)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn user_agent_includes_the_contact_url() {
        assert!(super::USER_AGENT.contains(super::CONTACT_URL));
    }
}
