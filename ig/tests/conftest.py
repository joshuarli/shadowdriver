import sys
from pathlib import Path

import pytest
import uvloop

sys.path.insert(0, str(Path(__file__).parents[1]))


@pytest.fixture(scope="session")
def event_loop_policy():
    return uvloop.EventLoopPolicy()
