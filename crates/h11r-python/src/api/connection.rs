//! The `Connection` class.

use super::*;
use h11r as core;
use pyo3::exceptions::PyValueError;
use pyo3::types::{PyAny, PyBytes};
use std::collections::VecDeque;

#[pyclass(name = "Connection", module = "h11r")]
#[derive(Debug)]
pub(super) struct PyConnection(
    core::Connection,
    // Received `bytes` that lie wholly within body payload, held instead of
    // copied and returned as `Data` before anything buffered after them.
    VecDeque<Py<PyBytes>>,
);

#[pymethods]
impl PyConnection {
    #[new]
    #[pyo3(signature = (
        role,
        *,
        max_head_bytes = 65536,
        max_header_count = 100,
        lenient = false,
        transfer_encoding_overrides_content_length = false,
    ))]
    fn new(
        role: &Bound<'_, PyAny>,
        max_head_bytes: usize,
        max_header_count: usize,
        lenient: bool,
        transfer_encoding_overrides_content_length: bool,
    ) -> PyResult<Self> {
        let limits = core::Limits::default()
            .with_max_head_bytes(max_head_bytes)
            .and_then(|limits| limits.with_max_header_count(max_header_count))
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        let mut connection = core::Connection::new(super::role(role)?).limits(limits);
        if lenient {
            connection = connection.lenient();
        }
        if transfer_encoding_overrides_content_length {
            connection = connection.transfer_encoding_overrides_content_length();
        }
        Ok(Self(connection, VecDeque::new()))
    }

    fn receive_data(&mut self, data: &Bound<'_, PyAny>) -> PyResult<()> {
        // Exact `bytes` only: a subclass or a mutable buffer could change what
        // consumers observe, so those are copied once first.
        let bytes = owned_bytes(data)?;
        if self.0.hold_body_data(bytes.as_bytes().len()) {
            self.1.push_back(bytes.unbind());
            return Ok(());
        }
        self.0.receive_data(bytes.as_bytes()).map_err(local_error)
    }

    fn next_event(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if let Some(len) = self.1.front().map(|data| data.bind(py).as_bytes().len()) {
            let (chunk_start, chunk_end) = self.0.next_event_in_place(len).map_err(local_error)?;
            // The held chunk leaves the queue only once the core accepted it.
            let data = self.1.pop_front().expect("the front chunk was just read");
            return data_to_py(py, data, chunk_start, chunk_end);
        }
        match self
            .0
            .next_event()
            .map_err(|error| protocol_error(py, error))?
        {
            core::NextEvent::NeedData => RECEIVE_STATUS.member(py, Wait::NeedData),
            core::NextEvent::NeedResponse => RECEIVE_STATUS.member(py, Wait::NeedResponse),
            core::NextEvent::Event(event) => event_to_py(py, event),
        }
    }

    #[pyo3(signature = (method, target, headers, *, http_version = None))]
    fn send_request(
        &mut self,
        py: Python<'_>,
        method: &Bound<'_, PyAny>,
        target: &Bound<'_, PyAny>,
        headers: &Bound<'_, PyAny>,
        http_version: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyBytes>> {
        self.0
            .send_request(extract_request(method, target, headers, http_version)?)
            .map(|bytes| PyBytes::new(py, &bytes).unbind())
            .map_err(local_error)
    }

    #[pyo3(signature = (status_code, headers = None, *, reason = None, http_version = None))]
    fn send_informational_response(
        &mut self,
        py: Python<'_>,
        status_code: &Bound<'_, PyAny>,
        headers: Option<&Bound<'_, PyAny>>,
        reason: Option<&Bound<'_, PyAny>>,
        http_version: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyBytes>> {
        let response = extract_response(status_code, headers, reason, http_version)?;
        self.0
            .send_informational_response(response)
            .map(|bytes| PyBytes::new(py, &bytes).unbind())
            .map_err(local_error)
    }

    #[pyo3(signature = (status_code, headers = None, *, reason = None, http_version = None))]
    fn send_response(
        &mut self,
        py: Python<'_>,
        status_code: &Bound<'_, PyAny>,
        headers: Option<&Bound<'_, PyAny>>,
        reason: Option<&Bound<'_, PyAny>>,
        http_version: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyBytes>> {
        let response = extract_response(status_code, headers, reason, http_version)?;
        self.0
            .send_response(response)
            .map(|bytes| PyBytes::new(py, &bytes).unbind())
            .map_err(local_error)
    }

    fn send_data(&mut self, py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<Py<PyBytes>> {
        framed(py, data, |length| self.0.send_data_framing(length))
    }

    fn send_data_parts(
        &mut self,
        py: Python<'_>,
        data: Py<PyAny>,
    ) -> PyResult<(Py<PyBytes>, Py<PyAny>, Py<PyBytes>)> {
        let length = body_nbytes(data.bind(py))?;
        let framing = self.0.send_data_framing(length).map_err(local_error)?;
        Ok((
            PyBytes::new(py, &framing.prefix).unbind(),
            data,
            PyBytes::new(py, framing.suffix).unbind(),
        ))
    }

    #[pyo3(signature = (trailers = None))]
    fn end_of_message(
        &mut self,
        py: Python<'_>,
        trailers: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyBytes>> {
        let trailers = extract_headers(trailers)?;
        self.0
            .end_of_message(trailers)
            .map(|bytes| PyBytes::new(py, &bytes).unbind())
            .map_err(local_error)
    }

    fn close(&mut self) -> PyResult<()> {
        self.0.close().map_err(local_error)
    }

    #[getter]
    fn local_state(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        STATE.member(py, self.0.local_state())
    }
    #[getter]
    fn peer_state(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        STATE.member(py, self.0.peer_state())
    }
    #[getter]
    fn peer_http_version<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyBytes>> {
        self.0
            .peer_http_version()
            .map(|version| py_version(py, version))
    }
    #[getter]
    fn keep_alive(&self) -> bool {
        self.0.keep_alive()
    }
    #[getter]
    fn client_is_waiting_for_100_continue(&self) -> bool {
        self.0.client_is_waiting_for_100_continue()
    }
    #[getter]
    fn buffered_nbytes(&self) -> usize {
        self.0.buffered_len() + self.0.held_body_len()
    }
}
