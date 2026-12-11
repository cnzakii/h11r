//! Python bindings for the HTTP/1.1 library.

use h11r as core;
use h11r::StatusCode;
use pyo3::exceptions::{PyException, PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyModule};

mod buffers;
mod connection;
mod events;
mod headers;

use buffers::*;
use connection::*;
use events::*;
use headers::*;

pyo3::create_exception!(h11r, ProtocolError, PyException);
pyo3::create_exception!(h11r, LocalProtocolError, ProtocolError);
pyo3::create_exception!(h11r, RemoteProtocolError, ProtocolError);

/// A Python `enum.Enum` class created when the module loads, and its members
/// in declaration order, each beside the Rust value it stands for, so the one
/// table defines both the Python class and the conversions.
pub(super) struct PyEnum<T: 'static> {
    name: &'static str,
    members: &'static [(T, &'static str)],
    cell: PyOnceLock<(Py<PyAny>, Vec<Py<PyAny>>)>,
}

impl<T: Copy + PartialEq> PyEnum<T> {
    const fn new(name: &'static str, members: &'static [(T, &'static str)]) -> Self {
        Self {
            name,
            members,
            cell: PyOnceLock::new(),
        }
    }

    fn get(&self, py: Python<'_>) -> PyResult<&(Py<PyAny>, Vec<Py<PyAny>>)> {
        self.cell.get_or_try_init(py, || {
            let kwargs = PyDict::new(py);
            kwargs.set_item("module", "h11r")?;
            kwargs.set_item("qualname", self.name)?;
            let names: Vec<_> = self.members.iter().map(|(_, name)| *name).collect();
            let class = py
                .import("enum")?
                .getattr("Enum")?
                .call((self.name, names), Some(&kwargs))?;
            let members = self
                .members
                .iter()
                .map(|(_, name)| Ok(class.getattr(*name)?.unbind()))
                .collect::<PyResult<_>>()?;
            Ok((class.unbind(), members))
        })
    }

    /// The member for `value`, or `None` for a value without one, such as
    /// an `ErrorKind` added to the core before it has a Python member.
    pub(super) fn member(&self, py: Python<'_>, value: T) -> PyResult<Py<PyAny>> {
        let members = &self.get(py)?.1;
        Ok(self
            .members
            .iter()
            .position(|(member, _)| *member == value)
            .map_or_else(|| py.None(), |index| members[index].clone_ref(py)))
    }

    /// The Rust value of `value`, if it is one of the members.
    fn value_of(&self, value: &Bound<'_, PyAny>) -> PyResult<Option<T>> {
        let members = &self.get(value.py())?.1;
        Ok(members
            .iter()
            .position(|member| value.is(member))
            .map(|index| self.members[index].0))
    }
}

/// The two waits of `next_event()`, which have no Rust enum of their own.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wait {
    NeedData,
    NeedResponse,
}

pub(super) static ROLE: PyEnum<core::Role> = PyEnum::new(
    "Role",
    &[
        (core::Role::Client, "CLIENT"),
        (core::Role::Server, "SERVER"),
    ],
);
pub(super) static STATE: PyEnum<core::State> = PyEnum::new(
    "State",
    &[
        (core::State::Idle, "IDLE"),
        (core::State::SendResponse, "SEND_RESPONSE"),
        (core::State::SendBody, "SEND_BODY"),
        (core::State::Done, "DONE"),
        (core::State::MightSwitchProtocol, "MIGHT_SWITCH_PROTOCOL"),
        (core::State::SwitchedProtocol, "SWITCHED_PROTOCOL"),
        (core::State::MustClose, "MUST_CLOSE"),
        (core::State::Closed, "CLOSED"),
        (core::State::Error, "ERROR"),
    ],
);
pub(super) static RECEIVE_STATUS: PyEnum<Wait> = PyEnum::new(
    "ReceiveStatus",
    &[
        (Wait::NeedData, "NEED_DATA"),
        (Wait::NeedResponse, "NEED_RESPONSE"),
    ],
);
pub(super) static ERROR_KIND: PyEnum<core::ErrorKind> = PyEnum::new(
    "ErrorKind",
    &[
        (core::ErrorKind::Malformed, "MALFORMED"),
        (core::ErrorKind::Framing, "FRAMING"),
        (core::ErrorKind::Unsupported, "UNSUPPORTED"),
        (core::ErrorKind::TooLarge, "TOO_LARGE"),
        (core::ErrorKind::Truncated, "TRUNCATED"),
        (core::ErrorKind::NoResponse, "NO_RESPONSE"),
        (core::ErrorKind::Unexpected, "UNEXPECTED"),
    ],
);

fn role(value: &Bound<'_, PyAny>) -> PyResult<core::Role> {
    ROLE.value_of(value)?
        .ok_or_else(|| PyTypeError::new_err("role must be a Role member"))
}

fn status(value: &Bound<'_, PyAny>) -> PyResult<StatusCode> {
    // An int beyond `u16` is an invalid status like any other out of range.
    let code = match value.extract::<u16>() {
        Ok(code) => code,
        Err(error) if error.is_instance_of::<PyOverflowError>(value.py()) => 0,
        Err(error) => return Err(error),
    };
    StatusCode::from_u16(code).map_err(|error| PyValueError::new_err(error.to_string()))
}

fn local_error(error: core::LocalProtocolError) -> PyErr {
    LocalProtocolError::new_err(error.to_string())
}

fn remote_error(py: Python<'_>, error: core::RemoteProtocolError) -> PyErr {
    let exception = RemoteProtocolError::new_err(error.to_string());
    let value = exception.value(py);
    let set = || {
        value.setattr("kind", ERROR_KIND.member(py, error.kind())?)?;
        value.setattr(
            "suggested_status_code",
            error.suggested_status_code().map(StatusCode::as_u16),
        )
    };
    match set() {
        Ok(()) => exception,
        Err(error) => error,
    }
}

fn protocol_error(py: Python<'_>, error: core::ProtocolError) -> PyErr {
    match error {
        core::ProtocolError::Local(error) => local_error(error),
        core::ProtocolError::Remote(error) => remote_error(py, error),
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add(ROLE.name, &ROLE.get(py)?.0)?;
    module.add(STATE.name, &STATE.get(py)?.0)?;
    module.add(RECEIVE_STATUS.name, &RECEIVE_STATUS.get(py)?.0)?;
    module.add(ERROR_KIND.name, &ERROR_KIND.get(py)?.0)?;
    // The two waits under their own names, for `case h11r.NEED_DATA:`.
    module.add("NEED_DATA", RECEIVE_STATUS.member(py, Wait::NeedData)?)?;
    module.add(
        "NEED_RESPONSE",
        RECEIVE_STATUS.member(py, Wait::NeedResponse)?,
    )?;
    module.add_class::<PyHeaders>()?;
    module.add_class::<PyRequest>()?;
    module.add_class::<PyInformationalResponse>()?;
    module.add_class::<PyResponse>()?;
    module.add_class::<PyData>()?;
    module.add_class::<PyEndOfMessage>()?;
    module.add_class::<PyConnectionClosed>()?;
    module.add_class::<PyProtocolSwitched>()?;
    module.add_class::<PyConnection>()?;
    // The union of the event classes, for annotations and `isinstance`.
    let event = [
        py.get_type::<PyInformationalResponse>(),
        py.get_type::<PyResponse>(),
        py.get_type::<PyData>(),
        py.get_type::<PyEndOfMessage>(),
        py.get_type::<PyConnectionClosed>(),
        py.get_type::<PyProtocolSwitched>(),
    ]
    .iter()
    .try_fold(py.get_type::<PyRequest>().into_any(), |union, class| {
        union.bitor(class)
    })?;
    module.add("Event", event)?;
    module.add("ProtocolError", module.py().get_type::<ProtocolError>())?;
    module.add(
        "LocalProtocolError",
        module.py().get_type::<LocalProtocolError>(),
    )?;
    let remote = module.py().get_type::<RemoteProtocolError>();
    // Instances raised by the connection set their own values.
    remote.setattr("kind", module.py().None())?;
    remote.setattr("suggested_status_code", module.py().None())?;
    module.add("RemoteProtocolError", remote)?;
    Ok(())
}
