//! Reading peer bytes into events.

use super::{Connection, Polled, content_forbidden, request_event};
use crate::state::StateEvent;
use crate::wire::{
    Chunk, Fields, Framing, Reader, Section, SectionProgress, find_crlf, incomplete_line_len,
    lines_so_far, local, only_empty_lines, parse_chunk_header, parse_request_head,
    parse_response_head, parse_trailers, reader, remote, start_line_unfinished, trim_ows_end,
    upgrade_protocols, valid_request_target,
};
use crate::{
    Data, EndOfMessage, ErrorKind, Event, Headers, LocalProtocolError, NextEvent, ProtocolError,
    ProtocolSwitched, RemoteProtocolError, Request, Response, Role, State, StatusCode, Version,
};

impl Connection {
    /// Appends peer bytes. Empty bytes mark transport EOF.
    ///
    /// A server discards bytes that follow a request ending the connection,
    /// such as one with `Connection: close` (RFC 9112 Section 9.6). A client
    /// discards empty lines received while no response is due; any other
    /// bytes received then end [`Connection::keep_alive`] at once and fail
    /// the next [`Connection::next_event`] (RFC 9112 Section 9.2).
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`], leaving the connection unchanged, if
    /// non-empty bytes are supplied after EOF has already been recorded, or
    /// if HTTP input is over: [`Event::ConnectionClosed`] or
    /// [`Event::ProtocolSwitched`] was delivered, or
    /// [`Connection::next_event`] returned a [`RemoteProtocolError`].
    pub fn receive_data(&mut self, data: &[u8]) -> Result<(), LocalProtocolError> {
        self.check_receiving()?;
        if self.eof && !data.is_empty() {
            return Err(local("receive_data called after EOF"));
        }
        if data.is_empty() {
            self.record_eof();
        } else if !self.discards_input() {
            self.input.extend(data);
            self.end_reuse_on_unsolicited_bytes();
        }
        Ok(())
    }

    /// RFC 9112 Section 9.6: a server must not process requests that follow
    /// one ending the connection, so it neither reads nor buffers them.
    /// https://www.rfc-editor.org/rfc/rfc9112.html#section-9.6
    fn discards_input(&self) -> bool {
        self.role == Role::Server && self.peer_state() == State::MustClose
    }

    #[doc(hidden)]
    /// Records `count` received body bytes that the caller keeps instead of
    /// passing to [`Connection::receive_data`], and returns whether it may.
    ///
    /// Bytes may be held only inside message payload with nothing buffered
    /// and no EOF, so they never need framing work. Held bytes count as
    /// received, and the caller hands them over, oldest first, with
    /// [`Connection::next_event_in_place`] before any `next_event` poll.
    pub fn hold_body_data(&mut self, count: usize) -> bool {
        let fits = count != 0
            && !self.eof
            && self.input.as_slice().is_empty()
            && self
                .payload_remaining()
                .is_some_and(|remaining| (self.held + count) as u64 <= remaining);
        if fits {
            self.held += count;
        }
        fits
    }

    #[doc(hidden)]
    /// Number of held body bytes not yet handed over.
    #[must_use]
    pub const fn held_body_len(&self) -> usize {
        self.held
    }

    #[doc(hidden)]
    /// Polls the `Data` event for the oldest `count` held body bytes and
    /// returns its chunk flags.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] if `count` is zero or exceeds the held
    /// bytes.
    pub fn next_event_in_place(
        &mut self,
        count: usize,
    ) -> Result<(bool, bool), LocalProtocolError> {
        if count == 0 || count > self.held {
            return Err(local("count does not match held body bytes"));
        }
        let (_, chunk_start, chunk_end) = self.advance_payload(count);
        self.peer_data(count, chunk_start, chunk_end)
            .map_err(|_| local("held body bytes are invalid in the peer state"))?;
        self.held -= count;
        Ok((chunk_start, chunk_end))
    }

    /// Polls the next peer event, or the reason there is none yet.
    ///
    /// Each event is returned once. The two waits may repeat:
    /// [`NextEvent::NeedData`] until more peer bytes arrive, and
    /// [`NextEvent::NeedResponse`] until the local response is complete.
    ///
    /// When the event is the [`Event::EndOfMessage`] that completes an
    /// exchange whose local message is already complete, and
    /// [`Connection::keep_alive`] holds, the next cycle has started by the
    /// time this returns: both states are [`State::Idle`].
    ///
    /// # Errors
    ///
    /// Returns [`ProtocolError::Remote`] if the peer input violates HTTP
    /// syntax, framing, configured limits, or the current protocol state,
    /// including bytes other than empty lines that reach a client with no
    /// response due (RFC 9112 Section 9.2). The connection has failed: the
    /// peer state is [`State::Error`].
    ///
    /// Returns [`ProtocolError::Local`], leaving the connection unchanged,
    /// if HTTP input is over: [`Event::ConnectionClosed`] or
    /// [`Event::ProtocolSwitched`] was delivered, or an earlier call
    /// returned [`ProtocolError::Remote`]; or if body bytes held by the
    /// caller have not been handed over.
    // Inlined so the event is built in the caller's frame, not copied out.
    #[inline(always)]
    pub fn next_event(&mut self) -> Result<NextEvent<'_>, ProtocolError> {
        self.check_receiving()?;
        // Held bytes precede the buffer, so polling it first would reorder the body.
        if self.held != 0 {
            return Err(local("held body bytes must be handed over first").into());
        }
        // No event borrows the buffer any more, so a drained one can shrink.
        self.input.release_if_empty(self.limits.max_head_bytes);
        Ok(match self.next_event_inner() {
            Ok(Polled::Event(event)) => NextEvent::Event(event),
            Ok(Polled::Data {
                count,
                chunk_start,
                chunk_end,
            }) => NextEvent::Event(Event::Data(Data {
                data: self.input.take(count),
                chunk_start,
                chunk_end,
            })),
            Ok(Polled::ProtocolSwitched) => {
                NextEvent::Event(Event::ProtocolSwitched(ProtocolSwitched {
                    trailing_data: self.input.take(self.input.as_slice().len()),
                    eof: self.eof,
                }))
            }
            Ok(Polled::NeedData) => NextEvent::NeedData,
            Ok(Polled::NeedResponse) => NextEvent::NeedResponse,
            Err(error) => return Err(self.peer_failed(error)),
        })
    }

    #[cold]
    fn peer_failed(&mut self, mut error: RemoteProtocolError) -> ProtocolError {
        if self.role == Role::Client {
            error.suggested_status_code = None;
        }
        self.state.process_error(self.role.peer());
        error.into()
    }

    fn record_eof(&mut self) {
        self.eof = true;
        self.end_reuse_after_eof();
    }

    /// Peer EOF ends reuse once no further message can follow it. A server
    /// that closed cannot answer another request, while a server keeps
    /// draining requests that a client buffered before its EOF.
    fn end_reuse_after_eof(&mut self) {
        if self.eof && (self.role == Role::Client || only_empty_lines(self.input.as_slice())) {
            self.state.disable_keep_alive();
        }
    }

    fn next_event_inner(&mut self) -> Result<Polled, RemoteProtocolError> {
        // RFC 9112 Section 9.2: with no response due, a client discards
        // empty lines and takes anything else as the end of delimitation.
        // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.2
        if self.no_response_due() {
            let Some(empty_lines) = self.idle_empty_lines() else {
                return Err(remote(
                    ErrorKind::Unexpected,
                    "the peer sent bytes that answer no request",
                    None,
                ));
            };
            self.input.consume(empty_lines);
        }

        match self.peer_state() {
            // RFC 9112 Section 2.2: empty lines before a message are ignored,
            // so they cannot turn a clean close into a truncated head. Lines
            // beyond the head limit still fail it, whatever the poll order.
            State::Idle
                if self.eof
                    && self.input.as_slice().len() <= self.limits.max_head_bytes
                    && only_empty_lines(self.input.as_slice()) =>
            {
                self.input.consume(self.input.as_slice().len());
                return self.peer_closed();
            }
            // The request proposed a switch that the local server has
            // neither accepted nor declined.
            State::MightSwitchProtocol => return Ok(Polled::NeedResponse),
            State::SwitchedProtocol => {
                self.switched = true;
                return Ok(Polled::ProtocolSwitched);
            }
            State::Done | State::MustClose => {
                if self.discards_input() {
                    self.input.consume(self.input.as_slice().len());
                } else if self.role == Role::Server
                    && !only_empty_lines(lines_so_far(self.input.as_slice(), self.eof))
                {
                    // Pipelined bytes wait for the local response to end;
                    // empty lines before a request are not one.
                    return Ok(Polled::NeedResponse);
                }
                return self.peer_closed_or_need_data();
            }
            _ => {}
        }

        match self.cycle.reader {
            Reader::Head => self.read_head(),
            Reader::Fixed(0) => self.finish_peer(Headers::new()),
            Reader::Fixed(_) => self.read_payload("unexpected EOF in Content-Length body"),
            Reader::CloseDelimited => {
                let count = self.input.as_slice().len();
                if count > 0 {
                    return self.peer_data(count, false, false);
                }
                if self.eof {
                    return self.finish_peer(Headers::new());
                }
                Ok(Polled::NeedData)
            }
            Reader::Chunked(chunk) => self.read_chunked(chunk),
        }
    }

    fn read_head(&mut self) -> Result<Polled, RemoteProtocolError> {
        if !self.section_due(Section::Head) {
            return self.wait_for_section(Section::Head);
        }
        let max_headers = self.limits.max_header_count;
        if self.role == Role::Server {
            let Some((end, request)) = parse_request_head(self.section(), max_headers)? else {
                return self.wait_for_section(Section::Head);
            };
            self.input.consume(end);
            self.cycle.progress = SectionProgress::default();
            self.accept_request(request)
        } else {
            let Some((end, response, dropped)) =
                parse_response_head(self.section(), max_headers, self.lenient)?
            else {
                return self.wait_for_section(Section::Head);
            };
            // A dropped line may have been a framing field, so the next
            // message's boundary cannot be trusted.
            if dropped {
                self.state.disable_keep_alive();
            }
            self.input.consume(end);
            self.cycle.progress = SectionProgress::default();
            self.accept_response(response)
        }
    }

    /// Whether the buffered field section should be handed to `httparse`.
    ///
    /// A section larger than the limit is parsed once more before it is
    /// rejected, so a syntax error within the limit wins under any
    /// segmentation.
    fn section_due(&mut self, section: Section) -> bool {
        self.eof
            || self.input.as_slice().len() > self.limits.max_head_bytes
            || self.cycle.progress.due(self.input.as_slice(), section)
    }

    /// The buffered field section prefix within the configured byte limit.
    fn section(&self) -> &[u8] {
        let data = self.input.as_slice();
        &data[..data.len().min(self.limits.max_head_bytes)]
    }

    fn wait_for_section(&mut self, section: Section) -> Result<Polled, RemoteProtocolError> {
        if self.input.as_slice().len() <= self.limits.max_head_bytes {
            if self.eof && section == Section::Head && self.no_response_received() {
                return Err(remote(
                    ErrorKind::NoResponse,
                    "the peer closed the connection before sending a response",
                    None,
                ));
            }
            return self.need_data_or_eof(match section {
                Section::Head => "unexpected EOF in HTTP head",
                Section::Trailers => "unexpected EOF in trailers",
            });
        }
        if section == Section::Trailers {
            return Err(remote(
                ErrorKind::TooLarge,
                "HTTP trailers exceed max_head_bytes",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        // RFC 9112 Section 3: a request line too long to parse is a 414.
        let status = if start_line_unfinished(self.section()) {
            StatusCode::URI_TOO_LONG
        } else {
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE
        };
        Err(remote(
            ErrorKind::TooLarge,
            "HTTP head exceeds max_head_bytes",
            Some(status),
        ))
    }

    fn accept_request(&mut self, mut request: Request) -> Result<Polled, RemoteProtocolError> {
        let version = request.http_version;
        self.cycle.request_version = Some(version);
        self.peer_version = Some(version);
        if !valid_request_target(request.method.as_bytes(), &request.target) {
            return Err(remote(
                ErrorKind::Malformed,
                "invalid request target",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        let fields = Fields::scan(&request.headers);
        if !fields.valid_host(version) {
            return Err(remote(
                ErrorKind::Malformed,
                "request has a missing, duplicate, or invalid Host field",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        let framing = fields.framing(version, false)?;
        if content_forbidden(&request.method, framing) {
            return Err(remote(
                ErrorKind::Framing,
                "CONNECT and TRACE requests cannot carry content",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        let upgrades = if version == Version::Http11 && fields.upgrade {
            upgrade_protocols(&request.headers).unwrap_or_default()
        } else {
            Vec::new()
        };
        self.advance_peer(request_event(&request.method, &upgrades))?;
        self.record_request(&request.method, version, &fields, framing, upgrades);
        self.cycle.reader = reader(framing);
        request.content_length = framing.length();
        Ok(Polled::Event(Event::Request(request)))
    }

    fn accept_response(&mut self, mut response: Response) -> Result<Polled, RemoteProtocolError> {
        let (status, version) = (response.status, response.http_version);
        let mut fields = Fields::scan(&response.headers);
        // RFC 9112 Section 6.3 item 3: the message may be an attempt at
        // response splitting, so the connection is not reused after it.
        let overridden =
            self.transfer_encoding_overrides_content_length && fields.drop_overridden_length();
        let framing = fields.framing(version, true);
        if status.is_informational() {
            let event = self
                .informational_event(status, version, &fields, &response.headers)
                .ok_or_else(|| {
                    remote(ErrorKind::Unexpected, "invalid 101 Upgrade response", None)
                })?;
            self.advance_peer(event)?;
            // RFC 9112 Sections 6.1 and 6.3: faulty framing fields end the
            // connection even on a message that has no content.
            if framing.is_err() || overridden {
                self.state.disable_keep_alive();
            }
            self.record_informational(status);
            self.peer_version = Some(version);
            response.content_length = Some(0);
            return Ok(Polled::Event(Event::InformationalResponse(response)));
        }
        self.advance_peer(self.final_response_event(status))?;
        if !fields.persistent(version) || overridden {
            self.state.disable_keep_alive();
        }
        self.record_response();
        self.peer_version = Some(version);
        let framing = if self.response_has_no_body(status) {
            if framing.is_err() {
                self.state.disable_keep_alive();
            }
            Framing::Fixed(0)
        } else {
            framing?
        };
        if framing == Framing::CloseDelimited {
            self.state.disable_keep_alive();
        }
        self.cycle.reader = reader(framing);
        response.content_length = framing.length();
        Ok(Polled::Event(Event::Response(response)))
    }

    fn read_chunked(&mut self, chunk: Chunk) -> Result<Polled, RemoteProtocolError> {
        match chunk {
            Chunk::Size { scanned } => self.read_chunk_size(scanned),
            Chunk::Data { .. } => self.read_payload("unexpected EOF in chunk data"),
            Chunk::DataEnd => {
                if self.input.as_slice().len() < 2 {
                    return self.need_data_or_eof("unexpected EOF after chunk data");
                }
                if &self.input.as_slice()[..2] != b"\r\n" {
                    return Err(remote(
                        ErrorKind::Framing,
                        "chunk data is not followed by CRLF",
                        Some(StatusCode::BAD_REQUEST),
                    ));
                }
                self.input.consume(2);
                self.cycle.reader = Reader::Chunked(Chunk::Size { scanned: 0 });
                self.next_event_inner()
            }
            Chunk::Trailers => {
                if !self.section_due(Section::Trailers) {
                    return self.wait_for_section(Section::Trailers);
                }
                let Some((end, trailers)) = parse_trailers(
                    self.section(),
                    self.limits.max_header_count,
                    self.role == Role::Client,
                )?
                else {
                    return self.wait_for_section(Section::Trailers);
                };
                self.input.consume(end);
                self.cycle.progress = SectionProgress::default();
                self.finish_peer(trailers)
            }
        }
    }

    /// Reads a chunk-size line, whose CRLF search resumes at `scanned`.
    fn read_chunk_size(&mut self, scanned: usize) -> Result<Polled, RemoteProtocolError> {
        let input = self.input.as_slice();
        let end = find_crlf(input, scanned);
        let line_len = end.map_or_else(|| incomplete_line_len(input), |end| end - 2);
        if line_len > self.limits.max_head_bytes {
            return Err(remote(
                ErrorKind::TooLarge,
                "chunk line exceeds max_head_bytes",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        let Some(end) = end else {
            self.cycle.reader = Reader::Chunked(Chunk::Size {
                scanned: input.len().saturating_sub(1),
            });
            return self.need_data_or_eof("unexpected EOF in chunk size");
        };
        let line = &input[..end - 2];
        // RFC 9112 Section 7.1 allows no whitespace ending the line; only a
        // lenient client tolerates it, since requests are never lenient.
        let size_line = if self.lenient && self.role == Role::Client {
            trim_ows_end(line)
        } else {
            line
        };
        let size = parse_chunk_header(size_line).ok_or_else(|| {
            remote(
                ErrorKind::Framing,
                "invalid chunk size",
                Some(StatusCode::BAD_REQUEST),
            )
        })?;
        // RFC 9112 Section 7.1.1: bound extension bytes across the whole
        // message, not only within one chunk-size line.
        let digits = line
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count();
        self.cycle.chunk_extension_bytes += line.len() - digits;
        if self.cycle.chunk_extension_bytes > self.limits.max_head_bytes {
            return Err(remote(
                ErrorKind::TooLarge,
                "chunk extensions exceed max_head_bytes",
                Some(StatusCode::BAD_REQUEST),
            ));
        }
        self.input.consume(end);
        if size == 0 {
            self.cycle.reader = Reader::Chunked(Chunk::Trailers);
            self.cycle.progress = SectionProgress::default();
        } else {
            self.cycle.reader = Reader::Chunked(Chunk::Data {
                remaining: size,
                first: true,
            });
        }
        self.next_event_inner()
    }

    /// Payload bytes left before the decoder needs framing again, while the
    /// peer is sending a body.
    fn payload_remaining(&self) -> Option<u64> {
        if self.peer_state() != State::SendBody {
            return None;
        }
        match self.cycle.reader {
            Reader::Fixed(remaining) if remaining > 0 => Some(remaining),
            Reader::Chunked(Chunk::Data { remaining, .. }) => Some(remaining),
            Reader::CloseDelimited => Some(u64::MAX),
            _ => None,
        }
    }

    /// Moves the decoder past at most `available` payload bytes and returns
    /// how many it took with their chunk flags. The reader must be in payload.
    fn advance_payload(&mut self, available: usize) -> (usize, bool, bool) {
        match self.cycle.reader {
            Reader::Fixed(remaining) => {
                let count = within(remaining, available);
                self.cycle.reader = Reader::Fixed(remaining - count as u64);
                (count, false, false)
            }
            Reader::Chunked(Chunk::Data { remaining, first }) => {
                let count = within(remaining, available);
                let last = count as u64 == remaining;
                self.cycle.reader = Reader::Chunked(if last {
                    Chunk::DataEnd
                } else {
                    Chunk::Data {
                        remaining: remaining - count as u64,
                        first: false,
                    }
                });
                (count, first, last)
            }
            _ => (available, false, false),
        }
    }

    fn read_payload(&mut self, eof_message: &str) -> Result<Polled, RemoteProtocolError> {
        let available = self.input.as_slice().len();
        if available == 0 {
            return self.need_data_or_eof(eof_message);
        }
        let (count, chunk_start, chunk_end) = self.advance_payload(available);
        self.peer_data(count, chunk_start, chunk_end)
    }

    fn peer_data(
        &mut self,
        count: usize,
        chunk_start: bool,
        chunk_end: bool,
    ) -> Result<Polled, RemoteProtocolError> {
        self.advance_peer(StateEvent::Data)?;
        self.cycle.expect.proceed();
        Ok(Polled::Data {
            count,
            chunk_start,
            chunk_end,
        })
    }

    fn finish_peer(&mut self, trailers: Headers) -> Result<Polled, RemoteProtocolError> {
        self.advance_peer(StateEvent::EndOfMessage)?;
        self.end_reuse_after_eof();
        self.end_reuse_on_unsolicited_bytes();
        self.cycle.reader = Reader::Head;
        // A request that ended has nothing left to send after 100 Continue.
        self.cycle.expect.proceed();
        self.finish_cycle();
        Ok(Polled::Event(Event::EndOfMessage(EndOfMessage {
            trailers,
        })))
    }

    fn peer_closed_or_need_data(&mut self) -> Result<Polled, RemoteProtocolError> {
        if self.eof {
            return self.peer_closed();
        }
        Ok(Polled::NeedData)
    }

    fn peer_closed(&mut self) -> Result<Polled, RemoteProtocolError> {
        self.advance_peer(StateEvent::ConnectionClosed)?;
        Ok(Polled::Event(Event::ConnectionClosed))
    }

    /// Whether a client's request has had no response byte: no `1xx`
    /// response and nothing buffered but empty lines.
    fn no_response_received(&self) -> bool {
        self.role == Role::Client
            && !self.cycle.informational_received
            && only_empty_lines(self.input.as_slice())
    }

    fn need_data_or_eof(&mut self, message: &str) -> Result<Polled, RemoteProtocolError> {
        if self.eof {
            Err(remote(
                ErrorKind::Truncated,
                message,
                Some(StatusCode::BAD_REQUEST),
            ))
        } else {
            Ok(Polled::NeedData)
        }
    }
}

/// The bytes of `available` that a payload with `remaining` bytes left takes.
/// A remainder beyond `usize` on a 32-bit target exceeds any buffer.
fn within(remaining: u64, available: usize) -> usize {
    usize::try_from(remaining).map_or(available, |remaining| remaining.min(available))
}
