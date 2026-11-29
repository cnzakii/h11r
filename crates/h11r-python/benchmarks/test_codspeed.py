"""Track the h11r side of the h11 comparison scenarios with CodSpeed."""

import pytest
from compare import PIPELINE_DEPTH, SCENARIOS, H11rPair, run


@pytest.mark.parametrize(
    "scenario", SCENARIOS, ids=[scenario.name for scenario in SCENARIOS]
)
def test_scenario(benchmark, scenario):
    if scenario.mode == "new connection":

        def connect() -> int:
            pair = H11rPair(scenario.workload)
            pair.exchange()
            return pair.finished

        assert benchmark(connect) == 1
        return
    pair = H11rPair(scenario.workload)
    run(pair, scenario, 1)

    benchmark(run, pair, scenario, 1)

    if scenario.mode == "pipelined":
        assert pair.received[0] % PIPELINE_DEPTH == 0
    else:
        assert pair.finished == pair.received[0] == pair.received[2]
