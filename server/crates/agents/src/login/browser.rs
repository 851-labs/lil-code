//! Bind the exact loopback callback before opening the browser. A random
//! single-use launch path keeps the provider URL out of command arguments,
//! service receipts and the public API. This is not a general HTTP proxy.

use super::{Agent, Answer, Error, challenge::Challenge};
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{self, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{
    convert::Infallible,
    future::pending,
    net::{Ipv4Addr, Ipv6Addr},
    sync::Mutex,
    time::Duration,
};
use tokio::{net::TcpListener, time::timeout};

/// A short-lived callback on the controlling device. Drop it to close the ports.
pub struct Browser {
    request: Challenge,
    launch: String,
    ipv4: TcpListener,
    ipv6: Option<TcpListener>,
}

#[derive(Default)]
struct State {
    launched: bool,
    answer: Option<Result<Answer, Error>>,
}

type Reply = Response<Full<Bytes>>;

fn page(status: StatusCode, message: &'static str) -> Reply {
    let mut response = Response::new(Full::new(Bytes::from_static(message.as_bytes())));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'"),
    );
    response
}

// Strip the provider's single-use query from the visible address and this
// history entry. Only the fixed script below is allowed. No browser or
// provider data is interpolated into the document.
fn returned() -> Reply {
    let mut response = page(
        StatusCode::OK,
        concat!(
            "<!doctype html><meta charset=utf-8><title>Lil Code</title>",
            "<script>history.replaceState(null,'','/complete')</script>",
            "<p>Return to Lil Code to check sign-in. You can close this tab.</p>"
        ),
    );
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
        "default-src 'none'; frame-ancestors 'none'; script-src 'sha256-NAt9JyhmCdvVN4GeQSj2SqRKx4Gyt7DE1JDE37MPPl0='"
    ));
    response
}

impl Browser {
    /// Validate the CLI's request and reserve the callback on loopback only.
    /// The caller limits the lifetime of the entire handoff.
    pub async fn bind(agent: Agent, url: &str) -> Result<Self, Error> {
        let request = Challenge::parse(agent, url)?;
        let ipv4 = TcpListener::bind((Ipv4Addr::LOCALHOST, request.port))
            .await
            .map_err(|_| Error::PortBusy)?;
        let ipv6 = if request.host == "localhost" {
            match TcpListener::bind((Ipv6Addr::LOCALHOST, request.port)).await {
                Ok(listener) => Some(listener),
                Err(err) if err.kind() == std::io::ErrorKind::AddrNotAvailable => None,
                Err(_) => return Err(Error::PortBusy),
            }
        } else {
            None
        };
        Ok(Self {
            request,
            ipv4,
            ipv6,
            launch: format!("/login/{}", crate::uid()),
        })
    }

    /// This local URL may be opened once by the initiating owner.
    pub fn launch_url(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.request.port, self.launch)
    }

    fn handle(&self, request: &Request<Incoming>, state: &mut State) -> Option<Reply> {
        let uri = request.uri();
        if request.method() != Method::GET || uri.authority().is_some() || state.answer.is_some() {
            return None;
        }
        let host = request.headers().get(header::HOST)?.to_str().ok()?;
        if !state.launched {
            if uri.path() != self.launch
                || uri.query().is_some()
                || host != format!("127.0.0.1:{}", self.request.port)
            {
                return None;
            }
            let mut response = page(StatusCode::FOUND, "");
            let mut location = HeaderValue::from_str(&self.request.url).ok()?;
            location.set_sensitive(true);
            response.headers_mut().insert(header::LOCATION, location);
            state.launched = true;
            return Some(response);
        }
        if uri.path() != self.request.path
            || host != format!("{}:{}", self.request.host, self.request.port)
        {
            return None;
        }
        state.answer = Some(self.request.reply(uri.query()?)?);
        Some(returned())
    }

    /// Receive one matching callback. Unrelated browser requests are ignored.
    pub async fn wait(self) -> Result<Answer, Error> {
        let state = Mutex::new(State::default());
        loop {
            let connection = tokio::select! {
                result = self.ipv4.accept() => result,
                result = async {
                    match &self.ipv6 {
                        Some(listener) => listener.accept().await,
                        None => pending().await,
                    }
                } => result,
            };
            let (stream, _) = connection.map_err(|_| Error::Failed)?;
            let service = service_fn(|request| {
                let response = state
                    .lock()
                    .ok()
                    .and_then(|mut s| self.handle(&request, &mut s))
                    .unwrap_or_else(|| page(StatusCode::NOT_FOUND, "Unknown or expired sign-in."));
                std::future::ready(Ok::<_, Infallible>(response))
            });
            let mut http = http1::Builder::new();
            http.keep_alive(false)
                .max_headers(48)
                .max_buf_size(16 * 1024);
            let _ = timeout(
                Duration::from_secs(2),
                http.serve_connection(TokioIo::new(stream), service),
            )
            .await;
            if let Some(answer) = state.lock().map_err(|_| Error::Failed)?.answer.take() {
                return answer;
            }
        }
    }
}
