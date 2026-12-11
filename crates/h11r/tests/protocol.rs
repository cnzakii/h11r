use h11r::{
    Connection, Data, EndOfMessage, Event, Headers, Limits, NextEvent, ProtocolSwitched, Request,
    Response, Role, State, Version,
};
use h11r::{ErrorKind, InvalidLimits, LocalProtocolError, Method, ProtocolError, StatusCode};

fn headers<const COUNT: usize>(fields: [(&[u8], &[u8]); COUNT]) -> Headers {
    Headers::from(fields)
}

fn data(value: &[u8], chunk_start: bool, chunk_end: bool) -> Data<'_> {
    Data {
        data: value,
        chunk_start,
        chunk_end,
    }
}

/// Whether both actors are idle: no exchange has begun, or the last one
/// completed and the connection started its next cycle.
fn idle(connection: &Connection) -> bool {
    (connection.local_state(), connection.peer_state()) == (State::Idle, State::Idle)
}

/// The kind of the peer error that the next poll returns.
fn remote_kind(connection: &mut Connection) -> ErrorKind {
    match connection.next_event() {
        Err(ProtocolError::Remote(error)) => error.kind(),
        other => panic!("expected a peer error, got {other:?}"),
    }
}

fn event(connection: &mut Connection) -> Event<'_> {
    match connection.next_event().expect("valid peer input") {
        NextEvent::Event(event) => event,
        other => panic!("expected event, got {other:?}"),
    }
}

/// An owned copy of a drained event, for tests that accumulate events while
/// continuing to feed the connection.
#[derive(Debug, Eq, PartialEq)]
enum Received {
    Request,
    Data {
        data: Vec<u8>,
        chunk_start: bool,
        chunk_end: bool,
    },
    EndOfMessage {
        trailers: Headers,
    },
}

fn drain(connection: &mut Connection, events: &mut Vec<Received>) {
    assert!(
        !drain_until_wait(connection, events),
        "no response is owed before more requests can be read"
    );
}

/// Collects events until a wait; returns whether it is `NeedResponse`.
fn drain_until_wait(connection: &mut Connection, events: &mut Vec<Received>) -> bool {
    loop {
        match connection.next_event().expect("valid peer input") {
            NextEvent::Event(Event::Request(_)) => events.push(Received::Request),
            NextEvent::Event(Event::Data(data)) => events.push(Received::Data {
                data: data.data.to_vec(),
                chunk_start: data.chunk_start,
                chunk_end: data.chunk_end,
            }),
            NextEvent::Event(Event::EndOfMessage(end)) => events.push(Received::EndOfMessage {
                trailers: end.trailers,
            }),
            NextEvent::Event(event) => panic!("unexpected event {event:?}"),
            NextEvent::NeedData => return false,
            NextEvent::NeedResponse => return true,
        }
    }
}

#[test]
fn public_states_follow_a_complete_reusable_exchange() {
    // RFC 9112 Sections 2.1 and 9.3:
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.1
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3
    let mut server = Connection::new(Role::Server);
    assert_eq!(
        (server.local_state(), server.peer_state()),
        (State::Idle, State::Idle)
    );

    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert_eq!(
        (server.local_state(), server.peer_state()),
        (State::SendResponse, State::Done)
    );

    let bytes = server
        .send_response(Response::new(StatusCode::NO_CONTENT, Headers::new()))
        .unwrap();
    assert_eq!(bytes, b"HTTP/1.1 204 No Content\r\n\r\n");
    assert_eq!(
        (server.local_state(), server.peer_state()),
        (State::SendBody, State::Done)
    );
    assert!(server.end_of_message(Headers::new()).unwrap().is_empty());
    assert_eq!(
        (server.local_state(), server.peer_state()),
        (State::Idle, State::Idle)
    );
}

#[test]
fn segmented_request_preserves_headers_and_content_length_body() {
    // RFC 9112 Sections 2.2 and 6.3:
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    let mut server = Connection::new(Role::Server);
    for part in [
        b"POST /items HTTP/1.1\r\nHost: ex".as_slice(),
        b"ample.test\r\nX-Tag: one\r\nX-Tag: two\r\nContent-Length: 5\r\n\r\nhe",
    ] {
        server.receive_data(part).unwrap();
    }

    let Event::Request(request) = event(&mut server) else {
        panic!("expected request")
    };
    assert_eq!(request.method.as_bytes(), b"POST");
    assert_eq!(request.target, b"/items");
    assert_eq!(request.http_version, Version::Http11);
    assert_eq!(
        request.headers,
        headers([
            (b"Host", b"example.test"),
            (b"X-Tag", b"one"),
            (b"X-Tag", b"two"),
            (b"Content-Length", b"5"),
        ])
    );
    assert_eq!(event(&mut server), Event::Data(data(b"he", false, false)));
    assert_eq!(server.next_event().unwrap(), NextEvent::NeedData);

    server.receive_data(b"llo").unwrap();
    assert_eq!(event(&mut server), Event::Data(data(b"llo", false, false)));
    assert_eq!(
        event(&mut server),
        Event::EndOfMessage(EndOfMessage::default())
    );
}

#[test]
fn incomplete_invalid_heads_have_one_error_across_transport_splits() {
    // Transport segmentation cannot change a parser diagnosis. In particular,
    // EOF must give httparse one final chance to reject an invalid prefix.
    let cases = [b"\n~\x8a".as_slice(), b"\r\nHTTP/X".as_slice()];
    for wire in cases {
        let run = |chunk_size: usize| {
            let mut client = Connection::new(Role::Client);
            client
                .send_request(Request::new(
                    Method::GET,
                    b"/",
                    headers([(b"Host", b"example.test")]),
                ))
                .unwrap();
            client.end_of_message(Headers::new()).unwrap();
            for chunk in wire.chunks(chunk_size) {
                client.receive_data(chunk).unwrap();
                if let Err(error) = client.next_event() {
                    return error.to_string();
                }
            }
            client.receive_data(b"").unwrap();
            client.next_event().unwrap_err().to_string()
        };
        assert_eq!(run(wire.len()), run(1), "wire={wire:?}");
    }
}

#[test]
fn chunked_body_reports_chunk_boundaries_and_trailers() {
    // RFC 9112 Sections 7.1 and 7.1.2:
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nDigest: ok\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert_eq!(event(&mut server), Event::Data(data(b"abc", true, true)));
    assert_eq!(
        event(&mut server),
        Event::EndOfMessage(EndOfMessage {
            trailers: headers([(b"Digest", b"ok")])
        })
    );
}

#[test]
fn head_limit_also_bounds_incomplete_chunk_size_lines() {
    // Chunk extensions are unbounded protocol syntax, so the field-section
    // byte budget also caps an incomplete chunk-size control line.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.1
    let limits = Limits::default()
        .with_max_head_bytes(64)
        .unwrap()
        .with_max_header_count(8)
        .unwrap();
    let mut chunked = Connection::new(Role::Server).limits(limits);
    chunked
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut chunked), Event::Request(_)));
    assert_eq!(chunked.next_event().unwrap(), NextEvent::NeedData);

    let mut body = b"1;".to_vec();
    body.extend(std::iter::repeat_n(b'a', 62));
    body.extend_from_slice(b"\r\nx\r\n0\r\n\r\n");
    let mut events = Vec::new();
    for byte in body {
        chunked.receive_data(&[byte]).unwrap();
        drain(&mut chunked, &mut events);
    }
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Received::Data { .. }))
    );
    assert!(matches!(events.last(), Some(Received::EndOfMessage { .. })));

    let mut oversized_chunk = Connection::new(Role::Server).limits(limits);
    oversized_chunk
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut oversized_chunk), Event::Request(_)));
    oversized_chunk.receive_data(&[b'1'; 65]).unwrap();
    let error = oversized_chunk.next_event().unwrap_err();
    assert_eq!(
        (
            error.kind(),
            error.suggested_status_code().map(StatusCode::as_u16)
        ),
        (Some(ErrorKind::TooLarge), Some(400))
    );
}

#[test]
fn independent_inbound_limits_are_segmentation_invariant() {
    // RFC 9112 leaves concrete resource limits to implementations. A complete
    // section and every transport segmentation of it must have one decision.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    let cases = [
        (
            Limits::default()
                .with_max_head_bytes(24)
                .unwrap()
                .with_max_header_count(10)
                .unwrap(),
            b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n".as_slice(),
            431,
        ),
        (
            Limits::default()
                .with_max_head_bytes(128)
                .unwrap()
                .with_max_header_count(1)
                .unwrap(),
            b"GET / HTTP/1.1\r\nHost: x\r\nX: y\r\n\r\n",
            431,
        ),
    ];

    for (limits, wire, status) in cases {
        for split in 0..=wire.len() {
            let mut connection = Connection::new(Role::Server).limits(limits);
            if split > 0 {
                connection.receive_data(&wire[..split]).unwrap();
            }
            if split < wire.len() {
                connection.receive_data(&wire[split..]).unwrap();
            }
            let error = connection.next_event().unwrap_err();
            assert_eq!(
                (
                    error.kind(),
                    error.suggested_status_code().map(StatusCode::as_u16)
                ),
                (Some(ErrorKind::TooLarge), Some(status)),
                "status={status}, split={split}"
            );
            assert_eq!(connection.peer_state(), State::Error);
        }
    }

    let mut client = Connection::new(Role::Client).limits(
        Limits::default()
            .with_max_head_bytes(8)
            .unwrap()
            .with_max_header_count(10)
            .unwrap(),
    );
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client.receive_data(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    let error = client.next_event().unwrap_err();
    assert_eq!(
        (
            error.kind(),
            error.suggested_status_code().map(StatusCode::as_u16)
        ),
        (Some(ErrorKind::TooLarge), None)
    );
}

#[test]
fn send_framing_and_end_of_message_are_explicit() {
    // RFC 9112 Sections 6.3 and 7.1:
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1
    let mut client = Connection::new(Role::Client);
    let head = client
        .send_request(Request::new(
            Method::POST,
            b"/upload",
            headers([
                (b"Host", b"example.test"),
                (b"Transfer-Encoding", b"chunked"),
            ]),
        ))
        .unwrap();
    assert_eq!(
        head,
        b"POST /upload HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    assert_eq!(client.send_data(b"abc").unwrap(), b"3\r\nabc\r\n");
    assert_eq!(
        client
            .end_of_message(headers([(b"Digest", b"ok")]))
            .unwrap(),
        b"0\r\nDigest: ok\r\n\r\n"
    );
}

#[test]
fn zero_copy_framing_surrounds_the_body_the_caller_writes() {
    // This is an API/performance contract, not an RFC rule: the connection
    // returns only the framing, and the caller writes the body itself.
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::POST,
            b"/",
            headers([(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")]),
        ))
        .unwrap();
    let framing = client.send_data_framing(b"payload".len()).unwrap();
    assert_eq!(
        (framing.prefix.as_ref(), framing.suffix),
        (b"7\r\n".as_slice(), b"\r\n".as_slice())
    );
    for (length, size_line) in [
        (0x1_0000, b"10000\r\n".as_slice()),
        (usize::MAX, format!("{:x}\r\n", usize::MAX).as_bytes()),
    ] {
        assert_eq!(
            &*client.send_data_framing(length).unwrap().prefix,
            size_line
        );
    }
}

#[test]
fn only_status_100_clears_continue_waiting() {
    // RFC 9110 Section 10.1.1 ties the expectation to a 100 response, a final
    // response, or the client proceeding without waiting. A different 1xx,
    // such as 103, does not satisfy it.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::POST,
            b"/",
            headers([
                (b"Host", b"x"),
                (b"Content-Length", b"1"),
                (b"Expect", b"100-continue"),
            ]),
        ))
        .unwrap();
    assert!(client.client_is_waiting_for_100_continue());

    client
        .receive_data(b"HTTP/1.1 103 Early Hints\r\n\r\n")
        .unwrap();
    assert!(matches!(
        event(&mut client),
        Event::InformationalResponse(_)
    ));
    assert!(client.client_is_waiting_for_100_continue());

    client
        .receive_data(b"HTTP/1.1 100 Continue\r\n\r\n")
        .unwrap();
    assert!(matches!(
        event(&mut client),
        Event::InformationalResponse(_)
    ));
    assert!(!client.client_is_waiting_for_100_continue());
}

#[test]
fn continue_waiting_is_gated_by_the_request_http_version() {
    // RFC 9110 Section 10.1.1 defines 100-continue for an HTTP/1.1 request.
    // The same rule applies whether the request is local or received.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    for (version, wire_version, expected) in [
        (Version::Http10, b"1.0".as_slice(), false),
        (Version::Http11, b"1.1".as_slice(), true),
    ] {
        let mut client = Connection::new(Role::Client);
        client
            .send_request({
                let mut head = Request::new(
                    Method::POST,
                    b"/",
                    headers([
                        (b"Host", b"x"),
                        (b"Content-Length", b"1"),
                        (b"Expect", b"100-continue"),
                    ]),
                );
                head.http_version = version;
                head
            })
            .unwrap();
        assert_eq!(
            client.client_is_waiting_for_100_continue(),
            expected,
            "local HTTP/{:?}",
            wire_version
        );

        let mut wire = b"POST / HTTP/".to_vec();
        wire.extend_from_slice(wire_version);
        wire.extend_from_slice(b"\r\nHost: x\r\nContent-Length: 1\r\nExpect: 100-continue\r\n\r\n");
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert_eq!(
            server.client_is_waiting_for_100_continue(),
            expected,
            "peer HTTP/{:?}",
            wire_version
        );
    }
}

#[test]
fn rfc_body_length_precedence_and_incomplete_eof() {
    // RFC 9112 Section 6.3 defines this ordered algorithm:
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: nope\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut client), ErrorKind::Framing);

    let mut close_delimited = Connection::new(Role::Client);
    close_delimited
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    close_delimited.end_of_message(Headers::new()).unwrap();
    close_delimited
        .receive_data(b"HTTP/1.1 200 OK\r\n\r\nbody")
        .unwrap();
    assert!(matches!(event(&mut close_delimited), Event::Response(_)));
    assert_eq!(
        event(&mut close_delimited),
        Event::Data(data(b"body", false, false))
    );
    close_delimited.receive_data(b"").unwrap();
    assert!(matches!(
        event(&mut close_delimited),
        Event::EndOfMessage(_)
    ));
    assert!(!idle(&close_delimited));

    let mut incomplete = Connection::new(Role::Server);
    incomplete
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\na")
        .unwrap();
    assert!(matches!(event(&mut incomplete), Event::Request(_)));
    assert!(matches!(event(&mut incomplete), Event::Data(_)));
    incomplete.receive_data(b"").unwrap();
    assert_eq!(remote_kind(&mut incomplete), ErrorKind::Truncated);
}

#[test]
fn content_length_and_no_body_response_framing_follow_the_ordered_algorithm() {
    // RFC 9112 Section 6.3 makes method/status precedence higher than framing
    // fields and accepts repeated decimal Content-Length values only when all
    // values agree.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    for fields in [
        b"Content-Length: 2\r\nContent-Length: 2\r\n".as_slice(),
        b"Content-Length: 2, 2\r\n",
    ] {
        let mut wire = b"POST / HTTP/1.1\r\nHost: x\r\n".to_vec();
        wire.extend_from_slice(fields);
        wire.extend_from_slice(b"\r\nok");
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert_eq!(event(&mut server), Event::Data(data(b"ok", false, false)));
        assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    }

    for fields in [
        b"Content-Length: 2\r\nContent-Length: 3\r\n".as_slice(),
        b"Content-Length: 2, 3\r\n",
        b"Content-Length: 999999999999999999999999999999\r\n",
    ] {
        let mut wire = b"POST / HTTP/1.1\r\nHost: x\r\n".to_vec();
        wire.extend_from_slice(fields);
        wire.extend_from_slice(b"\r\n");
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert_eq!(
            server
                .next_event()
                .unwrap_err()
                .suggested_status_code()
                .map(StatusCode::as_u16),
            Some(400)
        );
    }

    for (method, status, fields) in [
        (b"HEAD".as_slice(), 200, b"Content-Length: 8\r\n".as_slice()),
        (b"HEAD", 200, b"Transfer-Encoding: chunked\r\n"),
        (b"GET", 304, b"Content-Length: 8\r\n"),
        (b"GET", 304, b"Transfer-Encoding: chunked\r\n"),
    ] {
        let mut client = Connection::new(Role::Client);
        client
            .send_request(Request::new(
                Method::from_bytes(method).unwrap(),
                b"/",
                headers([(b"Host", b"x")]),
            ))
            .unwrap();
        client.end_of_message(Headers::new()).unwrap();
        let mut wire = format!("HTTP/1.1 {status} Test\r\n").into_bytes();
        wire.extend_from_slice(fields);
        wire.extend_from_slice(b"\r\nnext");
        client.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut client), Event::Response(_)));
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        // The bytes after the head are not content, so they answer nothing.
        assert_eq!(remote_kind(&mut client), ErrorKind::Unexpected);
    }
}

#[test]
fn request_transfer_codings_without_final_chunked_are_bad_requests() {
    // RFC 9112 Section 6.3 item 4: a request whose final transfer coding is
    // not chunked has no reliable length and MUST get a 400. Section 6.1
    // recommends 501 for an unsupported coding before a final chunked one.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    for (codings, status) in [
        (b"gzip".as_slice(), 400),
        (b"chunked, gzip", 400),
        (b"chunked, chunked", 400),
        (b"gzip, chunked", 501),
    ] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(
                &[
                    b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: ",
                    codings,
                    b"\r\n\r\n",
                ]
                .concat(),
            )
            .unwrap();
        assert_eq!(
            server
                .next_event()
                .unwrap_err()
                .suggested_status_code()
                .map(StatusCode::as_u16),
            Some(status)
        );
    }
}

#[test]
fn expect_continue_is_sent_only_when_request_content_will_follow() {
    // RFC 9110 Section 10.1.1 forbids a client from generating 100-continue
    // for a request without content.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    for headers in [
        headers([(b"Host", b"x"), (b"Expect", b"100-continue")]),
        headers([
            (b"Host", b"x"),
            (b"Content-Length", b"0"),
            (b"Expect", b"100-continue"),
        ]),
    ] {
        let mut client = Connection::new(Role::Client);
        assert!(
            client
                .send_request(Request::new(Method::POST, b"/", headers))
                .is_err()
        );
        assert_eq!(client.local_state(), State::Idle);
    }
}

#[test]
fn a_pipelined_request_waits_until_the_response_has_ended() {
    // RFC 9112 Sections 9.2 and 9.3.2 require response ordering. The
    // NeedResponse wait prevents a second request from overwriting the active
    // response cycle.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\nGET /2 HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_response(Response::new(StatusCode::NO_CONTENT, Headers::new()))
        .unwrap();

    assert_eq!(server.next_event().unwrap(), NextEvent::NeedResponse);
}

#[test]
fn an_empty_line_after_a_request_is_not_a_pipelined_request() {
    // RFC 9112 Section 2.2: empty lines before a request-line are ignored,
    // so a stray CRLF after a body leaves no request waiting.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\na\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::Data(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));

    assert_eq!(server.next_event().unwrap(), NextEvent::NeedData);
}

#[test]
fn an_empty_line_split_after_its_cr_is_still_not_a_pipelined_request() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\na")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::Data(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));

    server.receive_data(b"\r").unwrap();
    let after_cr = server.next_event().unwrap() == NextEvent::NeedData;
    server.receive_data(b"\n").unwrap();
    let after_lf = server.next_event().unwrap() == NextEvent::NeedData;

    assert_eq!((after_cr, after_lf), (true, true));
}

#[test]
fn proposed_protocol_switch_waits_for_the_server_to_decide() {
    // RFC 9110 Sections 7.8 and 9.3.6: bytes after a completed switch proposal
    // are ambiguous until the server accepts or rejects the proposal.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6
    for wire in [
        b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\ntunnel"
            .as_slice(),
        b"GET /chat HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: next-protocol\r\n\r\nprotocol"
            .as_slice(),
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
        assert_eq!(server.peer_state(), State::MightSwitchProtocol);
        assert_eq!(server.next_event().unwrap(), NextEvent::NeedResponse);
        assert_eq!(server.next_event().unwrap(), NextEvent::NeedResponse);
    }
}

#[test]
fn handed_over_protocol_bytes_leave_the_buffer() {
    // RFC 9110 Section 7.8: the bytes after a 101 response belong to the
    // switched protocol, so the connection keeps none of them.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    let mut client = Connection::new(Role::Client);
    send_upgrade(&mut client).unwrap();
    client
        .receive_data(b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\nprotocol-data")
        .unwrap();
    while !matches!(event(&mut client), Event::ProtocolSwitched(_)) {}

    assert_eq!(client.buffered_len(), 0);
}

#[test]
fn upgrade_negotiation_enforces_required_headers_and_response_order() {
    // RFC 9110 Section 7.8 requires Connection: upgrade, an Upgrade protocol
    // selected from the request, and 100 Continue before 101 when expected.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    let request = Request::new(
        Method::GET,
        b"/chat",
        headers([
            (b"Host", b"x"),
            (b"Connection", b"Upgrade"),
            (b"Upgrade", b"next-protocol"),
        ]),
    );

    for headers in [
        Headers::new(),
        headers([(b"Connection", b"Upgrade")]),
        headers([(b"Upgrade", b"next-protocol")]),
        headers([(b"Connection", b"Upgrade"), (b"Upgrade", b"other-protocol")]),
    ] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(
                b"GET /chat HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: next-protocol\r\n\r\n",
            )
            .unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
        assert!(
            server
                .send_informational_response(Response::new(
                    StatusCode::SWITCHING_PROTOCOLS,
                    headers
                ))
                .is_err()
        );
        assert_eq!(server.local_state(), State::SendResponse);
    }

    for wire in [
        b"HTTP/1.1 101 Switching Protocols\r\n\r\n".as_slice(),
        b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: other-protocol\r\n\r\n",
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: next-protocol\r\n\r\n",
    ] {
        let mut client = Connection::new(Role::Client);
        client.send_request(request.clone()).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(wire).unwrap();
        assert_eq!(remote_kind(&mut client), ErrorKind::Unexpected);
        assert_eq!(client.peer_state(), State::Error);
    }

    for headers in [
        headers([(b"Host", b"x"), (b"Upgrade", b"next-protocol")]),
        headers([(b"Host", b"x"), (b"Connection", b"Upgrade")]),
    ] {
        let mut client = Connection::new(Role::Client);
        assert!(
            client
                .send_request(Request::new(Method::GET, b"/", headers))
                .is_err()
        );
        assert_eq!(client.local_state(), State::Idle);
    }

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST /chat HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: next-protocol\r\nExpect: 100-continue\r\nContent-Length: 1\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    let switching = Response::new(
        StatusCode::SWITCHING_PROTOCOLS,
        headers([(b"Connection", b"Upgrade"), (b"Upgrade", b"next-protocol")]),
    );
    assert!(
        server
            .send_informational_response(switching.clone())
            .is_err()
    );
    server
        .send_informational_response(Response::new(StatusCode::CONTINUE, Headers::new()))
        .unwrap();
    assert!(server.send_informational_response(switching).is_ok());
}

#[test]
fn a_client_accepts_101_without_100_and_sends_its_content_before_switching() {
    // RFC 9110 Section 7.8 requires the server to send 100 Continue before
    // 101, and Section 10.1.1 lets a client send content without waiting;
    // neither asks the client to refuse a switch that skipped the 100, so
    // the client accepts it, finishes its request, then switches.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    let switching = b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: next-protocol\r\n\r\n";
    for (sent, ended) in [(false, false), (true, false), (true, true)] {
        let mut client = Connection::new(Role::Client);
        client
            .send_request(Request::new(
                Method::POST,
                b"/chat",
                headers([
                    (b"Host", b"x"),
                    (b"Connection", b"Upgrade"),
                    (b"Upgrade", b"next-protocol"),
                    (b"Expect", b"100-continue"),
                    (b"Content-Length", b"1"),
                ]),
            ))
            .unwrap();
        if sent {
            client.send_data(b"x").unwrap();
        }
        if ended {
            client.end_of_message(Headers::new()).unwrap();
        }
        client.receive_data(switching).unwrap();

        assert!(
            matches!(event(&mut client), Event::InformationalResponse(_)),
            "sent={sent} ended={ended}"
        );
        // No 100 Continue follows a 101, so the client no longer waits for one.
        assert!(!client.client_is_waiting_for_100_continue());
        if !sent {
            client.send_data(b"x").unwrap();
        }
        if !ended {
            client.end_of_message(Headers::new()).unwrap();
        }
        assert_eq!(client.local_state(), State::SwitchedProtocol);
    }
}

#[test]
fn a_server_owes_100_continue_before_101_even_after_the_content_arrived() {
    // RFC 9110 Section 7.8: a server that receives Upgrade with a
    // 100-continue expectation "MUST send a 100 (Continue) response before
    // sending a 101", whatever content it has already received.
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST /chat HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: next-protocol\r\nExpect: 100-continue\r\nContent-Length: 1\r\n\r\nx",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::Data(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    let switching = Response::new(
        StatusCode::SWITCHING_PROTOCOLS,
        headers([(b"Connection", b"Upgrade"), (b"Upgrade", b"next-protocol")]),
    );

    let refused = server.send_informational_response(switching.clone());

    assert!(refused.is_err_and(|error| error.to_string().contains("100 Continue before 101")));
    assert_eq!(server.local_state(), State::SendResponse);
    server
        .send_informational_response(Response::new(StatusCode::CONTINUE, Headers::new()))
        .unwrap();
    assert!(server.send_informational_response(switching).is_ok());
}

#[test]
fn an_empty_send_does_not_end_the_wait_for_100_continue() {
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::POST,
            b"/",
            headers([
                (b"Host", b"x"),
                (b"Expect", b"100-continue"),
                (b"Content-Length", b"1"),
            ]),
        ))
        .unwrap();

    assert_eq!(client.send_data(b"").unwrap(), b"");

    assert!(client.client_is_waiting_for_100_continue());
    client.send_data(b"x").unwrap();
    assert!(!client.client_is_waiting_for_100_continue());
}

#[test]
fn send_rejects_status_line_injection_and_forbidden_framing_fields() {
    // RFC 9112 Sections 4, 6.1, and 6.2 constrain status-line syntax and
    // prohibit framing fields on responses that cannot contain a body.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-4
    let mut server = Connection::new(Role::Server);
    for (status, reason, headers) in [
        (200, b"OK\r\nInjected: yes".as_slice(), Headers::new()),
        (
            204,
            b"No Content".as_slice(),
            headers([(b"Transfer-Encoding", b"chunked")]),
        ),
        (
            204,
            b"No Content".as_slice(),
            headers([(b"Content-Length", b"0")]),
        ),
    ] {
        assert!(
            server
                .send_response({
                    let mut head = Response::new(StatusCode::from_u16(status).unwrap(), headers);
                    head.reason = reason.to_vec();
                    head
                })
                .is_err()
        );
        assert_eq!(server.local_state(), State::Idle);
    }
}

#[test]
fn http10_messages_persist_only_with_the_legacy_keep_alive_option() {
    // RFC 9112 Section 9.3: an HTTP/1.0 connection persists when the message
    // carries the `keep-alive` option, and only while each response has a
    // known length and says `keep-alive` itself, as mainstream servers do.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3
    let server = |connection: &[u8]| {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(&[b"GET / HTTP/1.0\r\n", connection, b"\r\n"].concat())
            .unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
        server
    };
    let mut kept = server(b"Connection: keep-alive\r\n");
    assert_eq!(kept.peer_state(), State::Done);
    let mut wire = kept
        .send_response(response(200, headers([(b"Content-Length", b"2")])))
        .unwrap();
    wire.extend(kept.send_data(b"ok").unwrap());
    wire.extend(kept.end_of_message(Headers::new()).unwrap());
    assert_eq!(
        wire,
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok"
    );
    assert!(idle(&kept));

    // Without a length the body ends at close, so the connection cannot persist.
    let mut unframed = server(b"Connection: keep-alive\r\n");
    assert_eq!(
        unframed
            .send_response(response(200, Headers::new()))
            .unwrap(),
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n"
    );
    assert_eq!(server(b"").peer_state(), State::MustClose);

    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.0 204 No Content\r\nConnection: keep-alive\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
    assert!(idle(&client));
}

#[test]
fn http10_peer_never_gets_automatic_chunked_framing() {
    // RFC 9112 Section 6.1 forbids a server from sending Transfer-Encoding
    // unless the corresponding request indicates HTTP/1.1 or later.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    let head = server
        .send_response(Response::new(StatusCode::OK, Headers::new()))
        .unwrap();
    assert_eq!(head, b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
    assert_eq!(server.send_data(b"body").unwrap(), b"body");
    assert!(server.end_of_message(Headers::new()).unwrap().is_empty());
    assert_eq!(server.local_state(), State::MustClose);

    // Framing is checked as for HTTP/1.1 before it is dropped, and bodyless
    // metadata only as response framing.
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"HEAD / HTTP/1.0\r\n\r\n").unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    let head = server
        .send_response(Response::new(
            StatusCode::OK,
            headers([(b"Transfer-Encoding", b"gzip, chunked")]),
        ))
        .unwrap();
    assert_eq!(head, b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");

    let mut server = Connection::new(Role::Server);
    server.receive_data(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(
        server
            .send_response(Response::new(
                StatusCode::OK,
                headers([
                    (b"Transfer-Encoding", b"chunked"),
                    (b"Content-Length", b"4")
                ])
            ))
            .is_err()
    );
}

#[test]
fn responses_normalize_the_connection_close_signal() {
    // RFC 9112 Sections 9.3 and 9.6 require the wire response to communicate
    // that a connection will not persist.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert_eq!(
        server
            .send_response(Response::new(
                StatusCode::NO_CONTENT,
                headers([(b"Connection", b"keep-alive")])
            ))
            .unwrap(),
        b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
    );

    let mut early = Connection::new(Role::Server);
    assert_eq!(
        early
            .send_response(Response::new(
                StatusCode::REQUEST_TIMEOUT,
                headers([(b"Content-Length", b"0")])
            ))
            .unwrap(),
        b"HTTP/1.1 408 Request Timeout\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

#[test]
fn request_target_forms_round_trip() {
    // RFC 9112 Section 3.2 defines origin-, absolute-, authority-, and
    // asterisk-form request targets.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-3.2
    for (method, target) in [
        (b"GET".as_slice(), b"/items?q=1".as_slice()),
        (b"GET", b"https://example.test/items"),
        (b"CONNECT", b"example.test:443"),
        (b"OPTIONS", b"*"),
    ] {
        let mut client = Connection::new(Role::Client);
        let wire = client
            .send_request(Request::new(
                Method::from_bytes(method).unwrap(),
                target.to_vec(),
                headers([(b"Host", b"example.test")]),
            ))
            .unwrap_or_else(|error| panic!("request target {target:?}: {error}"));
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        let Event::Request(request) = event(&mut server) else {
            panic!("expected request")
        };
        assert_eq!(request.target, target);
    }
}

#[test]
fn request_target_rejects_bytes_outside_its_field_boundary() {
    for target in [
        b"".as_slice(),
        b"/bad target",
        b"/bad\taccess",
        b"/bad\r\nInjected: yes",
        b"/bad\x7f",
        b"/bad\xff",
    ] {
        let mut client = Connection::new(Role::Client);
        let result = client.send_request(Request::new(
            Method::GET,
            target.to_vec(),
            headers([(b"Host", b"example.test")]),
        ));
        assert!(result.is_err(), "target {target:?}");
        assert_eq!(client.local_state(), State::Idle);
    }
}

#[test]
fn host_field_uses_uri_host_and_optional_port_grammar() {
    // RFC 9112 Section 3.2 requires 400 for missing, duplicate, or invalid
    // Host. RFC 9110 Section 7.2 defines Host as uri-host plus optional port.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-3.2
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.2
    for host in [
        b"".as_slice(),
        b"example.test",
        b"example.test:8080",
        b"127.0.0.1",
        b"[2001:db8::1]:443",
        b"[v1.fe80::a+b]",
        b"ex%41mple.test",
    ] {
        let mut client = Connection::new(Role::Client);
        client
            .send_request(Request::new(Method::GET, b"/", headers([(b"Host", host)])))
            .unwrap_or_else(|error| panic!("valid Host {host:?}: {error}"));
    }

    for host in [
        b"bad host".as_slice(),
        b"user@example.test",
        b"example.test/path",
        b"[2001:db8::1",
        b"[not-an-address]",
        b"example.test:80:80",
        b"example.test:not-a-port",
        b"[v.x]",
        b"[v1.]",
        b"ex%4",
        b"ex%zzmple.test",
    ] {
        let mut client = Connection::new(Role::Client);
        assert!(
            client
                .send_request(Request::new(Method::GET, b"/", headers([(b"Host", host)])))
                .is_err(),
            "local Host {host:?}"
        );

        let mut wire = b"GET / HTTP/1.1\r\nHost: ".to_vec();
        wire.extend_from_slice(host);
        wire.extend_from_slice(b"\r\n\r\n");
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert_eq!(
            server
                .next_event()
                .unwrap_err()
                .suggested_status_code()
                .map(StatusCode::as_u16),
            Some(400),
            "peer Host {host:?}"
        );
    }

    for wire in [
        b"GET / HTTP/1.1\r\n\r\n".as_slice(),
        b"GET / HTTP/1.0\r\nHost: one\r\nHost: two\r\n\r\n",
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        assert_eq!(
            server
                .next_event()
                .unwrap_err()
                .suggested_status_code()
                .map(StatusCode::as_u16),
            Some(400)
        );
    }
}

#[test]
fn token_field_value_and_reason_phrase_have_distinct_octet_grammars() {
    // RFC 9110 Sections 5.5 and 5.6.2 define token and field-content. RFC 9112
    // Section 4 separately allows SP and HTAB in a reason phrase. A single
    // SP/HTAB is line OWS, not a one-byte field value.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-5.5
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-4
    for byte in u8::MIN..=u8::MAX {
        let token = byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
        let field_value = matches!(byte, b'!'..=b'~' | 0x80..=0xff);
        let reason_phrase = matches!(byte, b'\t' | b' '..=b'~' | 0x80..=0xff);

        let mut with_name = Connection::new(Role::Client);
        assert_eq!(
            with_name
                .send_request(Request::new(
                    Method::GET,
                    b"/",
                    headers([(b"Host", b"x"), (&[byte], b"value")])
                ))
                .is_ok(),
            token,
            "header name byte 0x{byte:02x}"
        );

        let mut with_value = Connection::new(Role::Client);
        assert_eq!(
            with_value
                .send_request(Request::new(
                    Method::GET,
                    b"/",
                    headers([(b"Host", b"x"), (b"X-Test", &[byte])])
                ))
                .is_ok(),
            field_value,
            "header value byte 0x{byte:02x}"
        );

        let mut with_reason = Connection::new(Role::Server);
        assert_eq!(
            with_reason
                .send_response({
                    let mut head = Response::new(StatusCode::NO_CONTENT, Headers::new());
                    head.reason = vec![byte];
                    head
                })
                .is_ok(),
            reason_phrase,
            "reason phrase byte 0x{byte:02x}"
        );

        let mut from_peer = Connection::new(Role::Client);
        from_peer
            .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
            .unwrap();
        let mut wire = b"HTTP/1.1 204 ".to_vec();
        wire.push(byte);
        wire.extend_from_slice(b"\r\n\r\n");
        from_peer.receive_data(&wire).unwrap();
        let received = from_peer.next_event();
        assert_eq!(
            received.is_ok(),
            reason_phrase || byte == b'\n',
            "received reason phrase byte 0x{byte:02x}"
        );
        if reason_phrase || byte == b'\n' {
            let NextEvent::Event(Event::Response(response)) = received.unwrap() else {
                panic!("expected response")
            };
            // On receive, LF is an accepted line delimiter rather than a
            // reason-phrase octet (RFC 9112 Section 2.2).
            if byte == b'\n' {
                assert!(response.reason.is_empty());
            } else {
                assert_eq!(response.reason, [byte]);
            }
        }
    }

    for value in [b" leading".as_slice(), b"trailing ", b"\tboth\t"] {
        let mut client = Connection::new(Role::Client);
        assert!(
            client
                .send_request(Request::new(
                    Method::GET,
                    b"/",
                    headers([(b"Host", b"x"), (b"X-Test", value)])
                ))
                .is_err()
        );
    }
}

#[test]
fn chunk_extensions_are_ignored_only_after_validating_their_grammar() {
    // RFC 9112 Section 7.1.1 requires recipients to ignore unknown chunk
    // extensions, but they still have to be syntactically valid chunk-ext.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.1
    let prefix = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
    for body in [
        b"1;foo\r\na\r\n0\r\n\r\n".as_slice(),
        b"1 ; foo = bar ; quoted = \"a\\\"b\"\r\na\r\n0 ; done = yes\r\n\r\n",
        // BWS may follow a valueless name before the next extension.
        b"1;foo ;bar\r\na\r\n0\r\n\r\n",
    ] {
        let mut wire = prefix.to_vec();
        wire.extend_from_slice(body);
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert!(matches!(event(&mut server), Event::Data(_)));
        assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    }

    for line in [
        b"1;\r\n".as_slice(),
        b"1;foo=\r\n",
        b"1;foo=\"unterminated\r\n",
        b"1;foo=a b\r\n",
        b"1;foo bar\r\n",
        // chunk-ext has no BWS after a valueless name that ends the line.
        b"1;foo \r\n",
        b"1;foo=\"\x01\"\r\n",
        b"1;foo=\"\\\x01\"\r\n",
        b"1;\0\r\n",
    ] {
        let mut wire = prefix.to_vec();
        wire.extend_from_slice(line);
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert_eq!(
            remote_kind(&mut server),
            ErrorKind::Framing,
            "chunk line {line:?}"
        );
    }
}

#[test]
fn trailer_field_lines_exclude_ows_from_the_parsed_value() {
    // RFC 9112 Sections 5.1 and 7.1.2 apply the same field-line parser to
    // headers and trailers. Leading and trailing OWS is not part of the value.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Test:\t value \t\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert_eq!(
        event(&mut server),
        Event::EndOfMessage(EndOfMessage {
            trailers: headers([(b"X-Test", b"value")]),
        })
    );
}

#[test]
fn sender_rejects_core_fields_that_cannot_be_trailers() {
    // RFC 9110 Section 6.5.1 forbids generating a trailer unless the field's
    // definition permits it. These core fields affect framing, routing, or the
    // connection before the trailer section can be read.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-6.5.1
    for name in [
        b"Content-Length".as_slice(),
        b"Transfer-Encoding",
        b"Host",
        b"Connection",
        b"Trailer",
        b"Upgrade",
        b"Expect",
        b"TE",
    ] {
        let mut client = Connection::new(Role::Client);
        client
            .send_request(Request::new(
                Method::POST,
                b"/",
                headers([(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")]),
            ))
            .unwrap();
        assert!(
            client.end_of_message(headers([(name, b"value")])).is_err(),
            "trailer {name:?}"
        );
        assert_eq!(client.local_state(), State::SendBody);
    }
}

#[test]
fn response_obs_fold_is_normalized_but_request_obs_fold_is_rejected() {
    // RFC 9112 Section 5.2 requires a user agent receiving obs-fold in a
    // response to replace it with SP. A server may reject obs-fold in a request;
    // this engine chooses that strict alternative.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-5.2
    let mut client =
        Connection::new(Role::Client).limits(Limits::default().with_max_header_count(1).unwrap());
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 204 No Content\r\nX-Test: one\r\n two\t\r\n\r\n")
        .unwrap();
    let Event::Response(response) = event(&mut client) else {
        panic!("expected response")
    };
    assert_eq!(response.headers, headers([(b"X-Test", b"one two")]));

    let mut first_line = Connection::new(Role::Client);
    first_line
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    first_line.end_of_message(Headers::new()).unwrap();
    first_line
        .receive_data(b"HTTP/1.1 204 No Content\r\n X-Test: hidden\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut first_line), ErrorKind::Malformed);

    let mut trailers =
        Connection::new(Role::Client).limits(Limits::default().with_max_header_count(1).unwrap());
    trailers
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    trailers.end_of_message(Headers::new()).unwrap();
    trailers
        .receive_data(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Test: one\r\n two\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut trailers), Event::Response(_)));
    assert_eq!(
        event(&mut trailers),
        Event::EndOfMessage(EndOfMessage {
            trailers: headers([(b"X-Test", b"one two")]),
        })
    );

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\nX-Test: one\r\n two\r\n\r\n")
        .unwrap();
    assert_eq!(
        server
            .next_event()
            .unwrap_err()
            .suggested_status_code()
            .map(StatusCode::as_u16),
        Some(400)
    );
}

#[test]
fn parser_accepted_leading_empty_lines_are_segmentation_invariant() {
    // RFC 9112 Section 2.2 recommends ignoring at least one leading empty line
    // before a request-line. httparse accepts any number, so Connection must
    // preserve that decision across transport segmentation.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    fn outcome<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> Result<(), Option<u16>> {
        let mut server = Connection::new(Role::Server);
        for part in parts {
            server.receive_data(part).unwrap();
            match server.next_event() {
                Ok(NextEvent::NeedData) => {}
                Ok(NextEvent::Event(Event::Request(_))) => return Ok(()),
                Ok(other) => panic!("unexpected result: {other:?}"),
                Err(error) => return Err(error.suggested_status_code().map(StatusCode::as_u16)),
            }
        }
        panic!("request outcome remained incomplete")
    }

    for count in [0, 1, 2, 16] {
        let mut wire = b"\r\n".repeat(count);
        wire.extend_from_slice(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!(outcome([wire.as_slice()]), Ok(()), "count={count}");
        assert_eq!(outcome(wire.chunks(1)), Ok(()), "count={count}");
        for split in 1..wire.len() {
            assert_eq!(
                outcome([&wire[..split], &wire[split..]]),
                Ok(()),
                "count={count}, split={split}"
            );
        }
    }
}

#[test]
fn parser_accepted_lf_is_preserved_for_heads_and_trailers() {
    // RFC 9112 Section 2.2 permits recipients to recognize LF as a line ending.
    // This engine follows httparse for heads and trailer field sections.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"GET / HTTP/1.1\nHost: x\n\n").unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));

    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 204 All Good\nX-Test: one\n two\t\n\n")
        .unwrap();
    let Event::Response(response) = event(&mut client) else {
        panic!("expected response")
    };
    assert_eq!(response.reason, b"All Good");
    assert_eq!(response.headers, headers([(b"X-Test", b"one two")]));

    let mut trailers = Connection::new(Role::Server);
    trailers
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Test: y\n\n",
        )
        .unwrap();
    assert!(matches!(event(&mut trailers), Event::Request(_)));
    assert_eq!(
        event(&mut trailers),
        Event::EndOfMessage(EndOfMessage {
            trailers: headers([(b"X-Test", b"y")]),
        })
    );
}

#[test]
fn connection_close_disables_reuse_when_sent_by_either_actor() {
    // RFC 9112 Section 9.3 makes persistence a property of the exchanged
    // messages, not merely of bytes received by one endpoint. Exercise the
    // same Connection option through both public send paths.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::GET,
            b"/",
            headers([(b"Host", b"x"), (b"Connection", b"close")]),
        ))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 204 No Content\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
    assert_eq!(client.local_state(), State::MustClose);
    assert!(!idle(&client));

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_response(Response::new(
            StatusCode::NO_CONTENT,
            headers([(b"Connection", b"close")]),
        ))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    assert_eq!(server.local_state(), State::MustClose);
    assert!(!idle(&server));
}

#[test]
fn transfer_encoding_is_gated_by_the_peer_http_version() {
    // RFC 9112 Section 6.1 forbids treating Transfer-Encoding as valid HTTP/1.0
    // framing and forbids sending it to a peer known only to speak HTTP/1.0.
    // Cover both directions and both local/remote paths as one version gate.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    let mut inbound_request = Connection::new(Role::Server);
    inbound_request
        .receive_data(b"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut inbound_request), ErrorKind::Framing);

    let mut inbound_response = Connection::new(Role::Client);
    inbound_response
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    inbound_response.end_of_message(Headers::new()).unwrap();
    inbound_response
        .receive_data(b"HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut inbound_response), ErrorKind::Framing);

    let mut outbound_request = Connection::new(Role::Client);
    assert!(
        outbound_request
            .send_request({
                let mut head = Request::new(
                    Method::POST,
                    b"/",
                    headers([(b"Transfer-Encoding", b"chunked")]),
                );
                head.http_version = Version::Http10;
                head
            })
            .is_err()
    );
    assert_eq!(outbound_request.local_state(), State::Idle);

    let mut outbound_response = Connection::new(Role::Server);
    outbound_response
        .receive_data(b"GET / HTTP/1.0\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut outbound_response), Event::Request(_)));
    assert!(matches!(
        event(&mut outbound_response),
        Event::EndOfMessage(_)
    ));
    let head = outbound_response
        .send_response(Response::new(
            StatusCode::OK,
            headers([(b"Transfer-Encoding", b"chunked")]),
        ))
        .unwrap();
    assert_eq!(head, b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
    assert_eq!(outbound_response.send_data(b"body").unwrap(), b"body");
    assert!(
        outbound_response
            .end_of_message(Headers::new())
            .unwrap()
            .is_empty()
    );
    assert_eq!(outbound_response.local_state(), State::MustClose);

    for headers in [
        Headers::new(),
        headers([(b"Transfer-Encoding", b"chunked")]),
    ] {
        let mut http10_response = Connection::new(Role::Server);
        http10_response
            .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        assert!(matches!(event(&mut http10_response), Event::Request(_)));
        assert!(matches!(
            event(&mut http10_response),
            Event::EndOfMessage(_)
        ));
        let head = http10_response
            .send_response({
                let mut head = Response::new(StatusCode::OK, headers);
                head.http_version = Version::Http10;
                head
            })
            .unwrap();
        assert_eq!(head, b"HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n");
        assert_eq!(http10_response.send_data(b"body").unwrap(), b"body");
        assert!(
            http10_response
                .end_of_message(Headers::new())
                .unwrap()
                .is_empty()
        );
        assert_eq!(http10_response.local_state(), State::MustClose);
    }
}

#[test]
fn eof_preserves_complete_pipelined_messages_already_in_the_buffer() {
    // RFC 9112 Sections 9.3.2 and 9.6: closure forbids future transport data,
    // but does not erase complete pipelined requests received before EOF.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\nGET /2 HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    server.receive_data(b"").unwrap();

    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_response(Response::new(StatusCode::NO_CONTENT, Headers::new()))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    assert!(idle(&server));

    let Event::Request(request) = event(&mut server) else {
        panic!("expected buffered request")
    };
    assert_eq!(request.target, b"/2");
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert!(matches!(event(&mut server), Event::ConnectionClosed));
}

#[test]
fn eof_is_idempotent_but_cannot_be_followed_by_bytes() {
    // RFC 9112 Section 9.6 makes transport closure terminal. Repeating the
    // same EOF notification changes nothing; bytes after it are impossible.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.6
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"").unwrap();
    server.receive_data(b"").unwrap();
    assert!(server.receive_data(b"GET /").is_err());
    assert!(matches!(event(&mut server), Event::ConnectionClosed));
}

/// Feeds `wire` in `size`-byte reads, holding each read the connection accepts
/// in place and polling after every read, as the Python binding does.
fn receive_holding(wire: &[u8], size: usize) -> Vec<Received> {
    let mut server = Connection::new(Role::Server);
    let mut events = Vec::new();
    for part in wire.chunks(size) {
        if server.hold_body_data(part.len()) {
            let (chunk_start, chunk_end) = server.next_event_in_place(part.len()).unwrap();
            events.push(Received::Data {
                data: part.to_vec(),
                chunk_start,
                chunk_end,
            });
        } else {
            server.receive_data(part).unwrap();
        }
        drain_until_wait(&mut server, &mut events);
    }
    events
}

#[test]
fn held_body_bytes_produce_the_same_events_as_received_bytes() {
    let wires: [&[u8]; 2] = [
        b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\n0123456789GET / HTTP/1.1\r\nHost: x\r\n\r\n",
        b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n6;x=y\r\nabcdef\r\n4\r\nghij\r\n0\r\nDigest: ok\r\n\r\n",
    ];
    for wire in wires {
        for size in 1..=wire.len() {
            let mut server = Connection::new(Role::Server);
            let mut expected = Vec::new();
            for part in wire.chunks(size) {
                server.receive_data(part).unwrap();
                drain_until_wait(&mut server, &mut expected);
            }
            assert_eq!(receive_holding(wire, size), expected, "read size {size}");
        }
    }
}

#[test]
fn bytes_are_held_only_inside_payload_with_nothing_buffered() {
    let mut server = Connection::new(Role::Server);
    assert!(!server.hold_body_data(1));
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nab")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(!server.hold_body_data(1), "bytes are buffered");
    assert!(matches!(event(&mut server), Event::Data(_)));
    assert!(!server.hold_body_data(0));
    assert!(!server.hold_body_data(4), "past the payload");
    assert!(server.hold_body_data(2));
    assert!(
        !server.hold_body_data(2),
        "held bytes count toward the payload"
    );
    assert!(server.hold_body_data(1));
    assert_eq!(server.held_body_len(), 3);

    assert!(server.next_event_in_place(0).is_err());
    assert!(server.next_event_in_place(4).is_err());
    assert_eq!(server.next_event_in_place(2), Ok((false, false)));
    assert_eq!(server.next_event_in_place(1), Ok((false, false)));
    assert_eq!(server.held_body_len(), 0);
    assert!(!server.hold_body_data(1), "payload is complete");
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
}

#[test]
fn connection_debug_shows_only_unread_input_as_a_byte_string() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\nGET /2")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));

    let debug = format!("{server:?}");

    assert!(debug.contains(r#"input: Buffer(b"GET /2")"#), "{debug}");
}

#[test]
fn polling_before_held_bytes_are_handed_over_fails_and_keeps_the_body_order() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 6\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(server.hold_body_data(3));
    server.receive_data(b"def").unwrap();

    let polled = server.next_event().map(|_| ());

    assert!(matches!(polled, Err(ProtocolError::Local(_))));
    assert_eq!(server.next_event_in_place(3), Ok((false, false)));
    assert_eq!(event(&mut server), Event::Data(data(b"def", false, false)));
}

#[test]
fn held_chunk_data_carries_chunk_boundaries() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(server.next_event(), Ok(NextEvent::NeedData)));
    assert!(!server.hold_body_data(6), "past the chunk");
    assert!(server.hold_body_data(2));
    assert!(server.hold_body_data(3));
    assert_eq!(server.next_event_in_place(2), Ok((true, false)));
    assert_eq!(server.next_event_in_place(3), Ok((false, true)));
    assert!(!server.hold_body_data(1), "CRLF must be parsed");
    server.receive_data(b"\r\n0\r\n\r\n").unwrap();
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
}

#[test]
fn held_bytes_are_not_accepted_after_eof_but_still_drain() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(server.hold_body_data(4));
    // Bytes held before EOF still precede it.
    server.receive_data(b"").unwrap();
    assert!(!server.hold_body_data(1));
    assert_eq!(server.next_event_in_place(4), Ok((false, false)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
}

#[test]
fn a_held_body_ends_the_wait_for_100_continue_when_polled() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(server.hold_body_data(2));
    assert!(server.client_is_waiting_for_100_continue());
    server.next_event_in_place(2).unwrap();
    assert!(!server.client_is_waiting_for_100_continue());
}

// RFC 9112 Section 6.3 item 8: a response without framing ends at close.
#[test]
fn held_bytes_extend_a_close_delimited_response() {
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client.receive_data(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert!(client.hold_body_data(5));
    assert!(client.hold_body_data(6));
    assert_eq!(client.next_event_in_place(5), Ok((false, false)));
    assert_eq!(client.next_event_in_place(6), Ok((false, false)));
    client.receive_data(b"").unwrap();
    assert!(!client.hold_body_data(1));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
}

// Content that has arrived, held or not, counts as received when the
// response is sent, so finishing its events lets the connection be reused.
#[test]
fn a_held_body_counts_as_received_when_the_response_is_sent() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(server.hold_body_data(3));
    let head = server
        .send_response(Response::new(StatusCode::NO_CONTENT, Headers::new()))
        .unwrap();
    assert!(!head.to_ascii_lowercase().windows(5).any(|w| w == b"close"));
    server.end_of_message(Headers::new()).unwrap();
    server.next_event_in_place(3).unwrap();
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert!(idle(&server));
}

#[test]
fn lengths_of_4_gib_and_above_frame_on_every_target() {
    // RFC 9110 Section 8.6 and RFC 9112 Section 7.1 set no upper bound on a
    // length; any u64 frames the message, whatever the target's usize.
    for (fields, body, first) in [
        (
            b"Content-Length: 4294967296\r\n".as_slice(),
            b"ab".as_slice(),
            false,
        ),
        (b"Content-Length: 18446744073709551615\r\n", b"ab", false),
        (b"Transfer-Encoding: chunked\r\n", b"100000000\r\nab", true),
    ] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(&[b"POST / HTTP/1.1\r\nHost: x\r\n", fields, b"\r\n", body].concat())
            .unwrap();

        assert!(matches!(event(&mut server), Event::Request(_)));
        assert_eq!(event(&mut server), Event::Data(data(b"ab", first, false)));
        assert_eq!(server.next_event().unwrap(), NextEvent::NeedData);
    }

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 18446744073709551616\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Framing);

    let mut client = Connection::new(Role::Client);
    let mut request = get(b"/");
    request.headers.push(b"Content-Length", b"4294967296");
    client.send_request(request).unwrap();
    assert_eq!(client.send_data(b"ab").unwrap(), b"ab");
    assert_eq!(
        client
            .end_of_message(Headers::new())
            .unwrap_err()
            .to_string(),
        "body is shorter than Content-Length"
    );
}

#[test]
fn chunked_message_is_invariant_under_transport_segmentation() {
    // RFC 9112 Sections 2.1 and 7.1 define HTTP message and chunk boundaries;
    // transport read boundaries have no protocol meaning.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1
    let wire = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3;tag=yes\r\nabc\r\n0\r\nDigest: ok\r\n\r\n";
    for size in 1..=wire.len() {
        let mut server = Connection::new(Role::Server);
        let mut events = Vec::new();
        for part in wire.chunks(size) {
            server.receive_data(part).unwrap();
            drain(&mut server, &mut events);
        }
        assert!(matches!(events.first(), Some(Received::Request)));
        assert_eq!(
            events.last(),
            Some(&Received::EndOfMessage {
                trailers: headers([(b"Digest", b"ok")]),
            })
        );
        let chunks = &events[1..events.len() - 1];
        let body: Vec<_> = chunks
            .iter()
            .flat_map(|event| match event {
                Received::Data { data, .. } => data.iter().copied(),
                _ => panic!("body contained a non-data event"),
            })
            .collect();
        assert_eq!(body, b"abc");
        assert!(matches!(
            chunks.first(),
            Some(Received::Data {
                chunk_start: true,
                ..
            })
        ));
        assert!(matches!(
            chunks.last(),
            Some(Received::Data {
                chunk_end: true,
                ..
            })
        ));
    }
}

#[test]
fn a_server_rejecting_connect_closes_but_a_client_follows_the_response() {
    // RFC 9931 Section 8 updates HTTP/1.1: a proxy server rejecting CONNECT
    // must close the connection unless it has external knowledge that the
    // client did not send tunnel bytes optimistically. This engine has no such
    // external policy input, so a server always closes. The section places no
    // requirement on a client receiving the rejection, which follows the
    // response's own framing and Connection field.
    // https://www.rfc-editor.org/rfc/rfc9931.html#section-8
    let request = Request::new(
        Method::CONNECT,
        b"example.test:443",
        headers([(b"Host", b"example.test:443")]),
    );
    let response = Response::new(
        StatusCode::PROXY_AUTHENTICATION_REQUIRED,
        headers([(b"Content-Length", b"0")]),
    );

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert_eq!(
        server.send_response(response).unwrap(),
        b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    server.end_of_message(Headers::new()).unwrap();
    assert_eq!(server.local_state(), State::MustClose);
    assert!(!idle(&server));

    for (wire, reusable) in [
        (
            b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n".as_slice(),
            true,
        ),
        (
            b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            false,
        ),
    ] {
        let mut client = Connection::new(Role::Client);
        client.send_request(request.clone()).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(wire).unwrap();
        assert!(matches!(event(&mut client), Event::Response(_)));
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));

        assert_eq!(client.keep_alive(), reusable);
        assert_eq!(idle(&client), reusable);
    }
}

fn get(target: &[u8]) -> Request {
    Request::new(Method::GET, target, headers([(b"Host", b"example.test")]))
}

#[test]
fn head_syntax_errors_win_over_limits_under_any_segmentation() {
    // A complete section and every transport segmentation of it must have one
    // decision. Syntax errors within max_head_bytes take precedence over the
    // limit, and are found without buffering the whole limit first.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    fn status(wire: &[u8], limits: Limits, chunk: usize) -> (Option<u16>, usize) {
        let mut server = Connection::new(Role::Server).limits(limits);
        let mut received = 0;
        for part in wire.chunks(chunk) {
            received += part.len();
            server.receive_data(part).unwrap();
            match server.next_event() {
                Ok(NextEvent::NeedData) => {}
                Ok(other) => panic!("unexpected result: {other:?}"),
                Err(error) => {
                    return (
                        error.suggested_status_code().map(StatusCode::as_u16),
                        received,
                    );
                }
            }
        }
        panic!("head outcome remained incomplete")
    }

    let limits = Limits::default()
        .with_max_head_bytes(512)
        .unwrap()
        .with_max_header_count(8)
        .unwrap();
    let mut invalid_early = b"GET / HTTP/1.1\r\nHost: x\r\nBad\x00Name: v\r\n".to_vec();
    invalid_early.extend(std::iter::repeat_n(b'a', 600));
    let mut invalid_late = b"GET / HTTP/1.1\r\nHost: x\r\nX: ".to_vec();
    invalid_late.extend(std::iter::repeat_n(b'a', 600));
    invalid_late.extend_from_slice(b"\x00\r\n");
    for (wire, expected) in [(invalid_early, 400), (invalid_late, 431)] {
        for chunk in 1..=wire.len() {
            assert_eq!(
                status(&wire, limits, chunk).0,
                Some(expected),
                "chunk={chunk}"
            );
        }
    }

    let mut wire = b"GET / HTTP/1.1\r\nHost: x\r\nX\x00: y\r\n".to_vec();
    wire.extend(std::iter::repeat_n(b'z', 70_000));
    let (status, received) = status(&wire, Limits::default(), 16);
    assert_eq!(status, Some(400));
    assert!(received < 1024, "rejected after {received} bytes");
}

#[test]
fn client_refuses_reuse_when_bytes_follow_the_response() {
    // RFC 9112 Section 6.3: a client must not process extra data after a
    // complete response as a separate response.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/a")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\naHTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nforged",
        )
        .unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert_eq!(event(&mut client), Event::Data(data(b"a", false, false)));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
    // The response was delivered whole; reuse ended with it, not at the
    // poll that reports the bytes.
    assert!(!client.keep_alive());
    assert_eq!(
        (client.local_state(), client.peer_state()),
        (State::MustClose, State::MustClose)
    );
    assert_eq!(
        client.send_request(get(b"/b")).unwrap_err().to_string(),
        "event is invalid in the local state"
    );

    let error = client.next_event().unwrap_err();
    assert!(matches!(error, ProtocolError::Remote(_)));
    assert_eq!(
        error.to_string(),
        "the peer sent bytes that answer no request"
    );
    assert_eq!(client.peer_state(), State::Error);
}

#[test]
fn a_request_in_flight_rejects_another_for_its_state_whatever_is_buffered() {
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/a")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client.receive_data(b"HTTP/1.1 200 OK\r\n").unwrap();

    let error = client.send_request(get(b"/b")).unwrap_err();

    assert_eq!(error.to_string(), "event is invalid in the local state");
}

#[test]
fn a_client_cannot_send_a_request_after_a_recorded_eof() {
    // RFC 9112 Section 9.6: a server that closed answers no further request.
    let mut client = Connection::new(Role::Client);
    client.receive_data(b"").unwrap();

    let error = client.send_request(get(b"/")).unwrap_err();

    assert_eq!(error.to_string(), "the peer closed the connection");
    assert!(idle(&client) && !client.keep_alive());
    assert!(matches!(event(&mut client), Event::ConnectionClosed));
}

#[test]
fn client_ends_reuse_as_soon_as_unsolicited_bytes_arrive() {
    // RFC 9112 Section 9.2: data with no outstanding request means message
    // delimitation is lost, however the bytes were segmented and whether the
    // client's own request is still being sent.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.2
    let mut reused = Connection::new(Role::Client);
    reused.send_request(get(b"/")).unwrap();
    reused.end_of_message(Headers::new()).unwrap();
    reused
        .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut reused), Event::Response(_)));
    assert!(matches!(event(&mut reused), Event::EndOfMessage(_)));
    assert!(idle(&reused) && reused.keep_alive());
    reused.receive_data(b"\r\n\r").unwrap();
    assert!(reused.keep_alive());
    reused.receive_data(b"x").unwrap();
    assert!(!reused.keep_alive());
    assert_eq!(remote_kind(&mut reused), ErrorKind::Unexpected);

    let mut sending = Connection::new(Role::Client);
    let mut request = get(b"/");
    request.headers.push(b"Content-Length", b"1");
    sending.send_request(request).unwrap();
    sending
        .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut sending), Event::Response(_)));
    assert!(matches!(event(&mut sending), Event::EndOfMessage(_)));
    assert!(sending.keep_alive());
    sending.receive_data(b"x").unwrap();
    assert!(!sending.keep_alive());
    assert_eq!(remote_kind(&mut sending), ErrorKind::Unexpected);
}

#[test]
fn informational_responses_are_never_sent_to_http10_clients() {
    // RFC 9110 Section 15.2: a server must not send a 1xx response to an
    // HTTP/1.0 client.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-15.2
    for status in [100, 103] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(b"POST / HTTP/1.0\r\nContent-Length: 1\r\nExpect: 100-continue\r\n\r\n")
            .unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        let result = server.send_informational_response(Response::new(
            StatusCode::from_u16(status).unwrap(),
            Headers::new(),
        ));
        assert!(result.is_err(), "status={status}");
        assert_eq!(server.local_state(), State::SendResponse);
    }
}

#[test]
fn http10_upgrade_proposals_are_ignored() {
    // RFC 9110 Section 7.8: a server must ignore Upgrade received in an
    // HTTP/1.0 request.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.0\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert_eq!(server.peer_state(), State::MustClose);
    let switch = server.send_informational_response(Response::new(
        StatusCode::SWITCHING_PROTOCOLS,
        headers([(b"Connection", b"upgrade"), (b"Upgrade", b"websocket")]),
    ));
    assert!(switch.is_err());
}

#[test]
fn chunk_extension_bytes_are_bounded_per_message() {
    // RFC 9112 Section 7.1.1: a server ought to limit the total length of
    // chunk extensions received in a request.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.1
    let limits = Limits::default()
        .with_max_head_bytes(64)
        .unwrap()
        .with_max_header_count(8)
        .unwrap();
    let message = |chunks: usize| {
        let mut wire = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for _ in 0..chunks {
            wire.extend_from_slice(b"1;ext=abcd\r\na\r\n");
        }
        wire.extend_from_slice(b"0\r\n\r\n");
        wire
    };

    let mut server = Connection::new(Role::Server).limits(limits);
    for _ in 0..2 {
        server.receive_data(&message(7)).unwrap();
        loop {
            if let Event::EndOfMessage(_) = event(&mut server) {
                break;
            }
        }
        server
            .send_response(Response::new(StatusCode::NO_CONTENT, Headers::new()))
            .unwrap();
        server.end_of_message(Headers::new()).unwrap();
        assert!(idle(&server));
    }

    let mut server = Connection::new(Role::Server).limits(limits);
    server.receive_data(&message(8)).unwrap();
    let error = loop {
        match server.next_event() {
            Ok(NextEvent::Event(Event::EndOfMessage(_))) => panic!("extensions were accepted"),
            Ok(_) => {}
            Err(error) => break error,
        }
    };
    assert_eq!(
        (
            error.kind(),
            error.suggested_status_code().map(StatusCode::as_u16)
        ),
        (Some(ErrorKind::TooLarge), Some(400))
    );
}

#[test]
fn request_target_form_depends_on_the_method() {
    // RFC 9112 Section 3.2: authority-form is only for CONNECT, asterisk-form
    // only for OPTIONS, and a request-target has no fragment.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-3.2
    for (method, target, valid) in [
        (b"CONNECT".as_slice(), b"example.test:443".as_slice(), true),
        (b"CONNECT", b"[::1]:443", true),
        (b"CONNECT", b"/", false),
        (b"CONNECT", b"example.test", false),
        (b"CONNECT", b"example.test:65535", true),
        // RFC 9110 Section 9.3.6: reject an empty or invalid port.
        // https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6
        (b"CONNECT", b"example.test:", false),
        (b"CONNECT", b"example.test:0", false),
        (b"CONNECT", b"example.test:65536", false),
        (b"CONNECT", b"https://example.test/", false),
        (b"OPTIONS", b"*", true),
        (b"GET", b"*", false),
        (b"GET", b"/a?b=c", true),
        (b"GET", b"http://example.test/a", true),
        (b"GET", b"/a#fragment", false),
        (b"GET", b"example", false),
    ] {
        let request = Request::new(
            Method::from_bytes(method).unwrap(),
            target.to_vec(),
            headers([(b"Host", b"example.test")]),
        );
        let mut client = Connection::new(Role::Client);
        assert_eq!(
            client.send_request(request).is_ok(),
            valid,
            "send {target:?}"
        );

        let mut wire = method.to_vec();
        wire.push(b' ');
        wire.extend_from_slice(target);
        wire.extend_from_slice(b" HTTP/1.1\r\nHost: example.test\r\n\r\n");
        let mut server = Connection::new(Role::Server);
        server.receive_data(&wire).unwrap();
        match server.next_event() {
            Ok(NextEvent::Event(Event::Request(_))) => assert!(valid, "receive {target:?}"),
            Err(error) => {
                assert!(!valid, "receive {target:?}");
                assert_eq!(
                    error.suggested_status_code().map(StatusCode::as_u16),
                    Some(400)
                );
            }
            Ok(other) => panic!("unexpected result: {other:?}"),
        }
    }
}

#[test]
fn final_response_before_the_request_body_ends_leaves_reuse_to_the_caller() {
    // RFC 9110 Section 10.1.1: a server that responds before reading the
    // entire request content says whether it will close or read on; RFC 9112
    // Section 9.3 lets it read the rest and reuse the connection.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    let bytes = server
        .send_response(response(413, headers([(b"Content-Length", b"0")])))
        .unwrap();
    assert_eq!(
        bytes,
        b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n"
    );
    server.end_of_message(Headers::new()).unwrap();
    assert!(server.keep_alive());
    assert!(!idle(&server));
    server.receive_data(b"defghij").unwrap();
    while !matches!(event(&mut server), Event::EndOfMessage(_)) {}
    assert!(idle(&server));
}

#[test]
fn final_response_while_content_awaits_100_continue_announces_close() {
    // RFC 9110 Section 10.1.1: a client told no 100 Continue may never send
    // the content it held back, so the server cannot read on.
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\nExpect: 100-continue\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    let bytes = server
        .send_response(response(417, headers([(b"Content-Length", b"0")])))
        .unwrap();
    assert!(bytes.ends_with(b"Connection: close\r\n\r\n"));
    assert!(!server.keep_alive());
}

#[test]
fn early_response_closes_only_when_the_rest_cannot_arrive() {
    // RFC 9112 Section 9.3: content cut short by the peer's close never
    // completes, so the response must not promise persistence. Content the
    // client already started sending despite Expect, or a request that has
    // ended, leaves reuse open whether or not its events were polled.
    // Request fields, content, whether the peer then closed, events polled,
    // and whether the response must close.
    type Case = (&'static [u8], &'static [u8], bool, usize, bool);
    let cases: [Case; 5] = [
        (b"Content-Length: 10\r\n", b"abc", true, 1, true),
        (b"Transfer-Encoding: chunked\r\n", b"5\r\nab", true, 1, true),
        (
            b"Content-Length: 10\r\nExpect: 100-continue\r\n",
            b"abc",
            false,
            1,
            false,
        ),
        (
            b"Content-Length: 10\r\nExpect: 100-continue\r\n",
            b"abc",
            false,
            2,
            false,
        ),
        (
            b"Transfer-Encoding: chunked\r\nExpect: 100-continue\r\n",
            b"0\r\n\r\n",
            false,
            2,
            false,
        ),
    ];
    for (index, (fields, content, peer_closed, events, closes)) in cases.into_iter().enumerate() {
        let mut server = Connection::new(Role::Server);
        let mut wire = b"POST / HTTP/1.1\r\nHost: x\r\n".to_vec();
        wire.extend_from_slice(fields);
        wire.extend_from_slice(b"\r\n");
        wire.extend_from_slice(content);
        server.receive_data(&wire).unwrap();
        if peer_closed {
            server.receive_data(b"").unwrap();
        }
        for _ in 0..events {
            event(&mut server);
        }
        let bytes = server
            .send_response(response(413, headers([(b"Content-Length", b"0")])))
            .unwrap();
        let announced = bytes.ends_with(b"Connection: close\r\n\r\n");
        assert_eq!(
            (announced, !server.keep_alive()),
            (closes, closes),
            "case {index}"
        );
    }
}

#[test]
fn a_response_after_the_peer_closed_announces_close() {
    // RFC 9112 Section 9.6: a peer that closed sends no further request, so
    // the response must not promise persistence. Whether the EOF arrived with
    // the request or after it, and whether it was polled, does not matter.
    for (wire, polls) in [
        (b"GET / HTTP/1.1\r\nHost: x\r\n\r\n".as_slice(), 2),
        (b"GET / HTTP/1.1\r\nHost: x\r\n\r\n\r\n", 2),
        (b"GET / HTTP/1.1\r\nHost: x\r\n\r\n", 3),
        (
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\na",
            3,
        ),
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        server.receive_data(b"").unwrap();
        for _ in 0..polls {
            event(&mut server);
        }
        assert!(!server.keep_alive(), "{}", wire.escape_ascii());

        let bytes = server
            .send_response(response(200, headers([(b"Content-Length", b"0")])))
            .unwrap();
        server.end_of_message(Headers::new()).unwrap();

        assert_eq!(
            bytes,
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(server.local_state(), State::MustClose);
    }

    // So does a response sent before the end of a buffered request is polled,
    // whatever the request's framing.
    for wire in [
        b"GET / HTTP/1.1\r\nHost: x\r\n\r\n".as_slice(),
        b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\na\r\n",
        b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n\r\n",
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        server.receive_data(b"").unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));

        let bytes = server
            .send_response(response(200, headers([(b"Content-Length", b"0")])))
            .unwrap();

        assert_eq!(
            bytes,
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "{}",
            wire.escape_ascii()
        );
    }

    // Requests buffered before the EOF are still answered on a persistent
    // connection until the last one.
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\nGET /2 HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    server.receive_data(b"").unwrap();
    event(&mut server);
    event(&mut server);
    assert!(server.keep_alive());

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST /1 HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\naGET /2 HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .unwrap();
    server.receive_data(b"").unwrap();
    event(&mut server);
    assert_eq!(
        server
            .send_response(response(200, headers([(b"Content-Length", b"0")])))
            .unwrap(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
    );
}

#[test]
fn content_where_none_is_allowed_names_the_reason() {
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/")).unwrap();
    assert_eq!(
        client.send_data(b"x").unwrap_err().to_string(),
        "a request without Content-Length or Transfer-Encoding has no content"
    );

    for (method, status, expected) in [
        (
            &b"HEAD"[..],
            200,
            "a response to a HEAD request has no content",
        ),
        (b"GET", 204, "a 204 or 304 response has no content"),
        (b"GET", 304, "a 204 or 304 response has no content"),
        (b"GET", 205, "a 205 response has no content"),
    ] {
        let mut server = Connection::new(Role::Server);
        let mut wire = method.to_vec();
        wire.extend_from_slice(b" / HTTP/1.1\r\nHost: x\r\n\r\n");
        server.receive_data(&wire).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        server
            .send_response(response(status, Headers::new()))
            .unwrap();
        assert_eq!(server.send_data(b"x").unwrap_err().to_string(), expected);
    }

    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    server
        .send_response(response(200, headers([(b"Content-Length", b"0")])))
        .unwrap();
    assert_eq!(
        server.send_data(b"x").unwrap_err().to_string(),
        "body exceeds Content-Length"
    );
}

#[test]
fn keep_alive_reports_whether_the_connection_can_be_reused() {
    // RFC 9112 Section 9.3 makes HTTP/1.1 connections persistent unless
    // either message closes them; protocol errors and switches also end HTTP.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3
    let outcome = |wire: &[u8]| {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        while let Ok(NextEvent::Event(_)) = server.next_event() {}
        server.keep_alive()
    };
    assert!(outcome(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"));
    assert!(!outcome(
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    ));
    assert!(!outcome(b"GET / HTTP/1.0\r\n\r\n"));
    assert!(!outcome(b"GET / HTTP/1.1\r\n\r\n"));

    let mut closed = Connection::new(Role::Server);
    closed.close().unwrap();
    assert!(!closed.keep_alive());

    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::GET,
            b"/",
            headers([
                (b"Host", b"x"),
                (b"Connection", b"upgrade"),
                (b"Upgrade", b"websocket"),
            ]),
        ))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    assert!(client.keep_alive());
    client
        .receive_data(
            b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(
        event(&mut client),
        Event::InformationalResponse(_)
    ));
    assert!(!client.keep_alive());
}

#[test]
fn error_response_after_a_peer_protocol_error_announces_close() {
    // After a peer protocol error the connection cannot carry another
    // request, so the error response must say that it closes.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.6
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    let error = server.next_event().unwrap_err();
    assert!(!server.keep_alive());

    // The suggested status is a `StatusCode`, ready to send as is.
    let bytes = server
        .send_response(Response::new(
            error.suggested_status_code().unwrap(),
            headers([(b"Content-Length", b"0")]),
        ))
        .unwrap();
    assert_eq!(
        bytes,
        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

fn response(status: u16, headers: Headers) -> Response {
    Response::new(StatusCode::from_u16(status).unwrap(), headers)
}

#[test]
fn a_response_after_all_request_content_arrived_keeps_the_connection() {
    // RFC 9110 Section 10.1.1 concerns content not yet read. Once every
    // content byte has arrived, only the end event is pending.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.1
    for (wire, events) in [
        (b"GET / HTTP/1.1\r\nHost: x\r\n\r\n".as_slice(), 1),
        (
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc",
            2,
        ),
        // The content is buffered though not yet polled.
        (
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc",
            1,
        ),
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(wire).unwrap();
        for _ in 0..events {
            event(&mut server);
        }
        assert_eq!(
            server
                .send_response(response(200, headers([(b"Content-Length", b"0")])))
                .unwrap(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
        );
        server.end_of_message(Headers::new()).unwrap();
        while !matches!(event(&mut server), Event::EndOfMessage(_)) {}
        assert!(idle(&server));
    }
}

#[test]
fn a_successful_connect_response_carries_no_content() {
    // RFC 9110 Section 9.3.6: a 2xx response to CONNECT switches to tunnel
    // mode after its header section and has no content.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\n")
        .unwrap();
    event(&mut server);
    server.send_response(response(200, Headers::new())).unwrap();

    assert!(server.send_data(b"x").is_err());
}

#[test]
fn connect_trace_and_reset_content_messages_carry_no_content() {
    // RFC 9110 Sections 9.3.6, 9.3.8, and 15.3.6: CONNECT and TRACE requests
    // have no content, and a 205 response indicates zero-length content.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.6
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-9.3.8
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-15.3.6
    let request = |method: &[u8], target: &[u8], framing: Option<(&[u8], &[u8])>| {
        let mut fields = headers([(b"Host", b"example.test:443")]);
        fields.extend(framing);
        Request::new(Method::from_bytes(method).unwrap(), target.to_vec(), fields)
    };
    for (method, target) in [
        (b"TRACE".as_slice(), b"/".as_slice()),
        (b"CONNECT", b"example.test:443"),
    ] {
        for framing in [
            (b"Content-Length".as_slice(), b"1".as_slice()),
            (b"Transfer-Encoding", b"chunked"),
        ] {
            let mut client = Connection::new(Role::Client);
            assert!(
                client
                    .send_request(request(method, target, Some(framing)))
                    .is_err()
            );
        }
        let mut client = Connection::new(Role::Client);
        client.send_request(request(method, target, None)).unwrap();
        assert!(client.send_data(b"x").is_err());
        Connection::new(Role::Client)
            .send_request(request(method, target, Some((b"Content-Length", b"0"))))
            .unwrap();
    }

    for (head, framing, valid) in [
        (
            b"TRACE / HTTP/1.1".as_slice(),
            b"Content-Length: 1".as_slice(),
            false,
        ),
        (
            b"CONNECT example.test:443 HTTP/1.1",
            b"Transfer-Encoding: chunked",
            false,
        ),
        (
            b"CONNECT example.test:443 HTTP/1.1",
            b"Content-Length: 0",
            true,
        ),
    ] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(
                &[
                    head,
                    b"\r\nHost: example.test:443\r\n",
                    framing,
                    b"\r\n\r\n",
                ]
                .concat(),
            )
            .unwrap();
        match server.next_event() {
            Ok(NextEvent::Event(Event::Request(_))) => assert!(valid),
            Err(error) => assert!(
                !valid && error.suggested_status_code().map(StatusCode::as_u16) == Some(400)
            ),
            other => panic!("unexpected {other:?}"),
        }
    }

    let server = || {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        event(&mut server);
        event(&mut server);
        server
    };
    let mut streaming = server();
    assert_eq!(
        streaming
            .send_response(response(205, Headers::new()))
            .unwrap(),
        b"HTTP/1.1 205 Reset Content\r\nContent-Length: 0\r\n\r\n"
    );
    assert!(streaming.send_data(b"x").is_err());
    assert!(
        server()
            .send_response(response(205, headers([(b"Content-Length", b"0")])))
            .is_ok()
    );
    assert!(
        server()
            .send_response(response(205, headers([(b"Content-Length", b"3")])))
            .is_err()
    );
}

#[test]
fn an_http11_response_without_framing_fields_is_chunked() {
    // RFC 9112 Section 6.1: an HTTP/1.1 server can frame content of unknown
    // length with chunked transfer coding.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    event(&mut server);
    event(&mut server);
    assert_eq!(
        server.send_response(response(200, Headers::new())).unwrap(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    assert_eq!(server.send_data(b"abc").unwrap(), b"3\r\nabc\r\n");
    assert_eq!(server.end_of_message(Headers::new()).unwrap(), b"0\r\n\r\n");
    assert!(server.keep_alive());
}

#[test]
fn a_response_that_ends_keep_alive_says_so_on_the_wire() {
    // RFC 9110 Section 15.5.9: a server sending 408 on an idle connection
    // SHOULD send `close`. Answering before any request ends keep-alive in
    // the state machine, and the head must announce it.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-15.5.9
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    event(&mut server);
    event(&mut server);
    server
        .send_response(response(200, headers([(b"Content-Length", b"0")])))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    assert!(idle(&server));
    assert_eq!(
        server
            .send_response(response(408, headers([(b"Content-Length", b"0")])))
            .unwrap(),
        b"HTTP/1.1 408 Request Timeout\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    server.end_of_message(Headers::new()).unwrap();
    assert_eq!(server.local_state(), State::MustClose);
}

#[test]
fn empty_lines_before_eof_are_a_clean_close() {
    // RFC 9112 Section 2.2: a server SHOULD ignore at least one empty line
    // received before a request-line, such as a stray CRLF after a POST body.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-2.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\na\r\n")
        .unwrap();
    event(&mut server);
    event(&mut server);
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_response(response(200, headers([(b"Content-Length", b"0")])))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    server.receive_data(b"").unwrap();
    assert!(matches!(event(&mut server), Event::ConnectionClosed));
    assert_eq!(server.buffered_len(), 0);

    // Empty lines beyond the head limit fail it whether or not they were
    // polled before EOF.
    for poll_first in [false, true] {
        let mut server =
            Connection::new(Role::Server).limits(Limits::default().with_max_head_bytes(4).unwrap());
        server.receive_data(b"\r\n\r\n\r\n").unwrap();
        if poll_first {
            assert_eq!(remote_kind(&mut server), ErrorKind::TooLarge);
            continue;
        }
        server.receive_data(b"").unwrap();
        let error = server.next_event().unwrap_err();
        assert_eq!(
            (
                error.kind(),
                error.suggested_status_code().map(StatusCode::as_u16)
            ),
            (Some(ErrorKind::TooLarge), Some(431))
        );
    }

    // A lone CR is not an empty line, so it stays a truncated head.
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"\r\n\r").unwrap();
    server.receive_data(b"").unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Truncated);
}

#[test]
fn only_chunked_messages_carry_trailers() {
    // RFC 9112 Section 7.1.2: trailer fields follow chunked content.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-7.1.2
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    event(&mut server);
    event(&mut server);
    server
        .send_response(response(200, headers([(b"Content-Length", b"0")])))
        .unwrap();
    let error = server
        .end_of_message(headers([(b"Example-Checksum", b"x")]))
        .unwrap_err();
    assert!(error.to_string().contains("chunked"), "{error}");
}

#[test]
fn response_transfer_codings_without_final_chunked_end_at_close() {
    // RFC 9112 Section 6.3 item 4: a response whose final transfer coding is
    // not chunked is read until the server closes. Codings before a final
    // chunked one stay in the body for the caller, as the field shows.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.3
    for (codings, wire_body, close) in [
        (b"gzip".as_slice(), b"coded".as_slice(), true),
        (b"gzip, chunked", b"5\r\ncoded\r\n0\r\n\r\n", false),
    ] {
        let mut client = Connection::new(Role::Client);
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client
            .receive_data(
                &[
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: ",
                    codings,
                    b"\r\n\r\n",
                    wire_body,
                ]
                .concat(),
            )
            .unwrap();
        assert!(matches!(event(&mut client), Event::Response(_)));
        let Event::Data(data) = event(&mut client) else {
            panic!("expected body data");
        };
        assert_eq!(data.data, b"coded");
        if close {
            client.receive_data(b"").unwrap();
        }
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        assert_eq!(client.keep_alive(), !close);
    }
}

#[test]
fn a_request_line_beyond_the_head_limit_is_uri_too_long() {
    // RFC 9112 Section 3: a server receiving a request-target longer than it
    // wishes to parse MUST respond with 414.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-3
    for (wire, status) in [
        (b"GET /very/long/target HTTP/1.1\r\n".as_slice(), 414),
        (b"GET / HTTP/1.1\r\nHost: example.test\r\n", 431),
    ] {
        let mut server = Connection::new(Role::Server)
            .limits(Limits::default().with_max_head_bytes(16).unwrap());
        server.receive_data(wire).unwrap();
        let error = server.next_event().unwrap_err();
        assert_eq!(
            (
                error.kind(),
                error.suggested_status_code().map(StatusCode::as_u16)
            ),
            (Some(ErrorKind::TooLarge), Some(status))
        );
    }
}

#[test]
fn transfer_coding_lists_split_only_outside_quoted_parameters() {
    // RFC 9110 Section 10.1.4: a transfer-coding may carry parameters whose
    // quoted values contain commas. RFC 9112 Sections 6.1 and 6.3: a request
    // with an unsupported coding is a 501; a malformed list is a 400.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-10.1.4
    for (codings, status) in [
        (b"x; p=\"a,chunked,b\", chunked".as_slice(), 501),
        (b"x; p=\"a,,b\" , chunked", 501),
        (b"x;p=1;q=\"\\\"\", chunked", 501),
        (b"gzip garbage, chunked", 400),
        (b"x; p=\"open, chunked", 400),
        (b"x; p=, chunked", 400),
        (b"chunked; q=1", 400),
    ] {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(
                &[
                    b"POST / HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: ",
                    codings,
                    b"\r\n\r\n",
                ]
                .concat(),
            )
            .unwrap();
        assert_eq!(
            server
                .next_event()
                .unwrap_err()
                .suggested_status_code()
                .map(StatusCode::as_u16),
            Some(status),
            "{}",
            String::from_utf8_lossy(codings)
        );
    }
}

#[test]
fn faulty_framing_on_a_bodyless_response_ends_the_connection() {
    // RFC 9112 Section 6.1: an HTTP/1.0 message with Transfer-Encoding has
    // faulty framing and the connection closes after it. Section 6.3 item 3:
    // so does a message with both Transfer-Encoding and Content-Length. A
    // response without content does not exempt the connection.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-6.1
    for (method, head) in [
        (
            b"GET".as_slice(),
            b"HTTP/1.0 103 Early Hints\r\nTransfer-Encoding: chunked\r\n\r\n\
              HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 0\r\n\r\n"
                .as_slice(),
        ),
        (
            b"HEAD",
            b"HTTP/1.0 200 OK\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\n\r\n"
                .as_slice(),
        ),
        (
            b"GET",
            b"HTTP/1.1 304 Not Modified\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n",
        ),
    ] {
        let mut client = Connection::new(Role::Client);
        let mut request = get(b"/");
        request.method = Method::from_bytes(method).unwrap();
        client.send_request(request).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(head).unwrap();
        if let Event::InformationalResponse(_) = event(&mut client) {
            assert!(matches!(event(&mut client), Event::Response(_)));
        }
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        assert!(!client.keep_alive());
        assert!(!idle(&client));
    }
}

#[test]
fn lenient_clients_accept_response_heads_mainstream_clients_tolerate() {
    // RFC 9112 Sections 4 and 5.1 leave these response defects to the client.
    // A strict connection rejects them; a lenient one accepts them, and does
    // not reuse a connection whose response had a field line dropped.
    for (head, kept, reason, reusable) in [
        (
            b"HTTP/1.1 200 OK\r\nget-ban/portal.php: x\r\nContent-Length: 0\r\n\r\n".as_slice(),
            1,
            b"OK".as_slice(),
            false,
        ),
        (
            b"HTTP/1.1 200 OK\r\nContent-Length : 0\r\n\r\n",
            1,
            b"OK",
            true,
        ),
        (
            b"HTTP/1.1  200  OK\r\nContent-Length: 0\r\n\r\n",
            1,
            b"OK",
            true,
        ),
        // A whitespace-led line before the first field is dropped, not folded.
        (
            b"HTTP/1.1 200 OK\r\n Content-Length: 45\r\nContent-Length: 0\r\n\r\n",
            1,
            b"OK",
            false,
        ),
        // Only SP delimits; an HTAB belongs to the reason.
        (
            b"HTTP/1.1  200 \tOK\r\nContent-Length: 0\r\n\r\n",
            1,
            b"\tOK",
            true,
        ),
    ] {
        let exchange = |lenient: bool| {
            let mut client = Connection::new(Role::Client);
            if lenient {
                client = client.lenient();
            }
            client.send_request(get(b"/")).unwrap();
            client.end_of_message(Headers::new()).unwrap();
            client.receive_data(head).unwrap();
            client
        };
        assert_eq!(remote_kind(&mut exchange(false)), ErrorKind::Malformed);
        let mut client = exchange(true);
        let Event::Response(response) = event(&mut client) else {
            panic!("expected a response");
        };
        assert_eq!(
            (response.headers.len(), &response.reason[..]),
            (kept, reason)
        );
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        assert_eq!(client.keep_alive(), reusable);
    }

    // Well-formed heads that are not one line per field drop nothing.
    for head in [
        b"HTTP/1.1 200 OK\r\nX: a\r\n b\r\nContent-Length: 0\r\n\r\n".as_slice(),
        b"\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nX: a \t\r\nY:\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\nX: a\nContent-Length: 0\n\n",
        b"HTTP/1.1 200 OK\r\nX: a\r\n \r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\nX: a\n\t\nContent-Length: 0\n\n",
        b"HTTP/1.1 204 No Content\r\n\r\n",
    ] {
        let mut client = Connection::new(Role::Client).lenient();
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(head).unwrap();
        assert!(matches!(event(&mut client), Event::Response(_)));
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        assert!(client.keep_alive(), "{head:?}");
    }

    // Requests stay strict.
    let mut server = Connection::new(Role::Server).lenient();
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\nbad/name: x\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Malformed);
}

/// A client with `GET /` sent, waiting for its response.
fn awaiting_response(mut client: Connection) -> Connection {
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
}

/// Feeds `wire` in `size`-byte pieces and returns the final response's
/// content length and body, or the kind of the peer error.
fn receive_response(
    client: &mut Connection,
    wire: &[u8],
    size: usize,
) -> Result<(Option<u64>, Vec<u8>), ErrorKind> {
    let mut content_length = None;
    let mut body = Vec::new();
    for piece in wire.chunks(size) {
        client.receive_data(piece).unwrap();
        loop {
            match client.next_event() {
                Ok(NextEvent::Event(Event::InformationalResponse(_))) => {}
                Ok(NextEvent::Event(Event::Response(response))) => {
                    content_length = response.content_length();
                }
                Ok(NextEvent::Event(Event::Data(data))) => body.extend_from_slice(data.data),
                Ok(NextEvent::Event(Event::EndOfMessage(_))) => return Ok((content_length, body)),
                Ok(NextEvent::NeedData) => break,
                Err(ProtocolError::Remote(error)) => return Err(error.kind()),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
    panic!("the response did not complete")
}

#[test]
fn lenient_clients_accept_whitespace_ending_a_chunk_size_line() {
    // RFC 9112 Section 7.1 allows whitespace in a chunk-size line only as
    // the BWS of a chunk extension. curl, hyper and Go accept it at the end
    // of the line too, which cannot move the chunk boundary.
    for line in [b"5 ".as_slice(), b"5\t", b"5 \t ", b"5;a=1 ", b"5 ;a\t"] {
        let wire = [
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".as_slice(),
            line,
            b"\r\nhello\r\n0 \r\n\r\n",
        ]
        .concat();
        for size in [wire.len(), 1] {
            let strict = Connection::new(Role::Client);
            assert_eq!(
                receive_response(&mut awaiting_response(strict), &wire, size),
                Err(ErrorKind::Framing),
                "{line:?}"
            );
            let mut lenient = awaiting_response(Connection::new(Role::Client).lenient());
            assert_eq!(
                receive_response(&mut lenient, &wire, size),
                Ok((None, b"hello".to_vec())),
                "{line:?}"
            );
            assert!(lenient.keep_alive());
        }
    }

    // Whitespace before the size, or in place of it, is still invalid.
    for line in [b" 5".as_slice(), b" ", b"5 x"] {
        let wire = [
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".as_slice(),
            line,
            b"\r\nhello\r\n0\r\n\r\n",
        ]
        .concat();
        let mut lenient = awaiting_response(Connection::new(Role::Client).lenient());
        assert_eq!(
            receive_response(&mut lenient, &wire, wire.len()),
            Err(ErrorKind::Framing),
            "{line:?}"
        );
    }

    // Requests stay strict: whitespace in a chunk-size line is a known
    // smuggling vector between parsers.
    let mut server = Connection::new(Role::Server).lenient();
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5 \r\nhello\r\n0\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert_eq!(remote_kind(&mut server), ErrorKind::Framing);
}

#[test]
fn transfer_encoding_overrides_content_length_only_when_enabled() {
    // RFC 9112 Section 6.3 item 3: Transfer-Encoding overrides
    // Content-Length, but such a message "ought to be handled as an error".
    // By default a client rejects it; with the option Transfer-Encoding
    // frames it, Content-Length is ignored whatever its value, and the
    // connection is not reused.
    let overriding = || {
        awaiting_response(
            Connection::new(Role::Client).transfer_encoding_overrides_content_length(),
        )
    };
    for length in [b"3".as_slice(), b"100", b"x", b"1, 2"] {
        let wire = [
            b"HTTP/1.1 200 OK\r\nContent-Length: ".as_slice(),
            length,
            b"\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        ]
        .concat();
        for size in [wire.len(), 1] {
            let lenient = Connection::new(Role::Client).lenient();
            assert_eq!(
                receive_response(&mut awaiting_response(lenient), &wire, size),
                Err(ErrorKind::Framing)
            );
            let mut client = overriding();
            assert_eq!(
                receive_response(&mut client, &wire, size),
                Ok((None, b"hello".to_vec()))
            );
            assert!(!client.keep_alive());
        }
    }

    // A response without content ends reuse too, informational or final.
    for wire in [
        b"HTTP/1.1 204 No Content\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n"
            .as_slice(),
        b"HTTP/1.1 103 Early Hints\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n\
          HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    ] {
        let mut client = overriding();
        assert_eq!(
            receive_response(&mut client, wire, wire.len()),
            Ok((Some(0), Vec::new()))
        );
        assert!(!client.keep_alive());
    }

    // Section 6.1: Transfer-Encoding is still faulty in HTTP/1.0.
    let wire = b"HTTP/1.0 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\nhello";
    assert_eq!(
        receive_response(&mut overriding(), wire, wire.len()),
        Err(ErrorKind::Framing)
    );

    // Requests carrying both are always rejected.
    let mut server = Connection::new(Role::Server).transfer_encoding_overrides_content_length();
    server
        .receive_data(b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n0\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Framing);
}

#[test]
fn bytes_received_before_a_request_never_answer_it() {
    // RFC 9112 Section 9.2: bytes with no outstanding request are not a
    // response, however long the caller waits before polling them.
    let forged = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
    let mut fresh = Connection::new(Role::Client);
    fresh.receive_data(forged).unwrap();
    assert!(!fresh.keep_alive());
    assert!(fresh.send_request(get(b"/")).is_err());
    assert_eq!(remote_kind(&mut fresh), ErrorKind::Unexpected);

    let mut reused = Connection::new(Role::Client);
    reused.send_request(get(b"/")).unwrap();
    reused.end_of_message(Headers::new()).unwrap();
    reused.receive_data(forged).unwrap();
    assert!(matches!(event(&mut reused), Event::Response(_)));
    assert!(matches!(event(&mut reused), Event::EndOfMessage(_)));
    assert!(idle(&reused));
    reused.receive_data(forged).unwrap();
    assert!(reused.send_request(get(b"/")).is_err());
    assert_eq!(remote_kind(&mut reused), ErrorKind::Unexpected);
}

#[test]
fn a_final_cr_at_eof_after_a_response_answers_no_request() {
    // RFC 9112 Section 9.2: once EOF ends the input, a final CR can no longer
    // begin an empty line, so it is data that answers no request.
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n\r\n\r")
        .unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));

    client.receive_data(b"").unwrap();

    assert_eq!(remote_kind(&mut client), ErrorKind::Unexpected);
}

#[test]
fn a_client_discards_empty_lines_while_no_response_is_due() {
    // RFC 9112 Section 9.2: data received with no outstanding request closes
    // the connection "unless the data consists only of one or more CRLF".
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.2
    // Stray bytes, whether they are polled, and what stays buffered: a final
    // CR may begin another empty line.
    for (stray, poll, kept) in [
        (b"\r\n".as_slice(), true, b"".as_slice()),
        (b"\r\n", false, b""),
        (b"\r\n\r\n\r", true, b"\r"),
        (b"\r\n\r\n\r", false, b"\r"),
    ] {
        let mut after_response = Connection::new(Role::Client);
        after_response.send_request(get(b"/")).unwrap();
        after_response.end_of_message(Headers::new()).unwrap();
        after_response
            .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        assert!(matches!(event(&mut after_response), Event::Response(_)));
        assert!(matches!(event(&mut after_response), Event::EndOfMessage(_)));
        for byte in stray.chunks(1) {
            after_response.receive_data(byte).unwrap();
            if poll {
                assert_eq!(after_response.next_event().unwrap(), NextEvent::NeedData);
            }
        }

        assert!(idle(&after_response));
        after_response.send_request(get(b"/")).unwrap();

        assert!(after_response.keep_alive());
        assert_eq!(after_response.buffered_len(), kept.len());
    }

    let mut idle = Connection::new(Role::Client);
    idle.receive_data(b"\r\n\r\n").unwrap();
    let mut invalid = get(b"/");
    invalid.headers.push(b"Content-Length", b"x");
    assert!(idle.send_request(invalid).is_err());
    assert_eq!(idle.buffered_len(), 4);
    idle.send_request(get(b"/")).unwrap();
    idle.end_of_message(Headers::new()).unwrap();
    assert_eq!(idle.buffered_len(), 0);
    idle.receive_data(b"HTTP/1.1 204 No Content\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut idle), Event::Response(_)));
}

#[test]
fn a_server_discards_bytes_after_a_request_that_ends_the_connection() {
    // RFC 9112 Section 9.6: a server that receives "close" MUST NOT process
    // further requests on the connection, and an HTTP/1.0 request without
    // keep-alive ends it the same way (Section 9.3). Such bytes are neither
    // parsed nor buffered, under any segmentation.
    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.6
    for first in [
        b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".as_slice(),
        b"GET / HTTP/1.0\r\n\r\n",
    ] {
        let wire = [first, b"GET /2 HTTP/1.1\r\nHost: x\r\n\r\n"].concat();
        for size in [1, wire.len()] {
            let mut server = Connection::new(Role::Server);
            let mut events = Vec::new();
            for part in wire.chunks(size) {
                server.receive_data(part).unwrap();
                drain(&mut server, &mut events);
            }
            server.receive_data(&[b'x'; 1024]).unwrap();
            assert_eq!(server.buffered_len(), 0);

            server
                .send_response(response(200, headers([(b"Content-Length", b"0")])))
                .unwrap();
            server.end_of_message(Headers::new()).unwrap();
            server
                .receive_data(b"GET /3 HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            assert_eq!(server.next_event().unwrap(), NextEvent::NeedData);
            server.receive_data(b"").unwrap();

            assert_eq!(event(&mut server), Event::ConnectionClosed);
            assert_eq!(
                events,
                [
                    Received::Request,
                    Received::EndOfMessage {
                        trailers: Headers::new()
                    }
                ]
            );
            assert_eq!(server.buffered_len(), 0);
        }
    }
}

#[test]
fn a_client_does_not_reuse_a_connection_the_server_closed() {
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    client.receive_data(b"").unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
    assert!(!client.keep_alive());
    assert!(!idle(&client));
}

#[test]
fn trailer_parsing_stops_at_the_end_of_the_message() {
    // A whitespace-led line after the message is not a folded trailer, so
    // completion does not depend on how the bytes were segmented.
    let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n x";
    for split in [wire.len() - 2, wire.len()] {
        let mut client = Connection::new(Role::Client);
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(&wire[..split]).unwrap();
        assert!(matches!(event(&mut client), Event::Response(_)));
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        client.receive_data(&wire[split..]).unwrap();
        assert!(!client.keep_alive());
        assert_eq!(remote_kind(&mut client), ErrorKind::Unexpected);
    }
}

/// Asserts that polling and receiving are both rejected as caller errors
/// that leave the connection as it was.
fn assert_http_input_is_over(connection: &mut Connection) {
    let before = (
        connection.local_state(),
        connection.peer_state(),
        connection.keep_alive(),
        connection.buffered_len(),
    );
    for _ in 0..2 {
        let Err(error @ ProtocolError::Local(_)) = connection.next_event() else {
            panic!("expected a local error");
        };
        // A caller error names no peer failure and reads as its inner error.
        assert_eq!(
            (
                error.kind(),
                error.suggested_status_code().map(StatusCode::as_u16)
            ),
            (None, None)
        );
        let ProtocolError::Local(local) = &error else {
            unreachable!()
        };
        assert_eq!(error.to_string(), local.to_string());
        assert!(connection.receive_data(b"more").is_err());
        assert!(connection.receive_data(b"").is_err());
    }
    assert_eq!(
        before,
        (
            connection.local_state(),
            connection.peer_state(),
            connection.keep_alive(),
            connection.buffered_len(),
        )
    );
}

#[test]
fn http_input_is_over_after_a_peer_error() {
    let mut server = Connection::new(Role::Server);
    server.receive_data(b"NOT HTTP\r\n\r\n").unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Malformed);
    assert_eq!(server.peer_state(), State::Error);
    assert_http_input_is_over(&mut server);

    // The server can still tell the client what was wrong.
    server
        .send_response(response(400, headers([(b"Content-Length", b"0")])))
        .unwrap();
}

#[test]
fn http_input_is_over_after_connection_closed_is_delivered() {
    for role in [Role::Client, Role::Server] {
        let mut connection = Connection::new(role);
        connection.receive_data(b"").unwrap();
        // EOF alone ends nothing: the event has to be delivered first.
        connection.receive_data(b"").unwrap();
        assert_eq!(event(&mut connection), Event::ConnectionClosed);
        assert_http_input_is_over(&mut connection);
    }
}

#[test]
fn http_input_is_over_after_protocol_switched_is_delivered() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"GET / HTTP/1.1\r\nHost: x\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\nfra",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_informational_response(response(
            101,
            headers([(b"Connection", b"upgrade"), (b"Upgrade", b"websocket")]),
        ))
        .unwrap();
    // Bytes received before the event is delivered still join it.
    server.receive_data(b"me").unwrap();
    server.receive_data(b"").unwrap();
    assert_eq!(
        event(&mut server),
        Event::ProtocolSwitched(ProtocolSwitched {
            trailing_data: b"frame",
            eof: true,
        })
    );
    assert_http_input_is_over(&mut server);
}

#[test]
fn a_server_switches_only_after_the_request_content_is_read() {
    // RFC 9110 Section 7.8: a 101 sent before the request content arrived
    // switches the connection where the request ends, not where it was sent.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-7.8
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nConnection: upgrade\r\nUpgrade: websocket\r\nContent-Length: 2\r\n\r\n",
        )
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    server
        .send_informational_response(response(
            101,
            headers([(b"Connection", b"upgrade"), (b"Upgrade", b"websocket")]),
        ))
        .unwrap();
    assert_eq!(server.next_event().unwrap(), NextEvent::NeedData);
    server.receive_data(b"hinext").unwrap();
    assert_eq!(event(&mut server), Event::Data(data(b"hi", false, false)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    assert_eq!(
        event(&mut server),
        Event::ProtocolSwitched(ProtocolSwitched {
            trailing_data: b"next",
            eof: false,
        })
    );
}

#[test]
fn a_close_delimited_response_waits_for_eof() {
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client.receive_data(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    assert!(matches!(event(&mut client), Event::Response(_)));
    // RFC 9112 Section 6.3 item 8: only closing ends this body, so the
    // connection cannot be reused from the moment its head is read.
    assert!(!client.keep_alive());
    assert_eq!(client.next_event().unwrap(), NextEvent::NeedData);
    client.receive_data(b"ab").unwrap();
    assert_eq!(event(&mut client), Event::Data(data(b"ab", false, false)));
    assert_eq!(client.next_event().unwrap(), NextEvent::NeedData);
    client.receive_data(b"").unwrap();
    assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
    assert_eq!(event(&mut client), Event::ConnectionClosed);
}

#[test]
fn the_head_limit_bounds_trailers_and_complete_chunk_lines() {
    let limits = Limits::default()
        .with_max_head_bytes(64)
        .unwrap()
        .with_max_header_count(10)
        .unwrap();
    let head = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
    let long = [b'a'; 80];
    for body in [
        [b"0\r\nX: ".as_slice(), &long, b"\r\n\r\n"].concat(),
        [b"1;".as_slice(), &long, b"\r\nx\r\n0\r\n\r\n"].concat(),
    ] {
        let mut server = Connection::new(Role::Server).limits(limits);
        server.receive_data(head).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        server.receive_data(&body).unwrap();
        let error = server.next_event().unwrap_err();
        assert_eq!(
            (
                error.kind(),
                error.suggested_status_code().map(StatusCode::as_u16)
            ),
            (Some(ErrorKind::TooLarge), Some(400))
        );
    }
}

#[test]
fn send_methods_require_the_matching_role_and_status() {
    let status = |code| StatusCode::from_u16(code).unwrap();
    let response = |code| Response::new(status(code), Headers::new());
    let mut client = Connection::new(Role::Client);
    assert!(client.send_informational_response(response(100)).is_err());
    assert!(client.send_response(response(200)).is_err());

    let mut server = Connection::new(Role::Server);
    assert!(server.send_request(get(b"/")).is_err());
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(server.send_informational_response(response(200)).is_err());
    assert!(server.send_response(response(100)).is_err());
    assert_eq!(server.local_state(), State::SendResponse);
}

#[test]
fn a_request_after_an_early_server_response_is_rejected() {
    // A server may answer before any request, for example to reject the
    // connection, but that response does not answer a later request.
    let mut server = Connection::new(Role::Server);
    server
        .send_response(response(400, headers([(b"Content-Length", b"0")])))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert_eq!(remote_kind(&mut server), ErrorKind::Unexpected);
}

#[test]
fn an_invalid_content_length_stays_invalid_whatever_follows() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(
            b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: x\r\nContent-Length: 1\r\n\r\n",
        )
        .unwrap();
    assert_eq!(
        server
            .next_event()
            .unwrap_err()
            .suggested_status_code()
            .map(StatusCode::as_u16),
        Some(400)
    );
}

#[test]
fn public_value_types_convert_display_and_close() {
    for method in [Method::PUT, Method::DELETE, Method::PATCH] {
        assert_eq!(Method::try_from(method.as_bytes()), Ok(method));
    }
    assert_eq!(Method::from_bytes(b"M'X").unwrap().to_string(), "M'X");
    assert!(
        Method::from_bytes(b"")
            .unwrap_err()
            .to_string()
            .contains("token")
    );
    let status = StatusCode::try_from(404).unwrap();
    assert_eq!((u16::from(status), status.to_string()), (404, "404".into()));
    assert!(
        StatusCode::from_u16(600)
            .unwrap_err()
            .to_string()
            .contains("599")
    );
    assert!(
        Limits::default()
            .with_max_head_bytes(0)
            .unwrap_err()
            .to_string()
            .contains("non-zero")
    );
    assert_eq!(
        Limits::default().with_max_header_count(0),
        Err(InvalidLimits)
    );

    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(
            Method::POST,
            b"/",
            headers([(b"Host", b"x"), (b"Transfer-Encoding", b"chunked")]),
        ))
        .unwrap();
    let framing = client.send_data_framing(b"hello".len()).unwrap();
    assert_eq!(
        format!("{framing:?}"),
        r#"DataFraming { prefix: DataPrefix(b"5\r\n"), suffix: b"\r\n" }"#
    );
    assert_eq!(client.peer_http_version(), None);
    client.end_of_message(Headers::new()).unwrap();
    client.close().unwrap();
    assert_eq!(client.local_state(), State::Closed);
}

#[test]
fn peer_http_version_follows_a_request_rejected_after_its_head_parsed() {
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    assert!(matches!(event(&mut server), Event::EndOfMessage(_)));
    server
        .send_response(Response::new(
            StatusCode::OK,
            headers([(b"Content-Length", b"0")]),
        ))
        .unwrap();
    server.end_of_message(Headers::new()).unwrap();
    server
        .receive_data(b"GET / HTTP/1.0\r\nHost: a\r\nHost: b\r\n\r\n")
        .unwrap();
    assert!(matches!(server.next_event(), Err(ProtocolError::Remote(_))));

    assert_eq!(server.peer_http_version(), Some(Version::Http10));
}

#[test]
fn header_count_limits_above_the_inline_slots_are_honored() {
    let limits = Limits::default().with_max_header_count(150).unwrap();
    let fields: Vec<u8> = (0..120)
        .flat_map(|at| format!("X-{at}: v\r\n").into_bytes())
        .collect();

    let mut server = Connection::new(Role::Server).limits(limits);
    server
        .receive_data(
            &[
                b"GET / HTTP/1.1\r\nHost: x\r\n".as_slice(),
                &fields,
                b"\r\n",
            ]
            .concat(),
        )
        .unwrap();
    let Event::Request(request) = event(&mut server) else {
        panic!("expected a request");
    };
    assert_eq!(request.headers.len(), 121);

    let mut client = Connection::new(Role::Client).limits(limits);
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client
        .receive_data(
            &[
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n".as_slice(),
                &fields,
                b"\r\n0\r\n",
                &fields,
                b"\r\n",
            ]
            .concat(),
        )
        .unwrap();
    let Event::Response(response) = event(&mut client) else {
        panic!("expected a response");
    };
    assert_eq!(response.headers.len(), 121);
    let Event::EndOfMessage(end) = event(&mut client) else {
        panic!("expected the end of the message");
    };
    assert_eq!(end.trailers.len(), 120);
}

#[test]
fn header_count_limits_larger_than_any_section_parse_heads_and_trailers() {
    let limits = Limits::default().with_max_header_count(usize::MAX).unwrap();
    // "a:\n", three bytes, is the shortest field line the slot bound must allow.
    let fields = b"a:\n".repeat(300);

    let mut server = Connection::new(Role::Server).limits(limits);
    server
        .receive_data(
            &[
                b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n".as_slice(),
                &fields,
                b"\r\n0\r\n",
                &fields,
                b"\r\n",
            ]
            .concat(),
        )
        .unwrap();
    let Event::Request(request) = event(&mut server) else {
        panic!("expected a request");
    };
    let Event::EndOfMessage(end) = event(&mut server) else {
        panic!("expected the end of the message");
    };

    assert_eq!((request.headers.len(), end.trailers.len()), (302, 300));
}

#[test]
fn the_header_count_limit_holds_for_the_shortest_field_lines() {
    let limits = Limits::default().with_max_header_count(200).unwrap();
    let head = |count: usize| {
        [
            b"GET / HTTP/1.1\r\nHost: x\r\n".as_slice(),
            &b"a:\n".repeat(count),
            b"\r\n",
        ]
        .concat()
    };

    let mut at_limit = Connection::new(Role::Server).limits(limits);
    at_limit.receive_data(&head(199)).unwrap();
    let mut over_limit = Connection::new(Role::Server).limits(limits);
    over_limit.receive_data(&head(200)).unwrap();

    assert!(matches!(event(&mut at_limit), Event::Request(_)));
    assert_eq!(remote_kind(&mut over_limit), ErrorKind::TooLarge);
}

#[test]
fn received_values_outside_their_grammar_are_rejected() {
    let mut client = Connection::new(Role::Client);
    client.send_request(get(b"/")).unwrap();
    client.end_of_message(Headers::new()).unwrap();
    // RFC 9110 Section 15: status codes are three digits from 100.
    client.receive_data(b"HTTP/1.1 099 X\r\n\r\n").unwrap();
    assert_eq!(remote_kind(&mut client), ErrorKind::Malformed);

    for (request, valid) in [
        // RFC 3986 Section 3.1: a scheme may contain "+", "-", and ".".
        (b"GET svn+ssh.x-y://x/ HTTP/1.1\r\nHost: x\r\n\r\n".as_slice(), true),
        // RFC 9110 Section 5.6.4: a quoted string may hold obs-text.
        (b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n1;a=\"\x80\"\r\nx\r\n0\r\n\r\n", true),
        // RFC 3986 Section 3.1: "_" is not a scheme character.
        (b"GET a_b://x/ HTTP/1.1\r\nHost: x\r\n\r\n", false),
        // RFC 9110 Section 7.2: only ":" port may follow an IP-literal.
        (b"GET / HTTP/1.1\r\nHost: [::1]x\r\n\r\n", false),
    ] {
        let mut server = Connection::new(Role::Server);
        server.receive_data(request).unwrap();
        let outcome = (0..4).try_for_each(|_| server.next_event().map(drop));
        assert_eq!(outcome.is_ok(), valid, "{}", request.escape_ascii());
    }
}

#[test]
fn a_received_status_above_599_is_a_server_error_that_cannot_be_sent() {
    // RFC 9110 Section 15: a client that receives an invalid status code
    // SHOULD process the response as if it had a 5xx status code. curl,
    // hyper, Go net/http, llhttp and nginx all accept 100 through 999.
    // https://www.rfc-editor.org/rfc/rfc9110.html#section-15
    for code in [600, 999] {
        let mut client = Connection::new(Role::Client);
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client
            .receive_data(format!("HTTP/1.1 {code} X\r\nContent-Length: 2\r\n\r\nok").as_bytes())
            .unwrap();

        let Event::Response(received) = event(&mut client) else {
            panic!("expected a response");
        };
        assert_eq!(received.status.as_u16(), code);
        assert!(received.status.is_server_error());
        assert_eq!(event(&mut client), Event::Data(data(b"ok", false, false)));
        assert!(matches!(event(&mut client), Event::EndOfMessage(_)));
        assert!(client.keep_alive());

        // A server cannot relay it: only 100 through 599 are valid to send.
        let mut server = Connection::new(Role::Server);
        server.receive_data(GET).unwrap();
        assert!(matches!(event(&mut server), Event::Request(_)));
        assert_eq!(
            server.send_response(received).unwrap_err().to_string(),
            "a status above 599 cannot be sent"
        );
        assert_eq!(server.local_state(), State::SendResponse);
    }
}

#[test]
fn local_messages_outside_their_grammar_are_rejected() {
    let mut client = Connection::new(Role::Client);
    assert!(client.send_data_framing(1).is_err());
    let mut upgrade = get(b"/");
    upgrade.headers.push(b"Connection", b"upgrade");
    upgrade.headers.push(b"Upgrade", b"a@b");
    // RFC 9110 Section 7.8: a protocol is a token with an optional version.
    assert!(client.send_request(upgrade).is_err());

    let response = |code, reason: &[u8], headers| {
        let mut head = Response::new(StatusCode::from_u16(code).unwrap(), headers);
        head.reason = reason.to_vec();
        head
    };
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    for informational in [
        response(100, b"", headers([(b"bad name", b"x")])),
        response(100, b"a\r\nb", Headers::new()),
    ] {
        assert!(server.send_informational_response(informational).is_err());
    }
    let invalid_length = headers([(b"Content-Length", b"x")]);
    assert!(
        server
            .send_response(response(205, b"", invalid_length))
            .is_err()
    );
    server
        .send_response(response(200, b"", Headers::new()))
        .unwrap();
    // A zero-length chunk would end the message, so empty data writes nothing.
    assert_eq!(server.send_data(b"").unwrap(), b"");
}

#[test]
fn local_events_outside_the_local_state_are_rejected() {
    let response = |code, headers| Response::new(StatusCode::from_u16(code).unwrap(), headers);
    let sized = || headers([(b"Content-Length", b"1")]);
    let mut server = Connection::new(Role::Server);
    server
        .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut server), Event::Request(_)));
    server.send_response(response(200, sized())).unwrap();
    assert!(server.close().is_err());
    let informational = response(100, Headers::new());
    assert!(server.send_informational_response(informational).is_err());
    assert!(server.send_response(response(200, sized())).is_err());
    assert_eq!(server.local_state(), State::SendBody);

    // RFC 9110 Section 9.3.6: a 2xx answer to CONNECT ends the HTTP message
    // exchange, so the tunnel carries no body and no message end.
    let mut tunnel = Connection::new(Role::Server);
    tunnel
        .receive_data(b"CONNECT x:443 HTTP/1.1\r\nHost: x:443\r\n\r\n")
        .unwrap();
    assert!(matches!(event(&mut tunnel), Event::Request(_)));
    tunnel.send_response(response(200, Headers::new())).unwrap();
    assert!(tunnel.send_data(b"").is_err());
    assert!(tunnel.end_of_message(Headers::new()).is_err());
    assert_eq!(tunnel.local_state(), State::SwitchedProtocol);
}

// Characterization of whole exchanges: every poll result, every local send,
// and the final states, fed whole and one byte at a time. Transport
// boundaries carry no protocol meaning, so both runs must agree.

/// One step of an exchange: peer bytes, empty for EOF, or a local action that
/// returns the bytes it sent.
enum Step {
    Peer(&'static [u8]),
    Local(fn(&mut Connection) -> Result<Vec<u8>, LocalProtocolError>),
}

/// An owned record of what a connection did. Consecutive `Data` events are
/// merged and a repeated `NeedResponse` wait is recorded once, so the record
/// does not depend on how the peer bytes were segmented. Once HTTP input is
/// over, the trace acts as a caller does: it stops polling, and the bytes
/// that follow a switch join the ones the event handed over.
#[derive(Debug, Eq, PartialEq)]
enum Seen {
    Request(Vec<u8>),
    Informational(u16),
    Response(u16),
    Data(Vec<u8>),
    EndOfMessage,
    ConnectionClosed,
    ProtocolSwitched(Vec<u8>),
    NeedResponse,
    Error(String),
    Sent(Vec<u8>),
    Rejected(String),
}

#[derive(Debug, Eq, PartialEq)]
struct Trace {
    seen: Vec<Seen>,
    local: State,
    peer: State,
    keep_alive: bool,
}

fn trace(role: Role, steps: &[Step]) -> Trace {
    let whole = run_steps(role, steps, false);
    assert_eq!(run_steps(role, steps, true), whole, "byte-by-byte input");
    whole
}

fn run_steps(role: Role, steps: &[Step], bytewise: bool) -> Trace {
    let mut connection = Connection::new(role);
    let mut seen = Vec::new();
    let mut over = false;
    for step in steps {
        match step {
            Step::Peer(wire) => {
                let size = if bytewise { 1 } else { wire.len().max(1) };
                let parts: Vec<&[u8]> = if wire.is_empty() {
                    vec![b""]
                } else {
                    wire.chunks(size).collect()
                };
                for part in parts {
                    if !over {
                        connection.receive_data(part).unwrap();
                        over = poll_all(&mut connection, &mut seen);
                        continue;
                    }
                    assert!(connection.receive_data(part).is_err());
                    if let Some(Seen::ProtocolSwitched(bytes)) = seen
                        .iter_mut()
                        .find(|seen| matches!(seen, Seen::ProtocolSwitched(_)))
                    {
                        bytes.extend_from_slice(part);
                    }
                }
            }
            Step::Local(action) => {
                seen.push(match action(&mut connection) {
                    Ok(bytes) => Seen::Sent(bytes),
                    Err(error) => Seen::Rejected(error.to_string()),
                });
                over = over || poll_all(&mut connection, &mut seen);
            }
        }
    }
    assert_eq!(
        over,
        matches!(connection.next_event(), Err(ProtocolError::Local(_))),
        "only a poll after HTTP input is over is a caller error"
    );
    Trace {
        seen,
        local: connection.local_state(),
        peer: connection.peer_state(),
        keep_alive: connection.keep_alive(),
    }
}

/// Polls until a wait, or until HTTP input is over, and returns whether it is.
fn poll_all(connection: &mut Connection, seen: &mut Vec<Seen>) -> bool {
    loop {
        let next = match connection.next_event() {
            Ok(NextEvent::NeedData) => return false,
            Ok(NextEvent::NeedResponse) => {
                if seen.last() != Some(&Seen::NeedResponse) {
                    seen.push(Seen::NeedResponse);
                }
                return false;
            }
            Ok(NextEvent::Event(Event::Data(data))) => {
                match seen.last_mut() {
                    Some(Seen::Data(bytes)) => bytes.extend_from_slice(data.data),
                    _ => seen.push(Seen::Data(data.data.to_vec())),
                }
                continue;
            }
            Ok(NextEvent::Event(Event::Request(request))) => Seen::Request(request.target),
            Ok(NextEvent::Event(Event::InformationalResponse(response))) => {
                Seen::Informational(response.status.as_u16())
            }
            Ok(NextEvent::Event(Event::Response(response))) => {
                Seen::Response(response.status.as_u16())
            }
            Ok(NextEvent::Event(Event::EndOfMessage(_))) => Seen::EndOfMessage,
            Ok(NextEvent::Event(Event::ConnectionClosed)) => Seen::ConnectionClosed,
            Ok(NextEvent::Event(Event::ProtocolSwitched(switched))) => {
                Seen::ProtocolSwitched(switched.trailing_data.to_vec())
            }
            Err(ProtocolError::Remote(error)) => Seen::Error(error.to_string()),
            Err(ProtocolError::Local(error)) => panic!("polled after the end: {error}"),
        };
        let over = matches!(
            next,
            Seen::ConnectionClosed | Seen::ProtocolSwitched(_) | Seen::Error(_)
        );
        seen.push(next);
        if over {
            return true;
        }
    }
}

fn sent(bytes: &[u8]) -> Seen {
    Seen::Sent(bytes.to_vec())
}

fn send_get(client: &mut Connection) -> Result<Vec<u8>, LocalProtocolError> {
    let mut bytes = client.send_request(get(b"/"))?;
    bytes.extend(client.end_of_message(Headers::new())?);
    Ok(bytes)
}

fn send_upgrade(client: &mut Connection) -> Result<Vec<u8>, LocalProtocolError> {
    let mut request = get(b"/");
    request.headers.push(b"Connection", b"upgrade");
    request.headers.push(b"Upgrade", b"websocket");
    let mut bytes = client.send_request(request)?;
    bytes.extend(client.end_of_message(Headers::new())?);
    Ok(bytes)
}

fn send_connect(client: &mut Connection) -> Result<Vec<u8>, LocalProtocolError> {
    let mut bytes = client.send_request(Request::new(
        Method::CONNECT,
        b"example.test:443",
        headers([(b"Host", b"example.test:443")]),
    ))?;
    bytes.extend(client.end_of_message(Headers::new())?);
    Ok(bytes)
}

fn respond_empty(server: &mut Connection) -> Result<Vec<u8>, LocalProtocolError> {
    let mut bytes = server.send_response(response(200, headers([(b"Content-Length", b"0")])))?;
    bytes.extend(server.end_of_message(Headers::new())?);
    Ok(bytes)
}

const GET: &[u8] = b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n";
const OK_EMPTY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";

#[test]
fn a_simple_exchange_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\nhi"),
            Step::Local(|server| {
                let mut bytes =
                    server.send_response(response(200, headers([(b"Content-Length", b"2")])))?;
                bytes.extend(server.send_data(b"ok")?);
                bytes.extend(server.end_of_message(Headers::new())?);
                Ok(bytes)
            }),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/".to_vec()),
                Seen::Data(b"hi".to_vec()),
                Seen::EndOfMessage,
                sent(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );

    let client = trace(
        Role::Client,
        &[
            Step::Local(send_get),
            Step::Peer(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(GET),
                Seen::Response(200),
                Seen::Data(b"ok".to_vec()),
                Seen::EndOfMessage,
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );
}

#[test]
fn a_reused_connection_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(GET),
            Step::Local(respond_empty),
            Step::Peer(GET),
            Step::Local(respond_empty),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/".to_vec()),
                Seen::EndOfMessage,
                sent(OK_EMPTY),
                Seen::Request(b"/".to_vec()),
                Seen::EndOfMessage,
                sent(OK_EMPTY),
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );

    let client = trace(
        Role::Client,
        &[
            Step::Local(send_get),
            Step::Peer(OK_EMPTY),
            Step::Local(send_get),
            Step::Peer(OK_EMPTY),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(GET),
                Seen::Response(200),
                Seen::EndOfMessage,
                sent(GET),
                Seen::Response(200),
                Seen::EndOfMessage,
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );
}

#[test]
fn pipelined_messages_are_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\nGET /2 HTTP/1.1\r\nHost: x\r\n\r\n"),
            Step::Local(respond_empty),
            Step::Local(respond_empty),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/1".to_vec()),
                Seen::EndOfMessage,
                Seen::NeedResponse,
                sent(OK_EMPTY),
                Seen::Request(b"/2".to_vec()),
                Seen::EndOfMessage,
                sent(OK_EMPTY),
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );

    // A client sends one request at a time, so a second response answers
    // no request, in the same read or a later one.
    let client = trace(
        Role::Client,
        &[
            Step::Local(send_get),
            Step::Peer(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(GET),
                Seen::Response(200),
                Seen::EndOfMessage,
                Seen::Error("the peer sent bytes that answer no request".to_string()),
            ],
            local: State::MustClose,
            peer: State::Error,
            keep_alive: false,
        }
    );
}

#[test]
fn an_upgrade_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(
                b"GET / HTTP/1.1\r\nHost: x\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\nproto",
            ),
            Step::Local(|server| {
                server.send_informational_response(response(
                    101,
                    headers([(b"Connection", b"upgrade"), (b"Upgrade", b"websocket")]),
                ))
            }),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/".to_vec()),
                Seen::EndOfMessage,
                Seen::NeedResponse,
                sent(b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\n"),
                Seen::ProtocolSwitched(b"proto".to_vec()),
            ],
            local: State::SwitchedProtocol,
            peer: State::SwitchedProtocol,
            keep_alive: false,
        }
    );

    let client = trace(
        Role::Client,
        &[
            Step::Local(send_upgrade),
            Step::Peer(
                b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\nproto",
            ),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(b"GET / HTTP/1.1\r\nHost: example.test\r\nConnection: upgrade\r\nUpgrade: websocket\r\n\r\n"),
                Seen::Informational(101),
                Seen::ProtocolSwitched(b"proto".to_vec()),
            ],
            local: State::SwitchedProtocol,
            peer: State::SwitchedProtocol,
            keep_alive: false,
        }
    );
}

#[test]
fn a_connect_tunnel_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(
                b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\ntunnel",
            ),
            Step::Local(|server| server.send_response(response(200, Headers::new()))),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"example.test:443".to_vec()),
                Seen::EndOfMessage,
                Seen::NeedResponse,
                sent(b"HTTP/1.1 200 OK\r\n\r\n"),
                Seen::ProtocolSwitched(b"tunnel".to_vec()),
            ],
            local: State::SwitchedProtocol,
            peer: State::SwitchedProtocol,
            keep_alive: false,
        }
    );

    let client = trace(
        Role::Client,
        &[
            Step::Local(send_connect),
            Step::Peer(b"HTTP/1.1 200 Connection Established\r\n\r\ntunnel"),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(b"CONNECT example.test:443 HTTP/1.1\r\nHost: example.test:443\r\n\r\n"),
                // The tunnel replaces the response content, so no
                // EndOfMessage separates the head from the switch.
                Seen::Response(200),
                Seen::ProtocolSwitched(b"tunnel".to_vec()),
            ],
            local: State::SwitchedProtocol,
            peer: State::SwitchedProtocol,
            keep_alive: false,
        }
    );
}

#[test]
fn an_early_response_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[
            Step::Peer(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc"),
            Step::Local(|server| {
                let mut bytes =
                    server.send_response(response(413, headers([(b"Content-Length", b"0")])))?;
                bytes.extend(server.end_of_message(Headers::new())?);
                Ok(bytes)
            }),
            Step::Peer(b"defghij"),
        ],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/".to_vec()),
                Seen::Data(b"abc".to_vec()),
                sent(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n"),
                Seen::Data(b"defghij".to_vec()),
                Seen::EndOfMessage,
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );

    let client = trace(
        Role::Client,
        &[
            Step::Local(|client| {
                let mut request = get(b"/");
                request.headers.push(b"Content-Length", b"10");
                let mut bytes = client.send_request(request)?;
                bytes.extend(client.send_data(b"abc")?);
                Ok(bytes)
            }),
            Step::Peer(b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n"),
            Step::Local(|client| {
                let mut bytes = client.send_data(b"defghij")?;
                bytes.extend(client.end_of_message(Headers::new())?);
                Ok(bytes)
            }),
        ],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(b"GET / HTTP/1.1\r\nHost: example.test\r\nContent-Length: 10\r\n\r\nabc"),
                Seen::Response(413),
                Seen::EndOfMessage,
                sent(b"defghij"),
            ],
            local: State::Idle,
            peer: State::Idle,
            keep_alive: true,
        }
    );
}

#[test]
fn eof_on_an_idle_connection_is_traced_identically_under_any_segmentation() {
    assert_eq!(
        trace(Role::Server, &[Step::Peer(b"")]),
        Trace {
            seen: vec![Seen::ConnectionClosed],
            local: State::MustClose,
            peer: State::Closed,
            keep_alive: false,
        }
    );
    assert_eq!(
        trace(Role::Client, &[Step::Peer(b"")]),
        Trace {
            seen: vec![Seen::ConnectionClosed],
            local: State::MustClose,
            peer: State::Closed,
            keep_alive: false,
        }
    );
}

#[test]
fn eof_inside_a_head_is_traced_identically_under_any_segmentation() {
    assert_eq!(
        trace(
            Role::Server,
            &[Step::Peer(b"GET / HTTP/1.1\r\nHo"), Step::Peer(b"")]
        ),
        Trace {
            seen: vec![Seen::Error("unexpected EOF in HTTP head".to_string())],
            local: State::Idle,
            peer: State::Error,
            keep_alive: false,
        }
    );
    assert_eq!(
        trace(
            Role::Client,
            &[
                Step::Local(send_get),
                Step::Peer(b"HTTP/1.1 200 OK\r\nCont"),
                Step::Peer(b""),
            ]
        ),
        Trace {
            seen: vec![
                sent(GET),
                Seen::Error("unexpected EOF in HTTP head".to_string()),
            ],
            local: State::MustClose,
            peer: State::Error,
            keep_alive: false,
        }
    );
}

#[test]
fn eof_after_a_complete_message_is_traced_identically_under_any_segmentation() {
    let server = trace(
        Role::Server,
        &[Step::Peer(GET), Step::Peer(b""), Step::Local(respond_empty)],
    );
    assert_eq!(
        server,
        Trace {
            seen: vec![
                Seen::Request(b"/".to_vec()),
                Seen::EndOfMessage,
                Seen::ConnectionClosed,
                sent(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            ],
            local: State::MustClose,
            peer: State::Closed,
            keep_alive: false,
        }
    );

    let client = trace(
        Role::Client,
        &[Step::Local(send_get), Step::Peer(OK_EMPTY), Step::Peer(b"")],
    );
    assert_eq!(
        client,
        Trace {
            seen: vec![
                sent(GET),
                Seen::Response(200),
                Seen::EndOfMessage,
                Seen::ConnectionClosed,
            ],
            local: State::MustClose,
            peer: State::Closed,
            keep_alive: false,
        }
    );
}

#[test]
fn a_close_before_any_response_byte_is_no_response_and_a_partial_one_is_truncated() {
    // A pooled connection the server closed while idle fails the next
    // request with no response byte, which a client may retry; a response
    // cut short may have been acted on, so it is classified apart.
    let reused = || {
        let mut client = Connection::new(Role::Client);
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client
            .receive_data(b"HTTP/1.1 204 No Content\r\n\r\n")
            .unwrap();
        while client.next_event().unwrap() != NextEvent::NeedData {}
        client.send_request(get(b"/")).unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client
    };
    let sending = || {
        let mut client = Connection::new(Role::Client);
        let mut request = get(b"/");
        request.headers.push(b"Content-Length", b"1");
        client.send_request(request).unwrap();
        client
    };
    type Client = fn() -> Connection;
    let cases: [(Client, &[u8], ErrorKind); 6] = [
        (reused, b"", ErrorKind::NoResponse),
        (reused, b"\r\n\r\n", ErrorKind::NoResponse),
        (sending, b"", ErrorKind::NoResponse),
        (reused, b"HTTP/1.1 200", ErrorKind::Truncated),
        (reused, b"\r", ErrorKind::Truncated),
        (
            reused,
            b"HTTP/1.1 100 Continue\r\n\r\n",
            ErrorKind::Truncated,
        ),
    ];

    for (client, wire, kind) in cases {
        for size in [1, wire.len().max(1)] {
            let mut client = client();
            for part in wire.chunks(size) {
                client.receive_data(part).unwrap();
                while let NextEvent::Event(_) = client.next_event().unwrap() {}
            }
            client.receive_data(b"").unwrap();

            let error = client.next_event().unwrap_err();

            assert_eq!(
                (
                    error.kind(),
                    error.suggested_status_code().map(StatusCode::as_u16)
                ),
                (Some(kind), None),
                "{wire:?}"
            );
            assert_eq!(client.peer_state(), State::Error);
        }
    }
}

#[test]
fn a_head_without_a_reason_carries_the_registered_phrase() {
    // RFC 9112 Section 4: the reason-phrase is optional, so an explicit
    // empty one is still sent as given.
    let send = |status: u16, reason: Option<&[u8]>| {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        while server.next_event().unwrap() != NextEvent::NeedData {}
        let fields = if matches!(status, 100..=199 | 204) {
            Headers::new()
        } else {
            headers([(b"Content-Length", b"0")])
        };
        let mut head = Response::new(StatusCode::from_u16(status).unwrap(), fields);
        if let Some(reason) = reason {
            head.reason = reason.to_vec();
        }
        if status < 200 {
            server.send_informational_response(head).unwrap()
        } else {
            server.send_response(head).unwrap()
        }
    };

    assert_eq!(send(103, None), b"HTTP/1.1 103 Early Hints\r\n\r\n");
    assert_eq!(send(204, None), b"HTTP/1.1 204 No Content\r\n\r\n");
    assert_eq!(
        send(413, None),
        b"HTTP/1.1 413 Content Too Large\r\nContent-Length: 0\r\n\r\n"
    );
    assert_eq!(
        send(299, None),
        b"HTTP/1.1 299 \r\nContent-Length: 0\r\n\r\n"
    );
    assert_eq!(
        send(200, Some(b"")),
        b"HTTP/1.1 200 \r\nContent-Length: 0\r\n\r\n"
    );
    assert_eq!(
        send(200, Some(b"Fine")),
        b"HTTP/1.1 200 Fine\r\nContent-Length: 0\r\n\r\n"
    );
}

#[test]
fn received_heads_report_the_body_length_known_before_the_body() {
    // RFC 9112 Section 6.3: the length comes from Content-Length, is zero
    // for a request without framing and a response without content, and is
    // unknown for chunked and close-delimited bodies.
    let request = |fields: &[u8]| {
        let mut server = Connection::new(Role::Server);
        server
            .receive_data(&[b"POST / HTTP/1.1\r\nHost: x\r\n", fields, b"\r\n"].concat())
            .unwrap();
        let Event::Request(request) = event(&mut server) else {
            panic!("expected a request");
        };
        request.content_length()
    };
    assert_eq!(request(b"Content-Length: 413\r\n"), Some(413));
    assert_eq!(request(b""), Some(0));
    assert_eq!(request(b"Transfer-Encoding: chunked\r\n"), None);

    let response = |method: Method, head: &[u8]| {
        let mut client = Connection::new(Role::Client);
        client
            .send_request(Request::new(method, b"/", headers([(b"Host", b"x")])))
            .unwrap();
        client.end_of_message(Headers::new()).unwrap();
        client.receive_data(head).unwrap();
        match event(&mut client) {
            Event::Response(response) | Event::InformationalResponse(response) => {
                response.content_length()
            }
            other => panic!("expected a response, got {other:?}"),
        }
    };
    let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
    assert_eq!(response(Method::GET, ok), Some(5));
    assert_eq!(response(Method::HEAD, ok), Some(0));
    assert_eq!(
        response(
            Method::GET,
            b"HTTP/1.1 304 Not Modified\r\nContent-Length: 5\r\n\r\n"
        ),
        Some(0)
    );
    assert_eq!(
        response(Method::GET, b"HTTP/1.1 103 Early Hints\r\n\r\n"),
        Some(0)
    );
    assert_eq!(response(Method::GET, b"HTTP/1.1 200 OK\r\n\r\n"), None);
    assert_eq!(
        response(
            Method::GET,
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"
        ),
        None
    );

    // The length describes how the head was received, so equality ignores it.
    let mut client = Connection::new(Role::Client);
    client
        .send_request(Request::new(Method::GET, b"/", headers([(b"Host", b"x")])))
        .unwrap();
    client.end_of_message(Headers::new()).unwrap();
    client.receive_data(ok).unwrap();
    let Event::Response(received) = event(&mut client) else {
        panic!("expected a response");
    };
    let built = Response::new(StatusCode::OK, headers([(b"Content-Length", b"5")]));
    assert_eq!(built.content_length(), None);
    assert_eq!(received, built);
}
