//! Sign-in to the Web API: Authorization Code with PKCE, no secret. The
//! browser comes back to a listener on this computer that lives only as long
//! as the sign-in.

use std::time::Duration;

use base64::Engine;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::{Error, SCOPES};

/// The port in the redirect URI the user registers. Spotify accepts any port on
/// a loopback address with PKCE, so another one is used when this one is taken.
pub const PORT: u16 = 43827;
const PATH: &str = "/callback";
const MAX_REQUEST: usize = 16 * 1024;

pub struct Login {
    pub url: String,
    pub client_id: String,
    pub redirect: String,
    pub verifier: String,
    state: String,
    listener: TcpListener,
}

fn random() -> String {
    // 244 bits from the system's generator, in characters PKCE allows.
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let hi = (bytes.next()? as char).to_digit(16)?;
                let lo = (bytes.next()? as char).to_digit(16)?;
                (hi * 16 + lo) as u8
            }
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

/// What a request to the listener means.
#[derive(PartialEq)]
enum Answer {
    Code(String),
    Refused(String),
    /// Not Spotify's answer to this sign-in: another page, a favicon, a wrong
    /// `state`. Ignored, so that it cannot end the sign-in either.
    Other,
}

fn read_answer(request: &str, state: &str) -> Answer {
    let target = request
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.split(' ').next());
    let Some((PATH, query)) = target.and_then(|t| t.split_once('?')) else {
        return Answer::Other;
    };
    let get = |name: &str| {
        query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == name)
            .and_then(|(_, v)| decode(v))
    };
    if get("state").as_deref() != Some(state) {
        return Answer::Other;
    }
    match (get("error"), get("code")) {
        (Some(e), _) => Answer::Refused(e),
        (None, Some(c)) if !c.is_empty() => Answer::Code(c),
        _ => Answer::Other,
    }
}

async fn read_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let read = async {
        while buf.len() < MAX_REQUEST && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut chunk).await {
                Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                _ => break,
            }
        }
    };
    // A browser may open a connection ahead of time and say nothing.
    let _ = tokio::time::timeout(Duration::from_secs(2), read).await;
    String::from_utf8_lossy(&buf).into_owned()
}

async fn reply(stream: &mut TcpStream, status: &str, message: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>dsone</title>\
         <body style=\"font:16px sans-serif;margin:4em;text-align:center\"><p>{message}</p>"
    );
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let send = async {
        let _ = stream.write_all(answer.as_bytes()).await;
        let _ = stream.shutdown().await;
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), send).await;
}

impl Login {
    pub async fn new(accounts: &str, client_id: &str) -> Result<Self, Error> {
        let listener = match TcpListener::bind(("127.0.0.1", PORT)).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(|e| Error::Network(e.to_string()))?,
        };
        let port = listener
            .local_addr()
            .map_err(|e| Error::Network(e.to_string()))?
            .port();
        let redirect = format!("http://127.0.0.1:{port}{PATH}");
        let (verifier, state) = (random(), random());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        let url = format!(
            "{accounts}/authorize?client_id={}&response_type=code&redirect_uri={}&state={state}\
             &scope={}&code_challenge_method=S256&code_challenge={challenge}",
            encode(client_id),
            encode(&redirect),
            encode(SCOPES),
        );
        Ok(Self {
            url,
            client_id: client_id.to_string(),
            redirect,
            verifier,
            state,
            listener,
        })
    }

    /// Waits for the browser to come back with the authorization code.
    pub async fn code(&self) -> Result<String, Error> {
        loop {
            let (mut stream, _) = self
                .listener
                .accept()
                .await
                .map_err(|e| Error::Network(e.to_string()))?;
            let request = read_request(&mut stream).await;
            match read_answer(&request, &self.state) {
                Answer::Code(code) => {
                    reply(&mut stream, "200 OK", "You can go back to dsone.").await;
                    return Ok(code);
                }
                Answer::Refused(why) => {
                    reply(&mut stream, "200 OK", "Nothing was connected.").await;
                    return Err(if why == "access_denied" {
                        Error::Declined
                    } else {
                        // A word such as `invalid_scope`, from Spotify.
                        Error::BadApp(why.chars().take(80).collect())
                    });
                }
                Answer::Other => reply(&mut stream, "404 Not Found", "Nothing here.").await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_spotifys_own_answer_counts() {
        let read = |l: &str| read_answer(&format!("{l} HTTP/1.1\r\nHost: x\r\n\r\n"), "good");
        assert!(read("GET /callback?code=a%2Bb&state=good") == Answer::Code("a+b".into()));
        assert!(
            read("GET /callback?error=access_denied&state=good")
                == Answer::Refused("access_denied".into())
        );
        for l in [
            "GET /callback?code=a&state=bad",
            "GET /callback?code=a",
            "GET /callback?error=access_denied",
            "GET /callback?code=&state=good",
            "GET /callback?code=%zz&state=good",
            "GET /callback",
            "GET /favicon.ico",
            "GET /other?code=a&state=good",
            "POST /callback?code=a&state=good",
            "",
        ] {
            assert!(read(l) == Answer::Other, "{l}");
        }
    }

    #[test]
    fn encoding_round_trips() {
        assert_eq!(encode("a b:é"), "a%20b%3A%C3%A9");
        assert_eq!(decode(&encode("a b:é/+")).as_deref(), Some("a b:é/+"));
        assert_eq!(decode("%"), None);
    }
}
