from __future__ import annotations

import re
import sys
import sysconfig
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier, Event, Lock, Thread

import h11r
import pytest

FREE_THREADED = bool(sysconfig.get_config_var("Py_GIL_DISABLED"))
WORKERS = 4
CYCLES = 100

# With the GIL, threads rarely interleave inside one native call, so these
# tests would pass without exercising the shared-state paths they target.
free_threaded_only = pytest.mark.skipif(
    not FREE_THREADED, reason="requires free-threaded CPython"
)


@free_threaded_only
def test_import_leaves_gil_disabled() -> None:
    assert not sys._is_gil_enabled()


@free_threaded_only
def test_extension_types_are_immortal_so_freeing_events_does_not_contend() -> None:
    types = [value for value in vars(h11r._core).values() if isinstance(value, type)]

    assert {cls.__name__ for cls in types} >= {"Request", "Headers", "EndOfMessage"}
    assert [cls for cls in types if not sys._is_immortal(cls)] == []


def test_independent_connections_do_not_share_state() -> None:
    barrier = Barrier(WORKERS)

    def exchange(worker: int) -> None:
        client = h11r.Connection(h11r.Role.CLIENT)
        server = h11r.Connection(h11r.Role.SERVER)
        barrier.wait()

        for cycle in range(CYCLES):
            identity = f"{worker}-{cycle}".encode()
            request_body = b"request-" + identity
            request_wire = client.send_request(
                "POST",
                b"/workers/" + identity,
                [
                    ("Host", "example.test"),
                    ("Content-Length", str(len(request_body))),
                ],
            )
            request_wire += client.send_data(request_body)
            request_wire += client.end_of_message()
            server.receive_data(request_wire)

            request = server.next_event()
            request_data = server.next_event()
            request_end = server.next_event()
            assert isinstance(request, h11r.Request)
            assert request.target == b"/workers/" + identity
            assert isinstance(request_data, h11r.Data)
            assert request_data.data == request_body
            assert isinstance(request_end, h11r.EndOfMessage)

            response_body = b"response-" + identity
            response_wire = server.send_response(
                200, [("Content-Length", str(len(response_body)))]
            )
            response_wire += server.send_data(response_body)
            response_wire += server.end_of_message()
            client.receive_data(response_wire)

            response = client.next_event()
            response_data = client.next_event()
            response_end = client.next_event()
            assert isinstance(response, h11r.Response)
            assert response.status_code == 200
            assert isinstance(response_data, h11r.Data)
            assert response_data.data == response_body
            assert isinstance(response_end, h11r.EndOfMessage)

            # HTTP operations on one Connection remain ordered by its caller.
            # This regression covers only module-global and cross-instance state.
            assert client.local_state is server.local_state is h11r.State.IDLE

    with ThreadPoolExecutor(max_workers=WORKERS) as executor:
        futures = [executor.submit(exchange, worker) for worker in range(WORKERS)]
        for future in futures:
            future.result()


@free_threaded_only
def test_shared_connection_serializes_or_raises() -> None:
    # A Connection is not thread-safe: a call that overlaps another either
    # runs after it or raises PyO3's borrow RuntimeError, without losing,
    # repeating or reordering what the connection yields.
    tokens = [f"{index:04d}".encode() for index in range(200)]
    wire = (
        b"POST / HTTP/1.1\r\nHost: example.test\r\nTransfer-Encoding: chunked\r\n\r\n"
    )
    wire += b"".join(b"4\r\n" + token + b"\r\n" for token in tokens) + b"0\r\n\r\n"
    server = h11r.Connection(h11r.Role.SERVER)
    server.receive_data(wire)

    barrier = Barrier(WORKERS)
    finished = Event()
    lock = Lock()
    seen: list[object] = []
    body = bytearray()
    failures: list[BaseException] = []

    borrow_error = re.compile(r"Already (mutably )?borrowed")

    def poll() -> None:
        barrier.wait()
        for _ in range(100_000):
            if finished.is_set():
                return
            try:
                # A refused read must not hide an event the poll already took.
                server.local_state, server.buffered_nbytes  # noqa: B018
            except RuntimeError as error:
                if not borrow_error.fullmatch(str(error)):
                    failures.append(error)
            try:
                event = server.next_event()
            except RuntimeError as error:
                if not borrow_error.fullmatch(str(error)):
                    failures.append(error)
                continue
            with lock:
                if isinstance(event, h11r.Data):
                    body.extend(event.data)
                elif not isinstance(event, h11r.ReceiveStatus):
                    seen.append(type(event))
                if isinstance(event, h11r.EndOfMessage):
                    finished.set()

    with ThreadPoolExecutor(max_workers=WORKERS) as executor:
        for future in [executor.submit(poll) for _ in range(WORKERS)]:
            future.result()

    assert not failures
    assert finished.is_set()
    assert sorted(seen, key=lambda cls: cls.__name__) == [
        h11r.EndOfMessage,
        h11r.Request,
    ]
    assert sorted(body[i : i + 4] for i in range(0, len(body), 4)) == tokens
    assert server.peer_state is h11r.State.DONE


def _resize_until(stop: Event, buffer: bytearray, snapshots: list[bytes]) -> list[int]:
    # An export blocks resizing, so each swap lands between two reads and a
    # reader copies exactly one snapshot; a refused swap is retried.
    swaps = [0]
    while not stop.is_set():
        for snapshot in snapshots:
            try:
                buffer[:] = snapshot
            except BufferError:
                continue
            swaps[0] += 1
    return swaps


@free_threaded_only
def test_receive_data_copies_a_bytearray_another_thread_resizes() -> None:
    requests = [
        (b"/" + b"x" * length, b"b" * length) for length in (1, 7, 64, 500, 3000)
    ]
    snapshots = [
        b"POST "
        + target
        + b" HTTP/1.1\r\nHost: example.test\r\nContent-Length: "
        + str(len(body)).encode()
        + b"\r\n\r\n"
        + body
        for target, body in requests
    ]
    buffer = bytearray(snapshots[0])
    stop = Event()
    swaps: list[int] = []
    mutator = Thread(
        target=lambda: swaps.extend(_resize_until(stop, buffer, snapshots))
    )
    mutator.start()
    try:
        for _ in range(300):
            server = h11r.Connection(h11r.Role.SERVER)
            server.receive_data(buffer)
            request = server.next_event()
            body = b""
            event = server.next_event()
            while isinstance(event, h11r.Data):
                body += event.data
                event = server.next_event()
            assert isinstance(request, h11r.Request)
            assert isinstance(event, h11r.EndOfMessage)
            assert (request.target, body) in requests
    finally:
        stop.set()
        mutator.join()
    assert swaps[0] > 0


@free_threaded_only
def test_send_data_copies_a_bytearray_another_thread_resizes() -> None:
    bodies = [b"b" * length for length in (1, 7, 64, 500, 3000)]
    buffer = bytearray(bodies[0])
    stop = Event()
    swaps: list[int] = []
    mutator = Thread(target=lambda: swaps.extend(_resize_until(stop, buffer, bodies)))
    mutator.start()
    try:
        for _ in range(300):
            client = h11r.Connection(h11r.Role.CLIENT)
            client.send_request(
                "POST",
                "/",
                [("Host", "example.test"), ("Transfer-Encoding", "chunked")],
            )
            wire = client.send_data(buffer)
            size, _, rest = wire.partition(b"\r\n")
            payload = rest[: int(size, 16)]
            # The chunk-size line and the payload come from one snapshot.
            assert rest == payload + b"\r\n"
            assert payload in bodies
    finally:
        stop.set()
        mutator.join()
    assert swaps[0] > 0


@free_threaded_only
def test_concurrent_first_reads_of_one_headers_agree() -> None:
    fields = [(f"X-Field-{index % 5}", f"value-{index}") for index in range(50)]
    fields.append(("Host", "example.test"))
    rounds = 100
    headers = [h11r.Headers(fields) for _ in range(rounds)]
    expected = h11r.Headers(fields)
    barrier = Barrier(WORKERS)

    def read_all() -> list[tuple[object, ...]]:
        results = []
        for current in headers:
            barrier.wait()
            results.append(
                (
                    current.get("x-field-3"),
                    current.get_all("X-FIELD-3"),
                    list(current),
                    current[7],
                    len(current),
                )
            )
        return results

    with ThreadPoolExecutor(max_workers=WORKERS) as executor:
        outcomes = [
            future.result()
            for future in [executor.submit(read_all) for _ in range(WORKERS)]
        ]

    reference = (
        expected.get("x-field-3"),
        expected.get_all("X-FIELD-3"),
        list(expected),
        expected[7],
        len(expected),
    )
    for outcome in outcomes:
        assert outcome == [reference] * rounds
