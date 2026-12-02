"""Compare the HTTP/1.1 protocol engines of h11r and the pure-Python h11.

Both libraries are Sans-I/O, so each scenario joins a client and a server of
one library in memory, and each side reads its peer's writes in pieces of at
most 64 KiB, as from a socket: the numbers are what the protocol work costs
one core, with no sockets, TLS or event loop. Bodies are written through each
library's passthrough call (h11r's send_data_parts, h11's
send_with_data_passthrough), so neither copies body bytes to frame them.
Before timing, every scenario checks that both libraries deliver the same
requests, responses and body bytes, and write the same number of bytes.

The scenarios follow what HTTP/1.1 load tools report. Requests per second
follow gRPC's benchmarking guide (https://grpc.io/docs/guides/benchmarking/):
one request in flight on a reused connection for latency, reported with P50
and P99 as wrk (https://github.com/wg/wrk) and h2load's HTTP/1.1 mode
(https://nghttp2.org/documentation/h2load.1.html) do, and many in flight for
throughput. HTTP/1.1 puts many requests in flight on one connection only by
pipelining (RFC 9112 section 9.3.2), which h11 and h11r clients do not do, so
that scenario writes 16 requests at once to the server, as TechEmpower's
Plaintext test does through wrk
(https://github.com/TechEmpower/FrameworkBenchmarks/wiki/Project-Information-Framework-Tests-Overview#plaintext),
and times the server alone. Those scenarios use the Plaintext test's request
and response; another carries the 10 header fields of a browser calling a
JSON API and its typical answer. Connections persist by default (RFC 9112
section 9.3); one scenario sends `Connection: close` and opens a new pair for
every request (section 9.6), as ApacheBench does without -k. Bulk transfer
moves 1 MiB each way in 64 KiB writes with Content-Length, and uploads 1 MiB
in 100 writes of 10 KiB with chunked transfer coding, as a streamed body
(RFC 9112 sections 6.2 and 7.1).

Timing uses pyperf as its documentation advises
(https://pyperf.readthedocs.io/en/latest/run_benchmark.html): 20 worker
processes, each calibrated to values of at least 100 ms, with one warm-up
value discarded and three kept; rates are the inverse of the mean. Latency
percentiles come from timing each request of a separate run after a warm-up,
with the garbage collector enabled so its pauses reach the tail, the median
of five runs. Memory per idle connection is the growth in resident memory
over 10,000 connected pairs that finished one exchange, which counts h11r's
Rust allocations too, the median of three fresh processes. Run on an idle
machine (on Linux, after `python -m pyperf system tune`), and quote numbers
only with the environment they record.

    uv run --no-sync python crates/h11r-python/benchmarks/compare.py --readme
"""

from __future__ import annotations

import gc
import statistics
import subprocess
import sys
from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass
from pathlib import Path
from time import perf_counter

import environment
import h11
import h11r
import psutil
import pyperf
import render_results

README = Path(__file__).parents[3] / "README.md"
Fields = tuple[tuple[bytes, bytes], ...]

READ_SIZE = 65_536
KiB, MiB = 1024, 1024 * 1024
BULK = 1 * MiB
PIPELINE_DEPTH = 16
IDLE_PAIRS = 10_000
_ZEROS = bytes(BULK)


def writes(size: int, count: int) -> tuple[bytes, ...]:
    """``count`` writes of ``size`` zero bytes, each its own object."""
    return tuple(_ZEROS[:size] for _ in range(count))


def head(start_line: bytes, fields: Fields) -> bytes:
    lines = (start_line, *(name + b": " + value for name, value in fields))
    return b"\r\n".join(lines) + b"\r\n\r\n"


# TechEmpower Plaintext: wrk sends these fields, and the server answers each
# request with "Hello, World!" plus Server and Date.
PLAINTEXT_REQUEST: Fields = (
    (b"Host", b"tfb-server:8080"),
    (
        b"Accept",
        b"text/plain,text/html;q=0.9,application/xhtml+xml;q=0.9,"
        b"application/xml;q=0.8,*/*;q=0.7",
    ),
    (b"Connection", b"keep-alive"),
)
PLAINTEXT_BODY = b"Hello, World!"
PLAINTEXT_RESPONSE: Fields = (
    (b"Content-Type", b"text/plain"),
    (b"Content-Length", b"%d" % len(PLAINTEXT_BODY)),
    (b"Server", b"example"),
    (b"Date", b"Wed, 29 Oct 2026 12:00:00 GMT"),
)
PIPELINED = head(b"GET /plaintext HTTP/1.1", PLAINTEXT_REQUEST) * PIPELINE_DEPTH

# A browser calling a JSON API, and its server's reply.
API_REQUEST: Fields = (
    (b"Host", b"api.example.test"),
    (
        b"User-Agent",
        b"Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 "
        b"(KHTML, like Gecko) Version/17.5 Safari/605.1.15",
    ),
    (b"Accept", b"application/json, text/plain, */*"),
    (b"Accept-Language", b"en-US,en;q=0.9"),
    (b"Accept-Encoding", b"gzip, deflate, br"),
    (b"Referer", b"https://app.example.test/dashboard"),
    (b"Origin", b"https://app.example.test"),
    (b"Cookie", b"session=4f1c2b7e9a0d4c3b8e6f5a1d2c3b4a59; theme=dark"),
    (b"Sec-Fetch-Mode", b"cors"),
    (b"Connection", b"keep-alive"),
)
JSON_BODY = (
    b'{"items":['
    + b",".join(b'{"id":%d,"name":"item-%d"}' % (index, index) for index in range(20))
    + b"]}"
)
API_RESPONSE: Fields = (
    (b"Content-Type", b"application/json"),
    (b"Content-Length", b"%d" % len(JSON_BODY)),
    (b"Date", b"Wed, 29 Oct 2026 12:00:00 GMT"),
    (b"Server", b"example"),
    (b"Cache-Control", b"no-store"),
    (b"Vary", b"Origin, Accept-Encoding"),
    (b"Access-Control-Allow-Origin", b"https://app.example.test"),
)


@dataclass(frozen=True)
class Workload:
    """One request and its response, each body given as the writes that send it."""

    method: bytes = b"GET"
    target: bytes = b"/plaintext"
    request: Fields = PLAINTEXT_REQUEST
    upload: tuple[bytes, ...] = ()
    response: Fields = PLAINTEXT_RESPONSE
    download: tuple[bytes, ...] = (PLAINTEXT_BODY,)
    close: bool = False

    @classmethod
    def transfer(cls, parts: tuple[bytes, ...], *, up: bool, chunked: bool = False):
        size = sum(map(len, parts))
        framing = (
            (b"Transfer-Encoding", b"chunked")
            if chunked
            else (b"Content-Length", b"%d" % size)
        )
        if up:
            return cls(
                method=b"POST",
                target=b"/upload",
                request=(*PLAINTEXT_REQUEST, framing),
                upload=parts,
                response=((b"Content-Length", b"0"),),
                download=(),
            )
        return cls(response=(framing,), download=parts)


PLAINTEXT = Workload()


def reads(pending: Iterable[bytes]) -> Iterator[bytes]:
    """Group writes into reads of at most READ_SIZE, as a socket returns them."""
    batch: list[bytes] = []
    size = 0
    for write in pending:
        if batch and size + len(write) > READ_SIZE:
            yield batch[0] if len(batch) == 1 else b"".join(batch)
            batch, size = [], 0
        if len(write) > READ_SIZE:
            for offset in range(0, len(write), READ_SIZE):
                yield write[offset : offset + READ_SIZE]
            continue
        batch.append(write)
        size += len(write)
    if batch:
        yield batch[0] if len(batch) == 1 else b"".join(batch)


# ---- one client and one server of one library, joined in memory


class Pair:
    """A connected client and server; subclasses speak one library."""

    def __init__(self, workload: Workload) -> None:
        self.workload = workload
        self.to_server: list[bytes] = []
        self.to_client: list[bytes] = []
        self.wire = 0
        self.finished = 0
        self.received = [0, 0, 0, 0]  # requests, their body bytes, responses, theirs

    def exchange(self) -> None:
        """Send one request and move bytes both ways until its response ends."""
        self.send(self.to_server, self.client, self.workload.upload, request=True)
        while self.to_server or self.to_client:
            self.deliver(at_server=True)
            self.deliver(at_server=False)

    def pipeline(self) -> None:
        """Write PIPELINE_DEPTH requests at once; the server answers each."""
        self.to_server.append(PIPELINED)
        self.deliver(at_server=True)
        self.wire += sum(map(len, self.to_client))
        self.to_client.clear()

    def deliver(self, *, at_server: bool) -> None:
        pending = self.to_server if at_server else self.to_client
        if not pending:
            return
        destination = self.server if at_server else self.client
        self.wire += sum(map(len, pending))
        for read in reads(pending):
            destination.receive_data(read)
            self.drain(destination, at_server)
        pending.clear()

    def ended(self, at_server: bool) -> None:
        """A message ended: the server answers a request, the client is done."""
        workload = self.workload
        if at_server:
            self.send(self.to_client, self.server, workload.download, request=False)
        else:
            self.finished += 1

    def send(self, out: list[bytes], connection, body, *, request: bool) -> None:
        raise NotImplementedError

    def drain(self, connection, at_server: bool) -> None:
        raise NotImplementedError


class H11rPair(Pair):
    def __init__(self, workload: Workload) -> None:
        self.client = h11r.Connection(h11r.Role.CLIENT)
        self.server = h11r.Connection(h11r.Role.SERVER)
        super().__init__(workload)

    def send(self, out, connection, body, *, request: bool) -> None:
        workload = self.workload
        if request:
            out.append(
                connection.send_request(
                    workload.method, workload.target, workload.request
                )
            )
        else:
            out.append(connection.send_response(200, workload.response, reason=b"OK"))
        for part in body:
            out.extend(connection.send_data_parts(part))
        out.append(connection.end_of_message())

    def drain(self, connection, at_server: bool) -> None:
        received = self.received
        while True:
            event = connection.next_event()
            if event is h11r.NEED_DATA or event is h11r.NEED_RESPONSE:
                return
            if isinstance(event, h11r.Data):
                received[1 if at_server else 3] += len(event.data)
            elif isinstance(event, (h11r.Request, h11r.Response)):
                received[0 if at_server else 2] += 1
            elif isinstance(event, h11r.EndOfMessage):
                self.ended(at_server)


class H11Pair(Pair):
    def __init__(self, workload: Workload) -> None:
        self.client = h11.Connection(h11.CLIENT)
        self.server = h11.Connection(h11.SERVER)
        super().__init__(workload)

    def ended(self, at_server: bool) -> None:
        super().ended(at_server)
        # h11 needs this call to start each cycle; h11r starts it by itself.
        if not self.workload.close:
            (self.server if at_server else self.client).start_next_cycle()

    def send(self, out, connection, body, *, request: bool) -> None:
        workload = self.workload
        if request:
            message = h11.Request(
                method=workload.method, target=workload.target, headers=workload.request
            )
        else:
            message = h11.Response(
                status_code=200, headers=workload.response, reason=b"OK"
            )
        out.append(connection.send(message))
        for part in body:
            out.extend(connection.send_with_data_passthrough(h11.Data(data=part)))
        out.append(connection.send(h11.EndOfMessage()))

    def drain(self, connection, at_server: bool) -> None:
        received = self.received
        while True:
            event = connection.next_event()
            if event is h11.NEED_DATA or event is h11.PAUSED:
                return
            if isinstance(event, h11.Data):
                received[1 if at_server else 3] += len(event.data)
            elif isinstance(event, (h11.Request, h11.Response)):
                received[0 if at_server else 2] += 1
            elif isinstance(event, h11.EndOfMessage):
                self.ended(at_server)


STACKS: dict[str, type[Pair]] = {"h11r": H11rPair, "h11": H11Pair}


# ---- what each scenario runs


def time_requests(loops: int, pair: Pair) -> float:
    start = perf_counter()
    for _ in range(loops):
        pair.exchange()
    return perf_counter() - start


def time_new_connections(loops: int, kind: type[Pair], workload: Workload) -> float:
    start = perf_counter()
    for _ in range(loops):
        kind(workload).exchange()
    return perf_counter() - start


def time_pipelined(loops: int, pair: Pair) -> float:
    start = perf_counter()
    for _ in range(loops):
        pair.pipeline()
    return perf_counter() - start


@dataclass(frozen=True)
class Scenario:
    """A timed workload and how its mean time per loop becomes a metric."""

    name: str
    metric: str
    rate: float  # the metric is rate / mean seconds per loop
    workload: Workload = PLAINTEXT
    mode: str = "reuse"  # "reuse", "new connection" or "pipelined"
    latency: bool = False

    def timer(self, kind: type[Pair]) -> tuple[Callable[..., float], tuple]:
        if self.mode == "new connection":
            return time_new_connections, (kind, self.workload)
        if self.mode == "pipelined":
            return time_pipelined, (kind(self.workload),)
        return time_requests, (kind(self.workload),)


def transfer(name: str, parts: tuple[bytes, ...], **options) -> Scenario:
    size = sum(map(len, parts))
    return Scenario(name, "Gbit/s", size * 8 / 1e9, Workload.transfer(parts, **options))


SCENARIOS = (
    Scenario("requests, 1 in flight", "requests/s", 1, latency=True),
    Scenario(
        "requests, 1 in flight, browser headers",
        "requests/s",
        1,
        Workload(
            target=b"/api/v1/items?page=2",
            request=API_REQUEST,
            response=API_RESPONSE,
            download=(JSON_BODY,),
        ),
        latency=True,
    ),
    Scenario(
        f"requests, {PIPELINE_DEPTH} pipelined",
        "requests/s",
        PIPELINE_DEPTH,
        mode="pipelined",
    ),
    Scenario(
        "requests, new connection each",
        "requests/s",
        1,
        Workload(
            request=(*PLAINTEXT_REQUEST[:2], (b"Connection", b"close")), close=True
        ),
        mode="new connection",
    ),
    transfer("download, 1 MiB in 64 KiB writes", writes(64 * KiB, 16), up=False),
    transfer("upload, 1 MiB in 64 KiB writes", writes(64 * KiB, 16), up=True),
    transfer(
        "upload, chunked, 100 writes of 10 KiB",
        writes(10 * KiB, 100),
        up=True,
        chunked=True,
    ),
)


def run(pair: Pair, scenario: Scenario, count: int) -> None:
    step = pair.pipeline if scenario.mode == "pipelined" else pair.exchange
    for _ in range(count):
        step()


def check_workloads() -> None:
    """Verify both libraries deliver the same messages and write the same bytes."""
    for scenario in SCENARIOS:
        workload = scenario.workload
        count = 1 if scenario.mode == "new connection" else 2
        upload, download = (
            sum(map(len, workload.upload)),
            sum(map(len, workload.download)),
        )
        if scenario.mode == "pipelined":
            expected = [count * PIPELINE_DEPTH, 0, 0, 0]
        else:
            expected = [count, count * upload, count, count * download]
        wire = set()
        for name, kind in STACKS.items():
            pair = kind(workload)
            run(pair, scenario, count)
            assert pair.received == expected, (scenario.name, name, pair.received)
            wire.add(pair.wire)
        assert len(wire) == 1, (scenario.name, wire)


# ---- the measurements that are not pyperf timings


def latency(kind: type[Pair], scenario: Scenario, count: int) -> dict[str, float]:
    """P50 and P99 of one request in flight, the median of five runs."""
    runs = []
    for _ in range(5):
        pair = kind(scenario.workload)
        run(pair, scenario, count // 10)  # warm-up
        latencies = []
        for _ in range(count):
            start = perf_counter()
            pair.exchange()
            latencies.append(perf_counter() - start)
        quantiles = statistics.quantiles(latencies, n=100)
        runs.append({"P50 µs": quantiles[49] * 1e6, "P99 µs": quantiles[98] * 1e6})
    return {
        metric: statistics.median(run[metric] for run in runs) for metric in runs[0]
    }


def idle_memory(stack: str) -> None:
    """Print the KiB of resident memory one idle connection adds, in this process."""
    kind = STACKS[stack]
    process = psutil.Process()
    kind(PLAINTEXT).exchange()
    gc.collect()
    before = process.memory_info().rss
    held = []
    for _ in range(IDLE_PAIRS):
        pair = kind(PLAINTEXT)
        pair.exchange()
        held += (pair.client, pair.server)
    del pair
    gc.collect()
    print((process.memory_info().rss - before) / len(held) / 1024)


def memory(stack: str) -> dict[str, float]:
    """The median of three fresh processes, so no earlier scenario's heap counts."""
    command = [sys.executable, __file__, "--idle-memory", stack]
    runs = [
        float(
            subprocess.run(command, capture_output=True, check=True, text=True).stdout
        )
        for _ in range(3)
    ]
    return {"KiB/connection": statistics.median(runs)}


# ---- the run


def versions() -> dict[str, str]:
    return {"h11r": h11r.__version__, "h11": h11.__version__}


def main() -> None:
    def add_cmdline_args(command: list[str], args) -> None:
        if args.stack:
            command.extend(("--stack", args.stack))
        if args.only:
            command.extend(("--only", args.only))

    runner = pyperf.Runner(add_cmdline_args=add_cmdline_args)
    parser = runner.argparser
    parser.description = __doc__.splitlines()[0]
    parser.add_argument(
        "--readme", action="store_true", help="write the tables into README.md"
    )
    parser.add_argument(
        "--quick", action="store_true", help="3 processes and 10 ms values"
    )
    parser.add_argument("--stack", choices=tuple(STACKS), help="measure one only")
    parser.add_argument("--only", default="", help="scenarios whose name has this")
    args = runner.parse_args()
    # Any other option makes a partial run or changes pyperf's timing.
    if args.readme and sys.argv[1:] != ["--readme"]:
        sys.exit("--readme publishes a full run with pyperf's default timing only")
    if args.quick:
        args.processes, args.values, args.min_time = 3, 2, 0.01

    stacks = {name: kind for name, kind in STACKS.items() if args.stack in (None, name)}
    chosen = [scenario for scenario in SCENARIOS if args.only in scenario.name]
    if not args.worker:
        check_workloads()
        env = environment.collect(versions())
    means: dict[tuple[str, str], float] = {}
    for scenario in chosen:
        for stack, kind in stacks.items():
            function, function_args = scenario.timer(kind)
            benchmark = runner.bench_time_func(
                f"{scenario.name} / {stack}", function, *function_args
            )
            if benchmark is not None and not args.worker:
                means[scenario.name, stack] = benchmark.mean()
    if args.worker:
        return

    rows = []
    count = 1000 if args.quick else 10_000
    for scenario in chosen:
        values = {
            stack: scenario.rate / means[scenario.name, stack] for stack in stacks
        }
        rows.append({"scenario": scenario.name, "metric": scenario.metric, **values})
        if scenario.latency:
            results = {
                stack: latency(kind, scenario, count) for stack, kind in stacks.items()
            }
            rows.extend(
                {
                    "scenario": scenario.name,
                    "metric": metric,
                    **{stack: results[stack][metric] for stack in stacks},
                }
                for metric in next(iter(results.values()))
            )
    if args.only in "idle connections":
        results = {stack: memory(stack) for stack in stacks}
        rows.append(
            {
                "scenario": "idle connections",
                "metric": "KiB/connection",
                **{stack: results[stack]["KiB/connection"] for stack in stacks},
            }
        )
    section = render_results.render({"environment": env, "results": rows})
    print(section, end="")
    if args.readme:
        readme = README.read_text(encoding="utf-8")
        README.write_text(
            render_results.replace_marked(readme, section), encoding="utf-8"
        )


if __name__ == "__main__":
    if sys.argv[1:2] == ["--idle-memory"]:
        idle_memory(sys.argv[2])
    else:
        main()
