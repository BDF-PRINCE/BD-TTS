"""Application pages: Generator, Captions, Production Queue and Benchmarks."""

from .benchmarks import BenchmarksPage
from .captions import CaptionsPage
from .generator import GeneratorPage
from .queue import ProductionQueuePage

__all__ = ["GeneratorPage", "CaptionsPage", "ProductionQueuePage", "BenchmarksPage"]
