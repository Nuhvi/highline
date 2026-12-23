//! RPC protocol.
//!
//! This module owns the wire messages, postcard encoding, and pure request
//! handling. It deliberately performs no network I/O. A transport adapter is
//! responsible for the observed source address, handshake confirmation, and
//! actually reading and writing streams.
//!
//! Each RPC uses exactly one QUIC bidirectional stream, and the stream's FIN is
//! the message boundary. There is no additional in-stream framing. A transport
//! must read at most [`MAX_MESSAGE_SIZE`] bytes and reject larger streams.

use std::convert::Infallible;
use std::fmt;
use std::net::IpAddr;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::id::{Position, Target};
use crate::ip_binding;

/// Maximum encoded postcard message size.
///
/// Transports should use this as the read limit for one request or response
/// stream.
pub const MAX_MESSAGE_SIZE: usize = 64 * 1024;

/// A claimed sender and an RPC request body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Claimed BEP42 routing position of the sender.
    ///
    /// The transport-observed source address is separate and must be checked
    /// with [`ip_binding`].
    pub from: Position,
    pub body: RequestBody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestBody {
    FindNode { target: Target },
}

impl Request {
    pub fn find_node(from: Position, target: Target) -> Self {
        Self {
            from,
            body: RequestBody::FindNode { target },
        }
    }

    /// Whether this request is safe to send or execute using 0-RTT data.
    ///
    /// State-changing requests must not be added to this set.
    pub fn is_read_only(&self) -> bool {
        match self.body {
            RequestBody::FindNode { .. } => true,
        }
    }

    pub fn sender_is_valid_for_ip(&self, observed_ip: IpAddr) -> bool {
        ip_binding::is_valid_for_ip(&self.from, observed_ip)
    }
}

/// A claimed sender and an RPC response body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    /// Claimed BEP42 routing position of the responder.
    pub from: Position,
    pub body: ResponseBody,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponseBody {
    FindNode { nodes: Vec<NodeContact> },
    Error(RpcError),
}

impl Response {
    pub fn find_node(from: Position, nodes: Vec<NodeContact>) -> Self {
        Self {
            from,
            body: ResponseBody::FindNode { nodes },
        }
    }

    pub fn error(from: Position, error: RpcError) -> Self {
        Self {
            from,
            body: ResponseBody::Error(error),
        }
    }

    pub fn sender_is_valid_for_ip(&self, observed_ip: IpAddr) -> bool {
        ip_binding::is_valid_for_ip(&self.from, observed_ip)
    }
}

/// A node returned by another node.
///
/// This is an unverified candidate. In particular, `position` must not be
/// admitted to a routing table until a direct connection to the node has
/// completed its handshake and the observed source address has been checked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeContact {
    pub position: Position,
    /// Opaque transport ticket bytes.
    ///
    /// The RPC layer does not interpret this value. Keeping it opaque lets the
    /// transport layer choose its own address and certificate verification
    /// scheme.
    pub ticket: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RpcError {
    InvalidPosition,
}

/// Handle one decoded request without performing I/O.
///
/// This only serves a static contact list for now; there is no routing table
/// or closest-node selection yet. It also does not admit `request.from` to any
/// state. A transport adapter may call this for read-only requests received in
/// 0-RTT, but must not perform state changes until the handshake is confirmed.
pub fn handle_request(
    local_position: Position,
    observed_ip: IpAddr,
    request: &Request,
    contacts: &[NodeContact],
) -> Response {
    if !request.sender_is_valid_for_ip(observed_ip) {
        return Response::error(local_position, RpcError::InvalidPosition);
    }

    match &request.body {
        RequestBody::FindNode { target: _ } => {
            Response::find_node(local_position, contacts.to_vec())
        }
    }
}

/// Encode one message as postcard bytes.
pub fn encode_message<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, CodecError> {
    let bytes = postcard::to_vec(value).map_err(CodecError::Encode)?;
    if bytes.is_empty() {
        return Err(CodecError::EmptyMessage);
    }
    if bytes.len() > MAX_MESSAGE_SIZE {
        return Err(CodecError::TooLarge {
            len: bytes.len(),
            max: MAX_MESSAGE_SIZE,
        });
    }
    Ok(bytes)
}

/// Decode one complete postcard message.
///
/// The input must contain exactly one message. Oversized inputs, empty inputs,
/// and trailing bytes are rejected.
pub fn decode_message<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, CodecError> {
    if bytes.is_empty() {
        return Err(CodecError::EmptyMessage);
    }
    if bytes.len() > MAX_MESSAGE_SIZE {
        return Err(CodecError::TooLarge {
            len: bytes.len(),
            max: MAX_MESSAGE_SIZE,
        });
    }

    let (value, rest) = postcard::take_from_bytes(bytes).map_err(CodecError::Decode)?;
    if !rest.is_empty() {
        return Err(CodecError::TrailingBytes { extra: rest.len() });
    }
    Ok(value)
}

#[derive(Debug)]
pub enum CodecError {
    EmptyMessage,
    TooLarge { len: usize, max: usize },
    TrailingBytes { extra: usize },
    Encode(postcard::SerializerError<Infallible, Infallible>),
    Decode(postcard::DeserializerError<postcard::UnexpectedEnd, Infallible>),
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMessage => f.write_str("message is empty"),
            Self::TooLarge { len, max } => {
                write!(f, "message is {len} bytes, maximum is {max}")
            }
            Self::TrailingBytes { extra } => {
                write!(f, "message has {extra} trailing bytes")
            }
            Self::Encode(error) => write!(f, "failed to encode postcard message: {error}"),
            Self::Decode(error) => write!(f, "failed to decode postcard message: {error}"),
        }
    }
}

impl std::error::Error for CodecError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Encode(error) => Some(error),
            Self::Decode(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    use crate::ip_binding::generate_for_ip;

    fn position(byte: u8) -> Position {
        Position::from_bytes([byte; 32])
    }

    fn target(byte: u8) -> Target {
        Target::from_bytes([byte; 32])
    }

    fn contact(byte: u8, ticket: &[u8]) -> NodeContact {
        NodeContact {
            position: position(byte),
            ticket: ticket.to_vec(),
        }
    }

    #[test]
    fn find_node_request_roundtrip() {
        let request = Request::find_node(position(0x11), target(0x22));
        let bytes = encode_message(&request).unwrap();

        assert_eq!(decode_message::<Request>(&bytes).unwrap(), request);
        assert!(request.is_read_only());
    }

    #[test]
    fn find_node_response_roundtrip() {
        let response = Response::find_node(
            position(0x33),
            vec![contact(0x44, b"hl1-ticket"), contact(0x55, b"hl1-other")],
        );
        let bytes = encode_message(&response).unwrap();

        assert_eq!(decode_message::<Response>(&bytes).unwrap(), response);
    }

    #[test]
    fn error_response_roundtrip() {
        let response = Response::error(position(0x66), RpcError::InvalidPosition);
        let bytes = encode_message(&response).unwrap();

        assert_eq!(decode_message::<Response>(&bytes).unwrap(), response);
    }

    #[test]
    fn find_node_request_wire_format_is_stable() {
        let request = Request::find_node(position(0x11), target(0x22));
        let bytes = encode_message(&request).unwrap();

        let mut expected = Vec::new();
        expected.extend_from_slice(&[0x11; 32]);
        expected.push(0x00); // RequestBody::FindNode variant index
        expected.extend_from_slice(&[0x22; 32]);

        assert_eq!(bytes, expected);
    }

    #[test]
    fn empty_find_node_response_wire_format_is_stable() {
        let response = Response::find_node(position(0x33), Vec::new());
        let bytes = encode_message(&response).unwrap();

        let mut expected = Vec::new();
        expected.extend_from_slice(&[0x33; 32]);
        expected.extend_from_slice(&[0x00, 0x00]); // FindNode variant, empty Vec

        assert_eq!(bytes, expected);
    }

    #[test]
    fn rejects_empty_messages() {
        assert!(matches!(
            decode_message::<Request>(&[]),
            Err(CodecError::EmptyMessage)
        ));
    }

    #[test]
    fn rejects_oversized_messages() {
        assert!(matches!(
            decode_message::<Request>(&vec![0; MAX_MESSAGE_SIZE + 1]),
            Err(CodecError::TooLarge { len, max })
                if len == MAX_MESSAGE_SIZE + 1 && max == MAX_MESSAGE_SIZE
        ));

        let large = Response::find_node(
            position(0x33),
            vec![NodeContact {
                position: position(0x44),
                ticket: vec![0; MAX_MESSAGE_SIZE],
            }],
        );
        assert!(matches!(
            encode_message(&large),
            Err(CodecError::TooLarge { len, max })
                if len > max && max == MAX_MESSAGE_SIZE
        ));
    }

    #[test]
    fn rejects_truncated_messages() {
        let request = Request::find_node(position(0x11), target(0x22));
        let mut bytes = encode_message(&request).unwrap();
        bytes.pop();

        assert!(matches!(
            decode_message::<Request>(&bytes),
            Err(CodecError::Decode(_))
        ));
    }

    #[test]
    fn rejects_trailing_bytes() {
        let request = Request::find_node(position(0x11), target(0x22));
        let mut bytes = encode_message(&request).unwrap();
        bytes.extend_from_slice(&[0xaa, 0xbb]);

        assert!(matches!(
            decode_message::<Request>(&bytes),
            Err(CodecError::TrailingBytes { extra: 2 })
        ));
    }

    #[test]
    fn rejects_malformed_postcard_message() {
        assert!(matches!(
            decode_message::<Request>(&[0xff]),
            Err(CodecError::Decode(_))
        ));
    }

    #[test]
    fn handler_returns_static_contacts_for_valid_sender() {
        let public_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
        let local_position = generate_for_ip(public_ip, [0x77; 32]);
        let remote_id = generate_for_ip(public_ip, [0x55; 32]);
        let request = Request::find_node(remote_id, target(0x22));
        let contacts = vec![contact(0x44, b"hl1-ticket")];

        let response = handle_request(local_position, public_ip, &request, &contacts);

        assert_eq!(
            response,
            Response::find_node(local_position, contacts.clone())
        );
        assert!(response.sender_is_valid_for_ip(public_ip));
    }

    #[test]
    fn handler_rejects_unbound_sender_position() {
        let local_position = position(0x77);
        let public_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
        let request = Request::find_node(Position::from_bytes([0; 32]), target(0x22));

        let response = handle_request(local_position, public_ip, &request, &[]);

        assert_eq!(
            response,
            Response::error(local_position, RpcError::InvalidPosition)
        );
    }

    #[test]
    fn handler_checks_position_against_observed_ip() {
        let local_position = position(0x77);
        let bound_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
        let other_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 20));
        let remote_id = generate_for_ip(bound_ip, [0x55; 32]);
        let request = Request::find_node(remote_id, target(0x22));

        assert_eq!(
            handle_request(local_position, other_ip, &request, &[]),
            Response::error(local_position, RpcError::InvalidPosition)
        );
    }

    #[test]
    fn local_sender_is_exempt_from_ip_binding() {
        let local_position = position(0x77);
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let request = Request::find_node(Position::from_bytes([0; 32]), target(0x22));
        let contacts = vec![contact(0x44, b"hl1-ticket")];

        let response = handle_request(local_position, loopback, &request, &contacts);

        assert_eq!(response, Response::find_node(local_position, contacts));
    }
}
