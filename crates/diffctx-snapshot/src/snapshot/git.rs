//! The one way this crate runs git: supervised children with a deadline and a
//! cancellation, a persistent `cat-file --batch`. Ported from the facade's
//! `git.rs`; the thread-local run limits became an explicit [`Exec`] carried by
//! whoever asks, so a reader used from a worker thread keeps its run's limits.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use wait_timeout::ChildExt;

use crate::snapshot::error::{Result, SnapshotError};
use crate::snapshot::grep::Searches;
use crate::snapshot::loss::SideTag;

#[cfg(windows)]
mod job;
mod together;

pub const DEFAULT_TIMEOUT_SECONDS: u64 = 60;
const CATFILE_TERMINATION_SECONDS: u64 = 2;
/// The exit status of every git `fatal:`: a usage error, a missing revision, an
/// unreadable config, no repository. One status for all of them, so it says
/// that git refused, never which question it refused.
pub(super) const FATAL_STATUS: i32 = 128;

thread_local! {
    static GIT_TIMEOUT_SECS: Cell<u64> = const { Cell::new(DEFAULT_TIMEOUT_SECONDS) };
}

/// The per-call ceiling of every git child started from this thread after the
/// call.
///
/// Thread-local, not a global: overlapping runs on worker threads must
/// not shorten each other's git calls (#210). A reader captures the value when
/// it is built.
pub fn set_git_timeout(secs: u64) {
    GIT_TIMEOUT_SECS.with(|c| c.set(secs));
}

thread_local! {
    static AMBIENT: RefCell<RunBudget> = const {
        RefCell::new(RunBudget { deadline: None, cancel: None, read_fault: None })
    };
}

/// Publishes a run's limits to this thread until the guard drops: every git
/// child the engine's questions start here ([`run_git`](crate::snapshot::run_git)
/// and its kin) is bounded by them, as a reader is by the budget it was built with.
pub fn enter_run(budget: RunBudget) -> RunScope {
    enter_run_memoized(budget, None)
}

/// [`enter_run`] with the run's memo of read-only git answers.
pub(crate) fn enter_run_memoized(budget: RunBudget, memo: Option<Arc<GitMemo>>) -> RunScope {
    RunScope(
        AMBIENT.with(|a| a.replace(budget)),
        MEMO.with(|m| m.replace(memo)),
    )
}

/// Restores the limits and the memo of the run that was current before
/// [`enter_run`].
pub struct RunScope(RunBudget, Option<Arc<GitMemo>>);

impl Drop for RunScope {
    fn drop(&mut self) {
        let before = std::mem::take(&mut self.0);
        AMBIENT.with(|a| *a.borrow_mut() = before);
        MEMO.with(|m| *m.borrow_mut() = self.1.take());
    }
}

thread_local! {
    static MEMO: RefCell<Option<Arc<GitMemo>>> = const { RefCell::new(None) };
}

/// Git children this process has started: what a gate on the number of
/// processes a run costs reads before and after.
#[cfg(any(test, feature = "test-support"))]
pub fn git_spawns() -> usize {
    GIT_SPAWNS.load(Ordering::Relaxed)
}

static GIT_SPAWNS: AtomicUsize = AtomicUsize::new(0);

/// The one place a git child starts, so the count above is every one of them.
fn start_git(cmd: &mut Command) -> std::io::Result<Child> {
    GIT_SPAWNS.fetch_add(1, Ordering::Relaxed);
    let child = cmd.spawn()?;
    #[cfg(windows)]
    job::adopt(&child);
    Ok(child)
}

/// What one run's read-only git commands answered, by the command asked: the
/// same question put again in the run is read from here, not from a new child.
/// A run's own value, never shared between runs: a repository may change
/// between them. Only a command that cannot change the repository, and an
/// answer git gave (success, or the 1 of "no"), is kept; a failure, a timeout
/// and a cancellation are asked again.
#[derive(Debug, Default)]
pub(crate) struct GitMemo {
    answers: Mutex<std::collections::HashMap<Asked, Arc<Mutex<Option<Output>>>>>,
    kept_bytes: AtomicUsize,
    derived: Mutex<std::collections::HashMap<Vec<u8>, Arc<Mutex<Option<Derived>>>>>,
    searches: Mutex<std::collections::HashMap<(PathBuf, Option<String>), Arc<Mutex<Searches>>>>,
    batches: Mutex<std::collections::HashMap<PathBuf, Arc<Mutex<CatBatch>>>>,
    /// Combined commands that were refused: their questions run alone.
    refused: Mutex<std::collections::HashSet<Asked>>,
    /// Files a search could not read while git went on with the others.
    unreadable: Mutex<std::collections::BTreeSet<String>>,
}

type Derived = Arc<dyn std::any::Any + Send + Sync>;

/// Larger answers stay unkept (a listing of a repository-sized tree), so the
/// memo never holds more than a run could have held as one read.
const KEPT_ANSWER_BYTES: usize = 8 * 1024 * 1024;
const KEPT_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// The git subcommands that read and never write, whose answer over one run's
/// repository does not change: the run reads one state of it.
const READ_ONLY: [&str; 11] = [
    "rev-parse",
    "rev-list",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "status",
    "diff",
    "diff-tree",
    "diff-files",
    "grep",
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Asked {
    dir: Option<PathBuf>,
    args: Vec<OsString>,
    envs: Vec<(OsString, Option<OsString>)>,
}

impl Asked {
    /// `Some` for a command whose answer may be kept: a read-only subcommand
    /// that takes no standard input, under the environment it names.
    fn of(cmd: &Command) -> Option<Self> {
        let args: Vec<OsString> = cmd.get_args().map(Into::into).collect();
        let mut rest = args.iter();
        let subcommand = loop {
            let arg = rest.next()?;
            match arg.to_str()? {
                "-C" | "-c" => {
                    rest.next()?;
                }
                option if option.starts_with('-') => {}
                name => break name,
            }
        };
        READ_ONLY.contains(&subcommand).then(|| Self {
            dir: cmd.get_current_dir().map(Path::to_path_buf),
            args,
            envs: cmd
                .get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(OsString::from)))
                .collect(),
        })
    }
}

impl GitMemo {
    pub(crate) fn unreadable(&self) -> Vec<String> {
        self.unreadable.lock().unwrap().iter().cloned().collect()
    }

    /// What a computation over this run's repository gave for `key` and the
    /// result's type, the whole of its inputs: a function of git's answers is as constant over
    /// the run as they are. A failure is not kept.
    fn derive<T: Clone + Send + Sync + 'static>(
        &self,
        key: Vec<u8>,
        compute: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let mut typed = std::any::type_name::<T>().as_bytes().to_vec();
        typed.push(0);
        typed.extend(key);
        let cell = Arc::clone(self.derived.lock().unwrap().entry(typed).or_default());
        let mut slot = cell.lock().unwrap();
        if let Some(known) = slot.as_ref().and_then(|v| v.downcast_ref::<T>()) {
            return Ok(known.clone());
        }
        let value = compute()?;
        *slot = Some(Arc::new(value.clone()));
        Ok(value)
    }

    fn answer(&self, asked: Asked, ask: impl FnOnce() -> Result<Output>) -> Result<Output> {
        let cell = Arc::clone(self.answers.lock().unwrap().entry(asked).or_default());
        // A second asker of the same command waits for the first's answer
        // rather than starting its own child.
        let mut slot = cell.lock().unwrap();
        if let Some(known) = slot.as_ref() {
            return Ok(known.clone());
        }
        let output = ask()?;
        if self.keeps(&output) {
            *slot = Some(output.clone());
        }
        Ok(output)
    }

    /// An answer given to a question nobody has asked yet, by a command that
    /// answered several. A question being answered right now keeps its own.
    fn offer(&self, asked: Asked, output: Output) {
        let cell = Arc::clone(self.answers.lock().unwrap().entry(asked).or_default());
        let Ok(mut slot) = cell.try_lock() else {
            return;
        };
        if slot.is_none() && self.keeps(&output) {
            *slot = Some(output);
        }
    }

    fn keeps(&self, output: &Output) -> bool {
        let kept = output.stdout.len() + output.stderr.len();
        let answered = output.status.success() || output.status.code() == Some(1);
        answered
            && kept <= KEPT_ANSWER_BYTES
            && self.kept_bytes.fetch_add(kept, Ordering::Relaxed) + kept <= KEPT_TOTAL_BYTES
    }
}

/// What a run lets a git child spend, beyond the per-call ceiling: the run's
/// own deadline and its cancellation.
#[derive(Clone, Debug, Default)]
pub struct RunBudget {
    pub deadline: Option<Instant>,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Test only: fails one blob read of the run on purpose.
    pub read_fault: Option<Arc<ReadFault>>,
}

/// Fails the `at`-th blob read of a run, on purpose.
///
/// Counted from 0 over every reader of the run, base and head alike, or over the
/// reads of one side when `side` says which (`base:3`), and failed with an error
/// that says so. Test only: it lets a sweep fail each read of a run in turn, the
/// way the git sweeps fail each call, and strike the base side alone.
#[derive(Debug)]
pub struct ReadFault {
    at: usize,
    side: Option<SideTag>,
    seen: std::sync::atomic::AtomicUsize,
}

impl ReadFault {
    pub fn at(at: usize) -> Arc<Self> {
        Self::scoped(None, at)
    }

    pub fn scoped(side: Option<SideTag>, at: usize) -> Arc<Self> {
        Arc::new(Self {
            at,
            side,
            seen: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// `N`, `base:N` or `head:N`.
    pub fn parse(spec: &str) -> Option<Arc<Self>> {
        let (side, at) = match spec.split_once(':') {
            Some(("base", n)) => (Some(SideTag::Base), n),
            Some(("head", n)) => (Some(SideTag::Head), n),
            Some(_) => return None,
            None => (None, spec),
        };
        // A malformed knob names no read: there is no fault.
        match at.parse() {
            Ok(at) => Some(Self::scoped(side, at)),
            Err(_) => None,
        }
    }

    fn strikes(&self, reading: SideTag) -> bool {
        if self.side.is_some_and(|only| only != reading) {
            return false;
        }
        let n = self.seen.fetch_add(1, Ordering::Relaxed);
        if n == self.at {
            eprintln!("diffctx: injected read fault: blob read {n} failed on purpose");
        }
        n == self.at
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Exec {
    timeout_secs: u64,
    budget: RunBudget,
    stall_file: Option<PathBuf>,
    /// The memo of the run on the thread that built this.
    memo: Option<Arc<GitMemo>>,
}

/// Test hook: the file a stalled child leaves when its output stops.
///
/// A git read that has waited empty gives up as timed out once the file exists,
/// whatever the clock says, so a stall test ends its run on the stall itself,
/// not on a short `--timeout` or a count of waits (fj#172). Semantic, like the
/// expired deadline.
const TEST_GIT_STALL_FILE_ENV: &str = "DIFFCTX_TEST_GIT_STALL_FILE";

fn test_git_stall_file() -> Option<PathBuf> {
    std::env::var_os(TEST_GIT_STALL_FILE_ENV).map(Into::into)
}

/// The slice a blocked wait sleeps before it looks at the cancellation flag
/// again; a finished child is noticed at once whatever the slice.
const POLL_SLICE: Duration = Duration::from_millis(100);

/// Items of a bounded or scanned loop between two polls of the run's limits:
/// microseconds of work between two.
pub(crate) const SCAN_STRIDE: usize = 64;

const MAX_STDERR_BYTES: usize = 64 * 1024;
const MAX_BATCH_HEADER_BYTES: u64 = 4096;

struct Limits {
    deadline: Instant,
    cancel: Option<Arc<AtomicBool>>,
    timeout_secs: u64,
    /// Test only (`DIFFCTX_TEST_GIT_STALL_FILE`): the file a stalled child
    /// leaves; once it exists, this read is out of time if it has waited.
    stall_file: Option<PathBuf>,
    waited_empty: AtomicBool,
}

impl Limits {
    fn stalled(&self) -> bool {
        self.waited_empty.load(Ordering::Relaxed)
            && self.stall_file.as_deref().is_some_and(Path::exists)
    }

    /// A wait for the child or its pipe that ended with nothing to read.
    fn waited(&self) {
        self.waited_empty.store(true, Ordering::Relaxed);
    }

    fn exhausted(&self) -> Option<SnapshotError> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
        {
            Some(SnapshotError::Cancelled)
        } else if Instant::now() >= self.deadline || self.stalled() {
            Some(SnapshotError::Timeout(self.timeout_secs))
        } else {
            None
        }
    }

    fn next_slice(&self) -> Duration {
        self.deadline
            .saturating_duration_since(Instant::now())
            .min(POLL_SLICE)
    }
}

impl Exec {
    pub(crate) fn ambient() -> Self {
        Self::with_budget(RunBudget::default())
    }

    /// Bounded by the limits of the run on this thread, none outside a run.
    pub(crate) fn current() -> Self {
        Self::with_budget(AMBIENT.with(|a| a.borrow().clone()))
    }

    pub(crate) fn with_budget(budget: RunBudget) -> Self {
        Self {
            timeout_secs: GIT_TIMEOUT_SECS.with(Cell::get),
            budget,
            stall_file: test_git_stall_file(),
            memo: MEMO.with(|m| m.borrow().clone()),
        }
    }

    fn limits(&self) -> Limits {
        let ceiling = Instant::now() + Duration::from_secs(self.timeout_secs);
        Limits {
            deadline: self.budget.deadline.map_or(ceiling, |d| d.min(ceiling)),
            cancel: self.budget.cancel.clone(),
            timeout_secs: self.timeout_secs,
            stall_file: self.stall_file.clone(),
            waited_empty: AtomicBool::new(false),
        }
    }

    /// The injected fault of a test run, when this read is the one it names.
    pub(crate) fn inject_read_fault(&self, reading: SideTag) -> Result<()> {
        match &self.budget.read_fault {
            Some(fault) if fault.strikes(reading) => Err(SnapshotError::Git(
                "injected read fault (DIFFCTX_TEST_READ_FAULT)".into(),
            )),
            _ => Ok(()),
        }
    }

    /// `Err` at once when the run is already over, before any child starts.
    pub(crate) fn check(&self) -> Result<()> {
        self.limits().exhausted().map_or(Ok(()), Err)
    }

    /// `items`, each as `Ok`, ending with one `Err` at the first poll that finds
    /// the run over: a loop over a repository-sized listing that does its own
    /// work per item (a stat, a read) is bounded by being one, not by
    /// remembering to poll. The poll is one per `SCAN_STRIDE` items, which
    /// is microseconds of work between two.
    pub(crate) fn bounded<'a, I>(&'a self, items: I) -> impl Iterator<Item = Result<I::Item>> + 'a
    where
        I: IntoIterator,
        I::IntoIter: 'a,
    {
        let mut seen = 0usize;
        let mut over = false;
        items.into_iter().map_while(move |item| {
            if over {
                return None;
            }
            let poll = seen % SCAN_STRIDE == 0;
            seen += 1;
            match poll.then(|| self.check()) {
                Some(Err(error)) => {
                    over = true;
                    Some(Err(error))
                }
                _ => Some(Ok(item)),
            }
        })
    }

    /// Runs a prepared git command (from [`git_command`]) to completion under
    /// the run's limits. A non-zero exit is an error unless its code is in
    /// `accept`; `label` names the call in the message.
    pub(crate) fn finish(&self, cmd: Command, label: &[&str], accept: &[i32]) -> Result<Output> {
        let output = self.output(cmd)?;
        let ok = output.status.success()
            || output
                .status
                .code()
                .is_some_and(|code| accept.contains(&code));
        if ok {
            Ok(output)
        } else {
            Err(refusal(label, &output))
        }
    }

    /// A file git could not read in a search it went on with: a loss of the
    /// run, kept with its memo.
    pub(crate) fn lose(&self, path: &str) {
        if let Some(memo) = &self.memo {
            memo.unreadable.lock().unwrap().insert(path.to_string());
        }
    }

    /// A prepared command run to completion under the run's limits, whatever
    /// its exit status: the caller reads the status.
    pub(crate) fn output(&self, cmd: Command) -> Result<Output> {
        match self.memo.as_deref().zip(Asked::of(&cmd)) {
            Some((memo, asked)) => {
                let own = asked.clone();
                memo.answer(asked, || match together::of(&cmd) {
                    Some(together) => self.together(memo, &own, together, cmd),
                    None => self.spawned(cmd),
                })
            }
            None => self.spawned(cmd),
        }
    }

    /// `cmd`'s answer from the command that answers it with its companions,
    /// whose other answers the memo keeps; `cmd` itself when that command
    /// refuses or answers in a shape not expected.
    fn together(
        &self,
        memo: &GitMemo,
        own: &Asked,
        together: together::Together,
        cmd: Command,
    ) -> Result<Output> {
        let together::Together { command, answers } = together;
        let Some(combined_asked) = Asked::of(&command) else {
            return self.spawned(cmd);
        };
        if memo.refused.lock().unwrap().contains(&combined_asked) {
            return self.spawned(cmd);
        }
        let combined = self.spawned(command)?;
        let answered = combined.status.success()
            || (combined.status.code() == Some(1)
                && combined.stdout.is_empty()
                && combined.stderr.is_empty());
        let mut mine = None;
        if let Some(parts) = answered.then(|| answers.of(&combined)).flatten() {
            for (asked, output) in parts {
                if asked == *own {
                    mine = Some(output);
                } else {
                    memo.offer(asked, output);
                }
            }
        }
        match mine {
            Some(output) => Ok(output),
            None => {
                memo.refused.lock().unwrap().insert(combined_asked);
                self.spawned(cmd)
            }
        }
    }

    fn spawned(&self, mut cmd: Command) -> Result<Output> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = start_git(&mut cmd).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SnapshotError::Git("git is not installed or not in PATH".into())
            } else {
                SnapshotError::Io(e)
            }
        })?;
        supervise(child, &self.limits())
    }

    /// `compute`, once per `key` in this run when it has a memo. `key` names
    /// every input of `compute`.
    pub(crate) fn derived<T: Clone + Send + Sync + 'static>(
        &self,
        key: Vec<u8>,
        compute: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        match &self.memo {
            Some(memo) => memo.derive(key, compute),
            None => compute(),
        }
    }

    /// The run's fixed-string searches of `root` at `rev`; `None` outside a run.
    pub(crate) fn searches(&self, root: &Path, rev: Option<&str>) -> Option<Arc<Mutex<Searches>>> {
        let memo = self.memo.as_deref()?;
        let key = (root.to_path_buf(), rev.map(str::to_string));
        Some(Arc::clone(
            memo.searches.lock().unwrap().entry(key).or_default(),
        ))
    }

    /// The object reader of `root`, one for every reader of the run, whatever
    /// size cap each keeps blobs under. Outside a run each reader has its own.
    pub(crate) fn batch(&self, root: &Path) -> Arc<Mutex<CatBatch>> {
        let open = || {
            // Without the memo: the run's memo owns this reader.
            let exec = Self {
                memo: None,
                ..self.clone()
            };
            Arc::new(Mutex::new(CatBatch::new(root, exec)))
        };
        match self.memo.as_deref() {
            Some(memo) => Arc::clone(
                memo.batches
                    .lock()
                    .unwrap()
                    .entry(root.to_path_buf())
                    .or_insert_with(open),
            ),
            None => open(),
        }
    }

    /// `finish` for a command that reads `input` on its stdin.
    pub(crate) fn feed(&self, mut cmd: Command, label: &[&str], input: Vec<u8>) -> Result<Output> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = start_git(&mut cmd).map_err(SnapshotError::Io)?;
        let mut stdin = child.stdin.take().ok_or_else(|| {
            SnapshotError::Git(format!("git {}: no stdin", label.first().unwrap_or(&"")))
        })?;
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = supervise(child, &self.limits())?;
        let _ = writer.join();
        if output.status.success() {
            Ok(output)
        } else {
            Err(refusal(label, &output))
        }
    }

    pub(crate) fn bytes(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = git_command(root);
        cmd.args(args);
        self.finish(cmd, args, &[]).map(|out| out.stdout)
    }

    pub(crate) fn text(&self, root: &Path, args: &[&str]) -> Result<String> {
        self.bytes(root, args)
            .map(|out| String::from_utf8_lossy(&out).into_owned())
    }

    /// NUL-separated records, raw: a path need not be UTF-8.
    pub(crate) fn records(&self, root: &Path, args: &[&str]) -> Result<Vec<Vec<u8>>> {
        Ok(self
            .bytes(root, args)?
            .split(|b| *b == 0)
            .filter(|record| !record.is_empty())
            .map(<[u8]>::to_vec)
            .collect())
    }

    /// The one situation in which an unknown revision is not a typo but a
    /// missing history. A failed probe is "no": it only decorates a message.
    pub(crate) fn is_shallow(&self, root: &Path) -> bool {
        self.text(root, &["rev-parse", "--is-shallow-repository"])
            .is_ok_and(|out| out.trim() == "true")
    }
}

/// The error of a git child that exited non-zero: its status, and its own
/// line for a person to read.
pub(crate) fn refusal(args: &[&str], output: &Output) -> SnapshotError {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let subcommand = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .copied()
        .unwrap_or("command");
    let reason = stderr
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| stderr.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("unknown error")
        .to_string();
    SnapshotError::GitRefused {
        subcommand: subcommand.to_string(),
        status: output.status.code(),
        reason,
    }
}

/// Always targets the repo via `-C`.
///
/// The variables that tell git which repository, work tree, index or object
/// store to use. A git hook exports them; a child that inherits them reads
/// and writes the hook's repository instead of the one it was pointed at.
pub const REPO_LOCATING_ENV: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
];

/// The one place this module names a program to start: git, and the watchdog's
/// shell.
#[allow(
    clippy::disallowed_methods,
    reason = "this module is the one door that starts git"
)]
fn spawn_command(program: &str) -> Command {
    Command::new(program)
}

/// The one way the crate builds a git command, the facade's included. The
/// repo-locating variables inherited from a parent process are scrubbed: they
/// silently redirect every command to the wrong repository.
pub fn git_command(root: &Path) -> Command {
    let mut cmd = spawn_command("git");
    cmd.arg("-C")
        .arg(root)
        // Under the MCP server stdin is the JSON-RPC pipe the client holds
        // open; a child inheriting it never exited on Windows.
        .stdin(Stdio::null())
        // A partial clone lazily fetches blobs, and a fetch that wants a
        // credential would block on the terminal for the whole timeout.
        .env("GIT_TERMINAL_PROMPT", "0")
        // git translates its messages and its `fatal:` prefix: a person reads
        // them, nothing here branches on them, and a child run in the C locale
        // answers the same way on every machine.
        .env("LC_ALL", "C")
        .env_remove("LANGUAGE")
        // `GIT_DIFF_OPTS` overrides `--unified`: a `-u3` in a user's shell
        // changed which fragment counted as the core (#263).
        .env_remove("GIT_DIFF_OPTS");
    for name in REPO_LOCATING_ENV {
        cmd.env_remove(name);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// A git child dies with the process that started it, however that process
/// ends: SIGKILL, or a supervisor's SIGTERM, left `git grep` running for 17
/// hours (fj#211). A handler in this process never sees SIGKILL, and
/// `PR_SET_PDEATHSIG` is Linux's and follows the forking thread, not the
/// process. One `sh` per process does it from outside, the same on every Unix:
/// it reads the pids of the supervised children from a pipe and, when the pipe
/// ends (this process is gone, by any signal), kills the process groups still
/// listed. Windows puts each child in a job object instead (`job`).
#[cfg(unix)]
mod watchdog {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, ChildStdin, Stdio};
    use std::sync::Mutex;

    /// `+pid` lists a group, `-pid` unlists it (a finished child's pid is
    /// reused). Signals aimed at this process's terminal group must not take the
    /// watchdog with them: it is the one thing that outlives them.
    const SCRIPT: &str = r#"trap '' INT HUP TERM
live=' '
while IFS= read -r line; do
  p=${line#?}
  case $line in
    +*) live="$live$p " ;;
    -*)
      pat=" $p "
      case $live in
        *"$pat"*) before=${live%%"$pat"*}; after=${live#*"$pat"}; live="$before $after" ;;
      esac ;;
  esac
done
for p in $live; do kill -KILL "-$p" 2>/dev/null; done
"#;

    static PIPE: Mutex<Option<ChildStdin>> = Mutex::new(None);

    fn start() -> std::io::Result<ChildStdin> {
        let mut shell = super::spawn_command("sh")
            .args(["-c", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        shell
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("the watchdog has no stdin pipe"))
    }

    /// Without a watchdog a killed run leaves its git children running; the
    /// run itself is unaffected, so it says so once and goes on.
    fn unguarded(error: &std::io::Error) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            eprintln!("diffctx: cannot start the orphan guard for git children: {error}");
        });
    }

    /// A line to the watchdog, started on the first. One that cannot be
    /// delivered ends the watchdog; the next line starts another.
    fn tell(line: &str) {
        let mut pipe = PIPE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pipe.is_none() {
            match start() {
                Ok(stdin) => *pipe = Some(stdin),
                Err(error) => unguarded(&error),
            }
        }
        if let Some(stdin) = pipe.as_mut() {
            if stdin.write_all(line.as_bytes()).is_err() {
                *pipe = None;
            }
        }
    }

    /// A child the watchdog kills if this process dies before the guard does.
    pub(super) struct Watched(u32);

    impl Watched {
        pub(super) fn new(child: &Child) -> Self {
            tell(&format!("+{}\n", child.id()));
            Self(child.id())
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            tell(&format!("-{}\n", self.0));
        }
    }
}

/// `cat-file --batch` children not yet handed to their owner's wait.
/// `process::exit` skips destructors, and a run's worker thread may still hold
/// a connection when the process ends (a watchdog, a hook past its ceiling):
/// git then exits on its own as an orphan, and a PID 1 that never reaps keeps
/// its zombie for ever (fj#168).
static LIVE_BATCHES: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Registers a connection's child; the first one installs the exit hook. The
/// owner drops it before it waits, so the hook and a wait never race for one
/// child.
struct Live(u32);

impl Live {
    fn new(child: &Child) -> Self {
        static HOOK: std::sync::Once = std::sync::Once::new();
        #[cfg(unix)]
        HOOK.call_once(|| {
            // SAFETY: registers a plain `extern "C"` function; it touches no
            // memory of ours until the process is ending.
            #[allow(unsafe_code)]
            unsafe {
                libc::atexit(reap_live_batches);
            }
        });
        let pid = child.id();
        LIVE_BATCHES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(pid);
        Self(pid)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE_BATCHES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|pid| *pid != self.0);
    }
}

/// The process is ending: the registry's lock is kept for good, so an owner
/// that has not yet claimed its child blocks until the process is gone instead
/// of waiting on one reaped under it.
#[cfg(unix)]
extern "C" fn reap_live_batches() {
    let held = LIVE_BATCHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reap_all(&held);
    std::mem::forget(held);
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn reap_all(pids: &[u32]) {
    for &pid in pids {
        let Ok(pid) = i32::try_from(pid) else {
            continue;
        };
        let mut status = 0;
        // SAFETY: waitpid(2) writes into the local it is given; kill(2) with
        // a negative pid signals the group the child leads.
        unsafe {
            if libc::waitpid(pid, &raw mut status, libc::WNOHANG) == 0 {
                libc::kill(-pid, libc::SIGKILL);
                libc::waitpid(pid, &raw mut status, 0);
            }
        }
    }
}

/// Kills the child and everything it started: on Unix every git child leads
/// its own process group, so a descendant holding the stdout pipe open dies
/// with it instead of keeping a reader blocked.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pgid) = i32::try_from(child.id()) {
            // SAFETY: kill(2) with a negative pid signals the group the child
            // leads; it touches no memory of ours.
            #[allow(unsafe_code)]
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
    }
    let _ = child.kill();
    // The kill is already delivered, so this returns at once; leaving the
    // leader unreaped would keep a zombie for as long as we live.
    let _ = child.wait();
}

type PipeRead = mpsc::Receiver<std::io::Result<Vec<u8>>>;

fn spawn_pipe_reader(mut pipe: impl Read + Send + 'static, keep: usize) -> PipeRead {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = vec![0u8; 65536];
        let result = loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break Ok(kept),
                Ok(n) => {
                    let room = keep.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e),
            }
        };
        let _ = tx.send(result);
    });
    rx
}

fn await_pipe(rx: Option<PipeRead>, limits: &Limits) -> Result<Vec<u8>> {
    let Some(rx) = rx else {
        return Ok(Vec::new());
    };
    loop {
        if let Some(stop) = limits.exhausted() {
            return Err(stop);
        }
        match rx.recv_timeout(limits.next_slice()) {
            Ok(read) => return read.map_err(SnapshotError::Io),
            Err(mpsc::RecvTimeoutError::Timeout) => limits.waited(),
            // A reader that vanished used to read as an empty buffer: an
            // unreadable `git diff` then looked exactly like an empty diff.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(SnapshotError::Io(std::io::Error::other(
                    "git pipe reader thread panicked",
                )));
            }
        }
    }
}

/// Waits for the child, its stdout and its stderr together under one deadline.
/// The pipes are read on their own threads and awaited through channels, so
/// neither a stalled child nor a descendant that inherited a pipe can hold the
/// caller past the deadline.
fn supervise(mut child: Child, limits: &Limits) -> Result<Output> {
    #[cfg(unix)]
    let _watched = watchdog::Watched::new(&child);
    let stdout = child
        .stdout
        .take()
        .map(|s| spawn_pipe_reader(s, usize::MAX));
    let stderr = child
        .stderr
        .take()
        .map(|s| spawn_pipe_reader(s, MAX_STDERR_BYTES));
    // A spent budget is judged before the child is asked: on a fast machine
    // `wait_timeout(0)` reaps an already-finished git and reports success.
    let status = loop {
        if let Some(stop) = limits.exhausted() {
            kill_tree(&mut child);
            return Err(stop);
        }
        if let Some(status) = child.wait_timeout(limits.next_slice())? {
            break status;
        }
        limits.waited();
    };
    let output = await_pipe(stdout, limits).and_then(|stdout| {
        await_pipe(stderr, limits).map(|stderr| Output {
            status,
            stdout,
            stderr,
        })
    });
    if output.is_err() {
        kill_tree(&mut child);
    }
    output
}

/// A private, exclusively created scratch directory, removed when dropped.
/// Created with `create_dir`, which refuses an existing path: a pre-planted
/// name (a symlink, a directory with a hostile config) costs a retry, never
/// an adoption.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new() -> Result<Self> {
        use std::sync::atomic::AtomicU64;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        static SWEPT: std::sync::Once = std::sync::Once::new();
        SWEPT.call_once(sweep_dead_scratch);
        for _ in 0..16 {
            let dir = std::env::temp_dir().join(format!(
                "diffctx-snapshot-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match create_private_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(SnapshotError::Io(e)),
            }
        }
        Err(SnapshotError::Io(std::io::Error::other(
            "no free scratch directory name",
        )))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A run killed before `Drop` (SIGKILL, abort) leaves its directory behind
/// (fj#212). The first scratch of a run removes the ones untouched for hours:
/// no run lives that long, so such a directory is a dead run's.
fn sweep_dead_scratch() {
    const DEAD_AFTER: Duration = Duration::from_secs(6 * 3600);
    // The temp dir is not a repository: `Path::read_dir` lists it, where the
    // clippy ban on `fs::read_dir` guards the repository doors.
    let Ok(entries) = std::env::temp_dir().read_dir() else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("diffctx-snapshot-"));
        // A stat or clock error reads as "not old": the directory stays.
        let idle = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|stamp| stamp.elapsed().is_ok_and(|age| age > DEAD_AFTER));
        if ours && idle && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

/// One `git cat-file --batch` answer as the reader of the connection saw it.
pub(crate) enum Reply {
    Blob(Vec<u8>),
    /// git has no such object. The caller knows whether the tree it listed
    /// names one: that is a broken repository, not an absent file.
    Missing,
    /// An object that is not a blob (a tree, a commit).
    NotBlob,
    TooLarge(usize),
}

enum Raw {
    Reply(Reply),
    /// The stream can no longer be trusted: malformed framing, early EOF, an
    /// I/O error. The connection is discarded.
    Broken(String),
}

/// A live `cat-file --batch` child. The caller owns the `Child` and nothing
/// else touches it, so killing it never waits on a lock held by a blocked
/// read; the pipes belong to a worker thread the caller only ever awaits with
/// a deadline.
struct BatchConn {
    child: Child,
    live: Option<Live>,
    requests: Option<mpsc::SyncSender<(Vec<u8>, usize)>>,
    replies: mpsc::Receiver<Raw>,
}

impl BatchConn {
    fn start(root: &Path) -> Result<Self> {
        let mut cmd = git_command(root);
        cmd.args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = start_git(&mut cmd)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            kill_tree(&mut child);
            return Err(SnapshotError::Protocol(
                "failed to capture the batch pipes".into(),
            ));
        };
        let (requests, request_rx) = mpsc::sync_channel::<(Vec<u8>, usize)>(1);
        let (reply_tx, replies) = mpsc::sync_channel(1);
        std::thread::spawn(move || batch_worker(stdin, stdout, &request_rx, &reply_tx));
        Ok(Self {
            live: Some(Live::new(&child)),
            child,
            requests: Some(requests),
            replies,
        })
    }

    fn send(&self, request: Vec<u8>, max_bytes: usize) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send((request, max_bytes)).is_ok())
    }

    /// A graceful close gives git the cleanup allowance to exit on EOF, cut to
    /// what the run has left; a cancelled or expired run kills at once. Either
    /// way the child is reaped before this returns.
    fn shut_down(mut self, graceful: Option<&Limits>) {
        self.requests = None;
        self.live = None;
        if let Some(limits) = graceful {
            let allowance = Duration::from_secs(CATFILE_TERMINATION_SECONDS)
                .min(limits.deadline.saturating_duration_since(Instant::now()));
            if limits.exhausted().is_none()
                && matches!(self.child.wait_timeout(allowance), Ok(Some(_)))
            {
                return;
            }
        }
        kill_tree(&mut self.child);
    }
}

/// A connection that goes out of scope without `shut_down` — a panic, an early
/// return — still closes git's stdin and reaps it: an unreaped child is a
/// zombie for as long as this process lives, and a process that dies first
/// leaves it to PID 1.
impl Drop for BatchConn {
    fn drop(&mut self) {
        self.requests = None;
        self.live = None;
        if matches!(self.child.try_wait(), Ok(None))
            && !matches!(
                self.child
                    .wait_timeout(Duration::from_secs(CATFILE_TERMINATION_SECONDS)),
                Ok(Some(_))
            )
        {
            kill_tree(&mut self.child);
        }
    }
}

fn batch_worker(
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    requests: &mpsc::Receiver<(Vec<u8>, usize)>,
    replies: &mpsc::SyncSender<Raw>,
) {
    let mut reader = BufReader::new(stdout);
    while let Ok((request, max_bytes)) = requests.recv() {
        let reply = match stdin.write_all(&request).and_then(|()| stdin.flush()) {
            Ok(()) => read_batch_reply(&mut reader, max_bytes),
            Err(e) => Raw::Broken(format!("write failed: {e}")),
        };
        let broken = matches!(reply, Raw::Broken(_));
        if replies.send(reply).is_err() || broken {
            return;
        }
    }
}

fn read_batch_reply(reader: &mut BufReader<ChildStdout>, max_bytes: usize) -> Raw {
    let mut header = Vec::new();
    match reader
        .by_ref()
        .take(MAX_BATCH_HEADER_BYTES)
        .read_until(b'\n', &mut header)
    {
        Ok(0) => return Raw::Broken("unexpected EOF".into()),
        Ok(_) if header.last() != Some(&b'\n') => {
            return Raw::Broken("unterminated header".into());
        }
        Ok(_) => {}
        Err(e) => return Raw::Broken(format!("read failed: {e}")),
    }
    let header = String::from_utf8_lossy(&header);
    let header = header.trim_end();
    if header.ends_with(" missing") || header.ends_with(" ambiguous") {
        return Raw::Reply(Reply::Missing);
    }
    let mut parts = header.rsplitn(3, ' ');
    let (Some(size), Some(kind)) = (parts.next(), parts.next()) else {
        return Raw::Broken(format!("malformed header: {header}"));
    };
    let Ok(size) = size.parse::<usize>() else {
        return Raw::Broken(format!("invalid size in header: {header}"));
    };
    let keep = kind == "blob" && size <= max_bytes;
    // An object that is not kept is drained in bounded chunks, so the stream
    // stays in step for the next request without allocating `size` bytes.
    let mut body = if keep { vec![0u8; size] } else { Vec::new() };
    let read = if keep {
        reader.read_exact(&mut body)
    } else {
        std::io::copy(&mut reader.by_ref().take(size as u64), &mut std::io::sink()).and_then(|n| {
            if n == size as u64 {
                Ok(())
            } else {
                Err(std::io::ErrorKind::UnexpectedEof.into())
            }
        })
    };
    // The record terminator is part of the protocol: failing to consume it
    // leaves the stream one byte off for every request after this one.
    let mut terminator = [0u8; 1];
    if let Err(e) = read.and_then(|()| reader.read_exact(&mut terminator)) {
        return Raw::Broken(format!("body read failed: {e}"));
    }
    if terminator[0] != b'\n' {
        return Raw::Broken("record terminator missing".into());
    }
    Raw::Reply(match (keep, kind) {
        (true, _) => Reply::Blob(body),
        (false, "blob") => Reply::TooLarge(size),
        (false, _) => Reply::NotBlob,
    })
}

pub(crate) struct CatBatch {
    root: PathBuf,
    exec: Exec,
    conn: Option<BatchConn>,
}

impl CatBatch {
    /// The child starts on the first request: a reader of the working tree
    /// alone never spawns one.
    pub(crate) fn new(root: &Path, exec: Exec) -> Self {
        Self {
            root: root.to_path_buf(),
            exec,
            conn: None,
        }
    }

    /// The object `oid` names, kept up to `max_bytes`, within the limits of the
    /// reader that asks. A connection that went wrong is replaced once
    /// and the request asked again; a second failure is an error, never an
    /// absent object.
    pub(crate) fn get(&mut self, asker: &Exec, oid: &str, max_bytes: usize) -> Result<Reply> {
        let mut last = String::new();
        for _ in 0..2 {
            match self.ask(asker, oid, max_bytes)? {
                Raw::Reply(reply) => return Ok(reply),
                Raw::Broken(why) => last = why,
            }
        }
        Err(SnapshotError::Protocol(format!("{last} ({oid})")))
    }

    fn ask(&mut self, asker: &Exec, oid: &str, max_bytes: usize) -> Result<Raw> {
        let limits = asker.limits();
        if let Some(stop) = limits.exhausted() {
            return Err(stop);
        }
        let conn = match self.conn.take() {
            Some(conn) => conn,
            None => BatchConn::start(&self.root)?,
        };
        if !conn.send(format!("{oid}\n").into_bytes(), max_bytes) {
            conn.shut_down(None);
            return Ok(Raw::Broken(format!("connection closed before {oid}")));
        }
        let reply = loop {
            if let Some(stop) = limits.exhausted() {
                // A half-consumed stream is never reused: the next request
                // would read this one's leftover bytes as its own answer.
                conn.shut_down(None);
                return Err(stop);
            }
            match conn.replies.recv_timeout(limits.next_slice()) {
                Ok(reply) => break reply,
                Err(mpsc::RecvTimeoutError::Timeout) => limits.waited(),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Raw::Broken("worker exited".into());
                }
            }
        };
        match reply {
            Raw::Broken(why) => {
                conn.shut_down(None);
                Ok(Raw::Broken(why))
            }
            reply @ Raw::Reply(_) => {
                self.conn = Some(conn);
                Ok(reply)
            }
        }
    }

    pub(crate) fn close(&mut self) {
        let limits = self.exec.limits();
        if let Some(conn) = self.conn.take() {
            conn.shut_down(Some(&limits));
        }
    }
}

impl std::fmt::Debug for CatBatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatBatch")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Drop for CatBatch {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "a test starts the child it supervises"
)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;

    fn within(timeout: Duration) -> Limits {
        Limits {
            deadline: Instant::now() + timeout,
            cancel: None,
            timeout_secs: 0,
            stall_file: None,
            waited_empty: AtomicBool::new(false),
        }
    }

    /// A deadline no runner reaches; the read gives up once `stall` exists.
    fn giving_up_at(stall: &Path) -> Limits {
        Limits {
            stall_file: Some(stall.to_path_buf()),
            ..within(Duration::from_secs(3600))
        }
    }

    #[test]
    fn a_child_that_records_its_stall_is_killed() {
        let dir = tempfile::TempDir::new().unwrap();
        let stall = dir.path().join("stalled");
        let child = Command::new("sh")
            .args(["-c", r#"echo stalled >> "$1"; exec sleep 30"#, "sh"])
            .arg(&stall)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();

        let result = supervise(child, &giving_up_at(&stall));

        assert!(
            matches!(result, Err(SnapshotError::Timeout(_))),
            "expected Timeout error, got {result:?}"
        );

        // The child must actually be reaped, not orphaned: `kill -0` on a
        // reaped pid fails once the OS releases it. Retry briefly since the
        // OS may hold a zombie slot for a moment after the kill.
        let mut still_alive = true;
        for _ in 0..20 {
            let status = Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("spawn kill -0");
            if !status.success() {
                still_alive = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!still_alive, "child pid {pid} was not reaped after timeout");
    }

    #[test]
    fn a_zero_ceiling_times_out_even_when_the_child_has_already_exited() {
        let child = Command::new("true")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn true");
        std::thread::sleep(Duration::from_millis(100));
        let result = supervise(child, &within(Duration::ZERO));
        assert!(
            matches!(result, Err(SnapshotError::Timeout(_))),
            "a zero ceiling must not depend on who finishes first, got {result:?}"
        );
    }

    #[test]
    fn wait_with_timeout_does_not_penalize_fast_commands() {
        let child = Command::new("true")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn true");
        let result = supervise(child, &within(Duration::from_secs(3600)));
        assert!(matches!(result, Ok(ref out) if out.status.success()));
    }

    /// A zombie still answers `kill(pid, 0)`; only a reaped child is `ESRCH`.
    #[cfg(unix)]
    fn is_gone(pid: u32) -> bool {
        let pid = i32::try_from(pid).unwrap();
        // SAFETY: signal 0 only asks whether the pid exists.
        #[allow(unsafe_code)]
        let found = unsafe { libc::kill(pid, 0) };
        found == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_batch_connection_is_reaped() {
        let repo = tempfile::TempDir::new().unwrap();
        let status = git_command(repo.path())
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
        let conn = BatchConn::start(repo.path()).unwrap();
        let pid = conn.child.id();
        drop(conn);
        assert!(is_gone(pid), "cat-file {pid} outlived its connection");
    }

    #[cfg(unix)]
    #[test]
    fn a_killed_tree_leaves_no_zombie() {
        let mut child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        kill_tree(&mut child);
        assert!(is_gone(pid), "sleep {pid} was killed and not reaped");
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_hook_reaps_a_child_nobody_waited_for() {
        let child = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        reap_all(&[pid]);
        assert!(is_gone(pid), "sleep {pid} outlived the exit hook");
    }
}
