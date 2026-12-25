from collections.abc import Callable
from typing import Any, TypeVar

_T = TypeVar("_T")

class GitError(Exception): ...
class GitUsageError(GitError): ...

# Subclasses TimeoutError so `except TimeoutError` catches an expired compute
# deadline without importing anything from the extension.
class ComputeTimeoutError(TimeoutError): ...

class PyProjectGraph:
    @property
    def fragment_count(self) -> int: ...
    @property
    def node_count(self) -> int: ...
    @property
    def edge_count(self) -> int: ...
    @property
    def root_dir(self) -> str: ...

class PyScoredState: ...

class CancelToken:
    def __init__(self) -> None: ...
    def cancel(self) -> None: ...
    @property
    def cancelled(self) -> bool: ...
    def scope(self, work: Callable[[], _T]) -> _T: ...

class PyQuotientGraph:
    @property
    def node_count(self) -> int: ...
    @property
    def edge_count(self) -> int: ...

class PyModuleMetrics:
    @property
    def name(self) -> str: ...
    @property
    def cohesion(self) -> float: ...
    @property
    def coupling(self) -> float: ...
    @property
    def instability(self) -> float: ...
    @property
    def fan_in(self) -> int: ...
    @property
    def fan_out(self) -> int: ...

def build_diff_context(
    root_dir: str,
    diff_range: str,
    budget_tokens: int | None = ...,
    alpha: float = ...,
    tau: float | None = ...,
    no_content: bool = ...,
    full: bool = ...,
    scoring_mode: str = ...,
    timeout: int = ...,
    paths: list[str] = ...,
    with_raw_diff: bool = ...,
) -> dict[str, Any]: ...
def deliver(
    root_dir: str,
    mode: str,
    diff_range: str = ...,
    symbol: str | None = ...,
    paths: list[str] = ...,
    budget: int | None = ...,
    ceiling: int | None = ...,
    envelope: str = ...,
    format: str = ...,
    unfold: bool = ...,
    alpha: float = ...,
    tau: float | None = ...,
    scoring_mode: str = ...,
    timeout: int = ...,
    no_content: bool = ...,
    full: bool = ...,
    with_raw_diff: bool = ...,
    overflow: bool = ...,
) -> tuple[str, list[tuple[str, str]], int, int, dict[str, Any] | None]: ...
def fit_artifact(document: dict[str, Any], format: str) -> tuple[dict[str, Any], str]: ...
def build_locate(
    root_dir: str,
    diff_range: str,
    budget_tokens: int | None = ...,
    alpha: float = ...,
    tau: float | None = ...,
    scoring_mode: str = ...,
    timeout: int = ...,
    paths: list[str] = ...,
    include_overflow: bool = ...,
) -> str: ...
def build_impact(
    root_dir: str,
    diff_range: str,
    alpha: float = ...,
    scoring_mode: str = ...,
    timeout: int = ...,
    paths: list[str] = ...,
    markdown: bool = ...,
    symbol: str | None = ...,
    budget: int | None = ...,
    unfold: bool = ...,
) -> str: ...
def hook_respond(event: str, stdin_json: str, gate: bool = ...) -> str | None: ...
def compute_scored_state(
    root_dir: str,
    diff_range: str,
    alpha: float = ...,
    scoring_mode: str = ...,
    timeout: int = ...,
) -> PyScoredState: ...
def select_with_params(
    state: PyScoredState,
    budget_tokens: int | None = ...,
    tau: float | None = ...,
    no_content: bool = ...,
) -> dict[str, Any]: ...
def get_raw_diff_text(
    root_dir: str, diff_range: str, timeout: int = ..., paths: list[str] = ...
) -> tuple[str, int, list[str]]: ...
def get_language_for_file(path: str) -> str | None: ...
def count_tokens(text: str) -> int: ...
def is_secret_path(path: str) -> bool: ...
def sanitize_text(text: str) -> tuple[str, int, list[str]]: ...
def withheld_paths(root_dir: str, rel_paths: list[str]) -> list[str]: ...
def build_project_graph(root_dir: str) -> PyProjectGraph: ...
def hotspots(
    pg: PyProjectGraph,
    top: int,
    edge_types: list[str] | None = ...,
) -> list[tuple[str, float, dict[str, Any]]]: ...
def coupling_metrics(
    pg: PyProjectGraph,
    level: str = ...,
    edge_types: list[str] | None = ...,
) -> list[PyModuleMetrics]: ...
def quotient_graph(pg: PyProjectGraph, level: str = ...) -> PyQuotientGraph: ...
def to_mermaid(qg: PyQuotientGraph, top_n: int) -> str: ...
def graph_summary(pg: PyProjectGraph, top_n: int = 10, level: str = "fragment") -> dict[str, Any]: ...
def graph_to_json_string(pg: PyProjectGraph, level: str = "fragment") -> str: ...
def graph_to_graphml_string(pg: PyProjectGraph, level: str = "fragment") -> str: ...

# The shipped defaults. Exported so the CLI, the MCP server and the eval
# harnesses read them instead of each restating the number (#175).
DEFAULT_TAU: float
DEFAULT_ALPHA: float
DEFAULT_CORE_BUDGET_FRACTION: float
DEFAULT_SCORING: str
DEFAULT_TIMEOUT: int
SCORING_MODES: list[str]
BUILD_LABEL: str
