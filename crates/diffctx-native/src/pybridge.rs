use std::path::Path;
use std::sync::Arc;

use pyo3::create_exception;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use crate::delivery::{Delivery, Mode, Note, Request};
use crate::pipeline;
use diffctx_answer::render::DiffContextOutput;
use diffctx_answer::run_provenance::state::ScoredState;
use diffctx_config::config::limits::{
    DEFAULT_PIPELINE_TIMEOUT_SECONDS, DEFAULT_PPR_ALPHA, DEFAULT_SCORING,
    DEFAULT_STOPPING_THRESHOLD,
};
use diffctx_config::mode::ScoringMode;
use diffctx_snapshot::snapshot::SnapshotError as RustGitError;

#[pyclass(unsendable)]
pub struct PyScoredState {
    inner: Arc<ScoredState>,
}

create_exception!(_diffctx, GitError, pyo3::exceptions::PyException);
create_exception!(_diffctx, GitUsageError, GitError);

// Raised when the per-run compute deadline expires. It subclasses the builtin
// `TimeoutError`, so `except TimeoutError` catches it without importing
// anything from this module.
create_exception!(
    _diffctx,
    ComputeTimeoutError,
    pyo3::exceptions::PyTimeoutError
);

/// Runs a compute phase off the GIL.
///
/// The compute deadline is cooperative (`resource::RunContext`): an expired
/// run returns a partial artifact whose `coverage` block names the limit,
/// so nothing here maps a panic to an error any more. `ComputeTimeoutError`
/// stays exported for callers that still name it; the engine no longer
/// raises it — a git subprocess that overruns is a `GitError`.
fn detach_guarded<T: Send>(
    py: Python<'_>,
    work: impl FnOnce() -> anyhow::Result<T> + Send,
) -> PyResult<T> {
    py.detach(work).map_err(map_pipeline_err)
}

/// A withdrawable request: `scope(fn)` runs `fn` so that every pipeline it
/// starts on this thread stops at its next poll, and every git child it is
/// waiting on is killed, once `cancel()` is called from any thread. The MCP
/// server cancels on its own deadline and on the client's cancellation, so a
/// worker it abandons does not run on to completion.
#[pyclass(name = "CancelToken", frozen)]
struct PyCancelToken {
    flag: Arc<std::sync::atomic::AtomicBool>,
}

#[pymethods]
impl PyCancelToken {
    #[new]
    fn new() -> Self {
        Self {
            flag: Arc::default(),
        }
    }

    fn cancel(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[getter]
    fn cancelled(&self) -> bool {
        self.flag.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn scope<'py>(&self, work: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        diffctx_snapshot::resource::with_cancel(self.flag.clone(), || work.call0())
    }
}

/// The request every door builds the same way: the Python spelling of an
/// unspecified range is the empty string, and means the working tree.
fn request_for(
    root_dir: &str,
    mode: Mode,
    diff_range: &str,
    scoring_mode: &str,
) -> PyResult<Request> {
    let mut request = Request::new(Path::new(root_dir).to_path_buf(), mode);
    request.scoring =
        ScoringMode::from_str(scoring_mode).map_err(pyo3::exceptions::PyValueError::new_err)?;
    request.range = (!diff_range.is_empty()).then(|| diff_range.to_string());
    Ok(request)
}

fn deliver_detached(py: Python<'_>, request: Request) -> PyResult<Delivery> {
    detach_guarded(py, move || crate::delivery::deliver(&request))
}

fn note_pair(note: Note) -> (&'static str, String) {
    match note {
        Note::Warning(text) => ("warning", text),
        Note::Detail(text) => ("detail", text),
        Note::Figure(text) => ("figure", text),
    }
}

/// What a door delivers (`crate::delivery`): the text, the notes for stderr as
/// `(kind, text)` pairs, the exit status, how many fragments or items the text
/// lists, and the telemetry that rides beside the artifact. The Python CLI and
/// the MCP server print and exit on what this returns and decide none of it.
#[pyfunction]
#[pyo3(signature = (
    root_dir,
    mode,
    diff_range = "",
    symbol = None,
    paths = Vec::new(),
    budget = None,
    ceiling = None,
    envelope = "",
    format = "md",
    unfold = false,
    alpha = DEFAULT_PPR_ALPHA,
    tau = None,
    scoring_mode = DEFAULT_SCORING,
    timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS,
    no_content = false,
    full = false,
    with_raw_diff = false,
    overflow = false,
))]
#[expect(clippy::too_many_arguments, clippy::type_complexity)]
fn deliver<'py>(
    py: Python<'py>,
    root_dir: &str,
    mode: &str,
    diff_range: &str,
    symbol: Option<String>,
    paths: Vec<String>,
    budget: Option<i64>,
    ceiling: Option<u32>,
    envelope: &str,
    format: &str,
    unfold: bool,
    alpha: f64,
    tau: Option<f64>,
    scoring_mode: &str,
    timeout: u64,
    no_content: bool,
    full: bool,
    with_raw_diff: bool,
    overflow: bool,
) -> PyResult<(
    String,
    Vec<(&'static str, String)>,
    i32,
    usize,
    Option<Bound<'py, PyAny>>,
)> {
    let mode = Mode::named(mode).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "unknown mode {mode:?}: pack, locate or impact"
        ))
    })?;
    let mut request = request_for(root_dir, mode, diff_range, scoring_mode)?;
    request.format = crate::artifact::Format::named(format).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "unknown format {format:?}: yaml, json, md or txt"
        ))
    })?;
    request.symbol = symbol;
    request.paths = paths;
    request.budget = budget;
    request.ceiling = ceiling;
    request.envelope = envelope.to_string();
    request.unfold = unfold;
    request.alpha = alpha;
    request.tau = tau;
    request.timeout = timeout;
    request.no_content = no_content;
    request.full = full;
    request.with_raw_diff = with_raw_diff;
    request.overflow = overflow;
    let delivery = deliver_detached(py, request)?;
    let latency = delivery
        .latency
        .as_ref()
        .map(|value| json_to_py(py, value))
        .transpose()?;
    Ok((
        delivery.text,
        delivery.notes.into_iter().map(note_pair).collect(),
        delivery.exit,
        delivery.listed,
        latency,
    ))
}

/// `--mode locate` (#126): same pipeline and selection as pack mode, rendered
/// as the compact `diffctx.locate.v2` JSON string (ranked items + provenance
/// reasons, no source bodies), the overflow list only when asked for.
#[pyfunction]
#[pyo3(signature = (
    root_dir,
    diff_range,
    budget_tokens = None,
    alpha = DEFAULT_PPR_ALPHA,
    tau = None,
    scoring_mode = DEFAULT_SCORING,
    timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS,
    paths = Vec::new(),
    include_overflow = false,
))]
#[expect(clippy::too_many_arguments)]
fn build_locate(
    py: Python<'_>,
    root_dir: &str,
    diff_range: &str,
    budget_tokens: Option<u32>,
    alpha: f64,
    tau: Option<f64>,
    scoring_mode: &str,
    timeout: u64,
    paths: Vec<String>,
    include_overflow: bool,
) -> PyResult<String> {
    let mut request = request_for(root_dir, Mode::Locate, diff_range, scoring_mode)?;
    request.budget = budget_tokens.map(i64::from);
    request.alpha = alpha;
    request.tau = tau;
    request.timeout = timeout;
    request.paths = paths;
    request.overflow = include_overflow;
    Ok(deliver_detached(py, request)?.text)
}

/// `--mode impact` (#310): callers outside the diff, their tests and the
/// range's cross-commit overlap, as `diffctx.impact.v2` JSON or as the
/// markdown the hook injects — one renderer for every surface.
#[pyfunction]
#[pyo3(signature = (
    root_dir,
    diff_range,
    alpha = DEFAULT_PPR_ALPHA,
    scoring_mode = DEFAULT_SCORING,
    timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS,
    paths = Vec::new(),
    markdown = false,
    symbol = None,
    budget = None,
    unfold = false,
))]
#[expect(clippy::too_many_arguments)]
fn build_impact(
    py: Python<'_>,
    root_dir: &str,
    diff_range: &str,
    alpha: f64,
    scoring_mode: &str,
    timeout: u64,
    paths: Vec<String>,
    markdown: bool,
    symbol: Option<String>,
    budget: Option<i64>,
    unfold: bool,
) -> PyResult<String> {
    let mut request = request_for(root_dir, Mode::Impact, diff_range, scoring_mode)?;
    request.format = if markdown {
        crate::artifact::Format::Md
    } else {
        crate::artifact::Format::Json
    };
    request.alpha = alpha;
    request.timeout = timeout;
    request.paths = paths;
    request.symbol = symbol;
    request.budget = budget;
    request.unfold = unfold;
    Ok(deliver_detached(py, request)?.text)
}

/// `diffctx hook <event>` for installs that reach diffctx through the PyPI
/// package (the Claude plugin runs it pinned under uvx): the JSON answer, or
/// `None` for silence. A panic is silence too — the hook contract is that a
/// failure never blocks the agent's tool call.
#[pyfunction]
#[pyo3(signature = (event, stdin_json, gate = false))]
fn hook_respond(
    py: Python<'_>,
    event: &str,
    stdin_json: String,
    gate: bool,
) -> PyResult<Option<String>> {
    let kind = match event {
        "pretooluse" => crate::hook::Event::PreToolUse,
        "posttooluse" => crate::hook::Event::PostToolUse { failed: false },
        "posttoolusefailure" => crate::hook::Event::PostToolUse { failed: true },
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown hook event {other:?}: pretooluse, posttooluse or posttoolusefailure"
            )));
        }
    };
    Ok(py.detach(move || {
        std::panic::catch_unwind(move || {
            crate::hook::respond_within_deadline(kind, stdin_json, gate)
        })
        .ok()
        .flatten()
    }))
}

fn map_pipeline_err(e: anyhow::Error) -> PyErr {
    if let Some(git_err) = e.downcast_ref::<RustGitError>() {
        let message = git_err.to_string();
        return if git_err.is_usage() {
            GitUsageError::new_err(message)
        } else {
            GitError::new_err(message)
        };
    }
    if let Some(q) = e.downcast_ref::<crate::pipeline::SymbolQueryError>() {
        return if q.malformed {
            pyo3::exceptions::PyValueError::new_err(q.message.clone())
        } else {
            pyo3::exceptions::PyLookupError::new_err(q.message.clone())
        };
    }
    pyo3::exceptions::PyRuntimeError::new_err(e.to_string())
}

#[pyfunction]
#[pyo3(signature = (
    root_dir,
    diff_range,
    budget_tokens = None,
    alpha = DEFAULT_PPR_ALPHA,
    tau = None,
    no_content = false,
    full = false,
    scoring_mode = DEFAULT_SCORING,
    timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS,
    paths = Vec::new(),
    with_raw_diff = false,
))]
fn build_diff_context<'py>(
    py: Python<'py>,
    root_dir: &str,
    diff_range: &str,
    budget_tokens: Option<u32>,
    alpha: f64,
    tau: Option<f64>,
    no_content: bool,
    full: bool,
    scoring_mode: &str,
    timeout: u64,
    paths: Vec<String>,
    with_raw_diff: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let mode =
        ScoringMode::from_str(scoring_mode).map_err(pyo3::exceptions::PyValueError::new_err)?;
    let path = Path::new(root_dir);
    let range = (!diff_range.is_empty()).then_some(diff_range);

    let start = std::time::Instant::now();
    let mut output = detach_guarded(py, || {
        pipeline::build_diff_context_in(
            path,
            range,
            &paths,
            budget_tokens,
            alpha,
            tau,
            no_content,
            full,
            mode,
            timeout,
        )
    })?;
    let total_ms = start.elapsed().as_secs_f64() * 1000.0;
    if with_raw_diff {
        detach_guarded(py, || {
            crate::delivery::with_raw_diff(&mut output, path, range, &paths, timeout)
        })?;
    }

    diff_context_output_to_dict(py, &output, Some(total_ms))
}

#[pyfunction]
#[pyo3(signature = (
    root_dir,
    diff_range,
    alpha = DEFAULT_PPR_ALPHA,
    scoring_mode = DEFAULT_SCORING,
    timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS,
))]
fn compute_scored_state(
    py: Python<'_>,
    root_dir: &str,
    diff_range: &str,
    alpha: f64,
    scoring_mode: &str,
    timeout: u64,
) -> PyResult<PyScoredState> {
    let mode =
        ScoringMode::from_str(scoring_mode).map_err(pyo3::exceptions::PyValueError::new_err)?;
    let path = Path::new(root_dir);
    let range = (!diff_range.is_empty()).then_some(diff_range);
    let state = detach_guarded(py, || {
        pipeline::compute_scored_state(path, range, &[], alpha, mode, timeout)
    })?;
    Ok(PyScoredState {
        inner: Arc::new(state),
    })
}

#[pyfunction]
#[pyo3(signature = (
    state,
    budget_tokens = None,
    tau = None,
    no_content = false,
))]
fn select_with_params<'py>(
    py: Python<'py>,
    state: &PyScoredState,
    budget_tokens: Option<u32>,
    tau: Option<f64>,
    no_content: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let inner = state.inner.clone();
    let output = detach_guarded(py, move || {
        if inner.all_fragments.is_empty() {
            // Same deletion/rename honesty as the CLI path: a deletion-only
            // diff still reports its file lists instead of a bare skeleton.
            return Ok(pipeline::empty_output_from_state(&inner));
        }
        Ok(pipeline::select_with_params(
            &inner,
            budget_tokens,
            tau,
            no_content,
        ))
    })?;
    diff_context_output_to_dict(py, &output, None)
}

/// The ONE place a `DiffContextOutput` becomes a Python dict: the artifact
/// serializes through serde, exactly as it does for the CLI's JSON and YAML,
/// and crosses as the value it denotes. The bridge used to repeat every field
/// by hand (#183, #229) — a field added to the struct had to be repeated
/// here, and nothing made the copies agree.
///
/// `latency` is telemetry outside the artifact; it rides beside it, with
/// `fallback_total_ms` (the caller's own wall-clock reading) when the
/// pipeline reported no block at all.
fn diff_context_output_to_dict<'py>(
    py: Python<'py>,
    output: &DiffContextOutput,
    fallback_total_ms: Option<f64>,
) -> PyResult<Bound<'py, PyDict>> {
    let runtime = |e: serde_json::Error| pyo3::exceptions::PyRuntimeError::new_err(e.to_string());
    let mut value = serde_json::to_value(output).map_err(runtime)?;
    let latency = match (&output.latency, fallback_total_ms) {
        (Some(lb), _) => serde_json::to_value(lb).map_err(runtime)?,
        (None, Some(total)) => serde_json::json!({ "total_ms": (total * 10.0).round() / 10.0 }),
        (None, None) => serde_json::json!({}),
    };
    if let serde_json::Value::Object(ref mut map) = value {
        map.insert("latency".to_string(), latency);
    }
    json_to_py(py, &value)?
        .cast_into::<PyDict>()
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
}

/// The document as the Python CLI, the MCP server and the API deliver it:
/// rendered in `format` and fitted by the same `artifact::fit` the binary
/// runs, so every door cuts one way, on the text it returns (#507). The
/// fitted document comes back beside its text.
#[pyfunction]
fn fit_artifact<'py>(
    py: Python<'py>,
    document: &Bound<'py, PyAny>,
    format: &str,
) -> PyResult<(Bound<'py, PyAny>, String)> {
    let format = crate::artifact::Format::named(format).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!(
            "unknown format {format:?}: yaml, json, md or txt"
        ))
    })?;
    let mut doc = py_to_json(document)?;
    // Telemetry rides beside the artifact: the document has no place for it, and
    // the caller reads it back from the fitted dict.
    let latency = doc
        .as_object_mut()
        .and_then(|map| map.shift_remove("latency"));
    let rendered = py
        .detach(|| crate::artifact::fit_value(&mut doc, format))
        .map_err(pyo3::exceptions::PyValueError::new_err)?;
    if let (Some(latency), Some(map)) = (latency, doc.as_object_mut()) {
        map.insert("latency".to_string(), latency);
    }
    Ok((json_to_py(py, &doc)?, rendered))
}

/// The Python value a document dict holds, as the serde value it denotes:
/// the inverse of `json_to_py`, key order kept.
fn py_to_json(value: &Bound<'_, PyAny>) -> PyResult<serde_json::Value> {
    use pyo3::types::{PyBool, PyFloat, PyInt, PyString, PyTuple};
    use serde_json::Value;
    if value.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(b) = value.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if value.is_instance_of::<PyInt>() {
        return Ok(match value.extract::<i64>() {
            Ok(i) => i.into(),
            Err(_) => value.extract::<u64>()?.into(),
        });
    }
    if let Ok(f) = value.cast::<PyFloat>() {
        return Ok(serde_json::Number::from_f64(f.value()).map_or(Value::Null, Value::Number));
    }
    if value.is_instance_of::<PyString>() {
        return Ok(Value::String(value.extract()?));
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let mut map = serde_json::Map::new();
        for (k, v) in dict.iter() {
            map.insert(k.str()?.extract()?, py_to_json(&v)?);
        }
        return Ok(Value::Object(map));
    }
    if value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>() {
        return value
            .try_iter()?
            .map(|item| py_to_json(&item?))
            .collect::<PyResult<Vec<_>>>()
            .map(Value::Array);
    }
    Err(pyo3::exceptions::PyTypeError::new_err(format!(
        "a document holds no {}",
        value.get_type().name()?
    )))
}

/// A serde value as the Python object it denotes. The bridge used to spell
/// every field of every struct by hand (`set_item` per key), which is how a
/// field added on one side went missing on the other (#183, #229); anything
/// that is already `Serialize` crosses through this instead.
fn json_to_py<'py>(py: Python<'py>, value: &serde_json::Value) -> PyResult<Bound<'py, PyAny>> {
    use pyo3::IntoPyObjectExt;
    Ok(match value {
        serde_json::Value::Null => py.None().into_bound(py),
        serde_json::Value::Bool(b) => b.into_bound_py_any(py)?,
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into_bound_py_any(py)?
            } else if let Some(u) = n.as_u64() {
                u.into_bound_py_any(py)?
            } else {
                n.as_f64().unwrap_or(f64::NAN).into_bound_py_any(py)?
            }
        }
        serde_json::Value::String(s) => s.into_bound_py_any(py)?,
        serde_json::Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_to_py(py, item)?)?;
            }
            list.into_any()
        }
        serde_json::Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k, json_to_py(py, v)?)?;
            }
            dict.into_any()
        }
    })
}

/// The disclosable patch, and what the sanitizer replaced in it: a secret on
/// a removed line exists nowhere else in the artifact, so the caller merges
/// this count into the document's own `redactions`.
#[pyfunction]
#[pyo3(signature = (root_dir, diff_range, timeout = DEFAULT_PIPELINE_TIMEOUT_SECONDS, paths = Vec::new()))]
fn get_raw_diff_text(
    py: Python<'_>,
    root_dir: &str,
    diff_range: &str,
    timeout: u64,
    paths: Vec<String>,
) -> PyResult<(String, usize, Vec<&'static str>)> {
    let range = (!diff_range.is_empty()).then_some(diff_range);
    let (text, r) = detach_guarded(py, || {
        pipeline::raw_diff_text(Path::new(root_dir), range, &paths, timeout)
    })?;
    Ok((text, r.count, r.categories))
}

#[pyfunction]
fn get_language_for_file(path: &str) -> Option<String> {
    diffctx_base::languages::get_language_for_file(path).map(|s| s.to_string())
}

/// The engine's secret-path policy, for tree mode and the MCP tools (#227).
#[pyfunction]
fn is_secret_path(path: &str) -> bool {
    diffctx_snapshot::source::is_secret_path(Path::new(path))
}

/// Which of `rel_paths` the engine withholds — secret by name or ignored as
/// git resolves it — so the MCP fetch refuses exactly what selection refuses
/// (#228). Off the GIL: it spawns `git check-ignore`.
#[pyfunction]
fn withheld_paths(py: Python<'_>, root_dir: &str, rel_paths: Vec<String>) -> Vec<String> {
    let root = Path::new(root_dir).to_path_buf();
    py.detach(move || crate::pipeline::withheld_paths(&root, &rel_paths))
}

/// The artifact sanitizer for the surfaces Python reads itself (tree mode,
/// the MCP fetch and glob tools): the clean text, how many credential
/// shapes were replaced, and which.
#[pyfunction]
fn sanitize_text(text: &str) -> (String, usize, Vec<&'static str>) {
    let (clean, r) = diffctx_base::sanitize::sanitize(text);
    (clean, r.count, r.categories)
}

#[pyfunction]
fn count_tokens(py: Python<'_>, text: &str) -> PyResult<u32> {
    let owned = text.to_string();
    py.detach(move || diffctx_base::tokenizer::try_count_tokens(&owned))
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
}

// -- Project graph + analytics + export (Python-facing wrappers) -------------

use rustc_hash::{FxHashMap as RsFxHashMap, FxHashSet as RsFxHashSet};

use crate::analytics;
use crate::graph_export;
use crate::project_graph;
use diffctx_base::types::EdgeCategory;

#[pyclass]
pub struct PyProjectGraph {
    inner: project_graph::ProjectGraph,
    fragment_map: RsFxHashMap<diffctx_base::types::FragmentId, diffctx_base::types::Fragment>,
}

impl PyProjectGraph {
    fn view(&self) -> graph_export::ProjectGraphView<'_> {
        graph_export::ProjectGraphView {
            graph: &self.inner.graph,
            fragments: &self.fragment_map,
            root_dir: Some(self.inner.root_dir.as_path()),
        }
    }
}

#[pymethods]
impl PyProjectGraph {
    #[getter]
    fn fragment_count(&self) -> usize {
        self.inner.fragments.len()
    }

    #[getter]
    fn node_count(&self) -> usize {
        self.inner.graph.node_count()
    }

    #[getter]
    fn edge_count(&self) -> usize {
        self.inner.graph.edge_count()
    }

    #[getter]
    fn root_dir(&self) -> String {
        self.inner.root_dir.to_string_lossy().into_owned()
    }

    fn __repr__(&self) -> String {
        format!(
            "ProjectGraph(fragments={}, nodes={}, edges={})",
            self.inner.fragments.len(),
            self.inner.graph.node_count(),
            self.inner.graph.edge_count(),
        )
    }
}

#[pyclass]
pub struct PyQuotientGraph {
    inner: analytics::QuotientGraph,
}

#[pymethods]
impl PyQuotientGraph {
    #[getter]
    fn node_count(&self) -> usize {
        self.inner.nodes.len()
    }

    #[getter]
    fn edge_count(&self) -> usize {
        self.inner.edges.len()
    }
}

#[pyclass(skip_from_py_object)]
#[derive(Clone)]
pub struct PyModuleMetrics {
    #[pyo3(get)]
    pub name: String,
    #[pyo3(get)]
    pub cohesion: f64,
    #[pyo3(get)]
    pub coupling: f64,
    #[pyo3(get)]
    pub instability: f64,
    #[pyo3(get)]
    pub fan_in: u32,
    #[pyo3(get)]
    pub fan_out: u32,
}

fn parse_edge_categories(
    types: Option<Vec<String>>,
) -> PyResult<Option<RsFxHashSet<EdgeCategory>>> {
    let Some(v) = types else { return Ok(None) };
    let mut out = RsFxHashSet::default();
    for s in &v {
        let cat = EdgeCategory::try_from_str(s).ok_or_else(|| {
            pyo3::exceptions::PyValueError::new_err(format!("unknown edge category: {s:?}"))
        })?;
        out.insert(cat);
    }
    Ok(Some(out))
}

fn parse_quotient_level(level: &str) -> PyResult<analytics::QuotientLevel> {
    analytics::QuotientLevel::try_from_str(level).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!("unknown quotient level: {level:?}"))
    })
}

#[pyfunction]
#[pyo3(signature = (root_dir))]
fn build_project_graph(py: Python<'_>, root_dir: &str) -> PyResult<PyProjectGraph> {
    let root = std::path::Path::new(root_dir).to_path_buf();
    // Walks the repository and parses every file with tree-sitter. Held under
    // the GIL this was the heaviest single-threaded stall the extension could
    // impose on its host, and it made harness wall-clock unusable as a
    // product number (#245).
    let pg = py
        .detach(move || project_graph::build_project_graph(&root))
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
    let fragment_map: RsFxHashMap<_, _> = pg
        .fragments
        .iter()
        .map(|f| (f.id.clone(), f.clone()))
        .collect();
    Ok(PyProjectGraph {
        inner: pg,
        fragment_map,
    })
}

#[pyfunction]
#[pyo3(signature = (pg, top=10, edge_types=None))]
fn hotspots<'py>(
    py: Python<'py>,
    pg: &PyProjectGraph,
    top: usize,
    edge_types: Option<Vec<String>>,
) -> PyResult<Vec<(String, f64, Bound<'py, PyDict>)>> {
    let cats = parse_edge_categories(edge_types)?;
    let root = pg.inner.root_dir.to_str();
    let entries = analytics::hotspots(
        &pg.inner.graph,
        &pg.inner.fragments,
        top,
        root,
        cats.as_ref(),
    );
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let details = PyDict::new(py);
        details.set_item("out_degree", entry.out_degree)?;
        out.push((entry.path.to_string(), entry.score, details));
    }
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (pg, level="directory", edge_types=None))]
fn coupling_metrics(
    pg: &PyProjectGraph,
    level: &str,
    edge_types: Option<Vec<String>>,
) -> PyResult<Vec<PyModuleMetrics>> {
    let level = parse_quotient_level(level)?;
    let cats = parse_edge_categories(edge_types)?;
    let root = pg.inner.root_dir.to_str();
    let out = analytics::coupling_metrics(
        &pg.inner.graph,
        &pg.inner.fragments,
        level,
        root,
        cats.as_ref(),
    )
    .into_iter()
    .map(|m| PyModuleMetrics {
        name: m.name.to_string(),
        cohesion: m.cohesion,
        coupling: m.coupling,
        instability: m.instability,
        fan_in: m.fan_in,
        fan_out: m.fan_out,
    })
    .collect();
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (pg, level="directory"))]
fn quotient_graph(pg: &PyProjectGraph, level: &str) -> PyResult<PyQuotientGraph> {
    let level = parse_quotient_level(level)?;
    let root = pg.inner.root_dir.to_str();
    let qg = analytics::quotient_graph(&pg.inner.graph, &pg.inner.fragments, level, root, None);
    Ok(PyQuotientGraph { inner: qg })
}

#[pyfunction]
#[pyo3(signature = (qg, top_n=50))]
fn to_mermaid(qg: &PyQuotientGraph, top_n: usize) -> String {
    analytics::to_mermaid(&qg.inner, top_n)
}

fn graph_document(pg: &PyProjectGraph, level: &str) -> PyResult<graph_export::GraphDocument> {
    let view = pg.view();
    Ok(match parse_quotient_level(level)? {
        analytics::QuotientLevel::Fragment => graph_export::graph_to_document(&view),
        quotient => {
            let qg = analytics::quotient_graph(
                &pg.inner.graph,
                &pg.inner.fragments,
                quotient,
                pg.inner.root_dir.to_str(),
                None,
            );
            graph_export::quotient_document(&view, &qg, level)
        }
    })
}

#[pyfunction]
#[pyo3(signature = (pg, level="fragment"))]
fn graph_to_json_string(pg: &PyProjectGraph, level: &str) -> PyResult<String> {
    graph_export::document_to_json(&graph_document(pg, level)?)
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))
}

#[pyfunction]
#[pyo3(signature = (pg, level="fragment"))]
fn graph_to_graphml_string(pg: &PyProjectGraph, level: &str) -> PyResult<String> {
    Ok(graph_export::document_to_graphml(&graph_document(
        pg, level,
    )?))
}

#[pyfunction]
#[pyo3(signature = (pg, top_n=10, level="fragment"))]
fn graph_summary<'py>(
    py: Python<'py>,
    pg: &PyProjectGraph,
    top_n: usize,
    level: &str,
) -> PyResult<Bound<'py, PyDict>> {
    let view = pg.view();
    let summary = match parse_quotient_level(level)? {
        analytics::QuotientLevel::Fragment => graph_export::graph_summary(&view, top_n),
        quotient => {
            let qg = analytics::quotient_graph(
                &pg.inner.graph,
                &pg.inner.fragments,
                quotient,
                pg.inner.root_dir.to_str(),
                None,
            );
            graph_export::quotient_summary(&view, &qg, top_n)
        }
    };
    let dict = PyDict::new(py);
    dict.set_item("node_count", summary.node_count)?;
    dict.set_item("edge_count", summary.edge_count)?;
    dict.set_item("file_count", summary.file_count)?;
    dict.set_item("density", summary.density)?;
    let etc = PyDict::new(py);
    for (k, v) in &summary.edge_type_counts {
        etc.set_item(k, *v)?;
    }
    dict.set_item("edge_type_counts", etc)?;
    let top = PyList::empty(py);
    for entry in &summary.top_in_degree {
        let item = PyDict::new(py);
        item.set_item("label", &entry.label)?;
        item.set_item("in_degree", entry.in_degree)?;
        top.append(item)?;
    }
    dict.set_item("top_in_degree", top)?;
    Ok(dict)
}

#[pymodule]
pub fn _diffctx(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(build_diff_context, m)?)?;
    m.add_function(wrap_pyfunction!(fit_artifact, m)?)?;
    m.add_function(wrap_pyfunction!(deliver, m)?)?;
    m.add_function(wrap_pyfunction!(build_locate, m)?)?;
    m.add_function(wrap_pyfunction!(build_impact, m)?)?;
    m.add_function(wrap_pyfunction!(hook_respond, m)?)?;
    m.add_function(wrap_pyfunction!(compute_scored_state, m)?)?;
    m.add_function(wrap_pyfunction!(select_with_params, m)?)?;
    m.add_class::<PyScoredState>()?;
    m.add_class::<PyCancelToken>()?;
    m.add_function(wrap_pyfunction!(get_raw_diff_text, m)?)?;
    m.add_function(wrap_pyfunction!(get_language_for_file, m)?)?;
    m.add_function(wrap_pyfunction!(count_tokens, m)?)?;
    m.add_function(wrap_pyfunction!(is_secret_path, m)?)?;
    m.add_function(wrap_pyfunction!(sanitize_text, m)?)?;
    m.add_function(wrap_pyfunction!(withheld_paths, m)?)?;
    m.add_function(wrap_pyfunction!(build_project_graph, m)?)?;
    m.add_function(wrap_pyfunction!(hotspots, m)?)?;
    m.add_function(wrap_pyfunction!(coupling_metrics, m)?)?;
    m.add_function(wrap_pyfunction!(quotient_graph, m)?)?;
    m.add_function(wrap_pyfunction!(to_mermaid, m)?)?;
    m.add_function(wrap_pyfunction!(graph_to_json_string, m)?)?;
    m.add_function(wrap_pyfunction!(graph_to_graphml_string, m)?)?;
    m.add_function(wrap_pyfunction!(graph_summary, m)?)?;
    m.add_class::<PyProjectGraph>()?;
    m.add_class::<PyQuotientGraph>()?;
    m.add_class::<PyModuleMetrics>()?;
    // The shipped defaults, exported so the Python layers read them instead of
    // restating them. `cli.py` and `mcp/server.py` each carried their own
    // `_DEFAULT_TAU = 0.12` — the layering contract forbids mcp importing cli,
    // and the answer to that was a copy. Reading them from the extension keeps
    // the layering and removes the copy, which is how 0.12/0.08/0.05 drifted
    // apart across the harnesses in the first place.
    m.add("DEFAULT_TAU", DEFAULT_STOPPING_THRESHOLD)?;
    m.add("DEFAULT_ALPHA", DEFAULT_PPR_ALPHA)?;
    m.add(
        "DEFAULT_CORE_BUDGET_FRACTION",
        diffctx_config::config::selection::DEFAULT_CORE_BUDGET_FRACTION,
    )?;
    m.add("DEFAULT_SCORING", DEFAULT_SCORING)?;
    m.add("DEFAULT_TIMEOUT", DEFAULT_PIPELINE_TIMEOUT_SECONDS)?;
    // Same reason as the constants above: the Python CLI enumerated the accepted
    // --scoring values in its own literal and fell out of step the moment a mode
    // was added, so `pit` parsed everywhere except the two CLIs.
    m.add(
        "SCORING_MODES",
        diffctx_config::mode::SCORING_MODE_NAMES.to_vec(),
    )?;
    m.add("BUILD_LABEL", diffctx_answer::run_provenance::BUILD_LABEL)?;
    m.add("GitError", m.py().get_type::<GitError>())?;
    m.add("GitUsageError", m.py().get_type::<GitUsageError>())?;
    m.add(
        "ComputeTimeoutError",
        m.py().get_type::<ComputeTimeoutError>(),
    )?;
    Ok(())
}
