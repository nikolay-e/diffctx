# Decisions

## 2026-12-23 — What the opened holdout showed was the judge's

**Decision.** The oracle no longer counts as the engine's miss: Python data
the range adds, when the index shows no reader outside the range; a relation
inside a file to a function or class the file also imports under the same name
(it does not compile, and SCIP merges the two symbols); an import of a type
edited in place; a field of an enum variant the answer names; a container that
lost only members the answer names as removed.

**Reason.** The opened seed-2 set was red on both safety zeros and on
`incomplete_complete`. Each red line was read against its commit. The answer
says nothing of a constant or field a Python range adds and alone reads by
contract: reported one by one they were 231 rows nobody could act on (gh#647,
gh#672, fj#129). The index found no outside reader for any of the 52 such
names, so the rule asks the index, never the answer: one outside reader makes
the name lost again.

**Rejected.** Naming each added Python name, as TypeScript's and Java's are,
which brings the 231 rows back; raising a zero; dropping the commits from the
set; covering any member by its named container, which would hide a changed
method.

## 2026-12-23 — A count-only cover is verified by the uncapped answer

**Decision.** `safety.silent_loss` of 0 stands at the default budget when the
round's uncapped answer to the same question can be read and names each
definition the default answer only counted as shed; otherwise the row stays
`unverified` and stops the oracle job. A cap at the uncapped budget no longer
makes `safety.missing_uncapped` unverified: a definition a cap sheds is counted
as missing, and callers a cap sheds belong to a definition the answer names. The
blind round applies the same rule to its sums, and the holdout asks
`missing_uncapped` too.

**Reason.** Since the rows carry `unverified`, no run could be green: the default
budget sheds definitions by design and says how many (fj#534). On the full corpus
694 definitions in 49 answers were covered by a count alone; the uncapped answers
name all 694.

**Rejected.** Taking the count for proof; naming every shed definition in the
default answer, which spends the reader's budget on a list the larger budget
gives; judging the row by its value alone, which calls an unreadable answer a
zero.

## 2026-12-16 — Stable needs a measured zero of silent loss

**Decision.** The stable gate (`eval/oracle/release.toml`, judged by
`scripts/release_gate.py`) requires a measured
`safety.silent_loss` of 0 at both budgets on the full ordinary corpus
(`[scip_oracle]`: `oracle.json` scope `full`, set
`corpus`) and on a holdout (`[holdout]`: scope `full`, `held_out` true). A line
named in `zero` is judged by its value
alone: a real number, 0 passes, anything else fails, and a missing or
non-numeric value is not measured. The tier table
is bound to the candidate: `tier_table_sha` equals the judged sha and the
declared `PRECISE` cells are read from
`vocabulary.rs` at that sha, each of them must be reported and meet its
thresholds; the `tier-table-frozen` tag is gone.
The soak needs at least one MCP call, and none failing.
At the uncapped budget `safety.missing_uncapped` (definitions missing from an
answer) is a required zero as well; a
report without it is not measured. The soak's `partial_limit` is a read line.

**Replaces** the last sentence of the 2026-12-11 entry (rc.3 ships, and 2.0.0
follows when its smoke and the published
artifacts pass): 2.0.0 needs every gate of `release.toml` green on one commit
(owner, 2026-11-14), and `main` is
frozen from the rc tag to the stable release. The verdict (`EVIDENCE`) names
what judged: the sha256 of `release.toml`
and `gates.toml`, the commit of the judging tree and whether it was dirty, and
each input file with its sha256 and the
run and attempt it came from.

**Reason.** A real oracle report with one silent loss at both budgets left
`[scip_oracle]` green: `silent_loss` was a
`read` line there, and a status label was trusted over its count.

**Rejected.** Leaving `silent_loss` as a read-only line of the ordinary oracle;
trusting the status label of a line the
table says must be zero; a freeze tag for the tier table (dropped on 2026-12-11)
and a declared set read from the evidence
the collector writes.

**Consequences.** A report that lacks the line, or carries no number in it,
blocks the release as not measured. Each
promotion of a cell to `PRECISE` is judged on the commit that makes it, with no
tag to move first.

## 2026-12-11 — rc.3 ships as soon as it is ready, with no freeze

**Decision.** The 2.0 migration drops its freeze stage (a tag, then two clean
review rounds before rc.3). rc.3 is cut as soon as it is ready: the migration's
last batch is on `main`, every truth row is either closed or declared as a
pinned limit with its gate and issue, `main` CI is green on the candidate, and
a `cd.yml` `build_only` dry run is green on that commit.

**Reason.** The owner, verbatim: «fuck this freeze we rc.3 as soon as it is
ready» (2026-12-11). Every gate the freeze was meant to wait on already runs on
each epoch PR, so a week of waiting adds no evidence.

**Rejected.** The freeze of 22–30 Dec with two clean rounds; it would push rc.3
into January without a check that per-epoch CI does not already run.

**Consequences.** rc.3 moves from the first half of January to about
18–19 Dec. The release still needs the owner's yes at dispatch, and 2.0.0
follows rc.3 when its smoke and the published artifacts pass.

## 2026-11-23 — Source-available under PolyForm Shield 1.0.0

**Decision.** Starting after `v1.20.0`, `diffctx` is licensed under the
PolyForm Shield License 1.0.0 (`LICENSE.md`), carrying both a `Required Notice:`
attribution line and a `Licensor Line of Business:` line, with no trademark
grant. Inbound contributions in `CONTRIBUTING.md` grant Nikolay Eremeev a
sublicensable `Apache-2.0` license. The ~100 lines of code and tests previously
contributed by an outside author without a CLA (`swift.rs`, `hook.rs`, and five
test gates) were replaced from first principles (`SwiftEdgeBuilder` now reads
`facts::swift` AST facts directly) so the live tree has a single copyright
holder.

**Reason.** The owner decided that third parties must remain free to read, run,
modify, and redistribute `diffctx` for any non-competing use, while commercial
resale of clones, competing products or hosted wrappers, and stripping
authorship are permanently prohibited.

**Rejected.** `AGPL-3.0-only` (OSI rules cannot prohibit selling an open-source
fork under another name); `Elastic-2.0` (restricts managed SaaS but leaves a
loophole for selling a local CLI or IDE plugin clone); `BUSL-1.1` / `FSL-1.1`
(converts to permissive or copyleft after a time window);
`PolyForm-Noncommercial-1.0.0` (forbids internal use at companies without a
paid seat); keeping the outside `Apache-2.0` lines under a `NOTICE` split.

**Consequences.** Commits and releases up to `v1.20.0` (`8661e17e1`) remain
under their published `Apache-2.0` grant; every subsequent commit and release
ships under PolyForm Shield 1.0.0 (`LicenseRef-PolyForm-Shield-1.0.0` in
PEP 639 and `plugin.json`, `license-file` in `Cargo.toml`,
`SEE LICENSE IN LICENSE.md` in `package.json`, `license-url` in `CITATION.cff`).

## 2026-10-21 — Text says where to look; git says what landed (#508)

**Decision.** A line's `PreToolUse` records the refs of each repository
that one of its statements may record in, unless the verb is known to land
nothing (status, diff, log, fetch, pull, rebase, …). An alias, `am`, a
verb the hook does not know, and a git only the shell runs (in the cwd's
repository) all count. Each repository records what its statements can
move: `HEAD` for commit-like verbs, remote refs for a push, either for an
unknown verb. `PostToolUse` reviews every repository whose reflog shows a
movement one of those statements could have made. A line whose
`PostToolUse` comes at a background launch keeps its record, per session,
for the next hook event that finds it landed.

**Reason.** The 10-14 decision moved "what landed" onto git's record, but
three choices stayed on the command text. Whether to record at all came
from a five-verb list, so `am`, aliases and shell-run git were missed.
Which repositories to watch was the cwd's always, plus named ones, and only
the first that moved was reviewed. Whose movement it was was never asked.
The field paid for each choice: 57 background commits, an `am` landing of
ten commits and two-repository lines went unreviewed, and other sessions'
pushes and pulls were reviewed as this line's (#607, #608, #617, #618, #556).

**Rejected.** Recording before every git line, read-only verbs included:
another session's commit in a shared worktree would then be claimed by a
`git status`, which #575 already ruled out. Waiting at `PostToolUse` until a
background line lands: the hook's deadline is seconds, and a pre-commit
runs minutes.

**Consequences.** A pending record lives two hours. A foreground line that
reviews the same repository drops it, so the record never claims that
commit. Within one repository, a push of several ranges still reviews the
first and counts the rest.

## 2026-10-14 — The hook reviews what git recorded (#508)

**Decision.** The plugin hook answers a commit, merge, cherry-pick, revert
or push in `PostToolUse`, from git's own record: `PreToolUse` stores the refs
of each repository the line names, and once the line ran the hook reads the
range the reflog shows moved (`HEAD`'s last entry; a remote-tracking ref's
"update by push"). Nothing about what a line will stage is parsed any more.
The opt-in strict gate is the one review before git runs, and it reviews only
what needs no prediction: the index a plain `git commit` records. A commit
line that stages for itself (an add on the same line, paths, `-a`, `-i`,
`--pathspec-from-file`) is denied with the instruction to stage as its own
command.

**Reason.** The planner replayed a line's staging against a copy of the
index, read from the command text. Fifteen parser commits in nine days
(members #405, #422, #429, #436 and #501 among them) did not close the
class, and `--pathspec-from-file` reviewed another session's staged file
instead of the paths the commit took. Claude Code delivers a `PreToolUse`
note together with the tool's result anyway (#429), so the preview bought no
earlier reading, only a chance to be wrong.

**Rejected.** A git `pre-commit` hook in the reviewed repository: it would
see the exact index, but installing hooks into users' repositories is out of
the plugin's scope and the agent never reads its output. Keeping the planner
and patching each shape: the corpus shows every patch followed by a sibling.

**Consequences.** Without the gate, the impact arrives after the commit
landed: a caller it names is fixed in a follow-up commit, not before. A push
of several refs reviews the first and counts the rest. A line whose shell
cannot run it (bash 3.2 on a heredoc inside `$(…)`) records nothing and gets
nothing. The command parser remains for the gate, for `cd`/`-C` resolution
and for inspections and searches, where no record exists to read.
