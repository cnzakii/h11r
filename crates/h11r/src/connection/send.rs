//! Serializing local events into bytes.

use super::{Connection, RequestKind, content_forbidden, request_event};
use crate::state::StateEvent;
use crate::wire::{
    Fields, Framing, Reader, local, only_empty_lines, serialize_request, serialize_response,
    set_connection_option, upgrade_protocols, valid_request_target, validate_headers,
    validate_reason, validate_trailers, write_headers,
};
use crate::{
    DataParts, DataPrefix, Headers, InformationalResponse, LocalProtocolError, Request, Response,
    Role, State, StatusCode, Version,
};

impl Connection {
    /// Serializes a client request head and begins its body.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] for the wrong role or state, an invalid
    /// request target or field, inconsistent message framing, received
    /// bytes other than empty lines, which cannot answer this request, or a
    /// recorded EOF, after which no response can arrive.
    pub fn send_request(&mut self, request: Request) -> Result<Vec<u8>, LocalProtocolError> {
        if self.role != Role::Client {
            return Err(local("only a client connection can send a request"));
        }
        if self.local_state() != State::Idle {
            return Err(local("event is invalid in the local state"));
        }
        // RFC 9112 Section 9.2: bytes that arrived with no outstanding
        // request are not a response, so they cannot answer this one. Empty
        // lines are discarded once the request is accepted.
        let empty_lines = self
            .idle_empty_lines()
            .ok_or_else(|| local("the peer sent bytes before any request"))?;
        if self.eof {
            return Err(local("the peer closed the connection"));
        }
        let fields = Fields::scan(&request.headers);
        validate_request(&request, &fields)?;
        let framing = fields
            .framing(request.http_version, false)
            .map_err(|error| local(error.message))?;
        if content_forbidden(&request.method, framing) {
            return Err(local("CONNECT and TRACE requests cannot carry content"));
        }
        if framing == Framing::Fixed(0) && fields.expect_continue {
            return Err(local("100-continue requires request content"));
        }
        let upgrades =
            upgrade_protocols(&request.headers).ok_or_else(|| local("invalid Upgrade field"))?;
        if fields.upgrade && upgrades.is_empty() {
            return Err(local("Connection: upgrade requires an Upgrade field"));
        }
        let upgrades = if request.http_version == Version::Http11 {
            upgrades
        } else {
            Vec::new()
        };
        self.advance_local(request_event(&request.method, &upgrades))?;
        self.input.consume(empty_lines);
        self.record_request(
            &request.method,
            request.http_version,
            &fields,
            framing,
            upgrades,
        );
        self.cycle.writer = Some(framing);
        // RFC 9112 Section 6.3 item 7: such a request has no content.
        self.cycle.no_content = (!fields.has_framing())
            .then_some("a request without Content-Length or Transfer-Encoding has no content");
        Ok(serialize_request(&request, fields.host_at))
    }

    /// Serializes a server informational response head.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] for the wrong role or state, an invalid
    /// response, an HTTP/1.0 client, or a protocol switch that was not validly
    /// proposed.
    pub fn send_informational_response(
        &mut self,
        response: InformationalResponse,
    ) -> Result<Vec<u8>, LocalProtocolError> {
        if self.role != Role::Server || !response.status.is_informational() {
            return Err(local(
                "an informational response requires a server role and 1xx status",
            ));
        }
        // RFC 9110 Section 15.2: HTTP/1.0 did not define any 1xx status codes.
        if self.peer_version == Some(Version::Http10) {
            return Err(local("a 1xx response cannot be sent to an HTTP/1.0 client"));
        }
        validate_headers(&response.headers)?;
        validate_reason(&response.reason)?;
        let fields = Fields::scan(&response.headers);
        fields.check_send()?;
        if fields.has_framing() {
            return Err(local("informational responses cannot carry framing fields"));
        }
        let event = self
            .informational_event(
                response.status,
                response.http_version,
                &fields,
                &response.headers,
            )
            .ok_or_else(|| local("invalid 101 Upgrade response"))?;
        self.advance_local(event)?;
        self.record_informational(response.status);
        Ok(serialize_response(
            response.http_version,
            response.status,
            &response.reason,
            &response.headers,
        ))
    }

    /// Serializes a final server response head and begins its body.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] for the wrong role or state, an invalid
    /// response, a received status above `599`, or framing forbidden by the
    /// request method or status.
    pub fn send_response(&mut self, response: Response) -> Result<Vec<u8>, LocalProtocolError> {
        let Response {
            status,
            reason,
            mut headers,
            http_version: version,
            ..
        } = response;
        let fields = self.check_response(status, &reason, &headers)?;
        let http11 = self.peer_version == Some(Version::Http11) && version == Version::Http11;
        let framing = self.response_framing(status, version, http11, &fields, &mut headers)?;

        self.advance_local(self.final_response_event(status))?;
        // Recorded before the head is written, so its `Connection` option
        // reflects every reason to close known now.
        if self.response_requires_close(status, framing, &fields) {
            self.state.disable_keep_alive();
        }
        self.record_response();
        let connect = self.opens_tunnel(status);
        if !connect {
            if !self.keep_alive() {
                set_connection_option(&mut headers, b"close");
            } else if !http11 {
                // RFC 9112 Section 9.3: an HTTP/1.0 recipient persists only
                // when the response carries the legacy option.
                set_connection_option(&mut headers, b"keep-alive");
            }
        }
        // RFC 9110 Section 9.3.6: a tunnel replaces the message body.
        self.cycle.writer = (!connect).then_some(framing);
        self.cycle.no_content = match status.as_u16() {
            _ if self.request_is(RequestKind::Head) => {
                Some("a response to a HEAD request has no content")
            }
            204 | 304 => Some("a 204 or 304 response has no content"),
            205 => Some("a 205 response has no content"),
            _ => None,
        };
        Ok(serialize_response(version, status, &reason, &headers))
    }

    /// Validates a final response head and returns its scanned fields.
    fn check_response(
        &self,
        status: StatusCode,
        reason: &[u8],
        headers: &Headers,
    ) -> Result<Fields, LocalProtocolError> {
        if self.role != Role::Server || status.is_informational() {
            return Err(local(
                "a final response requires a server role and non-1xx status",
            ));
        }
        // RFC 9110 Section 15: codes above 599 are invalid on the wire.
        if !status.sendable() {
            return Err(local("a status above 599 cannot be sent"));
        }
        validate_headers(headers)?;
        validate_reason(reason)?;
        let fields = Fields::scan(headers);
        fields.check_send()?;
        // RFC 9110 Section 7.8: a 426 names the protocols to upgrade to.
        if status.as_u16() == 426
            && upgrade_protocols(headers).is_none_or(|protocols| protocols.is_empty())
        {
            return Err(local("a 426 response requires an Upgrade field"));
        }
        if (status.as_u16() == 204 || self.opens_tunnel(status)) && fields.has_framing() {
            return Err(local("this response status cannot carry framing fields"));
        }
        Ok(fields)
    }

    /// Chooses how the response content is framed, and edits `headers` to
    /// announce it when the caller declared none.
    fn response_framing(
        &self,
        status: StatusCode,
        version: Version,
        http11: bool,
        fields: &Fields,
        headers: &mut Headers,
    ) -> Result<Framing, LocalProtocolError> {
        // Bodyless framing fields describe the response a GET would get, so
        // they need only be valid response framing; content this connection
        // sends must use a framing it can write.
        let bodyless = self.response_has_no_body(status);
        let declared_framing = |version| {
            fields
                .framing(version, bodyless)
                .map_err(|error| local(error.message))
        };
        // A chunked response to an HTTP/1.0 peer is sent close-delimited,
        // once its framing has been checked as it would be for HTTP/1.1.
        let stripped = !http11 && fields.has_transfer_encoding();
        if stripped {
            declared_framing(Version::Http11)?;
            headers.retain(|name, _| !name.eq_ignore_ascii_case(b"transfer-encoding"));
        }
        let declared = fields.has_framing() && !stripped;
        if bodyless {
            if declared {
                declared_framing(version)?;
            }
            Ok(Framing::Fixed(0))
        } else if status.as_u16() == 205 {
            // RFC 9110 Section 15.3.6: a 205 response has no content and
            // indicates that with a zero length or by closing.
            if !declared {
                headers.push(b"Content-Length", b"0");
            } else if declared_framing(version)? != Framing::Fixed(0) {
                return Err(local("a 205 response cannot carry content"));
            }
            Ok(Framing::Fixed(0))
        } else if !declared && http11 {
            headers.push(b"Transfer-Encoding", b"chunked");
            Ok(Framing::Chunked)
        } else if !declared {
            Ok(Framing::CloseDelimited)
        } else {
            declared_framing(version)
        }
    }

    /// Whether the response ends connection reuse.
    ///
    /// RFC 9110 Section 10.1.1 leaves a response sent before the request
    /// content has been read to say whether the server will close or read on,
    /// so the caller decides. Unread content forces closure only when it can
    /// never arrive: the peer already closed, or the client is still awaiting
    /// 100 Continue and has sent none. After the peer's EOF, a request whose
    /// content is all buffered is the last one unless another follows it, so
    /// the response closes whether it is sent before or after the request's
    /// end is polled. RFC 9110 Section 15.5.9: a 408 means the server
    /// stopped waiting and will close. RFC 9931 Section 8: a proxy server
    /// rejecting CONNECT must close, since the client may have sent tunnel
    /// bytes already; this engine cannot know that the client waits for a
    /// 2xx, so a server always closes.
    /// https://www.rfc-editor.org/rfc/rfc9931.html#section-8
    fn response_requires_close(
        &self,
        status: StatusCode,
        framing: Framing,
        fields: &Fields,
    ) -> bool {
        let received = self.held + self.input.as_slice().len();
        let unread = self.peer_state() == State::SendBody
            && match self.cycle.reader {
                Reader::Fixed(remaining) => remaining > received as u64,
                _ => true,
            };
        // After EOF, a request is the last one unless more than empty lines
        // follow its content. A chunked request's end is unknown until it is
        // read, so its content counts as unread.
        let last_request = self.eof
            && self.peer_state() == State::SendBody
            && match self.cycle.reader {
                Reader::Fixed(remaining) => {
                    unread
                        || only_empty_lines(
                            &self.input.as_slice()[remaining as usize - self.held..],
                        )
                }
                _ => true,
            };
        framing == Framing::CloseDelimited
            || last_request
            || (unread && self.cycle.waiting_for_continue && received == 0)
            || status.as_u16() == 408
            || (self.request_is(RequestKind::Connect) && !self.opens_tunnel(status))
            || fields.close
    }

    /// Serializes body bytes according to the selected message framing.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] if no message body is active, the current
    /// state forbids data, or the bytes exceed `Content-Length`.
    pub fn send_data(&mut self, data: &[u8]) -> Result<Vec<u8>, LocalProtocolError> {
        let (prefix, suffix) = self.send_data_framing(data.len())?;
        Ok([&prefix, data, suffix].concat())
    }

    /// Returns framing around the unchanged body object, avoiding a body copy.
    ///
    /// Write the returned prefix, body, and suffix in order without changing
    /// the body until all three writes complete.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] under the same conditions as
    /// [`Connection::send_data`].
    pub fn send_data_parts<T: AsRef<[u8]>>(
        &mut self,
        data: T,
    ) -> Result<DataParts<T>, LocalProtocolError> {
        let (prefix, suffix) = self.send_data_framing(data.as_ref().len())?;
        Ok(DataParts {
            prefix,
            data,
            suffix,
        })
    }

    #[doc(hidden)]
    /// Returns framing bytes for a body object with `length` bytes.
    ///
    /// The caller must write exactly `length` body bytes between the returned
    /// prefix and suffix.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] if the current message cannot accept a
    /// body object of that length.
    pub fn send_data_framing(
        &mut self,
        length: usize,
    ) -> Result<(DataPrefix, &'static [u8]), LocalProtocolError> {
        let (next, prefix, suffix): (_, _, &'static [u8]) = match self
            .cycle
            .writer
            .ok_or_else(|| local("no message body is being sent"))?
        {
            Framing::Fixed(remaining) if length as u64 <= remaining => (
                Framing::Fixed(remaining - length as u64),
                DataPrefix::default(),
                b"",
            ),
            Framing::Fixed(_) => {
                return Err(local(
                    self.cycle
                        .no_content
                        .unwrap_or("body exceeds Content-Length"),
                ));
            }
            Framing::CloseDelimited => (Framing::CloseDelimited, DataPrefix::default(), b""),
            Framing::Chunked if length == 0 => (Framing::Chunked, DataPrefix::default(), b""),
            Framing::Chunked => (Framing::Chunked, DataPrefix::chunk_size(length), b"\r\n"),
        };
        self.advance_local(StateEvent::Data)?;
        self.cycle.writer = Some(next);
        self.cycle.waiting_for_continue = false;
        // A server may omit 100 Continue once content has started to arrive,
        // RFC 9110 Section 10.1.1, so a later 101 no longer needs one.
        self.cycle.continue_before_upgrade = false;
        Ok((prefix, suffix))
    }

    /// Finishes the local message and serializes any required terminator.
    ///
    /// When this completes an exchange whose peer message is already
    /// complete, and [`Connection::keep_alive`] holds, the next cycle has
    /// started by the time this returns: both states are [`State::Idle`],
    /// and a server's next poll reads a request that was pipelined.
    ///
    /// Core fields that require header-time processing are rejected in
    /// trailers. Callers remain responsible for ensuring that extension field
    /// definitions permit trailer use.
    ///
    /// # Errors
    ///
    /// Returns [`LocalProtocolError`] if the body length is incomplete, the
    /// framing forbids trailers, a trailer field is invalid, or the state does
    /// not permit message completion.
    pub fn end_of_message(&mut self, trailers: Headers) -> Result<Vec<u8>, LocalProtocolError> {
        validate_trailers(&trailers)?;
        let bytes = match self
            .cycle
            .writer
            .ok_or_else(|| local("no message body is being sent"))?
        {
            Framing::Fixed(0) | Framing::CloseDelimited if trailers.is_empty() => Vec::new(),
            Framing::Fixed(0) | Framing::CloseDelimited => {
                return Err(local("only chunked messages can carry trailers"));
            }
            Framing::Fixed(_) => return Err(local("body is shorter than Content-Length")),
            Framing::Chunked => {
                let mut out = b"0\r\n".to_vec();
                write_headers(&mut out, &trailers);
                out.extend_from_slice(b"\r\n");
                out
            }
        };
        self.advance_local(StateEvent::EndOfMessage)?;
        self.cycle.writer = None;
        self.cycle.waiting_for_continue = false;
        self.cycle.continue_before_upgrade = false;
        self.finish_cycle();
        Ok(bytes)
    }
}

/// Validates a request head before it is sent.
fn validate_request(request: &Request, fields: &Fields) -> Result<(), LocalProtocolError> {
    if !valid_request_target(request.method.as_bytes(), &request.target) {
        return Err(local("invalid request target for the request method"));
    }
    validate_headers(&request.headers)?;
    fields.check_send()?;
    // RFC 9110 Section 7.2: a user agent generates Host in every version.
    if !fields.valid_host(Version::Http11) {
        return Err(local(
            "request has a missing, duplicate, or invalid Host field",
        ));
    }
    Ok(())
}
