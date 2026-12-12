//! HTTP/1.1 connection lifecycle and semantic event flow.

mod receive;
mod send;

use crate::state::{ConnectionState, StateEvent, SwitchKind, SwitchProposals};
use crate::wire::{
    Buffer, Fields, Framing, Reader, SectionProgress, lines_so_far, local, only_empty_lines,
    protocol_matches, remote, upgrade_protocols,
};
use crate::{
    ErrorKind, Event, Headers, Limits, LocalProtocolError, Method, RemoteProtocolError, Role,
    State, StatusCode, Version,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequestKind {
    Other,
    Head,
    Connect,
}

impl RequestKind {
    fn from_method(method: &[u8]) -> Self {
        match method {
            b"HEAD" => Self::Head,
            b"CONNECT" => Self::Connect,
            _ => Self::Other,
        }
    }
}

/// Owned poll outcome. Body and next-protocol bytes are described without
/// borrowing and only borrowed from the input buffer in `next_event`, after
/// error bookkeeping that needs the connection mutably.
enum Polled {
    /// Any event except `Event::Data` and `Event::ProtocolSwitched`.
    Event(Event<'static>),
    /// The next `count` input bytes are decoded body data.
    Data {
        count: usize,
        chunk_start: bool,
        chunk_end: bool,
    },
    /// Everything buffered belongs to the next protocol.
    ProtocolSwitched,
    NeedData,
    NeedResponse,
}

/// One Sans-I/O HTTP/1 connection.
///
/// The connection owns the client and server protocol states, input buffering,
/// message framing, and switch negotiation. It never reads from or writes to a
/// transport: callers provide received bytes and write the bytes returned by
/// the send methods.
#[derive(Debug)]
pub struct Connection {
    role: Role,
    state: ConnectionState,
    limits: Limits,
    lenient: bool,
    transfer_encoding_overrides_content_length: bool,
    input: Buffer,
    /// Body bytes the caller holds in place of `input`, which precede it.
    held: usize,
    eof: bool,
    /// `Event::ProtocolSwitched` was delivered, which ends HTTP input.
    switched: bool,
    peer_version: Option<Version>,
    cycle: Cycle,
}

/// State scoped to one request/response cycle, reset by `finish_cycle`.
#[derive(Debug, Default)]
struct Cycle {
    progress: SectionProgress,
    reader: Reader,
    writer: Option<Framing>,
    /// Why the local message has no content when no `Content-Length` says so.
    no_content: Option<&'static str>,
    chunk_extension_bytes: usize,
    request_kind: Option<RequestKind>,
    /// The HTTP version of this cycle's request, once its head parsed.
    request_version: Option<Version>,
    upgrade_proposals: Vec<Vec<u8>>,
    /// A `1xx` response was sent or received in this exchange.
    informational_received: bool,
    expect: Continue,
}

/// Progress of a request's `Expect: 100-continue` (RFC 9110 Section 10.1.1).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Continue {
    /// The request carries no 100-continue expectation.
    #[default]
    NotExpected,
    /// The client expects 100 Continue and has sent no content.
    Awaiting,
    /// Content started, the request ended, a final status was given or the
    /// protocol switched, without a 100 Continue.
    Proceeding,
    /// A 100 Continue was sent or received.
    Continued,
}

impl Continue {
    /// Content bytes started to flow, a message ended, a final status was
    /// given or the protocol switched: the client is no longer waiting.
    fn proceed(&mut self) {
        if *self == Self::Awaiting {
            *self = Self::Proceeding;
        }
    }

    /// Whether the expectation still lacks its 100 Continue.
    const fn owes_continue(self) -> bool {
        matches!(self, Self::Awaiting | Self::Proceeding)
    }
}

impl Connection {
    /// Creates an idle connection with the default [`Limits`].
    #[must_use]
    pub fn new(role: Role) -> Self {
        Self {
            role,
            state: ConnectionState::new(),
            limits: Limits::default(),
            lenient: false,
            transfer_encoding_overrides_content_length: false,
            input: Buffer::default(),
            held: 0,
            eof: false,
            switched: false,
            peer_version: None,
            cycle: Cycle::default(),
        }
    }

    /// Bounds each inbound head or trailer section by `limits` instead of
    /// the default [`Limits`].
    #[must_use]
    pub const fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Accepts responses that break HTTP syntax in ways mainstream clients
    /// tolerate, where doing so cannot change message framing.
    ///
    /// Only a [`Role::Client`] connection parses responses, so this has no
    /// effect on a server connection.
    ///
    /// By default the connection is as strict as RFC 9110 and RFC 9112
    /// allow. A lenient connection additionally, for received responses
    /// only:
    ///
    /// - drops field lines that are not valid fields, such as a name
    ///   containing `/`, instead of failing;
    /// - accepts whitespace between a field name and its colon;
    /// - accepts more than one space between status-line elements;
    /// - accepts spaces and tabs at the end of a chunk-size line in chunked
    ///   content, such as `5 \r\n`.
    ///
    /// A connection that drops a field line is not reused, since the line
    /// may have framed the message.
    ///
    /// Requests are never parsed leniently, because a server that tolerates
    /// malformed requests can be led to frame them differently from another
    /// server on the path.
    #[must_use]
    pub const fn lenient(mut self) -> Self {
        self.lenient = true;
        self
    }

    /// Accepts a received response that carries both `Transfer-Encoding`
    /// and `Content-Length`, framing it by `Transfer-Encoding` alone.
    ///
    /// By default such a response fails, since RFC 9112 Section 6.3 says
    /// it "ought to be handled as an error": it may be an attempt at
    /// response splitting. With this option `Content-Length` is ignored,
    /// whatever its value, as Section 6.3 item 3 defines, so
    /// [`Response::content_length`](crate::Response::content_length) is
    /// `None` for chunked content; the field stays in the headers. The
    /// connection is not reused afterwards: [`Connection::keep_alive`]
    /// becomes `false`, since the next message's boundary cannot be
    /// trusted.
    ///
    /// This is independent of [`Connection::lenient`]. An HTTP/1.0 response
    /// with `Transfer-Encoding` still fails (Section 6.1), and requests
    /// carrying both fields are always rejected, so this has no effect on
    /// a [`Role::Server`] connection.
    #[must_use]
    pub const fn transfer_encoding_overrides_content_length(mut self) -> Self {
        self.transfer_encoding_overrides_content_length = true;
        self
    }

    /// Returns the local actor's lifecycle state, a diagnostic view.
    ///
    /// Events, the two waits of [`NextEvent`](crate::NextEvent) and
    /// [`Connection::keep_alive`] are enough to drive a connection; the
    /// states explain where it stands, for logs, assertions and tests. Both
    /// actors are back in [`State::Idle`] as soon as an exchange completes
    /// on a connection that persists.
    #[must_use]
    pub fn local_state(&self) -> State {
        self.state.state(self.role)
    }

    /// Returns the peer actor's lifecycle state, a diagnostic view like
    /// [`Connection::local_state`].
    #[must_use]
    pub fn peer_state(&self) -> State {
        self.state.state(self.role.peer())
    }

    /// Whether HTTP may continue on this connection after the current exchange.
    ///
    /// This becomes `false` once either actor requires closure, closes,
    /// fails, or switches protocols, once the peer's EOF leaves no further
    /// message to read, and once a client receives bytes that answer no
    /// request. It never becomes `true` again. A final response sends
    /// `Connection: close` exactly when this is `false`.
    ///
    /// When it is still `true` as the second of the two messages completes,
    /// the connection starts the next cycle by itself: both actors return to
    /// [`State::Idle`], a client may send its next request, and a server
    /// reads the next one. When it is `false` by then, close the transport
    /// after the exchange.
    #[must_use]
    pub fn keep_alive(&self) -> bool {
        self.state.keep_alive()
    }

    /// Returns the most recently parsed peer HTTP version.
    #[must_use]
    pub const fn peer_http_version(&self) -> Option<Version> {
        self.peer_version
    }

    /// Whether the client has sent `Expect: 100-continue` but has not begun its body.
    #[must_use]
    pub const fn client_is_waiting_for_100_continue(&self) -> bool {
        matches!(self.cycle.expect, Continue::Awaiting)
    }

    /// Number of received bytes buffered and not yet returned in events.
    ///
    /// The connection buffers only what it cannot yet turn into an event,
    /// such as a partial head, and pipelined messages waiting behind the
    /// current exchange. A caller can bound its memory by not reading the
    /// transport while this is large.
    #[must_use]
    pub fn buffered_len(&self) -> usize {
        self.input.as_slice().len()
    }

    /// RFC 9112 Section 9.2: bytes received while a client has no response
    /// due close the connection unless they are only empty lines. Returns
    /// how many buffered bytes are such lines, or `None` if anything else is
    /// buffered. Before EOF a final CR may begin another empty line, so it
    /// stays.
    /// https://www.rfc-editor.org/rfc/rfc9112.html#section-9.2
    fn idle_empty_lines(&self) -> Option<usize> {
        let lines = lines_so_far(self.input.as_slice(), self.eof);
        only_empty_lines(lines).then_some(lines.len())
    }

    /// Whether a client has no response to read: it has no request
    /// outstanding, or the response to its request is complete.
    fn no_response_due(&self) -> bool {
        self.role == Role::Client
            && (self.local_state() == State::Idle
                || matches!(self.peer_state(), State::Done | State::MustClose))
    }

    /// RFC 9112 Sections 6.3 and 9.2: a client must not process bytes that
    /// follow a complete response, or arrive with no request outstanding, as
    /// a response, so message delimitation is lost and reuse ends.
    /// https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    fn end_reuse_on_unsolicited_bytes(&mut self) {
        if self.no_response_due() && self.idle_empty_lines().is_none() {
            self.state.disable_keep_alive();
        }
    }

    /// HTTP input is over once the peer closed or failed, or the next
    /// protocol took the connection; reading it further is a caller error.
    fn check_receiving(&self) -> Result<(), LocalProtocolError> {
        if self.switched || matches!(self.peer_state(), State::Closed | State::Error) {
            return Err(self.receiving_error());
        }
        Ok(())
    }

    #[cold]
    fn receiving_error(&self) -> LocalProtocolError {
        match self.peer_state() {
            State::Closed => local("the peer has closed the connection"),
            State::Error => local("the peer broke the protocol; the connection failed"),
            _ => local("the connection has switched protocols"),
        }
    }

    /// Starts the next cycle once both messages are complete and the
    /// connection persists; otherwise leaves the exchange as it is.
    fn finish_cycle(&mut self) {
        if self.state.try_reset_cycle() {
            self.cycle = Cycle::default();
        }
    }

    fn advance_peer(&mut self, event: StateEvent) -> Result<(), RemoteProtocolError> {
        self.state
            .process_event(self.role.peer(), event)
            .map_err(|_| {
                remote(
                    ErrorKind::Unexpected,
                    "event is invalid in the peer state",
                    Some(StatusCode::BAD_REQUEST),
                )
            })
    }

    fn advance_local(&mut self, event: StateEvent) -> Result<(), LocalProtocolError> {
        self.state
            .process_event(self.role, event)
            .map_err(|_| local("event is invalid in the local state"))
    }

    fn request_is(&self, kind: RequestKind) -> bool {
        self.cycle.request_kind == Some(kind)
    }

    /// Whether a final response with `status` turns a CONNECT into a tunnel.
    fn opens_tunnel(&self, status: StatusCode) -> bool {
        self.request_is(RequestKind::Connect) && status.is_success()
    }

    /// RFC 9112 Section 6.3 items 1 and 2: these final responses have no
    /// content, whatever framing fields they carry.
    /// https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    fn response_has_no_body(&self, status: StatusCode) -> bool {
        matches!(status.as_u16(), 204 | 304)
            || self.request_is(RequestKind::Head)
            || self.opens_tunnel(status)
    }

    /// The event for a final response: CONNECT success switches protocols.
    fn final_response_event(&self, status: StatusCode) -> StateEvent {
        if self.opens_tunnel(status) {
            StateEvent::ProtocolSwitch(SwitchKind::Connect)
        } else {
            StateEvent::Response
        }
    }

    /// The event for a 1xx response, or `None` for a 101 that does not
    /// select an offered upgrade.
    fn informational_event(
        &self,
        status: StatusCode,
        version: Version,
        fields: &Fields,
        headers: &Headers,
    ) -> Option<StateEvent> {
        if status.as_u16() != 101 {
            return Some(StateEvent::InformationalResponse);
        }
        self.valid_upgrade_response(version, fields, headers)
            .then_some(StateEvent::ProtocolSwitch(SwitchKind::Upgrade))
    }

    // The `record_*` methods update the cycle after a message, sent or
    // received, has been accepted by the state machine.

    fn record_request(
        &mut self,
        method: &Method,
        version: Version,
        fields: &Fields,
        framing: Framing,
        upgrades: Vec<Vec<u8>>,
    ) {
        if !fields.persistent(version) {
            self.state.disable_keep_alive();
        }
        self.cycle.request_kind = Some(RequestKind::from_method(method.as_bytes()));
        if fields.expects_continue(version, framing) {
            self.cycle.expect = Continue::Awaiting;
        }
        self.cycle.upgrade_proposals = upgrades;
    }

    fn record_informational(&mut self, status: StatusCode) {
        self.cycle.informational_received = true;
        match status.as_u16() {
            100 => self.cycle.expect = Continue::Continued,
            // No 100 Continue follows a switch.
            101 => self.cycle.expect.proceed(),
            _ => {}
        }
    }

    fn record_response(&mut self) {
        self.cycle.expect.proceed();
        self.cycle.upgrade_proposals.clear();
    }

    fn valid_upgrade_response(&self, version: Version, fields: &Fields, headers: &Headers) -> bool {
        version == Version::Http11
            && fields.upgrade
            && upgrade_protocols(headers).is_some_and(|selected| {
                !selected.is_empty()
                    && selected.iter().all(|selected| {
                        self.cycle
                            .upgrade_proposals
                            .iter()
                            .any(|offered| protocol_matches(offered, selected))
                    })
            })
    }

    /// Marks the local protocol actor as closed.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] if closing is invalid in the current
    /// local state.
    pub fn close(&mut self) -> Result<(), LocalProtocolError> {
        self.advance_local(StateEvent::ConnectionClosed)?;
        self.cycle.writer = None;
        Ok(())
    }
}

/// The event that starts a request, proposing any switch it offers.
fn request_event(method: &Method, upgrades: &[Vec<u8>]) -> StateEvent {
    StateEvent::Request(SwitchProposals::from_flags(
        *method == Method::CONNECT,
        !upgrades.is_empty(),
    ))
}

/// RFC 9110 Sections 9.3.6 and 9.3.8: CONNECT and TRACE requests have no
/// content.
fn content_forbidden(method: &Method, framing: Framing) -> bool {
    framing != Framing::Fixed(0) && [Method::CONNECT, Method::TRACE].contains(method)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NextEvent;

    #[test]
    fn a_drained_receive_buffer_releases_a_large_allocation() {
        let body = vec![b'a'; 1 << 20];
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(
                format!(
                    "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            )
            .unwrap();
        server.receive_data(&body).unwrap();

        while server.next_event().unwrap() != NextEvent::NeedData {}

        assert!(server.input.capacity() <= Limits::default().max_head_bytes);
    }
}
