//! HTTP/1 wire parsing, message framing, buffering, and serialization.

mod buffer;
mod chunked;
mod fields;
mod framing;
mod head;
mod syntax;
mod target;

pub(crate) use buffer::*;
pub(crate) use chunked::*;
pub(crate) use fields::*;
pub(crate) use framing::*;
pub(crate) use head::*;
pub(crate) use syntax::*;
pub(crate) use target::*;

use crate::{ErrorKind, LocalProtocolError, RemoteProtocolError, StatusCode};

pub(crate) fn local(message: impl Into<String>) -> LocalProtocolError {
    LocalProtocolError(message.into())
}

pub(crate) fn remote(
    kind: ErrorKind,
    message: impl Into<String>,
    status: Option<StatusCode>,
) -> RemoteProtocolError {
    RemoteProtocolError {
        kind,
        message: message.into(),
        suggested_status_code: status,
    }
}
