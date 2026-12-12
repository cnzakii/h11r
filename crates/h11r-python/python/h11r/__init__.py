"""Sans-I/O HTTP/1.1 library."""

import sys as _sys
from collections.abc import Sequence as _Sequence

from . import _core
from ._core import (
    NEED_DATA,
    NEED_RESPONSE,
    Connection,
    ConnectionClosed,
    Data,
    EndOfMessage,
    ErrorKind,
    Event,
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


# Coverage runs on a GIL build; test_free_threading checks this on free-threaded ones.
def _immortalize_types() -> None:  # pragma: no cover
    # On free-threaded CPython, freeing an instance of an extension type
    # decrements the type's shared reference count, so threads freeing
    # instances at once contend on it; an immortal type's count never changes.
    # shortcut: private CPython function, replace once CPython or PyO3 offers
    # a public way to avoid the contention.
    if getattr(_sys, "_is_gil_enabled", lambda: True)():
        return

    try:
        from ctypes import py_object, pythonapi

        set_immortal = pythonapi._Py_SetImmortal
    except (ImportError, AttributeError):
        return

    set_immortal.argtypes = [py_object]
    set_immortal.restype = None
    for value in vars(_core).values():
        if isinstance(value, type):
            set_immortal(value)


_immortalize_types()
del _immortalize_types

__all__ = [
    "NEED_DATA",
    "NEED_RESPONSE",
    "Connection",
    "ConnectionClosed",
    "Data",
    "EndOfMessage",
    "ErrorKind",
    "Event",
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
