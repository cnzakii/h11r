"""Sans-I/O HTTP/1.1 library."""

from collections.abc import Sequence as _Sequence

from ._core import (
    NEED_DATA,
    NEED_RESPONSE,
    Connection,
    ConnectionClosed,
    Data,
    EndOfMessage,
    ErrorKind,
    Headers,
    InformationalResponse,
    LocalProtocolError,
    ProtocolError,
    ProtocolSwitched,
    ReceiveStatus,
    RemoteProtocolError,
    Request,
    Response,
    Role,
    State,
    __version__,
)

_Sequence.register(Headers)

__all__ = [
    "NEED_DATA",
    "NEED_RESPONSE",
    "Connection",
    "ConnectionClosed",
    "Data",
    "EndOfMessage",
    "ErrorKind",
    "Headers",
    "InformationalResponse",
    "LocalProtocolError",
    "ProtocolError",
    "ProtocolSwitched",
    "ReceiveStatus",
    "RemoteProtocolError",
    "Request",
    "Response",
    "Role",
    "State",
    "__version__",
]
