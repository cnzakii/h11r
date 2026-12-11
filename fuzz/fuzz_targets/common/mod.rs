// Each fuzz binary imports only the helpers needed by its own oracle.
#![allow(dead_code)]

use h11r::Method;
use h11r::{
    Connection, EndOfMessage, Event, Headers, Limits, NextEvent, ProtocolError, Request, Role,
    State, StatusCode,
};

pub(crate) const MAX_EVENTS: usize = 32;

pub(crate) fn seed_wire(role: Role, control: u8) -> &'static [u8] {
    if role == Role::Client {
        match control & 0x03 {
            1 => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n",
            2 => b"HTTP/1.1 200 Connection Established\r\n\r\n",
            3 => b"HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: next-protocol\r\n\r\n",
            _ => b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nbody",
        }
    } else {
        match control & 0x03 {
            1 => b"POST / HTTP/1.1\r\nHost: example.test\r\nContent-Length: 4\r\n\r\nbody",
            2 => b"POST / HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nbody\r\n0\r\n\r\n",
            3 => b"POST / HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: chunked\r\nContent-Length: 4\r\n\r\nbody",
            _ => b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n",
        }
    }
}

pub(crate) fn connection(role: Role, control: u8) -> Connection {
    let limits = if control & 0x80 == 0 {
        Limits::default()
    } else {
        Limits::default()
            .with_max_head_bytes(512)
            .unwrap()
            .with_max_header_count(8)
            .unwrap()
    };
    let mut connection = Connection::new(role).limits(limits);
    if control & 0x20 != 0 {
        connection = connection.lenient();
    }
    if control & 0x10 != 0 {
        connection = connection.transfer_encoding_overrides_content_length();
    }
    if role == Role::Client {
        connection.send_request(client_request(control)).unwrap();
        if control & 0x03 == 3 {
            connection.end_of_message(Headers::new()).unwrap();
        }
    }
    connection
}

fn client_request(control: u8) -> Request {
    let (method, headers) = match control & 0x03 {
        1 => (b"HEAD".as_slice(), headers([(b"Host", b"example.test")])),
        2 => (
            b"CONNECT".as_slice(),
            headers([(b"Host", b"example.test:443")]),
        ),
        3 => (
            b"GET".as_slice(),
            headers([
                (b"Host", b"example.test"),
                (b"Connection", b"upgrade"),
                (b"Upgrade", b"next-protocol"),
            ]),
        ),
        _ => (b"GET".as_slice(), headers([(b"Host", b"example.test")])),
    };
    let target: &[u8] = if method == b"CONNECT" {
        b"example.test:443"
    } else {
        b"/"
    };
    Request::new(Method::from_bytes(method).unwrap(), target, headers)
}

pub(crate) fn headers<const COUNT: usize>(fields: [(&[u8], &[u8]); COUNT]) -> Headers {
    Headers::from(fields)
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Terminal {
    Complete,
    /// HTTP handed the connection over with these bytes of the next
    /// protocol, which the caller reads from then on.
    Switched(Vec<u8>),
    Error {
        status: Option<StatusCode>,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Outcome {
    pub(crate) terminal: Terminal,
    pub(crate) events: Vec<Event<'static>>,
    pub(crate) body: Vec<u8>,
    pub(crate) states: (State, State),
    pub(crate) buffered: usize,
}

/// Rebuilds a drained event without the input-buffer borrow. Body bytes are
/// collected separately, so `Event::Data` never reaches storage.
pub(crate) fn detach(event: Event<'_>) -> Event<'static> {
    match event {
        Event::Request(head) => Event::Request(head),
        Event::InformationalResponse(head) => Event::InformationalResponse(head),
        Event::Response(head) => Event::Response(head),
        Event::EndOfMessage(end) => Event::EndOfMessage(end),
        Event::ConnectionClosed => Event::ConnectionClosed,
        Event::Data(_) => unreachable!("data events are drained into the body"),
        Event::ProtocolSwitched(_) => unreachable!("a switch ends the poll with its bytes"),
    }
}

pub(crate) fn poll(
    connection: &mut Connection,
    events: &mut Vec<Event<'static>>,
    body: &mut Vec<u8>,
    budget: usize,
) -> Terminal {
    for _ in 0..budget {
        let reusable = connection.keep_alive();
        // `Some` ends the poll; the flag says HTTP input is over.
        let end = match connection.next_event() {
            Ok(NextEvent::Event(Event::Data(data))) => {
                body.extend_from_slice(data.data);
                None
            }
            Ok(NextEvent::Event(Event::ProtocolSwitched(switched))) => {
                Some((Terminal::Switched(switched.trailing_data.to_vec()), true))
            }
            Ok(NextEvent::Event(event)) => {
                let closed = matches!(event, Event::ConnectionClosed);
                events.push(detach(event));
                closed.then_some((Terminal::Complete, true))
            }
            Ok(NextEvent::NeedData) => Some((Terminal::Complete, false)),
            Ok(NextEvent::NeedResponse) => {
                assert!(
                    matches!(
                        connection.local_state(),
                        State::SendResponse | State::SendBody
                    ),
                    "NeedResponse without a response to finish"
                );
                Some((Terminal::Complete, false))
            }
            Err(error) => {
                assert!(matches!(error, ProtocolError::Remote(_)), "{error}");
                Some((
                    Terminal::Error {
                        status: error.suggested_status_code(),
                    },
                    true,
                ))
            }
        };
        assert!(
            reusable || !connection.keep_alive(),
            "keep_alive became true again"
        );
        if let Some((terminal, over)) = end {
            if over {
                assert_input_is_over(connection);
            }
            return terminal;
        }
    }
    panic!("next_event made unbounded progress without new input")
}

/// After a close, a switch or an error, no event follows and no byte is
/// taken.
pub(crate) fn assert_input_is_over(connection: &mut Connection) {
    assert!(matches!(
        connection.next_event(),
        Err(ProtocolError::Local(_))
    ));
    assert!(connection.receive_data(b"x").is_err());
}

pub(crate) fn finish(
    connection: &mut Connection,
    events: Vec<Event<'static>>,
    body: Vec<u8>,
    terminal: Terminal,
) -> Outcome {
    Outcome {
        terminal,
        events,
        body,
        states: (connection.local_state(), connection.peer_state()),
        buffered: connection.buffered_len(),
    }
}

pub(crate) fn assert_message(events: &[Event<'_>], body: &[u8], expected_body: &[u8]) {
    assert!(matches!(
        events.first(),
        Some(Event::Request(_) | Event::Response(_))
    ));
    assert!(matches!(
        events.last(),
        Some(Event::EndOfMessage(EndOfMessage { .. }))
    ));
    assert_eq!(body, expected_body);
}
