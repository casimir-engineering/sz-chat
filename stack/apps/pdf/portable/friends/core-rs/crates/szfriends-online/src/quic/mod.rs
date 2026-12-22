//! Friends protocol 3 online (ADR 0028 § 2): what an attempt's iroh connection reports back to the online thread.

use szfriends_iroh::QuicStream;

#[derive(Debug)]
pub enum QuicInput {
    /// The client's dial: the session's stream, or why there is none.
    Connected(std::io::Result<QuicStream>),
    /// The server's: the friend's connection, taken by its endpoint id.
    Incoming(QuicStream),
    /// The connection ended.
    Closed,
}
