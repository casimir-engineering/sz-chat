//! Plain HTTPS calls to a relay's own pages (HTTP/1.1, one connection kept between calls): the system's routes and the
//! same TLS and server check as the host connection ([`super::websocket`]). It follows no redirect, sends no cookie and
//! no `User-Agent`, and says nothing in the log. Every call blocks: run it off the owner's thread.

use std::io::{Error, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use szfriends_datachannel_sys::tls::TlsStream;

pub use szfriends_datachannel_sys::tls::Roots;

const CONNECT: Duration = Duration::from_secs(10);
/// Added to a call's own wait for the rest of the answer.
const BODY: Duration = Duration::from_secs(60);
const HEAD_MAX: usize = 16 * 1024;

/// `https://host[:port]`, or `http://` to loopback where the caller allows it (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    host: String,
    port: u16,
    tls: bool,
}

impl Origin {
    /// One spelling only: lowercase, no path, no trailing slash, no user, no default port.
    pub fn parse(text: &str, loopback: bool) -> Option<Self> {
        let (tls, rest) = match text.strip_prefix("https://") {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix("http://").filter(|_| loopback)?),
        };
        let default = if tls { 443 } else { 80 };
        let (host, port) = match rest.split_once(':') {
            Some((host, digits)) => {
                let port = digits.parse::<u16>().ok().filter(|p| *p != 0 && *p != default)?;
                if port.to_string() != digits {
                    return None;
                }
                (host, port)
            }
            None => (rest, default),
        };
        let label = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        let known = host.len() <= 253 && host.split('.').all(label);
        (known && (tls || matches!(host, "127.0.0.1" | "localhost"))).then(|| Self { host: host.to_owned(), port, tls })
    }

    fn header(&self) -> String {
        if self.port == if self.tls { 443 } else { 80 } {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// Ends the call that holds it, from any thread; no later call starts.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<(AtomicBool, Mutex<Option<TcpStream>>)>);

impl Cancel {
    pub fn cancel(&self) {
        let held = self.0 .1.lock().unwrap_or_else(|e| e.into_inner());
        self.0 .0.store(true, Ordering::SeqCst);
        if let Some(stream) = held.as_ref() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0 .0.load(Ordering::SeqCst)
    }

    fn hold(&self, stream: &TcpStream) -> std::io::Result<()> {
        let mut held = self.0 .1.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        *held = Some(stream.try_clone()?);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct Answer {
    pub status: u16,
    /// The host's clock, in Unix seconds.
    pub date: Option<i64>,
    /// Seconds.
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

/// One call.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub method: &'a str,
    /// With the query, as it is sent.
    pub path: &'a str,
    pub authorization: Option<&'a str>,
    pub body: Option<&'a [u8]>,
    /// How long the answer may take to begin.
    pub wait: Duration,
    /// The longest body taken.
    pub max: usize,
}

#[derive(Debug)]
enum Stream {
    Clear(TcpStream),
    Tls(TlsStream),
}

impl Stream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Clear(tcp) => tcp,
            Self::Tls(tls) => tls.tcp(),
        }
    }

    fn read_some(&mut self, buf: &mut [u8], deadline: Instant) -> std::io::Result<usize> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            self.tcp().set_read_timeout(Some(left))?;
            let read = match self {
                Self::Clear(tcp) => tcp.read(buf),
                Self::Tls(tls) => tls.read(buf),
            };
            match read {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                other => return other,
            }
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match self {
            Self::Clear(tcp) => tcp.write_all(bytes),
            Self::Tls(tls) => tls.write_all_within(bytes, CONNECT),
        }
    }
}

/// A client of one origin.
#[derive(Debug)]
pub struct Http {
    origin: Origin,
    roots: Roots,
    cancel: Cancel,
    stream: Option<Stream>,
    met: bool,
}

impl Http {
    pub fn new(origin: Origin, roots: Roots, cancel: Cancel) -> Self {
        Self { origin, roots, cancel, stream: None, met: false }
    }

    /// Whether a call got as far as a connection to the host.
    pub fn met(&self) -> bool {
        self.met
    }

    fn connect(&self) -> std::io::Result<Stream> {
        let mut last = Error::other("no address");
        for address in (self.origin.host.as_str(), self.origin.port).to_socket_addrs()? {
            if self.cancel.is_cancelled() {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            if !self.origin.tls && !address.ip().is_loopback() {
                continue;
            }
            match TcpStream::connect_timeout(&address, CONNECT) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    self.cancel.hold(&stream)?;
                    if !self.origin.tls {
                        stream.set_write_timeout(Some(CONNECT))?;
                        return Ok(Stream::Clear(stream));
                    }
                    return TlsStream::connect(stream, &self.origin.host, &self.roots, CONNECT).map(Stream::Tls);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Connects before there is something to ask, so that the next call saves that time. Nothing is asked by it.
    pub fn open(&mut self) -> std::io::Result<()> {
        if self.stream.is_none() {
            self.stream = Some(self.connect()?);
            self.met = true;
        }
        Ok(())
    }

    /// A kept connection the host has closed meanwhile is opened again once, so a call must be safe to repeat.
    pub fn call(&mut self, call: &Call) -> std::io::Result<Answer> {
        if let Some(stream) = self.stream.take() {
            match self.exchange(stream, call) {
                Err((_, false)) if !self.cancel.is_cancelled() => {}
                Err((error, _)) => return Err(error),
                Ok(answer) => return Ok(answer),
            }
        }
        let stream = self.connect()?;
        self.met = true;
        self.exchange(stream, call).map_err(|(error, _)| error)
    }

    /// The error says whether any of the answer had come.
    fn exchange(&mut self, mut stream: Stream, call: &Call) -> Result<Answer, (Error, bool)> {
        let mut head = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", call.method, call.path, self.origin.header());
        if let Some(value) = call.authorization {
            head += &format!("Authorization: {value}\r\n");
        }
        if let Some(body) = call.body {
            head += &format!("Content-Type: application/octet-stream\r\nContent-Length: {}\r\n", body.len());
        }
        head += "\r\n";
        stream.write_all(head.as_bytes()).map_err(|e| (e, false))?;
        if let Some(body) = call.body {
            stream.write_all(body).map_err(|e| (e, false))?;
        }
        let begins = Instant::now() + call.wait;
        let mut data = Vec::new();
        let end = loop {
            if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            if data.len() > HEAD_MAX {
                return Err((bad(), true));
            }
            let deadline = if data.is_empty() { begins } else { begins + BODY };
            if let Err(error) = more(&mut stream, &mut data, deadline) {
                return Err((error, !data.is_empty()));
            }
        };
        let rest = data.split_off(end + 4);
        let (answer, keep) = self.body(&mut stream, &data, rest, call).map_err(|e| (e, true))?;
        if keep {
            self.stream = Some(stream);
        }
        Ok(answer)
    }

    fn body(&self, stream: &mut Stream, head: &[u8], data: Vec<u8>, call: &Call) -> std::io::Result<(Answer, bool)> {
        let head = std::str::from_utf8(head).map_err(|_| bad())?;
        let mut lines = head.split("\r\n");
        let status = lines.next().and_then(|l| l.strip_prefix("HTTP/1.1 ")).and_then(|l| l.get(..3)).ok_or_else(bad)?;
        let mut answer = Answer { status: status.parse().map_err(|_| bad())?, ..Answer::default() };
        let (mut length, mut chunked, mut keep) = (None, false, true);
        for (name, value) in lines.filter_map(|l| l.split_once(':')) {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = Some(value.parse::<usize>().map_err(|_| bad())?),
                "transfer-encoding" => chunked = value.eq_ignore_ascii_case("chunked"),
                "connection" => keep = !value.eq_ignore_ascii_case("close"),
                "date" => answer.date = date(value),
                "retry-after" => answer.retry_after = value.parse().ok(),
                _ => {}
            }
        }
        let deadline = Instant::now() + BODY;
        if answer.status == 204 || answer.status == 304 {
            return Ok((answer, keep));
        }
        if chunked {
            answer.body = chunks(stream, data, call.max, deadline)?;
        } else if let Some(length) = length {
            if length > call.max {
                return Err(bad());
            }
            answer.body = data;
            while answer.body.len() < length {
                more(stream, &mut answer.body, deadline)?;
            }
            answer.body.truncate(length);
        } else {
            answer.body = data;
            while answer.body.len() <= call.max {
                match more(stream, &mut answer.body, deadline) {
                    Ok(()) => {}
                    Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok((answer, false)),
                    Err(e) => return Err(e),
                }
            }
            return Err(bad());
        }
        Ok((answer, keep))
    }
}

fn bad() -> Error {
    ErrorKind::InvalidData.into()
}

fn more(stream: &mut Stream, data: &mut Vec<u8>, deadline: Instant) -> std::io::Result<()> {
    let mut buf = [0u8; 16 * 1024];
    match stream.read_some(&mut buf, deadline)? {
        0 => Err(ErrorKind::UnexpectedEof.into()),
        n => {
            data.extend_from_slice(&buf[..n]);
            Ok(())
        }
    }
}

fn chunks(stream: &mut Stream, mut data: Vec<u8>, max: usize, deadline: Instant) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut at = 0;
    let line = |stream: &mut Stream, data: &mut Vec<u8>, at: &mut usize| -> std::io::Result<String> {
        loop {
            if let Some(end) = data[*at..].windows(2).position(|w| w == b"\r\n") {
                let line = String::from_utf8(data[*at..*at + end].to_vec()).map_err(|_| bad())?;
                *at += end + 2;
                return Ok(line);
            }
            if data.len() - *at > HEAD_MAX {
                return Err(bad());
            }
            more(stream, data, deadline)?;
        }
    };
    loop {
        let size = line(stream, &mut data, &mut at)?;
        let size = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
        if size == 0 {
            // Trailers, to the empty line.
            while !line(stream, &mut data, &mut at)?.is_empty() {}
            return Ok(body);
        }
        if size > max.saturating_sub(body.len()) {
            return Err(bad());
        }
        while data.len() < at + size + 2 {
            more(stream, &mut data, deadline)?;
        }
        body.extend_from_slice(&data[at..at + size]);
        if &data[at + size..at + size + 2] != b"\r\n" {
            return Err(bad());
        }
        data.drain(..at + size + 2);
        at = 0;
    }
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` in Unix seconds.
fn date(text: &str) -> Option<i64> {
    let mut words = text.split_once(", ")?.1.split(' ');
    let day: i64 = words.next()?.parse().ok()?;
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let name = words.next()?;
    let month = months.iter().position(|m| *m == name)? as i64 + 1;
    let year: i64 = words.next()?.parse().ok().filter(|y| (1970..=9999).contains(y))?;
    let mut clock = words.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    // Days from the civil date, years beginning in March.
    let y = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = 365 * y + y / 4 - y / 100 + y / 400 + of_year - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}
