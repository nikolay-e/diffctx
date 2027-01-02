# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed

- A `--timeout` that ran out while the change itself was being read ended the
  run with exit 3 and an empty answer. It now answers `partial` and names the
  limit, whichever read it stopped.
- The hint on an empty answer names no command-line flag, so an MCP caller is
  no longer told to pass `--budget` or `--diff`.
- Java, Kotlin, PHP: a call through an interface the repository never
  implements itself (a remote client that only extends the implemented one) is
  a possible caller of the implementation, and its test a possible test link.
- Hook: two calls that commit in one checkout at once are each answered with
  the commit git printed for them, not with whatever landed meanwhile, and a
  review starts past the commits of the others.
- Hook: a commit is reviewed when `git gc` shortens the reflog in the same call.
- Hook: the strict gate reviews a commit whose line names the repository
  (`cd REPO && git commit`, `git -C REPO commit`), which it let through without
  a word. Where only the shell could name the directory, it says so.
- A deleted module is one `removed_api` line, not one per name it held; a name
  something outside still uses keeps its own. A field or a method that went
  with its type is not listed apart, and a shell script nothing sources is one
  line.
- TypeScript: the `from` of an import is not a read of a field named `from`.
- Rust: a word in a macro's message string (`println!("send: {n}")`) is no
  longer named as a possible call of `send`; what stands in `{}` still counts.
- A function in a test file that no test calls and no runner takes by its name
  is not a test, so code only it uses reads as untested. The same holds for a
  data file under a test directory and for a Java class named `*Spec`.
- A definition is no longer said to have no known test, or its tests to be not
  established, beside a caller whose row names one.
- The first line of an impact answer says the same at every budget. With room to
  list the definitions it said that no caller was found, with less room that their
  callers are unresolved; now it says the second, as their rows do.
- A call whose overload is not resolved is counted and listed once, not once per
  overload.
- A bare file name in code is no longer listed as naming a changed file by its
  path because the same source file spells the last segment of that file's
  directory somewhere else.
- The line that names the definitions a budget left out counts callers, possible
  callers and textual matches apart, and names the definitions with callers
  first. It called every one of them a caller.
- A checkout inside a directory named `tests`, `spec`, `generated`, `vendor` or
  `examples` answers as it does anywhere else. Its code read as tests or as
  generated files, so untested callers were reported as reached by tests.
- A working tree whose only change was a new source file too large to read
  answered that it matches `HEAD`. The file is now a change, and the answer says
  why it was not read.
- Terraform: an attribute of a resource is not a read of an output of the same
  name.
- Astro: a call in an attribute (`href={f()}`, `{...rest()}`) is a caller. A page
  that binds a name itself is no longer listed as a file that may use another
  definition of it.
- TypeScript: a `.js` file and the `.d.ts` beside it are one definition, and the
  calls of either are resolved on it.
- Hook: a push of new commits over ones already reviewed in the session reviews
  the new ones and says how many it left out.
- Hook: a line that commits in two repositories shows the review that found
  something in full. When the first reached nothing, the answer said so of both.
- Hook: the answer that a push reaches nothing still names the commits it
  publishes that the session did not make, and the other refs it moved.
- Hook: a commit made while an earlier background call ran is said to be that
  call's only when its text says it commits.
- YAML: the words of an unquoted value that reads as a sentence are no longer
  searched as names, as those of a quoted one are not.
- Shell: an assignment in a nested function to a `local` of the function around
  it is a write, not a new definition.
- A change to comments outside every definition says so, where it read "No
  resolved static callers".
- Hook: a file moved or removed while another session has edits in the same
  checkout is reviewed. Git refused the path that was gone, and no review ran.
- Hook: a command that commits nothing is no longer told "did not review" of a
  commit another session lands meanwhile. The other session gets that review.
- A test that still spells a string the change took out of the code is listed as
  stale, whether the constant changed its value or went.

## [2.0.1] - 2026-12-25

### Changed

- **Claude plugin:** the MCP server and the hooks start with `uv run --frozen`
  from the plugin's own `uv.lock`, so every dependency is the version and hash
  the release was tested with. Python 3.11 or newer must be installed: uv no
  longer downloads one for the plugin. The hook script drops any answer that
  would approve or rewrite a tool call: a denial is all it can pass on.
- **Claude plugin:** installs from `nikolay-e/plugins` as `diffctx@nikolay-e`. An
  existing `diffctx@diffctx` install keeps working and updating.

### Fixed

- `npx diffctx` and `npm install diffctx` work on npm 12, which runs no install
  script by default: the first run downloads the binary and checks its checksum.
- **Hook:** a commit made after a pull that rebased a local commit is reviewed,
  and a later push no longer says the session did not make it, however the
  rebase was asked for (`git pull -q --rebase`, `pull.rebase = true`).
- **Impact:** a script or config that still names a renamed Terraform module or
  resource by its old address is listed, where the answer said no caller was found.
- **Hook:** the line about a pending change it could not attribute is said once
  for the files as they stand; a push that only moved a branch to a new base says
  so instead of "changes no file"; inside a `.git` directory the hook is silent
  and the CLI names the reason.

## [2.0.0] - 2026-12-25

### Breaking

- **Licence.** diffctx is now under the PolyForm Shield License 1.0.0: free to
  use, modify and redistribute for any purpose that does not compete with it or
  with a product its licensor provides using it.
  [LICENSE.md](https://github.com/nikolay-e/diffctx/blob/main/LICENSE.md) holds
  the terms. 1.20.0 and earlier stay under Apache-2.0. `uvx` takes a version
  from its cache, so only new machines and CI move at once; `pip install -U
  diffctx` moves at once too. Pin `diffctx==1.20.0` to stay on the old terms.
- **JSON.** Every mode writes the v2 schema and v1 is gone, with no flag to
  bring it back.
  [MIGRATION.md](https://github.com/nikolay-e/diffctx/blob/main/MIGRATION.md)
  maps it field by field.
- **Provenance.** Locate and pack state `diffctx.provenance.v2`, which drops
  `input.diff_range`: it repeated `range.spec`. `base` and `head` stay.
- **Flags without a diff.** `--mode`, `--budget`, `--timeout` and the other
  diff-mode flags are an error (exit 2) without `--diff` or `--symbol` in the
  PyPI package's `diffctx`. It used to warn, print the tree and exit 0, so
  `diffctx . --mode impact` showed the tree instead of the change's callers.
- **Exit codes.** The PyPI package and the native binary now answer alike: 1 for
  a path that does not exist, 2 for an unknown revision or a malformed range, 3
  for a repository with no commits and for a shallow clone that lacks the
  revision. Against 1.20.0 an unknown revision was 3 in both. The native binary
  also answered 3 for a missing path, and, with no commits, 4 for
  `--diff staged` or a duration and 1 for `--symbol`.
- **zsh.** zsh files are no longer read as bash, so an answer names no callers
  in them.
- Python 3.10, the MCP tools `get_tree_map` and `get_file_context`, and the
  flags `--diff-ref` and `--budget-tokens` are dropped; the entries are below.

### Security

- Impact mode and the commit hook printed the old and new values of a changed
  config file, passwords and access keys included. Of the words they search for,
  only what the file writes as a name (a key, a section, a declared `name` or
  `id`) is printed now; every other term is `[REDACTED:value of <key path>]` or
  `[REDACTED:config_value]`, counted as a redaction. A secret written as a name
  can still pass:
  [SECURITY.md](https://github.com/nikolay-e/diffctx/blob/main/SECURITY.md#credential-shaped-strings-in-emitted-text)
  says what else can.

### Added

- Official plugins for Antigravity, Codex and Gemini CLI in `plugins/diffctx`:
  the MCP server, the `diffctx`, `diffctx-impact` and `diffctx-commit` skills,
  a standing rule, and lifecycle hooks that hand the agent a commit's or a
  push's impact, as the Claude Code plugin does. `agy plugin install
  https://github.com/nikolay-e/diffctx/tree/main/plugins/diffctx`, `codex
  plugin marketplace add nikolay-e/diffctx`, and `gemini extensions install
  https://github.com/nikolay-e/diffctx`, which each release now serves.

- Files that name the same environment variable or container image are linked
  across formats. A variable read in code (Python, JS/TS, Go, Rust,
  Java/Kotlin, Ruby, shell) meets the `.env`, compose, Kubernetes, Helm,
  CI, Dockerfile and Terraform files that set it; an image built by a
  pipeline or a compose `build:` meets the manifests, values and Dockerfiles
  that run it, and the Dockerfile the build names. A name that more than
  eight files spell is vocabulary and links nothing, an image nothing in the
  repository builds links nothing, and a sibling service's copy of the same
  name is left out when a nearer one exists. A changed file now brings in its
  counterparts.

- The same typed links cover HTTP routes (a handler and the calls, nginx
  locations, Ingress paths and OpenAPI documents that name its path), database
  tables (migrations, ORM models and raw SQL) and protobuf messages and
  services (a `.proto` and the code generated from it). Spring properties and
  their `SPRING_*` variables and `${...}` placeholders, `django-environ`
  reads in settings, nginx `envsubst` templates and the Kafka image
  variables are read by the rules their documentation states; Redis, whose
  images define none, stays plain name equality.
- A route is linked at the path the framework serves, not the one its decorator
  spells: a Flask blueprint's `url_prefix`, a FastAPI router's `prefix` and
  the `include_router` that mounts it (also from another file), a Spring class
  mapping in front of its method mappings, an Express `app.use('/api', router)`,
  a Go `PathPrefix(...).Subrouter()` or `Group(...)`. Calls spelled with a
  base-URL constant or template (`${API}/orders`, `API + "/orders"`), test
  clients (`MockMvc`, `httptest`, `TestRestTemplate`) and a literal id in a
  path meet the handler, and an nginx `location` or an Ingress path matches by
  prefix.
- A removed key in a YAML provider (a compose variable, a values or manifest
  env item) still names its readers and the other providers.
- The MCP tool takes `paths`, the CLI's positional paths: the analysis covers
  those children of a monorepo instead of the whole range. A call that passes
  its deadline names the scoped CLI form (`diffctx <child1> <child2> --diff
  <range> --mode impact`) instead of leaving the tool as the only way out.
- Parsed files are cached between runs, up to 1 GiB, in
  `~/.cache/diffctx/facts` (`%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` when
  set). It is safe to delete, and `DIFFCTX_CACHE_DIR` moves it.
- `diffctx.impact.v2` gives a changed definition and a contract an
  `overload` (its parameters) when other definitions of its holder share the
  name, and `coverage.keys_unsearched_in` names the files the capped key
  search left out.

### Changed

- The MCP tool refuses an argument it does not declare and names the nearest
  one. It used to drop it, so a misspelt argument answered another question.
- Answers say "a larger budget" and no longer name command-line flags, which an
  MCP caller cannot pass.
- Python 3.11 or newer is required; 3.10 is past end of life (see
  MIGRATION.md).
- Untyped name matches (the config-to-code scan and the shared-identifier
  fallback) are one category, `key_match`, which replaces `config_generic`
  (still accepted wherever a category is typed). A name match between two
  files the typed links already ruled on is dropped, and so is one between a
  changed file and a script that only spells, as a local constant, the name of
  an environment variable the change ties to its readers.
- One spelling decides whether two files name the same thing:
  `DATABASE_URL`, `databaseUrl` and `database-url` are one key for the
  config-to-code links and the shared-identifier fallback.
- A Dockerfile's `ENV` and `ARG` no longer link it to every `.env` file, and
  two Kubernetes manifests no longer link because they run the same image;
  both relations come from the typed key links.
- Every door delivers what the engine hands it. What an empty diff exits with
  (4) and says, the early-stop disclosure, the token summary, the redaction
  line and the share of the raw diff are decided once, so the Python CLI and
  the native binary word them alike: a locate run that finds nothing now names
  the hint the other modes do, and the native binary says when it redacted a
  secret. The Python CLI's impact and locate output goes out through the same
  writer as pack, so a closed pipe ends it with 141 there too. The native
  binary takes `--with-raw-diff` (pack mode only), and bundles the same patch
  the Python CLI does.
- The MCP tool's `max_tokens` is a ceiling the reply is fitted to, not a check
  made after it: an answer larger than it is cut to it instead of refused, and
  only a ceiling below the least an answer can say still sends the notice.
  `budget_tokens` defaults to none, so each mode's own default applies as at
  the command line: 2 000 for impact, the auto budget for locate and pack (the
  tool said 8 000 for all three). The raw diff counts against `max_tokens`.
- In `diffctx.impact.v2`, `coverage.keys_unsearched` counts every changed
  file whose keys and values the capped text search left out, in whole or in
  part, not only configs.

### Removed

- The plugin no longer hands the install line to each subagent at
  `SubagentStart`: it was shown 45 times and acted on never.
- The pre-v3 MCP tools `get_tree_map` and `get_file_context`, and the
  `DIFFCTX_MCP_LEGACY_TOOLS` variable that registered them. A server started
  with the variable set says on stderr that it is ignored; MIGRATION.md names
  what replaces each tool.
- The CLI flags `--diff-ref` and `--budget-tokens` (MCP argument spellings of
  `--diff` and `--budget`) exit 2 and name the flag to use. The MCP tool's
  `diff_ref` and `budget_tokens` arguments are unchanged.

### Fixed

- A removed Dockerfile `ENV` or `ARG` could crash impact mode, or be reported as
  used nowhere while another image still read it.
- A definition moved unchanged to another file is reported as removed from the
  old path when an importer or caller still reaches for it there (Python,
  TypeScript, JavaScript, Go, PHP, Kotlin).
- Python: a module variable rebound under `global`, or assigned again at module
  level, kept its first value, so a call to the new target was missed in an
  answer that called itself complete.
- TypeScript: dropping `export` from a definition is named as a change of the
  public API.
- The headline no longer says "no caller found" when the callers were cut by the
  budget, or when a file that may use the definition was not read.
- A file read that failed late in the run no longer leaves "nothing calls it"
  stated without a hedge.
- A file that could not be read is no longer called "too large".
- When a search limit cut a string, a settings key, a removed name or one of more
  than 2,000 definitions, the answer names what was not searched. A removed name
  could drop out of the answer, and the headline claimed "no caller found" for
  the whole scope.
- Rust: a module that code reaches through a longer path (`a::b::f()`) or through
  a `use` counts as used. It was listed with no caller.
- A definition in a test file is labelled "in a test file (a test or a helper)":
  the label used to call every helper a test.
- A read the hook could not finish in time is now called that, and no longer
  "git refused a read".
- A review of a large change repeats much less work, parses files and resolves
  references on all cores, and uses less memory. A very large one may still stop
  at its time limit.
- The Linux archives, which npm downloads too, need glibc 2.35 or newer (Ubuntu
  22.04, Debian 12 and later): up to 1.20.0 the x86-64 ones asked for glibc
  2.39. The PyPI wheels are not affected (manylinux 2.28).
- The MCP tool's argument names `--include-raw-diff`, `--include-overflow` and
  `--clipboard` are accepted as CLI flags: they parse as `--with-raw-diff`,
  `--overflow` and `--copy`. git's `--staged` and `--cached` read as `--diff
  staged`.
- `--symbol` outside a git repository, or in one with no commits, names
  `--symbol` in its error rather than `--diff`.
- `--mode impact -o out.txt` (or `-f txt`) writes the impact text instead of
  exiting 2; a structured extension such as `.yaml` is still refused.

- Two methods of one name in one file (`A::new` and `B::new`, `A.run` and
  `B.run`) that call a changed function are two callers, not one row named
  `new` spanning both classes. In the text answer an implementer of a changed
  trait method reads "implemented by", not "called from".
- A table keeps the schema it is spelled behind: `stems.assets` and
  `library.assets` are two tables, so a migration of one no longer pulls in the
  other's model or queries. A name written without a schema is the one its own
  service's migrations give it, and meets only that service.
- The hook read a session's own edits off file times against its transcript: a
  file the inspecting call itself rewrote, one a peer's process rewrote after
  the session wrote it, the old paths of a renamed directory, and a peer's file
  written while a call waited to run all landed on the wrong side. `PreToolUse`
  and `PostToolUse` of each Bash call now read what the checkout holds before
  and after it, and the paths that differ are the session's, kept for the rest
  of the session. Calls the hook did
  not see keep the transcript's span.
- A push review covered the range a remote-tracking ref moved over, so a
  push a peer made in the shared repository meanwhile, or a second remote
  alias left behind, was reviewed in place of the line's own. It covers the
  `old..new` git printed for the push.
- A commit or push review of a wide change (about 50 files of a large
  repository) ran past the hook's budget, and the agent got a bare timeout
  line or nothing. The engine's deadline was a fixed share that started after
  the hook's own work and left its tail no time, and the ceiling dropped the
  partial answer the engine was rendering. The engine now gets its share of
  the time left, the hook waits a further 10 s for that partial answer, a
  partial answer names the changed files with no caller listed and the
  command that finishes the review, and a commit, push or pull request the
  review could not cover says which files it changes.
- A background line that could only merge claimed a commit another session
  landed in the checkout while it waited, and delivered it as a late
  review. A line claims only the reflog actions its statements can write,
  and not a commit another session's hook already took.
- A search over a glob path (`grep -n 'fn total' src/*.rs`) got no answer: the
  hook looked for a repository at `src/*.rs`. A glob now searches the directory
  it starts in, as a path search does.
- Impact counted a test file the repository holds but no link reaches (a
  crate's unchanged `tests/*.rs`) as no test in view, so an untested caller
  got no negative claim; any test file in the tree now makes the absence of a
  link a finding. Changed data files (`.csv`, `.log`, `.txt` other than pip's
  `requirements*`/`constraints*` and `CMakeLists.txt`) are no longer counted
  as "not followed"; an extensionless changed file (`Procfile`, `CODEOWNERS`)
  still is.
- A C-style loop counter (`for (let k = 1; ...)`) is no longer a definition,
  so a change on the loop line lists no `k`.
- A file generated from another (`GENERATED from src/x.jsonnet`) is not listed
  as a separate consumer when its source names the changed file too.
- An unresolved receiver (`x.impact`, `w.write(...)`) in a sibling project that
  has its own manifest and never imports the module is no possible caller of a
  definition in another project root.
- "Named by path": a sentence in a config's string (a JSON dump, a
  `description:`) is no consumer, and pages and templates rank behind scripts
  and configs so the cap drops them first.
- The readers of a changed key past the cap were counted under "Named by
  path", which then printed only `- and N more` while the key list showed no
  count. Each list now counts its own rows, in the Markdown answer and in
  `named.by_path` and `named.by_key`.
- A component loaded with `const Card = lazy(() => import('./Card'))` had no
  callers: the dynamic import now binds the module's default export, so the
  component it renders is a reference to it.
- A change deep inside a YAML block scalar (a dashboard's JSON in a ConfigMap)
  showed the head of the scalar when the budget could not hold it, and
  `--mode locate` pointed there. The changed lines now come first, with the
  unchanged lines between them counted.
- A changed YAML, JSON or TOML value that another file spells was reported
  "not followed" unless it held a camelCase or CONSTANT_CASE word. The value
  itself (`up{job="demo"}`, an address, an image, a path) is now searched whole,
  as the keys were, and the file that spells it is named with its line. A key
  of the typed key table (an environment variable, an image, a route, a table)
  names its readers through the table, which knows `{id}` and `<int:id>` are
  one route. A value is read as its file quotes it: a quote
  opens where a value starts (`["--queue jobs"]`, `FLAGS='--profile nightly'`),
  and compact JSON splits at its commas and after a quoted key, so a word is
  never searched with a quote or a neighbour attached. The
  value search is bounded: the smallest changes are searched first, at most 16
  terms from each config and 96 in all, and the configs left out stay "not
  followed" with their count named.

### Known limitations

- The commit hook does not review a range of more than 1,000 changed files: it
  says so, with their number and the command to run. On the command line a range
  of 2,000 or more may reach the time limit and print nothing; narrow the range
  or scope the question to a path.
- One run searches at most 2,000 edited or added definitions for callers; a larger
  change is answered up to that bound, and the answer counts the rest as not
  searched.
- A repository with very many Markdown files is slow to review.
- A file that parses into one large error block takes quadratically longer with
  its size, and a
  changed file of several megabytes can take minutes.
- A change of more settings keys than are searched says the key search was
  capped and names the file, not how many keys were left out.
- Parsing: some valid Bash is read as a parse error, and a top-level
  variable read in a script that does not source its file is named as
  unresolved, not as a reader. A Swift file with a multi-pattern `catch` is not
  read. A Go file with a syntax error is read in part, as is one valid file we
  know of; a
  `//go:linkname` that names a method is not followed.
- In a checkout shared by several agent sessions the hook can give a commit's
  review to the wrong session, and it can call a
  session's own commit one it did not make after a resume or a push in the
  same command.
- Not measured for this release: a check of the answers against the code the
  tests of real projects run, a comparison with 1.20.0 on a set of reported
  issues, and the time within which 95 % of reviews answer.

## [1.20.0] - 2026-10-22

### Changed

- The native binary, the Python CLI and the MCP server render the pack
  artifact and fit it to `--budget` with one engine function, measured on
  the text each delivers: one range, budget and format gives the same
  document from each door that serves that format (#507).
- YAML has one writer for both CLIs. A string a YAML 1.1 reader would take
  for something else (`off`, `y`, `=`, a date) is quoted, so PyYAML reads a
  symbol named `off` as a string; the native YAML changes style to match
  (double quotes where needed, literal blocks). The Python CLI's YAML now
  carries `commit_count`, `redactions`, an empty `fragments` list and the
  schema's key order.

### Fixed

- "Named by path" took a bare file name for the root file of that name:
  with a root and a nested `AGENTS.md`, a test reading `"AGENTS.md"` beside
  the nested one was listed for an edit of the root's, and named as still
  naming it when the root's was deleted. A root file's bare name now counts
  only when no other file has it (#644).
- The MCP tool fitted an answer to a `budget_tokens` above `max_tokens`
  and then refused it whole, or overflowed the client. The budget is now
  lowered to `max_tokens`, and the reply says so in one line (#645).
- The impact header counted symbols whose callers could not be resolved
  ("callers unresolved for 2 symbol(s)") without naming them, so the one
  such row read like the rest among many. It now names them, up to three
  (#506).
- The plugin hook missed commits whose verb it did not list, and misread
  whose movement it saw. It now records before any git line whose verb may
  record, and reads what landed from git's reflog. That covers `git am`
  (#607), an alias, and a git only `sh -c`, `bash -lc` or `$(…)` runs, in
  the cwd's repository. Each repository the line records in is reviewed,
  not only the first one that moved (#608). A push of one range to two
  remotes is one review with no "not analysed" note (#608). A ref only
  another session could have moved is not this line's: a commit line is
  never answered with another checkout's push (#618). A `cd <repo> && git
  commit` is never answered with what moved in the cwd's repository
  meanwhile (#556). A line run in the background, whose `PostToolUse`
  fires at launch, is reviewed at the session's next hook event, once
  (#617). A git only the shell runs, that recorded nothing where the hook
  looked, is said to be unread after it ran, not before. What landed is
  every entry git's reflog gained while the line ran, not its last one, so
  a reset, switch, stash or rebase after the commit on the same line no
  longer hides it (#508); a push from a work tree the same line then
  removes is read in the repository's main work tree (#642); and
  `python3 -c` source that spells `git commit` is no git the shell runs
  (#635).
- A commit whose review timed out or failed got no word from the hook,
  which read as a clean review. It now says which range was not reviewed
  and the command to run (#612, #613).
- Uncommitted work with untracked files was read as two trees. git grep
  searched only tracked files, so a new untracked class whose untracked
  test calls it read as "nothing calls them, no static test link". An
  untracked script naming a deleted path was also no stale reference. The
  working tree is now tracked plus unignored untracked files for every
  reader (#625).
- Impact answered a confident "0 callers" for what it never looked at. A
  function only an `.astro` page calls, a module a CronWorkflow runs by
  name, a name a template or config spells: none were searched, and the
  zero read as a verdict. A zero now needs a witness. A changed definition
  no traced caller reaches, whose name a file outside code spells, keeps
  its row with "callers may be missing: named in `<file>:<line>` (a file
  whose references are not traced)". A changed module named by its name in
  a config or in another runtime's script is listed under "Named by path".
  The header then reads "0 resolved caller(s) …, callers may be missing for
  N symbol(s)", not a bare zero. A document mentioning a name is no reader,
  and a name spelled in more than 12 such files is too common to count
  (#505, #613). A verdict also needs a model: a changed method in a
  language no binding model reads (C#, Ruby, C, PHP, …) whose only caller
  is in its own file read "nothing calls them", and the hook said the
  commit reached nothing; its callers are now unresolved, said so and
  named in the header. And a hedge needs reach: a file over the size cap
  that spells the name but never names its module (an unexported Go
  function, a private Java method, a module function of another package)
  is no "callers may be missing" (#591).
- A search for a name got an answer only when the pending change edited
  that name, so on a clean tree, where most lookups happen, the hook said
  nothing: 132 of 3,757 searches were answered in a week. A Bash or Grep
  search for a name diffctx can define is now answered as `--symbol`
  answers it (definition, callers, the tests that reach them), in at most
  200 tokens, once per name in a session, and only when it resolved a
  caller: a caller in a file no model reads would otherwise read as none
  (#337, #483, #628). A search the hook cannot place (`grep x $OUT/notes`)
  and a name with more than three definitions get no answer: the first
  was read as a search of the cwd's repository, the second printed the
  first two of 44 `main`s. The answer is for what the search seeks and
  where it looks: each name an alternation or `-e` searches for, up to
  three (#634); never a word inside a line of code (`^from models
  import`) or a file name (`AGENTS.md` is no search for `md`) (#643,
  #646); and only the definitions under the searched paths or called from
  them, so a grep of one file is not answered with a same-named symbol of
  another subproject (fj#95). The paths are the files its result names
  when it names any; an inverted search (`-v`, `-L`), one that found
  nothing, and a `git grep` of a revision other than `HEAD` get no
  answer: a subagent's searches of `origin/main` got 17 answers from a
  checkout 36 commits behind. Replayed on the 38 field searches the
  first version answered whose checkout still exists: the 12 answers
  about another name or another place are gone, the 22 exact ones are
  unchanged, and four also answer the second name searched.
- Subagents never heard that diffctx was installed: the standing context
  reached the root session only. The plugin now gives each subagent the
  same line at `SubagentStart` (#543).
- Under a tight budget, "Still naming a deleted or renamed path" was cut
  to a bare count while routine callers printed in full, though those
  entries were the answer's only definite defects. They now outlive every
  caller row, and their first entries are kept (#600).
- A capture, log or document over the size cap beside a code change made
  the whole answer "partial; callers may be missing". A file outside code
  holds no caller, so it is now named as not followed and the answer stays
  whole. Without a language it is listed as "other", not "code" (#626).
- Impact named a changed config, template, stylesheet, `requirements.txt`
  or `CMakeLists.txt` as reaching nothing: a file outside code was dropped
  from the answer when nothing named it by path, though nothing traced what
  reads its keys and values. It is now listed as `content_untraced` ("not
  followed"), and such an answer is not empty (#559). A prose document or a
  binary is still found by its path alone, and a comment-only edit reaches
  no reader.
- A method a supertype, an interface or the runtime calls — a Java
  `@Override`, a Kotlin `override`, a class implementing an interface, a
  Python `__eq__`, a Go method — read as "nothing calls them" when no direct
  caller was found, and a change to it as reaching nothing. It now says
  which route is not traced (#566). A private or static method keeps its
  zero.
- A changed document was never "named by path": a config or code line naming
  `docs/x.md` is now listed. A document naming it, an `@AGENTS.md` import
  included, is not: on every edit the same line would repeat (#563, #564).
- A name several files of a language without a binding model define (Java's
  `findOne`, `toReport`) lost every caller, the one in its own file too. A
  call inside the definition's own file is now that file's own, with the
  tests that reach it; callers in other files stay "not resolved", worded as
  the ambiguity it is (#538).
- The hook never deleted an expired marker: one machine held 26,000 of them
  after 13 days. A hook run sweeps them once a day (#569).
- The hook read text the shell never runs as commands: an issue body quoting
  `git commit` in a quoted here-document drew "did not analyse this
  command" (#534), and `--jq '.commit.author.date'` made a read-only line
  claim another session's commit (#575). A line is now read by a lexer that
  sets quoted data aside, and whether it records is read off its git
  statements.
- A review of this session's files left out every file the session rewrote
  through Bash (`sed -i`, a heredoc, `git rm`) and paired its edits with the
  committed text of its own neighbours. A changed file that last changed
  while one of the session's Bash calls ran is now its own; the files still
  read as committed are named, with the definitions whose callers they may
  hide (#453).
- The answer's header called a session's edits, a `git diff --cached` and a
  commit's index alike "the snapshot tree"; it now says which (#549).
- The run log is `hook-runs.log`: a pin at or below 1.18.4 cut `hook.log` at
  256 KiB and overwrote its previous rotation, erasing the newer binary's
  history (#555).
- Shell scripts read off the bash syntax tree: a library sourced as
  `"$(dirname "$0")/lib.sh"`, through `BASH_SOURCE` or a variable, or
  under a hyphenated name now binds its callers (#533); an extensionless
  script is analysed, and a call in a quoted command substitution or after
  `time -p` is a caller (#541); a broken parse hedges only the names in the
  span it could not read (#521). A source no file resolves, or two files
  resolve, is said to be unresolved or ambiguous, never a zero.
- SQL `CREATE [OR REPLACE] FUNCTION|PROCEDURE|VIEW [schema.]name` is a
  definition and `[schema.]name(` a caller; comments and strings are no
  code, a dollar-quoted body is, and an unqualified call is left to the
  search path (#459, routines and views).
- Python imports in tests resolve through pytest's `pythonpath` (pytest.ini,
  pyproject, tox.ini, setup.cfg) and a `conftest.py` that extends
  `sys.path` (#553, #573), and through a uv project's path and workspace
  sources; a package's `__init__` re-exports are read (#557). A test
  that imported its module that way linked to a same-named module instead.
- Python: a method only a dispatch route reaches counts as tested when its
  class is (#578); a nested `def` is local, so no unread file is searched
  for its callers (#546, Python half); a removed definition is read off the
  base's syntax, so a parameter or docstring word of the name is no caller
  (#536); a field read through an instance a module builds at top level
  (`settings = AppSettings()`) is a use of the field (#400).
- Swift and Java calls resolve through the binding model Kotlin uses:
  typed parameters and fields, `x?.m()`, `self.m()`, implicit self,
  `guard let`/`if let`, extension members across files (#526), and a Java
  receiver typed by its field among same-named methods (#335, Java half).
  A receiver nothing types is a "possibly called" caller.
- A declaration in a test file is no public or removed API contract; a
  Gradle `testFixtures` source set and a `testing` package of main sources
  still are (#517).
- A file parsed with errors hedges only the names spelled on the lines it
  broke on, not every name it spells (#537, our half; the trigger is the
  pinned Swift grammar).
- Removing a binding a module exports — `export const f = () => …`, a
  Python module constant, a Rust `const`/`static`, a Go package-level
  `const`/`var` — answered 0 callers and no removed API; the readers that
  break are now named (#491). Go reads removals through its package and
  import model, so another package's own constant of the name is no reader
  and a declaration moved within its package is not removed.
- Rust callers resolve through a binding model: `use` imports and aliases,
  `crate::`/`super::`/`self::` paths, methods through typed fields,
  returned and aliased values, a function passed by name
  (`.and_then(f)`, #594), and a constant read by its own file's functions
  (#503, Rust half). A same-named local or imported function shadows one
  elsewhere, and an `impl X` header is no caller of `X` (#548). A move
  every importer follows, or a method moved to another `impl` of its type,
  is no removal (#540). A private item is hedged only by files that can
  name it (#599).
- A Kotlin removal from a renamed file names the base path its lines belong
  to (#540).
- JS/TS: a bare `&` in JSX text no longer marks a valid file "parsed with
  errors" (#531); a default import stands only for its module's default
  export, so `--symbol` lists no file that never names the symbol (#558);
  `self.x =`, `globalThis.x =`, `window.x =`, `module.exports.x =` and
  `exports.x =` define `x` (#426); module bindings in modules and in a
  page's scripts, interface and class members, and functions nested in a
  long factory closure are definitions (#420, #488, #554, #577); an HTML
  `<script type="module">` imports like a module and an import of a symlink
  reaches the file it names (#372, in part). A function nested in a long
  body is no longer dropped as a duplicate of the chunk holding the same
  lines, in every language.
- YAML output escapes what falls outside YAML's printable set: a file
  holding U+FFFE or U+FFFF made both writers emit a document every YAML
  reader rejects.
- A run of a diff is layout only when the syntax tree of both whole files
  is the same once a formatter's rewrites are taken out; a dedent out of a
  block, a tuple's comma, ASI's `return` split, a rune turned string, a
  regex's space, string content and an import alias swap read as
  formatting, and impact skipped the definition (#442, a regression since
  1.18.4).
- A coverage block the fit or the raw-diff path added after the run names
  its resource counts as `unknown` instead of reporting zeros (#550).
- `--symbol` reads every file naming the symbol under the raised cap, so a
  module over the size cap no longer hides a caller or subclass; a caller
  whose test file is over the cap names that test (#542).
- A changed Astro content-collection entry lists the `getCollection` /
  `getEntry` calls reading its collection (#432).
- A call inside a sub-fragment of a long function is the function's call,
  with the function's test link (#579); a Kotlin expression-bodied helper
  (`fun client() = ApiClient(…)`) types the calls made on it (#562).
- tree-sitter-swift 0.7.4 parses `as? T ?? default` in a trailing closure,
  which 0.7.3 read as a broken file (#537).
- A build no release pipeline made says so: `diffctx --version`,
  `diffctx-mcp --version`, the MCP server's reported version and every
  hook log line read `X.Y.Z+source`. A `uv tool install` of a checkout
  satisfies the plugin's `==X.Y.Z` launch, and its runs read as the release
  (#570).
- The MCP server no longer warns that `mcp` is the subcommand when a client
  launches it in a repository with an `mcp/` directory; the hint is for a
  terminal (#571).
- Impact counted what it had not looked at as a clean zero in more places:
  untyped reads (#399), builtin and literal receivers (#389), code embedded
  in shell scripts (#427), names too common to trace (#430), and callers the
  graph's edge cap dropped (#547, #552) are now counted or named. The header
  counts untested callers only beside a caller (#493).
- Callers by language: a Python assignment or attribute a method sets is a
  definition, a returned receiver is a possible caller and a test importing
  through `sys.path` reaches the module (#398, #477, #525); JS/TS uses are
  read off the syntax, with glob imports and Vite `resolve.alias` (#357,
  #504); a Rust inline `#[test]` is a test link (#528), one trait's
  dyn-dispatched methods fold into one line (#545), and a module split's
  re-exports are not removals.
- `named_by` lists the lines that run or ship a changed file by path (#393,
  #523).
- The hook answers a recording line from git's record (#527), reviews a line
  whose last command fails (#532), says once when a newer plugin is
  installed beside an older pin, and every `hook.log` line names its version
  (#524).
- The Windows test worker crash was pytest-timeout's thread method exiting
  the xdist worker; the dependency is gone (#529).
- A budget-bound `-f json`/`-f yaml` artifact from the Python CLI was cut by
  position: production before docs, and the rewrite of a multi-fragment
  file before its one-line bumps. A changed fragment is now shortened before
  it is dropped, so a larger budget never shows less of the change (#438).
- `--with-raw-diff` no longer spends `--budget`: the patch is not charged,
  as documented, and the selection under a binding budget is the same with
  and without it.
- The plugin's hook launches the pinned package with no environment
  assignment, since `diffctx hook` reads the `CLAUDE_PLUGIN_ROOT` Claude
  Code already exports, and its version variable is no longer named `pin`.
  The plugin directory has flagged every main-branch plugin since the change
  that introduced both as reading a credential; whether this clears the
  finding is read off the next directory scan (#565).
- "Review my last commit" with the plugin loaded never reached impact: the
  review skill asked only for the code (`pack`), and the session context
  named only commit and push. The skill now asks for impact first, and the
  session context names the review route. On the plugin's review eval, runs
  with the plugin reach impact 3 of 3 times, up from 0 (#551).
- The weekly channel check names every release tag that `main` does not
  reach and every tag whose release is missing or a draft: a consumer pins
  the commit a tag first named, and a moved tag strands it (#500).
- A removed definition's markdown row read like a live one: its range is in
  the base file, so a reader found the next definition there and its caller
  read as calling something still present. The CLI answer and the hook's
  block now print `path::name (removed; was 5-6)` (#598).

## [1.19.1] - 2026-10-14

### Added

- Go callers come from syntax facts: a package is its directory, an import
  binds it by the path `go.mod` gives it, an alias or a dot import names it,
  an unexported name never leaves its package, and a method call resolves
  when the syntax states the value's type (a receiver, a parameter,
  `x := &pkg.T{}`). A same-named function of another package, a struct
  field, a local and a string are no longer callers (#506).

### Fixed

- Module-level calls are listed beside a function-level caller in the same
  file (#449), and a caller split into chunks spans every call site (#472).
- A call inside a function's local `const` names the function as the caller,
  with its test link, not the local (#452).
- `async function` and generator functions are JS/TS definitions: a call
  from the same file read as "nothing calls them" (#481).
- Shell functions are called from their own script's body and from scripts
  that source them; a script calling its own `run_tool` read as no caller
  (#497).
- Callers of a removed definition keep their test links; a removed `pub fn`
  of a private Rust module or a binary is no removed API; possible callers
  are shed before contracts, and the header counts every caller found and
  every one without a test link at any budget (#413).
- `--full` reads under the run's deadline and names it, instead of exiting
  with "files over the size cap" when a git read stalls (#439).
- A tree the hook builds from the session's edits is "the snapshot tree",
  not "staged changes"; prose beside migrations is no schema contract; the
  hook asks to check callers only when it lists some (#463).
- `selftest*` files are tests (#428).
- Deleting a module of tens of thousands of definitions no longer overflows
  the argument list of the name search: the names go to `git grep` through a
  pattern file, and the callers are found instead of a failed read (#440).
- The search hook reads `git grep PATTERN REV -- PATH`'s revision as one,
  not as a directory outside any repository (#486), and a qualified search
  word (`tests.direct`) searches for its last name, not its qualifier
  (#402).
- A line the change itself wrote about a deletion (a changelog entry, a
  comment) is no stale reference, and a path that ends a sentence still is
  one (#456).
- A private Rust function removed in favour of an imported shared one has
  no callers: a private item is reachable only from its own module and the
  modules beneath it, a `use` from another module binds a file's calls
  there, and a `use` line is no reference (#519).
- The search hook answers a pattern branch only when it names exactly one
  identifier: a grep for a line of code is no search for each of its words
  (#402).
- A changed constructor (`__init__`, `constructor`) is called by its
  class's name: `cp.Model(…)`, `Model(…)` and `new Store(…)` are its callers
  (#318).
- JS/TS class methods, object-literal methods and a store's actions built
  inside `create(...)` are definitions with callers — through `this`, a typed
  instance, the object, or possibly any receiver (#444, #473); a call wrapped
  in parentheses at module level is a caller, and a call inside an anonymous
  arrow belongs to the definition around it (#520); a component reached
  through `lazy(() => import(…))` or `await import(…)` is referenced there
  (#479); a workspace package's specifier (`@scope/core`) resolves into its
  source (#474).
- Python: a pytest fixture is called by the tests and fixtures that take it
  as a parameter (#401); an `Any` receiver and an object from a factory
  classmethod are possible callers (#425).
- Java: a method calling a sibling of its own class with no qualifier is a
  caller (#496). Rust: a local closure named like a changed function is no
  caller of it (#391).
- A file over the size cap that names a changed definition is said as a
  place callers may be missing, instead of the answer reading complete
  (#484); a file of another runtime that breaks its parse is no such hedge
  (#521).
- A hand-written "do not edit" header no longer marks a file generated;
  a generator's header still does (#411).
- The native CLI refuses `--symbol` with another `--mode` named outright,
  reads `PATH` in `--symbol PATH:NAME` from the path it was given, and parses
  the watchdog override as the Python CLI does (#410).
- A file that declares a removed definition's name itself calls its own,
  not the removed one: deleting a private `declared_name` in one Rust file
  listed another file's calls to its own `declared_name` as broken callers.

## [1.19.0] - 2026-10-14

### Added

- Kotlin (`.kt`, `.kts`) parses with tree-sitter, through
  `brokk-tree-sitter-kotlin` 0.4.6 — the fwcd grammar as its maintained fork
  publishes it, since fwcd's own crate still pins tree-sitter < 0.23. On
  1,036 real files it lost no declaration and broke on none;
  `tree-sitter-kotlin-sg` 0.4.1 silently dropped seven classes (a bodyless
  annotated class swallowed the next one) and `tree-sitter-kotlin-ng` broke
  whole classes on a `get(...)` call. Classes, interfaces, objects,
  companions (`Companion` when unnamed), functions, extension functions,
  secondary constructors (named after their class), properties (a property
  spans its getter and setter; a local `val` is not a member) and type
  aliases become fragments (#303). This reverses the 1.7.0 removal, which
  dropped `.kt` read through the Java grammar, not a Kotlin one.
- Kotlin has a binding model, read off shared syntax facts (one parse per
  blob, shared by the fragmenter, `--symbol` and impact): a use binds through
  its import or alias, the declared package (not the directory), the
  receiver's declared type — a local, a parameter, a property of the class
  or of a source-visible base class, a constructor or a function with a
  written return type, called plainly or on a typed name
  (`val x = repo.find(id)`) — an object or companion qualifier, or the
  implicit `this`, which in an `inner class` reaches the outer instance too.
  What the syntax cannot settle stays a candidate with its reason
  (`receiver_unresolved`, `overloaded`, `wildcard_import`, `dispatch`,
  `project_dependency_unknown`); `internal` stops at the project, which its
  test source set shares. Callable references (`Obj::f`) are references,
  implementations of a changed abstract member are their own relation, a
  removed declaration is found by comparing the file's declarations at the
  base and the head, and a public contract changes when the header does —
  parameter defaults and all. In the context graph a Kotlin member use links
  only to the definition it resolves to: a candidate suggests, it does not
  link.

### Security

- Impact and `--symbol` no longer name a withheld file that refers to the
  change. 1.18.4's fix covered the changed side only: a file under
  `.diffctx/ignore` or with a secret name that called a removed definition or
  named a deleted path still appeared as a caller or a stale reference. The
  withhold policy now applies inside the `git grep` readers, so every surface
  gets only admissible files, and the files a read withheld count toward
  `withheld_files`. The header says "N file(s) withheld by ignore rules"
  rather than "N more", since they need not be changed files.

### Fixed

- **`A..B` is what `B` changed since it forked from `A`**, in every mode and
  at every entry point (CLI, MCP, the hook, the Action): the range resolves
  once to the merge base and `B`'s commit. Read as two trees, a base that
  moved on after the fork put its own later commits into the change as
  reverts — a PR's target branch in the Action (#485), a remote-tracking
  ref a `pull` on the same line had just moved in the hook (#462, which now
  also measures a push from where the push itself found the ref). The
  Action deepens a shallow checkout until the fork point is known, and says
  so when it is not. Histories with no common commit keep git's two-tree
  reading.
- A range is answered from its snapshot alone. The Helm chart root was
  probed on the disk, so a working tree without the range's `Chart.yaml`
  dropped the chart's templates from pack and locate (#408). A snapshot
  read that failed — out of time, cancelled, a broken stream — read as an
  absent file and now names its limit; a snapshot listing that failed no
  longer hands discovery or the token cache the working tree's files in its
  place (#443).
- The changed-file count of uncommitted work is what git would commit.
  Untracked files are analysed as before but named apart (`untracked_files`,
  "2 changed file(s), 1 untracked"), and an untracked binary — a local
  database, a build artefact — is no source change at all; two `.db` files
  and a notes file read as "5 changed file(s)" for a 2-file edit (#418,
  #423). A search for a name defined only in an untracked file is answered
  with its callers, as the inspection that follows already was (#448).
- `--full A..B` listed a file the range deleted, or renamed away, as
  changed and showed its old body read from `A`. One rule now names what a
  range's head no longer holds, for every mode; staged pack, `--full` and
  locate are pinned to read the index alone, renames and mode changes
  included (#409).
- A one-second impact run ends near its second: the loops over input-sized
  lists (stale-reference lines, unanalysed and namer files, test edges)
  iterate through the deadline instead of polling it by hand, and the
  stale-reference loop, which had no poll, ran such a run to 4.5 s (now
  1.04 s, #510). A deadline that loop hit is named in `limits`; it was read
  before the loop ran, so a run that had dropped its stale references
  looked complete. `DIFFCTX_TEST_DEADLINE_AFTER_POLLS=n` stops a run at its
  `n`th poll, so tests stop it at every point without racing the clock,
  and a corpus case its deadline stopped says so instead of failing on a
  score (#390).
- A call inside an f-string replacement field (`f"{fence(text)}"`) or a
  template-literal substitution (`` `${formatBytes(n)}` ``) is a caller. The
  hand lexer that impact and the binding resolver read code through
  blanked every quoted byte, interpolations included, so both read
  "0 callers" (#460, #475). Comments and string literals now come off the
  file's grammar, interpolations kept, in every language with one; the
  lexer and its special cases (`//` as floor division, a Rust lifetime,
  `*` block-comment lines) are gone (#506).
- A removed definition is one the file declared at the base and does not
  declare at the head, both read off the grammar. Read off removed lines by
  regex, a Rust tail expression `Err("zero")` became a removed member named
  `Err` with every `Err(` in the crate as its callers, a bare `int(text)` in
  a Python method a removed `int`, and a private function next to an
  `impl` a removed API (#515, #458). A member is as public as the class or
  interface it sits in, by nesting, not by the nearest class above it.
- A caller of a removed definition is code that can still reach it:
  through an import the binding model resolves to the file it left (a
  removed member through its imported class), else from the same runtime.
  By name alone, `subprocess.run`, another file's own `run`, a shell `die`
  and a TypeScript `test.describe` were callers of a deleted Python script's
  functions, and the import line was a second caller (#470, #471, #458,
  #450). Files the range deleted resolve as files an import still names.
- A dependency bump is a change: impact names the lock files a range
  changes (`lockfile_changes`) and never answers "No changes to analyse" for
  them (#495).
- The hook's search pre-filter in the plugin script read the session's
  cwd, not the Grep's own `path`, and ignored untracked files, so a search
  over a pending change elsewhere never reached the binary. `bash -lc
  "git commit …"` and `$(git -C r commit)` are named as unread rather than
  logged as no trigger; reminders and gate denials are logged as such. A
  cache directory the hook cannot write falls back to the temporary
  directory instead of silently rerunning every preview (#407).
- Before a commit or push the hook says what it did when it has no impact
  to show: one line when the change reaches nothing outside the diff, and
  one when it could not read the command (a git inside a subshell, a `cd`
  it cannot resolve), with the command to run instead. Silence then means
  the hook did not run, not a clean review; the hook log keeps tens of
  thousands of runs so an audit reads a whole session (#464).
- The MCP tool timed out at 300 s on a monorepo range the CLI answered in
  four seconds (#457), for two reasons. It widened a subdirectory
  `repo_path` to the whole repository; it now analyses the directory asked
  about, as the CLI does with the same path. And impact grepped every
  removed name as a fixed string in every file, so a deleted `call` matched
  each `callback` in the repository's data and the run never stopped
  (#413): the grep now reads whole words in code files only, at most 20
  lines a file, and a name on more than 500 lines is answered "too common to
  trace by name" instead of listed.
- Impact is fitted to its cap on the text the reader receives: markdown was
  shed against the size of its JSON, so a 148-token answer cited a
  2000-token cap and lost its contract block; an omitted count printed
  under the previous list's heading (#451). `--budget` (CLI) and
  `budget_tokens` (MCP) set the cap, which stayed 2000 whatever was asked,
  and a shed answer says which flag lists the rest (#466).
- The MCP tool's refusal of `symbol` together with `diff_ref` or
  `fragment_ids` names the call that answers: drop them and ask in
  `mode="impact"`, which looks the name up in the working tree (#499).
- Impact no longer reads "not examined" as "nothing there". A failed `git
  grep` or file listing marks the run partial (`read_failed`) instead of
  dropping the removed definition's callers and the stale references with
  exit 0; a failed snapshot listing no longer falls back to the working
  tree. A changed code file over the size cap or unreadable is named in
  `unanalysed_files` (it answered `"empty": true` while pack said
  `file_too_large`). Limits follow pack's rule, so the contribution and
  total-byte caps, which drop callers, are named; the per-node edge cap
  every repository trips still is not. A caller whose edge that cap cut
  faces the same tests an edge would have and stays a caller (`--symbol`
  answered "0 callers" for a function its route handler calls). A
  definition changed only in comments, formatting or position is listed
  in `layout_only` and the answer says its callers were not traced, where
  it said "No resolved static callers"; the hook's search answer says the
  same instead of claiming none. Under a limit, "nothing calls them" reads
  "no caller found in this partial run". Unparsed files that name a
  camelCase definition are disclosed: identifiers are stored lowercased,
  and the lookup compared them as written.
- Impact no longer calls a definition whose only callers are inside the diff
  one that "nothing calls": a helper extracted from a function the same
  commit changes read as dead code, on 62–75% of that list across three
  ranges of this repository. Such definitions are listed under "Changed,
  called only from inside the diff, no static test link" and in the new
  `untested_called_in_diff` field; an in-diff source counts when it passes
  the tests any caller passes. 1.18.3 never printed the clause, so 1.18.4
  added the false statement (#441).
- A control statement removed from a method body is no removed member:
  `match (a, b) {` in a Rust `impl` read as a removed API `match`, and
  every file spelling the keyword became its caller. `when`, `try`,
  `synchronized`, `using`, `lock`, `fixed`, `foreach` and `elseif` are
  filtered with it (#492).
- Impact looks a fragment id up as the fragment, not as the signature
  variant that shares its id when the signature spans the whole fragment: a
  Kotlin class whose header ends in `) {` answered `--symbol` with "0
  definition(s)".
- The JVM builder links an owner-qualified short member (`UI.DP`) to its
  declaration. Names under three characters never linked by name, so a
  constant read through its object was missed.
- A JVM framework annotation registers what it annotates and nothing else:
  a class-level `@Component` or `@Service` no longer marks every method a
  registered entry point (which hid its missing test link); method-level
  entry points (`@GetMapping`, `@Scheduled`, `@Bean`, …) count only when the
  file imports them from a framework package.
- Impact names a caller by its whole definition, not by the signature
  variant the graph linked: a use in the body — a constructor call after a
  long parameter list — was dropped from the caller's sites.
- A name shared across runtimes no runtime crosses is neither a caller nor
  a test link: a Kotlin test no longer reads as guarding a Swift function of
  the same name, and a Kotlin or Swift spelling of a Python or TypeScript
  name is not its caller. JVM languages still call each other, JavaScript
  its HTML and components, Swift and Objective-C their C (#487, #458).
- A changed symbol whose name is spelled in a file in view that did not
  parse cleanly lists that file (`missed_in`, "callers may be missing")
  instead of reading as one nothing calls (#454).
- JVM tests pair with their subject the way JVM projects name them:
  `FooTest`, `FooTests`, `FooSpec` and `FooIT` beside `Foo` are discovered
  and linked in both directions, and `src/<set>/<java|kotlin|scala|groovy>/`
  is a source root, so a test importing `com.acme.Foo` reaches
  `src/main/kotlin/com/acme/Foo.kt`. A related test file is not a guard: a
  method its tests never call keeps "no static test link".
- `--symbol Owner.name` reads Kotlin's owners and receivers from the syntax:
  `String.pad` names the extension, `Worker.Companion.create` the companion
  member; and the declaration search that keeps a capped query's definition
  file knows `fun` and `typealias`.
- A Kotlin type the text declares at the start of a line but the parse did
  not read — a grammar's silent misreading, with no error node — marks the
  file analysed only in part (0 of 1,036 files in a Kotlin codebase with the
  shipped grammar; local classes count as read).
- The parse outcome is recorded when the fragmenter parses a file, not
  inferred from the fragments that came out: a file that parsed with errors
  is reported as analysed only in part even when a definition survived, and
  a timed-out parse is named as such.

- Impact names the changed code files it could not read for definitions —
  no grammar for the language in this build, or a parse that broke — in its
  header and in `unanalysed_files`, and never calls such a change empty: a
  Kotlin-only commit read "0 callers outside the diff" and the commit hook
  stayed silent (#454). A script that parses cleanly and defines nothing is
  not listed.
- `--symbol` no longer answers only "no definition found" when the files
  naming the symbol were read as text: it names them and the reason, so an
  unparsed definition is not mistaken for a missing one (#454).
- Locate's `unparsed_files` uses the same test: code with no grammar in this
  build (Kotlin, F#, Fortran) or a broken parse is listed and lowers
  confidence; a script that parses cleanly and defines nothing (a
  `build.gradle.kts`, a Python script of top-level statements) no longer is.
  Data files (`.sql`, `.toml`, `.txt`) stay unlisted (#330).

### Changed

- **Plugin hook: a commit, merge, cherry-pick, revert or push is reviewed
  from what git recorded, once the line ran** — read off the reflog (`HEAD`'s
  last entry, a remote-tracking ref's "update by push"), never predicted
  from the command text. The prediction took fifteen parser commits in
  nine days and still reviewed another session's staged file for
  `git commit --pathspec-from-file` instead of the paths the commit took
  (#508). A loop, `xargs`, `git apply --cached`, `git --git-dir … commit` or
  an escaped quote now stage what they stage, and the review says what the
  commit took (#405, #436). A commit of a change already shown gets a
  one-line pointer instead of silence (#501); a push of several refs
  reviews the first and counts the rest; a `--squash` merge is reviewed by
  the commit that records it. `L=/abs; cd $L && git commit` follows the
  variable the line sets (#422). The opt-in strict gate still reviews
  before git runs, and only what needs no prediction: the index a plain
  `git commit` records; a commit line that stages for itself is denied with
  the instruction to stage as its own command. Without the gate the impact
  now arrives with the commit's result, which is when Claude Code delivered
  the old preview too (#429).
- Claude plugin: the MCP server and the hooks launch `uvx diffctx[mcp]==X`
  with no other option, and `plugin/uv.lock` pins the release's whole
  dependency tree with PyPI hashes, the shape the plugin directory reads as a
  locked launch ("Launcher lock invalid" before). `constraints.txt` is gone:
  uv resolves diffctx's dependencies within their declared ranges, as every
  other uvx install already did.
- CI and the pre-commit hook run the `impact`, `hook`, `bindings`, `staged`,
  `git_faults`, `in_memory` and `context_schema` test targets, which no gate
  ran before.

## [1.18.4] - 2026-10-07

### Security

- Impact no longer names a file the run withholds (`.diffctx/ignore`, a
  secret name): a definition removed from it, its deletion or its rename
  reached the answer while pack reported only a withheld count.

### Changed

- The MCP server runs on the MCP Python SDK 2.3 (`mcp>=2.3,<3`): it answers
  the `server/discover` probe Claude Code opens with, instead of rejecting it
  with 31 validation errors on every connect, and still accepts every
  `initialize` revision back to 2024-11-05 (#366).
- `ChangeClass` gains `layout`: a file whose diff changes only whitespace,
  comments, quote style, trailing commas, semicolons or import order. Pack
  ranks it with `mechanical` (#370).
- `diffctx graph --level file|directory` now applies to `-f json`, `-f
  graphml` and the `--summary` counts; without `--level` they stay per
  fragment (#352).

### Fixed

- Plugin hook: the commit is previewed as the index it will start from — the
  line's own `git add`/`git rm` replayed on a copy of the index, `-a`, a
  pathspec with `--only` semantics, `-i`, `--amend`, a first commit, a linked
  worktree — instead of the whole working tree; a here-document message is no
  pathspec; a multi-commit cherry-pick is reviewed whole; `cd ~/repo` is
  followed; a diff written to a file is no inspection; an empty answer stays
  empty after the commit lands (#384, #373, #380, #377). The session hint
  names `--symbol` again (#379).
- Impact: the header counts every caller its lines call untested, says
  "callers unresolved" instead of "0 caller(s)" when no binding model could
  resolve them, says when the run stopped early, and counts changed
  definitions no test reaches (#386, #387, #335). A caller registered by a
  decorator (`@register_node`, `@app.route`) is no longer called untested
  (#388). Adding fields or parameters with defaults collapses the call sites
  into one signature-compatible line (#388); formatting- or comment-only edits
  are no contract and list no callers (#370). An unchanged caller in a changed
  file is listed (#362). `pub` inside a `pub(crate)` module is no public API
  (#359); a script named for a schema is no schema contract (#374). A deleted
  path is matched by its path, a relative path, its module name or a
  basename no other file has, never by a bare word (#369, #383). A removed
  member and the remaining `?.()` calls to it are reported (#367).
- Impact on a large changed module took 74 s on one core; per-file indexes and
  memoized test links bring it to 4 s with byte-identical output (#385). The
  Python CLI's watchdog waits the binary's 30 s grace past `--timeout`, so a
  run that stops at its deadline answers partially instead of exiting 124
  with nothing (#382).
- MCP: `diff_ref="HEAD"` is documented as the uncommitted work, and a clean
  tree answers with the hint that `HEAD~1..HEAD` is the last commit (#368).
- Selection: changed code is placed by evidence tier (production, tests,
  config and docs, mechanical or layout edits, generated files) and by how
  densely each piece carries the change, not cheapest-first; a core the
  first pass could only place as its signature stub gets its body when the
  difference fits (#296, #327). A Django migration ("Generated by Django")
  is no longer a generated file ranked last (#311).
- Graph: a range's own commits no longer vouch for its files in the
  co-change channel, which now links two files once, representative to
  representative (#340). The tags fallback no longer links files of a
  language its own builder parsed (a stdlib module name, a keyword); a key
  most config files carry (`workflow_dispatch` in every CI workflow) links
  no source file to all of them (#286, #297); a setting spelled whole
  (`database_url` in two of four environment files) still links its reader.
  A bare `--diff X` or a time window reads history only up to its base.
- Imports that spell paths resolve through one rule — next to the importing
  file, then from the root, `..` folded: Nim `import vendor/palette`, Nix
  `import ../vendor/palette.nix` (and a directory's `default.nix`), Ruby
  `require_relative`; OCaml `open Palette` links `palette.ml` (#285). A
  TypeScript import resolves with the nearest `tsconfig*.json`, its relative
  `extends` folded in, not only the root one (#372).
- Plugin hook: `merge --squash`, `merge -S` and `cherry-pick -S` keep their
  target; a pathspec commit previews the paths the index knows, never an
  untracked file under them; `git apply`, `update-index`, `read-tree` and
  the like before a commit preview the working tree; a step in another
  repository stages nothing; the preview reads a copy of the index, so a
  held index lock neither blocks it nor is taken; a first commit is checked
  once it lands; a manual run that found nothing leaves no reminder;
  `git status && git diff --cached` reviews the index; the `impact_gate`
  option no longer silences PostToolUse answers; merging the branch's own
  upstream (`git merge --ff-only origin/main`) is silence.
- Impact: a definition moved to another module names the importers of the
  old one; removed methods are found in classes split into fragments, and
  `def self.x`, `func (r T) x`, `const x = () =>` name `x`; a deletion below
  a definition does not change it; a lexical test or caller link stops at
  a sibling project's manifest; a function nested in another has callers
  only inside it, and an untyped `x.name` attribute read is no possible
  caller. Formatting-only detection keeps a docstring
  that is not one, and no longer calls a change layout when it moves a line
  out of its Python or YAML block, drops a one-element tuple's comma, edits
  a mid-word `#` (`${#a}`), or removes a `;` before a line starting with `(`
  or `[` in JS/TS. Compatible extension requires the new field to be
  appended, and a relative path to a moved file is a stale reference.
- `--symbol` accepts `Owner.name`, `Owner::name` and dotted names; a
  malformed one exits 2 in both CLIs, and over MCP a malformed or unknown
  symbol is a refusal the agent can read, not "Error executing tool"; a
  name in more than 256 files keeps its definition past the cap.
- The Python budget fitter drops a `layout` witness with `mechanical` ones
  and ranks `unknown` with content, as the native CLI does.
- Release: post-publish smokes wait until both pip and uv resolve the version
  and fail with a named error after 10 minutes; dispatched runs are found by
  dispatch time (#364).
- Plugin hook: a path git cannot hash (an untracked nested repository, a
  moved submodule) no longer turns the answer into silence logged as
  "clean"; a multi-commit cherry-pick touching a non-UTF-8 file is reviewed;
  a `cd` that a search printed is not taken for where it ran. `--diff staged`
  writes a copy of the index, so a held `index.lock` is no "unmerged entries?".
- Impact: a Rust type and its `impl` blocks are one definition with its
  callers, a trait method is reached through its trait (`Display`, not
  `std`), and an unresolved name counts definitions, not "files" (#403).
  Python `//` hides no call; a root `"baseUrl": "."` resolves bare
  specifiers and overlapping `paths` take the longest prefix (#414). A
  non-ASCII path, a `diff.context` setting, a deleted call statement, a
  deletion right under a caller, a column-0 line removed from a body and a
  call still naming a moved Rust function's old module no longer hide or
  invent callers; a body call gaining an argument and an added `__slots__`
  are not signature-compatible; `pub mod r#type;` and an attributed
  `pub mod` are public; a same-language sibling module importing the
  qualified name keeps its test link. `--symbol Owner.name` answers only for
  that owner, and `PATH:Owner::name` parses. A call spread into an object
  (`...workboxPolicy({..})`) is a call, not a member access: four Vite
  configs read as zero callers.
- Impact counts the files the run withholds instead of reading them as
  nothing: the header says `N more withheld by ignore rules` for a range and
  `N file(s) naming it withheld` for `--symbol`, and that their calls and
  tests were not read (`withheld_files` in the JSON) (#392).
- Impact: a definition moved within its file with its text unchanged lists
  no callers, as a formatting-only edit does; moved and edited, it still
  does. `@value.setter`, `@attr.s`, `@define`, `@enum.unique` and Lombok
  annotations shape a definition and register it nowhere, so an untested
  setter reads untested instead of "registered by" (#414).
- The CLI and the MCP server report only the engine's own "nothing defines
  it" as a refusal; a `KeyError` or `IndexError` is an internal error with its
  traceback. Git output is decoded as UTF-8 on every platform.

## [1.18.3] - 2026-10-04

### Added

- `--symbol NAME` (or `PATH:NAME`) and the MCP `symbol` parameter: impact
  without a diff — where a name is defined, who calls it, and the tests that
  reach each caller, including calls from its own file. The questions an agent
  asks before it has changed anything used to have no answer but `grep` (#336).
- `--diff staged` (also `--diff=--cached`) and MCP `diff_ref="staged"`: the
  index captured once as a tree is the whole current side of the run — the
  changed files, the callers, their imports, the test files, the stale
  references — whatever the disk says. An unborn branch is diffed against the
  empty tree of the repository's object format, an unmerged index is an error,
  an empty index diff reads "No changes to analyse.", and impact names the
  snapshot (`index_tree`, "staged changes (index tree …)") (#354).
- `diffctx-mcp --version` / `-v`, and `diffctx mcp --version` (#334).
- Plugin hook: a grep/rg/ag/`git grep` or Grep-tool search for a name the
  pending change edits is answered once with that name's callers and tests,
  or one line saying nothing outside calls it (#337). Every hook run, and a
  launch that never reached diffctx, leaves one line in
  `<cache>/diffctx/hook.log`, so a silent hook can be told from a failed one (#338).

### Changed

- Impact resolves callers through import bindings in Python and JS/TS
  (#343, #344, #349, #353). A reference is a caller when the import it goes
  through lands on the changed file — relative and absolute Python imports,
  `import … as`, `from … import … as`, package re-exports, ES imports,
  `require`, `export … from`, and `tsconfig` `paths` read as data; a method
  call when its receiver is `self`/`this` in that class or a subclass, the
  class itself, or a variable constructed or annotated as it. Same-named
  modules (`shop/pricing.py` vs `legacy/pricing.py`, two `App.tsx`), duplicate
  source roots and unrelated receivers (`update.message`) no longer pass, and
  an alias call (`took()` for `elapsed`) does — in the graph too, so pack and
  locate see it. A reference whose import or receiver cannot be resolved is a
  possible caller (`evidence: "candidate"`, `reason`), listed after the
  resolved ones and counted in the header; other languages keep the name
  model and say so. A call through a parameter shadowing the import is not a
  caller; passing a function on is a `reference`; the chunks of one function,
  and a file's module-level code, are one caller with its `sites`.
- A name defined in many files of a language without a binding model, and a
  Rust method implementing a trait (reachable through `dyn Trait`), say
  `callers not resolved` instead of being dropped; a qualified `--symbol
  path:name` resolves whatever the global definition count. An empty impact
  reads "No resolved static callers outside the diff in the analysed scope."
- Plugin hook (#342): an answer is keyed by its result identity — the
  analyser version, the checkout, the base commit and every changed path's
  final blob id — so every spelling of one snapshot shares it and any new
  byte, a caller's edit included, is answered at once; there is no time
  window. An answer is recorded as delivered only when it is returned; a run
  that timed out is retried, at most twice per identity, and never counts as
  a review; a partial answer is retried within the same bound. A commit gets
  a reminder only when its target is exactly what was shown. A view the agent
  does not read whole is no inspection: `git diff | grep`, `|&`, `--stat`,
  `--name-only`, `--quiet` (but `--stat --patch`, `--exit-code` and `||` are);
  `git add … && git commit`, `-a` and pathspec commits are labelled as a
  preview, and the commit that lands is reviewed after it when it differs. A
  git command hidden in `$(…)`, backticks or `sh -c` is logged as
  `unsupported-syntax`. The automatic answer is fitted to 600 tokens with
  possible callers folded into a count; a search for an edited name never
  answers "nothing calls it" for a symbol whose callers were not resolved.
- Test labels say what static analysis shows: "reachable from tests: X" (via
  a caller, within two call hops), "no static test link found", "no static
  test link (its file has tests)" — never execution coverage, which a closing
  line states.

- MCP: `diffctx_context` defaults to `mode="impact"`. Its description and the
  server instructions promise what a change reaches outside its diff; a call
  that omitted `mode` got a locate ranking without reverse discovery, missed
  the callers it asked for and read `tests: 0` (#335). `mode="locate"` and the
  `fragment_ids` flow are unchanged.
- Impact names deleted files and counts them, and lists the lines outside the
  change that still name a deleted or renamed path — a Dockerfile `COPY`, a
  workflow step, an import (#313, #347). The markdown says "uncommitted
  changes" or "staged changes" instead of "HEAD".
- Impact's test labels: a caller is "tested by X" when a test reaches it
  directly or through up to two callers ("via f"); UNTESTED only when a test
  reaches its file but not it; otherwise "no test found". A test edge to the
  file no longer counts as the caller's guard (#348, half of #312).
- A commit of a change whose impact was already shown gets one line naming
  it instead of silence; `--amend` reviews the index against `HEAD~1` (#346).
- Coverage: `partial` only when a limit touched what the answer is about — a
  run-wide stop, or a per-file limit on a changed file, a selected file or a
  code file importing a changed module. `limited_files` names them; graph caps
  every repository hits go to `capped` and print nothing (#306).
- Python: an import confirms the calls of the whole file, not of the fragment
  that holds it, so a changed function's callee and callers clear the naming
  floor; discovery follows the changed files' own imports and no longer pulls
  in a whole package for an ancestor import (#317, #339, #341).
- Locate's serialized answer fits `--budget` (the overflow pointer list, which
  the MCP surface strips, is not charged) (#300).

### Fixed

- An explicit range is analysed from its own head: the discovery universe is
  the head tree's file list (`ls-tree`), and discovery, the edge builders and
  the fragment reader read that tree, never the checked-out files. A file
  added after the range's head no longer becomes context, one deleted only on
  disk is still there, and a read the snapshot cannot serve is not filled from
  the disk. Impact computes the base, the commit bounds and the
  stale-reference search from the resolved range, so a duration window such
  as `24h` no longer asks git about a revision named `24h` (#354).
- A stalled git can no longer hang a run (#356). Every git child gets what is
  left of the run's one deadline rather than a fresh full `--timeout`; its
  pipes are read on their own threads, so neither the child nor a descendant
  holding a pipe can hold the caller; on Unix the child's whole process group
  is killed. A `cat-file --batch` stream that timed out or lost framing is
  discarded, never reused, and the file is re-read through `git show`. A read
  the deadline interrupted is reported (`deadline`) instead of being replaced
  by the disk's copy. MCP cancellation and the MCP deadline now stop the native
  run and kill its git children (`cancelled`); the corpus harness ends a run
  whose case exceeds its limit, naming the case.
- `diffctx-mcp` from a base install (no `[mcp]` extra) died on
  `import anyio` with a traceback; it now answers `--help`/`--version` and
  otherwise names the extra to install, exit 3. The release smoke installs the
  base package into a fresh venv and checks both (#333).
- The plugin's session start removes the binaries 1.18.1 and earlier
  downloaded into `$CLAUDE_PLUGIN_DATA/bin` — 61 MB per version that no update
  ever deleted.
- A release whose GitHub tag is pruned after CD no longer loses its npm
  publish: `publish-extras` checks out the release commit, re-creates a
  missing tag, publishes a release that turned into a draft, and downloads
  assets by id (#332).
- Impact: a name inside a string literal or comment is not a call, and a
  dotted call to a module-level definition counts only through its own module
  — `re.search` is not a call to a changed `search` (#345); a caller importing
  a class through its package (`from models import Steps`) is found (#351).
- Reverse discovery reads Go/Kotlin/Swift `func`/`fun` and Java/C# methods,
  ignores indented locals and counts each document once per name (#319).
- Co-change history is read before the range's head, under the git timeout,
  with non-ASCII paths intact: a historical range no longer depends on what is
  checked out (#340).
- Locate lists a file as unparsed only when this build has a grammar for it;
  SQL, Kotlin or `.txt` changes no longer read `confidence 0.0` (#330).
  `.php3`–`.php7` and `.phps` reach the PHP grammar.
- The plugin hook dropped shell redirections into the git arguments, so
  `git commit -m x 2>&1 | tail` reviewed the whole dirty tree.
- The tags fallback no longer links code by syntax words (`self`, `None`,
  `int`, `public`).
- The in-memory harness marks changed files that yield no fragment (#321).

## [1.18.2] - 2026-10-01

### Changed

- **The Claude plugin no longer downloads anything but its pinned package.**
  The directory runs only code from the reviewed repository or a package
  pinned to an exact version, and refused 1.18.1 for fetching the release
  binary at session start. The git hooks now run `diffctx hook <event>` from
  `uvx diffctx[mcp]==<version>` — the MCP server's own pinned launch, so the
  environment its start cached is the one the hook finds, `--offline` on the
  commit path. The session start only warms that cache in the background and
  names the command; `diffctx-install.sh` and `plugin/checksums.json` are
  gone. The PyPI package gains the `diffctx hook` subcommand the native
  binary had. The skills' no-MCP fallback names the same exact version
  instead of a `<version>` placeholder, and the release bumps it.

### Fixed

- 1.18.1's impact listed every resource cap as a limit, so the fragment and
  edge caps nearly every repository hits printed `(partial: …)` and made the
  hook speak on every commit; only the deadline, a truncated reverse
  discovery and a capped candidate universe can lose a caller, and only those
  are listed (#306).
- A test file named for a schema (`test_context_schema.py`) is no longer
  reported as a schema contract.
- Impact: a changed module-level `export const f = (…) => …` is a changed
  symbol whose importers are its callers; it used to read "Nothing outside the
  diff depends on this change" (#324).
- Impact: "Contracts changed" lists an exported symbol only when its
  declaration moved; a body-only edit is what its callers already say (#325).
  A decorated export (`@Component({…}) export class …`) is public, and its
  decorator is not mistaken for the declaration.
- The hook's "already reviewed" markers are per session: a change one session
  was shown used to be silence for every other session for a day. A manual
  `--mode impact` run still silences the hook on the same content, for 15
  minutes (#323).
- `diffctx hook` from the PyPI package writes its answer as UTF-8: Windows'
  cp1252 stdout turned the answer's dashes into bytes Claude Code cannot
  read, and a character cp1252 lacks made the hook silent.
- `uv.lock`: urllib3 2.8.0 (GHSA-gh4c-6fx4-qh6g, GHSA-vxq7-64xx-v4gw,
  GHSA-8988-9cw3-xx77) and virtualenv 21.14.1 (GHSA-94p9-xgh2-xp45,
  GHSA-9h9j-4vrj-gf7g), both development-only.
- The hook no longer guesses the repository behind `cd $VAR`, `cd ~/…` or
  `git -C "$REPO"`: a directory only the shell can expand is skipped instead
  of reviewing whatever repository the agent's cwd is.

## [1.18.1] - 2026-09-30

### Fixed

- **The plugin's impact hook never ran under macOS `/bin/bash` 3.2**: an empty
  `gate=()` expanded under `set -u` is an unbound variable there, the pipeline
  died right of the pipe and `|| true` hid it. One never-empty argument array.
- Hook command parsing: `git add … && git commit` reviews the working tree
  (the add has not run when the hook sees the line — it reviewed the stale
  index and was silent on the commonest agent pattern); `-m a -m b`, `-F file`
  and other value flags no longer count as pathspecs; `git diff A B` and
  `git diff main` are history, not the pending change; `cd dir && git …` and
  a relative `-C` resolve against the agent's cwd.
- Impact: a test guards a caller only when it names the symbol *and* reaches
  the caller's module (a Rust test mentioning `render` was the guard of a
  Python `render()`, #312); a chunk caller named `main[88]` is looked up as
  `main`; two-letter modules (`db.py`) keep their callers; `*out = f()` and
  `#[derive]` lines are code, not comments; a wide changed-file list folds
  into a count before a single caller is dropped, and a symbol keeps its
  strongest caller; a run that hit a limit says `(partial: …)` and is never
  `empty`; schema contracts are listed before public symbols with a `+N more`
  count; SHA-256 repositories count commits.
- `diffctx.impact.v1` and `diffctx.locate.v1` required every field the
  serializer may omit (`truncated`, `commit_count`, `deleted_files`, …), so no
  real document validated; the schemas now require what is always present,
  and a test validates real impact and locate output against them.
- MCP: the default `diff_ref` on a clean single-commit repository is the
  working tree, not an error naming a range the caller never passed; the
  `git status` guess runs off the event loop with a 10 s cap and never leaks
  the command line into the response.
- CLI: `--mode impact -o out.yaml` is refused like `-f yaml` instead of
  writing JSON silently; `--mode` help names the text default.
- Plugin installer: the download is unpacked beside its target so the final
  `mv` is a rename, never a copy another session could execute half-written.
- MCP `mode=impact` with `paths` no longer marks the whole change reviewed.
- Landing page: the four-part iOS viewport contract (`viewport-fit=cover`,
  status-bar style, safe-area insets, taller `html`).
- Privacy page names the release-binary download the plugin makes.
- `bitcheck.sh` ranges re-pinned on the rewritten history; the old anchors
  kept the pre-rewrite tree, with third-party tokens in retired benchmark
  diffs, reachable on both forges.
- Runtime image: one package layer (Sonar `docker:S7031`/`S6595`); PyJWT
  2.15.1 in `uv.lock` (GHSA-w6j9-cwv2-h6wq, transitive).

## [1.18.0] - 2026-09-29

### Added

- **`--mode impact`: what a change reaches outside its own diff, under 2k
  tokens.** For each changed symbol, the callers in files the diff does not
  touch, whether a test guards each one, and which symbols more than one
  commit of the range edited; public API and schema changes are listed as
  facts. It walks the graph the other modes already build, with a discovery
  pass that follows references *into* the changed files (the other modes
  only follow what the changed files import), and filters name-only links
  the way a reader would: the caller must name the symbol in code and
  reference its module. An empty impact is an answer, not an error. CLI
  (`-f md` is the text form), MCP `mode="impact"`, the GitHub Action's
  `mode` input, and `schemas/diffctx.impact.v1.json`.
- **`diffctx hook pretooluse` / `posttooluse`: the Claude Code plugin hands
  the agent a change's impact without asking it to call anything.** Eight
  agent sessions with the tool installed made zero unprompted calls (#289).
  Before a commit, merge, cherry-pick, push or pull request the impact of
  what that command records is injected as context — a plain `git commit`
  reviews the index, `-a` the working tree, a merge the branch since its
  merge base; after a `git diff` or `git status` the agent ran itself, the
  pending change's impact rides on the answer it asked for. Once per change
  (content-keyed with `git patch-id`, so a manual `--mode impact` run
  counts), silent when nothing outside the diff depends on the change, and
  never blocking: a range that runs out of the 30 s deadline is marked
  reviewed rather than retried on every push. `impact_gate` (off by default)
  denies a commit until its impact was shown once. At session start the
  plugin fetches the release binary for the platform, verified against
  `checksums.json`, into its data directory, backs off for six hours after a
  failed download, and puts the one-line recipe into the session's context;
  `impact_hook` turns all of it off (#310).
- **`/diffctx:commit`**: the impact first, then the commit.
- **`diffctx_context` is always loaded** under Claude Code's tool search
  (`_meta.anthropic/alwaysLoad`), and its description names `impact` as the
  pre-commit call; both skills default to the server's own range choice.
- **The PR review comment opens with the impact view.**
- **Plugin eval `breaking-caller`** measures the number under the goal: with
  a contract change uncommitted and two callers about to break, does the
  agent handle or name them before committing.

## [1.17.0] - 2026-09-23

### Added

- **The site lives at <https://diffctx.com>.** It was a 301 to
  `nikolay-e.github.io/diffctx/`, so search engines indexed the github.io
  URL and the product domain had no presence of its own. It is now the
  GitHub Pages custom domain (github.io redirects to it), with a
  `robots.txt` and `sitemap.xml`; package metadata points at it.
- **Windows and Intel-Mac are release targets.** Every test matrix runs on
  Linux, macOS and Windows on x64 and ARM; wheels and binaries ship for
  `x86_64-apple-darwin` and `aarch64-pc-windows-msvc` as well, and `npm
  install diffctx` and the Scoop bucket select them. What that exposed is
  fixed: `--output-file` on Windows, backslashes in MCP output and in the
  Rust path matching (discovery, C#/Go/Cargo edges), datasets checked out
  byte-exact under a CRLF `autocrlf`, and a `--timeout 0` that now always
  reports the timeout instead of racing the subprocess.
- **The landing page installs and opens offline** — a web manifest, icons
  and a service worker that keeps every visit network-first.
- **Free-threaded CPython gets a wheel.** Each platform ships a `cp314t`
  wheel beside the `abi3` one; `uvx` on 3.14t no longer compiles the sdist
  (which timed MCP clients out), and the extension keeps the GIL off.
- **The GitHub Action works on a default shallow checkout**: with no
  `diff-range` it fetches the pull request's base and head (or `HEAD~1`)
  itself, so `fetch-depth: 0` is no longer required.
- **`provenance.engine.build` names the release commit** in wheels, binaries
  and the image.
- **A glossary line under the scoring modes** on the landing page: three
  independent first-visit probes stalled on `ego-network`, `PPR`, `rrf`,
  `pit`, `τ` and `o200k_base` with nothing on the page defining them.

### Removed

- **`build_diff_context(ignore_file=…, whitelist_file=…, no_default_ignores=…)`.**
  The engine never applied a custom path-spec layer in diff mode and the three
  arguments existed only to raise `NotImplementedError`; passing one is now a
  `TypeError`. `.gitignore` and `.diffctx/ignore` still apply.

### Fixed

- **The MCP server no longer hangs on Windows.** Every git child inherited the
  server's stdin, which under an MCP client is the JSON-RPC pipe the client
  holds open, and on Windows such a git never exited: any tool call that reached
  git hung. Child processes now get a null stdin in both the engine and the
  Python layer.
- **A long range says how many commits it held.** The commit list stops at
  the newest twenty; the artifact read "20 commits" over a 42-commit range. It
  now carries `commit_count` and reads "newest 20 of 42 commits" when the list
  is cut, in both CLIs, pack and locate.
- **`--budget` fitting never passes context off as the change.** The witness
  clip shortened any file's last fragment, so a context file shrank line by line
  under a "more lines of this change" marker before it dropped; only a changed
  fragment is shortened now.
- **MCP `fragment_ids` on a bare `diff_ref` read the code the change
  replaced.** `HEAD` (or `HEAD~3`, or a duration window) is git's
  base-versus-working-tree, so the locate ranking describes the files on
  disk; the fetch read the base blob instead and returned the old body under
  the ranking's own id. Bodies for a `..`-less ref now come from the working
  tree, and a file the named revision lacks (or a revision git cannot
  resolve) is reported as not found instead of being substituted with the
  working-tree file under a historical label.
- **The native binary fits the written artifact to `--budget`** (#277).
  npm, Scoop, Docker and the release archives ship the Rust binary, which
  documented `--budget` as a cap on the whole artifact and enforced nothing on
  the document it wrote: 9,121 tokens at `--budget 8000` on a real range. It
  now runs the same render-count-drop loop as the Python CLI (context from the
  tail first, a changed file's second fragment next, mechanical witnesses
  before hand-written ones), records `selection_budget_exceeded` in
  `coverage`, and exits 4 when nothing fits — the two CLIs deliver one set.
- **Eval harness: gold paths git had quoted** (`"b/caf\303\251.py"`) were
  taken literally, so every non-ASCII gold file scored as a miss; the patch
  header parser unquotes them. A checkpoint whose last line a kill left
  unterminated no longer swallows the next appended row on resume.

### Changed

- The GitHub Action's `python-version` defaults to `3.13` (`--output-file`
  needs `os.fchmod`, which Windows Python gained in 3.13); the action
  reference page says so. `--budget --help` names what `auto` resolves to.

## [1.16.0] - 2026-09-16

### Added

- **A FAQ and a benchmarks page** (#151): `docs/product/faq.md` answers the
  recurring critiques (heuristic or oracle, the `tree-sitter` extra that no
  longer exists, whose tokens `--budget` counts, MCP versus a prompt builder,
  monorepo limits, the raw diff, secrets) and `BENCHMARKS.md` carries every
  published number with what it was measured on and how to reproduce it.
- **A command-line reference page** (#240): `docs/product/cli.md` lists every
  flag with its default and meaning, rendered from the parsers by
  `scripts/update_cli_reference.py` and pinned by a test so it cannot drift
  from `diffctx --help`. Linked from the site's nav, `llms.txt` and the
  README.
- **Every changed file gets a witness before any file gets a second one**
  (#263). Selection now opens with an evidence floor: one representation per
  changed file — the same fragment the relevance pass would place, its
  stand-in when that does not fit, a clipped head of the change when nothing
  does — ordered by change class (hand-written content before mechanical
  version/tag bumps) and then by path. Relevance and density compete only
  for what is left. A range of nine one-line image-tag bumps plus four
  rewritten manifests at `--budget 4000` now keeps all thirteen; before, the
  four manifests were dropped in favour of the bumps. A file that still gets
  nothing marks the artifact `coverage.status: degraded` with
  `evidence_budget_exceeded`.
- **The rendered document is what `--budget` bounds** (#259). Every
  renderer — JSON, YAML, Markdown, text, the CLI and the Python `to_*`
  functions — counts its own output and drops context fragments from the
  tail (a changed fragment only when no context is left) until it fits,
  noting `selection_budget_exceeded` in coverage. The engine's envelope
  estimate still shapes what selection admits, but it no longer decides
  whether the artifact honours the cap.
- **The artifact inventories every changed file and says which ones it
  left out** (#263). `changes` carries one row per changed file — its
  `class` (`content`, `unknown`, `mechanical`: one-line version/tag/digest
  edits of the kind an image updater writes, `generated`), the `reason`, and
  `represented`, false when no fragment of the file is in the output. JSON,
  YAML, the Python dict, Markdown and text all say it; `locate`'s coverage
  lists `unrepresented_changed_files`. An incomplete context is no longer
  indistinguishable from a complete one on any surface.
- **The artifact carries the commit messages of the range, whole.**
  `commit_messages` lists every message — subject and body, up to 20
  commits, 2 000 characters each — newest first; Markdown and text render
  them instead of the subject of whichever commit happened to be last, and
  every message feeds the query expansion, not only the head's subject.
  `commit_message` stays the head's subject for existing readers. The list is
  bounded by the budget — every subject, bodies newest-first while they fit a
  tenth of it — and, like the inventory rows, charged before selection.
- **One artifact, `diffctx.context.v1`, on every surface.** JSON and YAML
  output open with `schema: diffctx.context.v1`; the document is generated
  from the engine's type and pinned as `schemas/diffctx.context.v1.json`
  (JSON Schema 2020-12, a test regenerates and compares it). The Python dict
  is that same serialization — the hand-written `set_item` copy of the
  shape, the one that never ran on the CLI path, is gone (#229).
- **Every run records what produced it.** JSON and YAML output (and the
  Python dict) carry a `provenance` block — `diffctx.provenance.v1`: engine
  version, the input revisions as object ids, the resolved effective
  configuration (`diffctx.effective_config.v1`: every parameter and every
  `DIFFCTX_*` override that shaped the selection) and its 64-bit hash, the
  selection parameters actually used (budget, tau, gate). The full record —
  every parameter, the tokenizer, the resource caps, ~500 tokens — is
  opt-in with `DIFFCTX_PROVENANCE=full`. Two runs that differ can now say
  what differed between them.
- **`DIFFCTX_EVAL_STRICT=1`** refuses to start when the environment carries a
  `DIFFCTX_*` name the effective configuration does not know — an evaluation
  row shaped by an undeclared knob is a number nobody can reproduce.
- **`DIFFCTX_TOKEN_SAFETY_FACTOR`** (≥ 1.0, default 1.0) scales every token
  count for consumers whose model tokenizes denser than `o200k_base`;
  `--budget N` stays "N o200k_base accounting tokens" and the factor is in
  provenance. No model-specific default is shipped.
- **A run that hits a limit says so instead of failing.** `--timeout` is
  cooperative now: the phase it interrupts stops at its next bounded unit (a
  file, an edge builder, a diffusion batch) and the run renders what it has,
  with a `coverage` block — `status: partial`, `limit_reasons`, and the
  resources consumed — on JSON, YAML, Markdown, text, the Python dict and
  `locate`'s coverage. The same vocabulary covers the new memory caps:
  `DIFFCTX_MAX_EDGE_CONTRIBUTIONS` (20M, counted before deduplication — the
  number that owned 11 GB on a 10k-module monorepo, #196),
  `DIFFCTX_MAX_SOURCE_BYTES` (256 MB of parsed source, never the changed
  files themselves), `DIFFCTX_MAX_CANDIDATE_FILES` (200k) and
  `DIFFCTX_MAX_NEEDS` (4k: every candidate is scored against every
  information need mined from the diff, and a repository-sized diff produced
  a need set that made selection take 413 s on this repository's own
  history — 6 s under the cap). The caps are part of the effective
  configuration and its hash.

### Security

- **Credential-shaped strings are redacted on every read surface** (#147).
  A last pass over the diff artifact (fragments, commit messages), the
  `--with-raw-diff` bundle, the MCP fetch and glob readers and tree mode
  replaces strings matching a small set of high-confidence shapes — AWS
  access key ids, GitHub, Slack, Stripe, Google and OpenAI keys, JWTs, PEM
  private-key blocks — with `[REDACTED:<category>]`; the artifact carries a
  `redactions` block (count, categories) and `sanitization_redaction` among
  its coverage limit reasons. Defence in depth, not a guarantee: only shapes
  that cannot be anything else are matched, and SECURITY.md says what is not
  caught. The withhold policy (secret-by-name files, ignore rules) is
  unchanged and remains the mechanism to rely on.
- **A `diff_ref` could turn the read-only MCP fetch into a file write.** With
  `fragment_ids` set the engine never sees `diff_ref`, and `fetch_fragments`
  passed whatever followed `..` straight to `git show <rev>:<path>` — so
  `HEAD..--output=/tmp/x` wrote a file. A rev starting with `-` is refused and
  `git show` runs with `--end-of-options`.
- **An explicit file argument bypassed the secret-path floor.** The tree walk
  applies `is_secret_path` to every entry, but `diffctx id_rsa` and
  `diffctx '**/*'` fed the expanded paths straight to the reader; the same
  policy now applies to them, with a one-line notice of how many were
  withheld.
- **The MCP allow-list is checked before the filesystem is.** `validate_repo_path`
  probed `is_dir()` and walked up to `.git` before consulting
  `DIFFCTX_ALLOWED_PATHS`, so a refused caller learned whether a path existed;
  the order now matches what SECURITY.md promised.
- **The scratch git dir for non-repository reads is created exclusively.** Its
  name was `temp_dir/diffctx-scratch-git-<pid>-<n>`, guessable, and `git init`
  adopts an existing `.git` — a pre-planted one with its own `excludesFile`
  decided what the reader called ignored. Created with `create_dir` (0700), a
  collision moves to the next name.
- **A `.diffctx/ignore` policy that could not be read failed open.** When
  `ls-files` or a pattern file read failed, the lookup reported "no patterns
  declared" and a subsequent `check-ignore` failure landed on the fail-open
  branch. Discovery failure now fails closed; a bare repository, which cannot
  carry a policy, is the one exception.

- **An ignored directory's contents were readable through the MCP glob**
  (regression introduced with #228, caught the same day). `withheld_paths`
  reused the engine's *attribution* lookup, which deliberately drops
  ancestor-inherited exclusions — a tracked file under a directory that
  `--no-index` reports excluded is not really ignored (#153). For the diff,
  whose paths are tracked by construction, that is right; for a reader walking
  the working tree it is exactly wrong, because `.venv/x.py` is ignored *by*
  the `.venv/` rule on its parent. `git check-ignore` called those paths
  ignored while the engine called them servable, so `get_file_context` and
  `diffctx_context` would return the contents of `.venv/`, `dist/`, `target/`
  and any repository's `secrets/`. Fixed with a lookup that keeps
  ancestor-inherited matches; `.git/` is withheld outright — it is not
  gitignored at all, and `.git/config` carries the remote URL.
- **The glob reader applies the tree-mode noise filter again**: unifying it
  onto the engine alone (#228) also dropped `node_modules/`, `target/` and
  lock files from `get_file_context`, contradicting the tool's own
  description. Both filters now apply there — the noise spec `get_tree_map`
  uses, and the engine as the security floor. `fetch_fragments` keeps the
  engine alone, which is what makes a ranked `build/gen.py` fetchable.

- **One secret-path policy for every surface** (#227): tree mode kept its own,
  shorter list, so `.netrc`, `credentials`, `_netrc`, `.npmrc`, `.pypirc`,
  `id_*_sk`, `*.ppk`, `*.p8` and `*.asc` — all withheld by diff mode — were
  printed in full by `diffctx .`. Tree mode now asks the engine
  (`_diffctx.is_secret_path`), unconditionally: `--no-default-ignores` drops
  the noise filters, never the secret policy, the same contract diff mode has.
- **The MCP fetch refuses exactly what the engine withholds** (#228). It
  re-derived admissibility with pathspec, so it served a `.netrc` the
  selection had refused and refused a `build/gen.py` the selection had
  ranked. `fragment_ids` and the legacy glob reader now ask the engine
  (`_diffctx.withheld_paths`: secret by name, or ignored as `git check-ignore`
  resolves `.gitignore` / `.diffctx/ignore`) in one batched call. Outside a
  git work tree — the legacy reader accepts any directory — git runs with a
  scratch `--git-dir`, so `.diffctx/ignore` binds there too.

### Fixed

- **A `---` bundle is every resource it holds, not its first** (#258). The
  Kubernetes edge builder now reads one view per YAML document, so a
  Service in the third document is indexed as a Service, its selector meets
  the Deployment in the second, and two Deployments' labels no longer
  collapse into one last-wins map. A generated manifest keeps its
  `apiVersion:`/`kind:`/`metadata:` pairs through the generated-file cut,
  which used to drop them as the shortest fragments and with them the
  detection that made the file a manifest at all.
- **Scala imports, packages and inheritance come off the parse tree**
  (#243). `tree-sitter-scala` already parsed every Scala file for
  fragmentation; the edge layer re-read the text with a regex on its fifth
  patch. `facts::scala` now walks `import_declaration` (braces, `=>` and
  `as` renames, `_`/`*`/`given` wildcards, multi-line groups),
  `package_clause` chains and `extends_clause` types; the regex reader
  stays as the fallback for text that does not parse cleanly, and the two
  are held to agree on every shape the tests name. An import inside a
  block comment is no longer an import.
- **The compose `context:` and CI→`package.json` channels revived on
  2026-09-02 were dead on arrival.** Both built their path reference from the
  fragment's absolute path, while the fragment index is keyed repo-relative,
  so nothing matched — and the CI walk, climbing to `/`, degraded to the bare
  name and linked every `package.json` again. Both resolve in the index's own
  key space now, the CI walk matches one exact path per level, and each
  builder has a test with absolute paths and a repo root, the shape
  production uses. Q-class: one overflow candidate moves on the bitcheck
  fixture (its workflows run `npm`), nothing in the selection.
- **A plain directory whose scratch `git init` failed withheld every file**:
  "no git dir" was read as "policy unreadable" and failed closed. It has no
  policy to read; gitignore filtering is skipped there, secret-by-name still
  applies.
- **A blank line after `selector:` let sibling keys back into the label
  block**; the indentation bar is taken from the first line carrying a key.
- **`envelope_tokens` was computed before the lockfile/ignored lists it
  summarises were set** on the empty-selection path.
- **`TestSetReport.n` reports instances attempted**, not survivors, so a cell
  that failed on every instance no longer reads as "ran fine, recall 0".
- **The dev-loop harness honours `DIFFCTX_YAML_MIN_SCORE`** like the CI gate,
  and `compare` / `aggregate-seeds` keep their exit code when run as scripts.

- **`stratified-analysis` returned no rows at all**: the 2026-09-01 fix that
  taught it the multi-budget checkpoint layout left the `rows.append` under a
  `continue` and the `return` inside the loop, so the first cell's rows were
  never appended and every later cell was never visited. Sonar's
  unreachable-code rule caught it; a test now feeds it two cells in both
  layouts and expects every row back — it fails on the previous code.
- **The demo names what it left out.** Its output panel showed the selection
  and nothing else; the real artifact lists omitted changed files and locate
  mode reports overflow. The toy now prints which fragments did not fit the
  budget and how many fell below τ, and a direct click on stage 5 renders
  the selection instead of "0 tokens".

- **Edge builders that linked the wrong thing, or everything.** A compose
  file's `context: .` stripped to `.` and `path.contains(".")` matched every
  file with an extension — the compose file linked to the whole universe at
  naming weight; `.` now means the compose file's own directory and a named
  context takes the path channel's ambiguity bar. A Service's selector regex
  kept consuming less-indented sibling keys (`type: ClusterIP`) and made each
  a required label, so kubectl-ordered Services never matched their workload;
  label blocks now end where their indentation does. `envFrom:
  configMapRef/secretRef` — the standard way to inject a whole map — was not
  a recognised reference. A shared base image linked every workload pairwise
  at naming weight; the image channel takes the same eight-file bar as every
  other reference channel and never links a manifest to itself. A CI file
  mentioning `npm` linked to every `package.json` in the repository; it links
  to the nearest one above it. A bare-name reference (`config.yaml`,
  `main.go`) linked to the first fragment of the first same-named file; it
  links each such file's representative, abstaining above the bar, and a
  module directory (`import Database`) still resolves as a path. Cargo
  entry-point edges landed on the last fragment of the target file instead
  of its representative, and Ansible role siblings were emitted
  fragment × fragment (22k emissions for two task files) — now one edge per
  file pair through representatives, capped like directory siblings. All
  Q-class; corpus 2902/2902, no baseline movement.
- **The eval harness's multi-budget checkpoints were invisible to
  `stratified-analysis` and `backfill-checkpoints`**: both globbed only the
  flat `<set>.checkpoint.jsonl`, so every diffctx cell of a full sweep
  contributed zero rows. One discovery helper serves all three readers.
  `--repos-dir` now relocates the bare-clone cache too (it read an
  import-time constant and sent clones to the home directory while the disk
  probe measured the flag's volume); `run-final` names its checkpoint after
  the ablation parameters so cells sharing an `--out` stop resuming each
  other's rows; `clone_fail`/`error` rows are re-evaluated on resume instead
  of being checkpointed as verdicts; infrastructure failures are excluded
  from the headline recall as `apply_gold_patch` always documented; per-depth
  reports no longer pool under one name; `compare` and `aggregate-seeds`
  exit non-zero on an unusable input.

- **A filename containing a newline desynchronised the cat-file batch**: the
  request stream is line-delimited, so one such path became two requests and
  every later file was served the previous request's leftover body. Paths with
  control characters go through `git show` on argv instead.
- **The native binary without `--diff` ran a bare `git diff`** (index vs
  worktree, staged edits invisible) while the pipeline read the same absence
  as "vs HEAD"; both now mean HEAD, and git/environment failures exit 3 as the
  README and the Python CLI already promised (was 1).
- **`diffctx . | head` exits 141 in tree and pack mode**, as documented; the
  writer swallowed the broken pipe and the run exited 0.
- **`-o FILE` no longer downgrades the output to mode 0600** — the temp file
  takes the mode the umask gives a new file before it replaces the target.
- **A fragment id past the end of its file is refused**, not silently clamped
  to the last line.
- **The discovery walk fallback used the attribution ignore lookup**, so an
  ignored directory's contents entered the universe when `ls-files` failed.
- **`--alpha` was documented backwards**: it is PPR's continuation
  probability, so a higher value sends relevance further from the change.
  README, CLI help and the Action docs said "tighter".
- **`--budget 0` was described four incompatible ways**; every surface now
  says what happens — no fragments, changed files listed as omitted.
- **Three CI gates could not fail**: the sdist "contains Rust sources" check
  returned `head`'s exit status, the results-branch push loop exited 0 after
  three failed pushes, and the radon complexity step returned 0 whatever it
  found (deleted; the pre-commit xenon hook is the gate). The sensitivity
  workflow gets pipefail, the Hetzner cleanup no longer cancels itself, the
  dead v1-artifact heartbeat is gone, and the release bump now patches
  `CITATION.cff` (the test that asserts it equal to `__version__` would have
  turned the next release red).
- **`bitcheck.sh`'s pinned commits are anchored by `bitcheck/<sha>` tags** on
  both remotes — the history rewrite had left them reachable from nothing.
- **The corpus harness verifies `auto_garbage`** as SCHEMA.md promised; the
  injection half existed alone. The pre-commit corpus sample covers every
  stratum and runs on case edits.

- **`--budget` now covers the whole artifact** (#241). It bounded only the
  fragments: the commit message and the changed/deleted/renamed/lockfile/
  ignored path lists rendered for free, and the changed-file list was printed
  twice — once in full, once again as a "not represented" footer. On an
  83-file range `--budget 1000` produced 3 150 tokens and `--budget 0`
  produced 2 464, with the selection dutifully under budget the whole time.
  The summary is charged before selection starts and printed once, with
  omitted entries marked in place. A budget too small to hold the summary now
  yields the summary and no fragments — a changed path is never dropped to fit.
- **One generated file can no longer take the budget from every other changed
  file** (#238). Cores that miss the core-budget reservation are swept
  cheapest-first, and that sweep applied no per-file ceiling — so a changed
  `records.json`, whose record-sized cores are the cheapest candidates in the
  run, refilled the whole budget while the files it was deferred behind got
  nothing. The sweep now runs in two rounds: the ceiling holds in the first,
  and only what it blocked is replayed in the second, so unclaimed budget
  still flows back.
- **The Kubernetes edge builder emitted nothing at all** (#226). Detection ran
  per fragment and required `apiVersion:` and `kind:` in the same one, but the
  YAML parser splits a manifest by top-level key — so no fragment of any
  manifest ever qualified and all six channels (selector→workload, configmap,
  secret, service, volume, image) were dead. Detection runs on the file, whose
  text is rebuilt from its fragments by line number, and each edge is anchored
  on the smallest fragment covering the construct it is about.
- **The deadline test measured the repository's history, not the deadline.**
  It asked for `HEAD~20`, which stopped exceeding the ceiling when the history
  was squashed into epochs; it now runs the root commit to HEAD, the largest
  diff the repo can produce.
- **`python -m eval equivalence` could not fail** (#233): the CLI dispatcher
  discarded each subcommand's return value, so the gate printed
  "EQUIVALENCE FAILED" and exited 0. Any CI job wired to the documented
  invocation was decorative.

- **A POSIX filename containing a backslash keeps its name and its own
  content** (#239). Every path written into output — and the `rev:path` spec
  handed to `git show` — rewrote `\` to `/`, so with `src\utils.py`
  (changed) and `src/utils.py` (untouched) both present, the changed file was
  listed under the other's name and rendered with the other's body. All
  eight sites now go through `paths.rs`, which rewrites only on Windows.
- **The corpus harness anchors a pure deletion where git does.** The
  in-memory diff started a deletion-only hunk one line below git's
  `@@ -5 +4,0 @@`, so `core_selection_range` — and therefore every
  deletion-carrying corpus case — scored a selection production never
  produces. Pinned by a test that compares both sides on the same deletion.
- **A truncated generated fragment costs what it weighs**: it carried
  `token_count: 0`, free for the budget while still rendering in full.
- **`cat-file --batch` stays in sync**: a swallowed record terminator used to
  shift the stream one byte for every later read, and a child that could not
  be queried counted as alive and was never restarted.
- **Naming only files roots the tree at their common parent**, not the
  current directory, so `.diffctx/ignore` and relative paths resolve where
  the files live; the wrapper node is named after that root instead of ".".
- **A failed native import no longer buries the error being handled**: the
  CLI's git-error handler imported the extension inside the `except` clause.
- **The quotient-graph registry holds the graphs it keys by `id()`**; a
  collected graph's recycled id could label the next graph with the wrong
  node keys.
- Boltzmann objective: the selection reason is decided after the loop, cores
  count toward the reported utility, and overlap goes through the shared
  `IntervalIndex` instead of a fourth hand-written check.

### Changed

- **File-level relations land on one fragment per file, and a change
  lifts to its file** (#196). An import, a directory sibling, a shared
  package or crate root, a covering test are relations between files: the
  Python, Rust and Go builders link the file's representative fragment (the
  same one every builder names, ties now broken by position rather than by
  the order a builder happened to hold the fragments in), and `from m import
  x` / `pkg.Sym` / `Mod::sym` link the fragment that defines the named
  symbol. In return the ego walk seeds each changed fragment's file
  representative at the containment discount, so a function added to an
  existing module still meets the module's importers and its tests. A name
  used in more than 64 files without importing its definer (`hass`,
  `config`, `entry`) is vocabulary and no longer fans out to its
  definitions; qualified calls (`Type::new(`, `pkg.New(`), method calls
  and definition lines no longer feed the unqualified call channel, which
  linked every `::new(` to every `fn new` in reach; Go imports come from
  the import block, not from any quoted line; Python relative imports
  resolve to the sibling module they name. Same machine, same instances as
  the issue's table: home-assistant 38.1M → 2.8M python edges, 100 s → 24 s,
  10.9 → 2.5 GB; polars 35.4M → 0.8M rust edges, 54 s → 4 s, 5.4 → 0.8 GB;
  kubernetes 14.3M → 4.9M go edges (the rest of that run is parsing).
  Q-class: 16 corpus cases lift above the threshold, one `gap` case is
  baselined (`gap_132`: the file lift admits a consumer of a sibling type).
  Edge-weight profile `v2-2026-09-16`.
- **One heavy phase for the product and the corpus harness.** From the
  fragments onward — token counts, cores and their stand-ins, signature
  variants, seed weights, scoring, information needs — both paths call
  `pipeline::score_from_fragments`; the harness's own spelling of those
  steps is gone, and the `DIFFCTX_OBJECTIVE` override, which only the
  product used to see, is resolved with the mode for every caller (#232).
- **The compute deadline is no longer a panic, and never an exception.**
  `ComputeTimeoutError` stays importable but the engine does not raise it;
  a git subprocess that overruns its share of the timeout is still a
  `GitError`. The native CLI exits 0 with a partial artifact at the deadline;
  124 is reserved for the watchdog that fires 30 s later when a phase could
  not stop. `--timeout 0` is therefore a git failure (exit 3), not an abort.

- **The hero comparison names both baselines.** It measured whole changed
  files pasted (17.6×) while the headline invites comparison with a raw
  `git diff` — the question three first-visit probes actually asked. The raw
  diff of the same commit is 169,809 tokens, so that ratio is 3.9×, and the
  caption says so next to the number.

- **The `tree-sitter` extra is gone** (`full` = charset-normalizer alone):
  it shipped seventeen grammar wheels nothing in the package imports — parsing
  lives in the Rust crate. `uv.lock` shrinks by ~370 lines.
- **The landing page's copy now matches the tool**: five scoring modes, the
  τ dial at the shipped 0.05, YAML labelled as the shown (not default)
  format, α attributed to PPR, the toy's numbers reconciled with the hero
  measurement and its denominator's generated snapshot named, `llms.txt`
  naming the one tool that exists.

- **The landing page's headline comparison names its source.** It shipped
  `48,210 → 6,930 tokens, 7×` with no provenance on the page and none in the
  repository either; three independent first-visit probes each reached the
  same verdict — the one number meant to justify adoption could not be checked.
  It now reads 768,268 → 43,769 (17.6×), measured on
  home-assistant/core@1d885bd0 (66 files changed) with the command printed
  beside it, and says plainly that the ratio tracks how much of the changed
  files is unrelated to the change. A test gates the provenance, not the value.

- **The GIL is released for the last three heavy extension calls** (#245):
  `build_project_graph` (a full repository walk plus a tree-sitter parse of
  every file), `resolve_diff_range` (spawns `git`) and `count_tokens`. Held
  under the GIL these blocked every other thread in the host interpreter for
  their whole duration, which is precisely the wall-clock a latency column is
  supposed to attribute to diffctx.
- **The eval sweep no longer runs 45 duplicate cells** (#233): `depth` reaches
  the runner only when it is non-negative, but `internal-bm25`, `rrf` and
  `pit` had no depth excludes, so each ran five byte-identical copies of its
  cell per test set — half the matrix, about a third of the machine hours. The
  smoke cell also asserts its own result now instead of printing it, and is
  handed `HF_TOKEN` so dataset reads are not rate-limited.

- **The eval harness's Python dependencies are a `uv` dependency group**
  (`uv sync --group eval`), locked in `uv.lock` like everything else.
  `requirements-eval.txt` + `.lock` — a second resolver with its own bot —
  are gone; `Dockerfile.eval` exports the group with hashes.
- `paper/v1` left the tree (it lives at tag `paper-v1-grid`); five
  never-called statistics helpers and `reset_to_commit` left `eval/`.
- Test hygiene: locate and pack are pinned to each other's `changed` set
  (pack used to be compared with itself); the path-jail refusal property
  runs on every example and registers the legacy tools once; the deadline
  test requires the ceiling to fire; the panic-profile test reads the
  release table only; the Rust and Python `.diffctx/ignore` anchorers share
  one fixture table instead of a "mirrors" comment.
- **A git subprocess whose output could not be read no longer reports an
  empty diff.** The pipe reader's failure collapsed into an empty buffer
  returned as success, so an unreadable `git diff` was indistinguishable from
  a range with no changes. It is an error now. `is_git_repo` likewise stops
  answering "not a git repository" when git did not run at all (missing from
  PATH, permission denied): only git's own "no" is a "no".
- **The weak stopping threshold never ships without the admission gate.**
  `tau = 0.05` was calibrated with the per-file naming gate on (#65);
  `--scoring bm25` has no graph to build a gate from and rode the weak stop
  anyway, re-admitting exactly the diffuse tail the gate blocks. A scorer that
  produces no gate — BM25, or `DIFFCTX_FILE_ADMISSION=0` — now uses the
  pre-gate threshold (0.12) whenever `--tau` is left at its default value
  (an explicit `--tau 0.05` is indistinguishable from the default and gets the
  same substitution; any other explicit value is used as given).
- **A range whose changed-file list is empty still discloses what it
  withheld**: the third early exit in `resolve_change_set` returned zeroed
  lock-file, ignored and policy counts it had already computed.
- **Rust lifetimes no longer break signature extraction.** `'` was a string
  opener in every language; `fn f<'a>(x: &'a T)` has no closing quote, the
  scanner swallowed the rest of the line and lost the parameter list, and the
  stub fell back to two lines cut mid-signature.
- **`.env` and `.editorconfig` are recognized.** They were registered as
  extensions, and a dotfile has none, so neither ever entered the candidate
  universe. A bare lowercase `build` or `workspace` is no longer classified as
  Bazel — only the capitalized names Bazel actually uses.
- **Scala imports inside an unbalanced brace group are kept.** The
  multi-line join consumed up to 32 lines and never re-scanned them, so an
  `import` in that window vanished; it now stops at the next `import` line.
  Scala 3 `as` renames split on any whitespace, not the literal single space.
- **The C-family pairing loop polls the deadline per pair, not per stem
  bucket** (#210): envoy's 520 files sharing one stem are a single bucket, so
  the bucket-level poll never fired inside the case it was added for.
- `scripts/bitcheck.sh` builds the binary it measures. It read whatever
  `target/release/diffctx` the last `cargo test --release` had left, so a
  `record`/`check` pair around an unbuilt edit compared one stale binary with
  itself.
- The MCP server warns at startup when `DIFFCTX_ALLOWED_PATHS` is unset, so
  running unconfined is a choice the log records rather than a default nobody
  sees.
- CI: `sensitivity-check` installs the pinned Rust toolchain before syncing
  (the sync compiles the extension); a release run that skipped PyPI attaches
  its wheels and sdist to the GitHub release instead of shipping none.
- **An expired compute deadline no longer kills the process.** The release
  profile set `panic = "abort"`, so the deadline — which fires as a panic on
  purpose, because the phases it guards return no `Result` — reached a
  published wheel as SIGABRT instead of an error (measured: signal 6 from a
  `pip install`ed 1.15.0 wheel). For the MCP server, which abandons a
  timed-out worker thread and keeps serving, that took every concurrent
  request down with it. The profile now unwinds, which is what lets PyO3
  convert a panic into a Python exception at all, and the deadline arrives as
  `TimeoutError` (`_diffctx.ComputeTimeoutError`) that a caller can catch. The
  test profile is now the shipped profile: the old `release-unwind` clone is
  exactly what let this mechanism pass its own test while aborting in
  production.
- **A timeout too small for git to answer no longer accuses the repository.**
  `is_git_repo` collapsed every failure into "false", so `timeout=0` reported
  a valid repo as "not a git repository" instead of saying it timed out.
- **The `changed` role is recorded where the substitution happens** (#209),
  not re-derived from a shared start line in three places (pack render,
  `locate`, and the post-pass coverage rank, the last scanning every core id
  per candidate). `SelectionResult::stand_in_ids` carries the fact and
  `types::carries_change` is the single predicate.
- **`<script type=>` is read from the AST** rather than scanned out of the
  start tag's text (#213), so `type = "..."` with spaces around the `=` and
  single-quoted values are handled by the grammar instead of by hand.

- **The per-file admission gate (#65) now covers every selection path**
  (#211): both post-selection passes and both singleton comparators used to
  admit files the greedy was forbidden to open. The rescue pass keeps a
  measured escape — when the selection holds no context at all, an admissible
  answer beats an empty one. Singletons admit via a wider declared-relation
  reachability (config keys, latex/terraform references) so weak-but-declared
  channels are not starved. Net on the 2725-case oracle corpus: 133 cases
  fixed, 6 explained regressions (`known_below_threshold.txt` 195 → 68).
- **`--alpha` now actually reaches PPR scoring** (it was validated and then
  silently discarded; every run used the default damping regardless).
- **A fragment deferred by the per-file ceiling still sets the stopping
  peak** (#197): the tau bar was being calibrated on whatever foreign-file
  fragment came after the deferred argmax.
- **Test-file imports are read from every fragment of the file** (#217):
  module-level imports land in a fragment appended after the definitions, so
  the old first-fragment read never saw them and the `test_direct` weight
  never fired for tree-sitter languages. Test-naming edges also join the
  naming class, so a `widget_test.go` with no import is admissible context.

## [1.15.0] - 2026-08-19

### Added

- **Changed files that produced no fragments are disclosed in the md/text
  output** ("Changed files not represented in the output"): a range whose
  selection dropped some changed files no longer hides the gap — the footer
  names exactly the changed files absent from the fragment list. Derived
  from the already policy-clean `changed_files`, so withheld paths can never
  appear in it.

### Fixed

- **Path-reference ambiguity cap counted duplicate index keys** (#207): every
  file was indexed under its absolute AND repo-relative path, so
  `MAX_FILES_PER_PATH_REF` (8) effectively halved, and host directory
  components (`/home/runner/work/...`) matched references they had nothing
  to do with. The index now carries one repo-relative posix entry per file.
- **`<script>` type detection** (#213): `data-type="json"` no longer opts a
  real JavaScript block out of parsing, and a legal MIME parameter
  (`type="text/javascript; charset=utf-8"`) no longer degrades the block to
  raw line windows.
- **Scala import/package extraction gaps** (#215): Scala 3 renames
  (`import a.b.C as D`, `a.{B as C}`) keep the original name, multi-line
  brace imports keep their selectors, and nested package blocks no longer
  concatenate sibling scopes into a nonexistent package.
- **Rust `pub use` re-export registration no longer depends on file
  iteration order** (#199): registration now runs after the definition maps
  are complete, so a re-export defined in a later-iterated file still
  resolves (`rust_027_arc_mutex` left the corpus baseline on this fix).
- **The per-file budget ceiling now also gates signature substitution**
  (#212): a file at its ceiling can no longer keep placing signature stubs
  ahead of other files' cores.
- **A signature stub substituted for a changed core renders as `changed`**
  (#209): the stub shares the core's location, and both surfaces (pack render
  and locate) now agree it carries the change, same as an excerpt. Ordinary
  context signatures stay context.
- **Config-key word boundaries treat non-ASCII bytes as word bytes** (#216):
  a config key ending exactly where a non-ASCII letter begins (e.g. inside
  `tokenización`) is no longer a match, restoring the Unicode-`\b` rejection
  the Aho-Corasick rewrite lost.

## [1.14.0] - 2026-08-16

### Fixed

- **Changed secret-classified files (`id_rsa`, `*.key`, `*.pem`, …) are now
  disclosed in `policy_excluded_count`** (#214): they were silently dropped
  before the ignore-exclusion disclosure ran, so a change touching only
  secret paths printed a bare stub and a mixed change under-counted its
  withheld files. Count only — the paths themselves stay out of the output,
  same stance as `.diffctx/ignore`. The renderers' note now reads "withheld
  by exclusion policy" to cover both families.
- **The compute deadline and the git subprocess timeout are per-run, not
  process-global** (#210): concurrent MCP requests overwrote each other's
  ceiling (a short-timeout request could abort a long-timeout one mid-flight,
  and vice versa disable it), an expired ceiling was never cleared and leaked
  into later in-process runs, and a single flooding edge builder could outrun
  the whole timeout between checks. The deadline is now a value threaded
  through the run, the git timeout is thread-scoped, and the known flooding
  loops (config-key scan, C-family pairing, Python identifier emission) poll
  the deadline inside the loop.
- A failed Aho-Corasick automaton build in the config-edge builder now logs a
  warning instead of silently disabling the entire keyed channel (#216).

- **A commit touching only excluded paths now renders its disclosure** (#188
  completion): the YAML/Markdown/text renderers and the CLI's empty-diff exit
  treated `ignored_changes`/`policy_excluded_count` as "no output", so the one
  case the disclosure exists for — every hunk withheld — printed a bare stub
  and exited 4. All three renderers, `locate`, and the exit path now count the
  disclosure as content.
- **Scala import with `}` before `{` no longer panics** the edge build
  (`import a}.{B` in any `.scala`/`.sbt` line aborted the whole run).
- The corpus harness (`build_diff_context_in_memory`) now passes the per-file
  admission gate to selection, matching the shipped pipeline; the full corpus
  is bit-stable under the fix (2902 passed, baseline unchanged).
- An absurd `timeout` value can no longer wrap the compute deadline into the
  past (saturating arithmetic); the token-cache eviction sweep no longer
  deletes another process's in-flight temp file.
- Text renderer writes one path per line (a comma or newline inside a path
  made the joined line unparseable).

### Changed

- **New default operating point: per-file admission ON, `tau` 0.12 -> 0.05,
  `core_budget_fraction` 0.5 -> 0.4** — the v5 evaluation cycle's validated
  winner. A file whose only connection to the change is proximity (sibling
  directory, shared rare token, lexical similarity) is no longer selectable as
  context; it must be naming-reachable (an import/call/type-ref path from the
  changed set, up to two hops, either direction). The weak stop then spends
  the freed budget inside that admissible set. Evidence chain: 12-cell
  screening grid (corpus known-failures 227 -> 196 with three xfails retiring;
  the strict-tau admission variant was killed by a significant real-commit
  recall loss), tau x cbf calibration + held-out validation (0.6815 vs 0.6684
  for the old point), and a six-arm confirmation sweep on the three 500-case
  test splits: file_recall parity with the old default, contextbench
  file_precision +0.041 (bootstrap CI excludes zero), dcbench-372 paired
  nontrivial recall within noise at -4% tokens. Opt out with
  `DIFFCTX_FILE_ADMISSION=0` and `--tau 0.12` to reproduce the old behaviour
  (#65).

- **Selection enforces a per-file budget ceiling** (#194): while other files
  still have unplaced candidates, one file may not consume more than
  `SELECTION.per_file_budget_fraction` (default 0.25) of the budget — the
  reporter's +9k-line generated JSON no longer crowds 34 source files out of
  the output. Blocked candidates are deferred, not dropped: once every other
  file has had its chance the ceiling lifts, so a single-file change still
  fills the whole budget.

## [1.13.0] - 2026-08-04

### Added

- **Inline `<script>` and `<style>` in HTML are parsed with their own
  grammars** (#181). A changed function inside a single-file web app's script
  now surfaces as a named definition fragment at its real file lines instead
  of degrading to a raw line window with no symbol boundaries. JS and CSS
  fragments overlay the `script_element`/`style_element` containers the way
  methods overlay a class; `type=` attributes naming non-JS payloads (JSON,
  templates) opt out.

- **`--diff <duration>`** — a time window instead of a revision: `24h`, `8d`,
  `90min`, `1h30m`, `2w` (units `s`, `m`/`min`, `h`, `d`, `w`, composable). The
  window resolves to the last commit before it and diffs the working tree
  against that, so one flag covers the commits made inside the window plus the
  uncommitted and untracked work on top — the "what have I touched today"
  question, which previously meant counting `HEAD~n` by hand. A window older
  than the repository falls back to the empty tree, so nothing is silently
  dropped. Both CLIs and the MCP `diff_ref` share the resolver; a ref that
  happens to look like a duration (a branch `24h`, an abbreviated sha) is
  probed first and keeps its git meaning, so no existing invocation changes.

- **`locate` discloses its own blind spots** — a `coverage` block and an
  `overflow` ranking, both omitted when there is nothing to report so a clean
  run costs no tokens. Trust drives repeat calls: an agent told honestly where
  the selection is thin can grep the gap itself, while one told nothing has to
  distrust the whole answer.

  `coverage.unparsed_files` names changed files whose language diffctx claims to
  parse but which yielded no symbol-level structure — nothing else in the output
  says the parser came back empty there. `zero_edge_files` names changed files
  with no graph edge in either direction, where relevance had no path to travel.
  `ppr_truncated` reports a diffusion cut short by its push cap.
  `overflow` ranks the admitted candidates that did not fit, with a one-line
  `why` and no bodies, capped at 50 entries against a full `overflow_count`.

  `coverage.next_up` counts how many of those a 25% larger budget would admit,
  and is zero when the budget was not what stopped selection — at `--budget -1`
  nothing is crowded out by tokens, so there is nothing to report. It feeds a
  documented `confidence` heuristic in [0, 1]
  (`parsed_share * linked_share * fit_share`, less 0.1 when PPR truncated),
  which says how much of the changed surface the run could see and fit and
  deliberately does **not** claim the selection is correct. Pack output is
  byte-unchanged — verified against the full 2902-case corpus (#136).
- **`--scoring pit`** — percentile fusion, the successor to `rrf`. Both blend
  the structural (`ego`) and lexical (`bm25`) signals over the same candidate
  universe; the difference is what is blended. `rrf` reduces each component to a
  rank, which discards the magnitude that says "this scored near zero", and on
  the oracle corpus that costs 79 cases against plain `ego` — every loss on
  precision, because BM25 gives any generic-token match a small positive score
  and `1/(k + rank)` promotes it to real fused mass. `pit` keeps the position
  instead, via each component's empirical CDF: a fragment in the 5th percentile
  of a signal contributes 0.05 from it, so two weak opinions cannot manufacture
  a strong candidate. `score = blend·PIT(ego) + (1-blend)·PIT(bm25) + bonus·[both
  in top-k]`, with `DIFFCTX_PIT_BLEND=0.65`, `DIFFCTX_PIT_AGREEMENT_BONUS=0.10`,
  `DIFFCTX_PIT_AGREEMENT_TOP_K=20`. Measured on the full corpus it recovers 40 of
  those 79 cases (`rrf` 450 below-threshold, `pit` 410) and still trails `ego`
  (371), so **`ego` remains the default** and fusion has yet to earn it (#125).

  Ablations settled *why*, and the answer is not calibration. At `blend=1.0` the
  lexical arm contributes nothing to the score, and fusion still scores 388
  against ego's 371 — so no mixing weight can recover the gap. Substituting the
  identity for the percentile at that blend reproduces ego **exactly** (371),
  which rules out every other difference between the fusion path and ego: the
  restricted score map, the max-normalisation with cores pinned to 1.0, and
  `finish_scoring` over the pre-filtered union all cost zero. The entire
  structural gap belongs to the transform.

  `DIFFCTX_PIT_TRANSFORM=maxnorm` fuses the components on their rescaled scores
  instead of their distributional position, and dominates the percentile at
  every blend measured (371 / 371 / 380 / 396 at blend 1.00 / 0.95 / 0.85 / 0.65
  against 388 and 412 for the percentile). It still does not beat ego: both
  curves rise monotonically with lexical weight, so in both families the optimum
  sits at zero lexical weight.

  One number invites a wrong reading: `--scoring bm25` alone scores 124, far
  ahead of ego's 371. It is not better — it emits a median of 6 fragments to
  ego's 10, half of them the change itself, and 71% of its failures are lost
  recall against ego's 19%. The corpus metric `recall * (1 - forbidden_rate)`
  has no over-selection term and a saturating forbidden term, so it rewards
  conservatism; the comparison is a metric artefact, not a ranking result.
- **`--scoring rrf`** — reciprocal-rank fusion of the structural (`ego`) and
  lexical (`bm25`) signals: each ranks the same candidate universe, and a
  fragment scores `Σ 1/(k + rank_i)` with `k=60` (`DIFFCTX_RRF_K`). Fusion on
  ranks alone removes the score-scale calibration between the two signals
  that made the deployed mixture rank below its own lexical component on
  genuine retrieval, and the candidate set becomes their union rather than
  either one alone. EGO's structural guards (hub-noise and
  generic-config-only suppression) and the per-file cap are re-applied to
  the union against the fused scores, so the wider candidate set does not
  leak the noise EGO already rejects. `ego` remains the default (#125).
- **`--mode locate`** emits the ranked selection as compact
  `diffctx.locate.v1` JSON — path, line range, kind, symbol, relevance score
  and machine-readable provenance reasons (`changed`, `edge` with category /
  strongest source / mass, `proximity` seed-hops) with **no source bodies**:
  a navigation prior for agents at a fraction of pack-mode tokens. Available
  on the Python CLI, the native binary, and the MCP `diffctx_context` tool
  (`mode="locate"`); pack output is byte-unchanged (#126). Each item carries
  a coarse impact `group` (`test` / `type` / `config`) and the header a
  blast-radius `summary` (files, changed, context, tests) — with
  `--diff --mode locate` this answers "what does my uncommitted change
  touch, and which tests cover it" in one call (#135).
- `DIFFCTX_PROVENANCE_DUMP=<path>` writes one JSONL record per scored
  candidate — relevance, core/selected verdicts, seed-hop distance, and
  per-edge-category incoming mass — for offline analysis of why the selector
  included or skipped a fragment. Experimental telemetry, not a stable
  interface; the rendered output is byte-identical with the variable set
  (#93).
- The YAML test-case schema can express **deletions and renames**
  (`repo.deleted_files`, `repo.renamed_files`), so rename regression cases
  exercise git's real rename path instead of silently degrading to adds
  (#176).

### Security

- **A symlinked directory inside a repository was a way out of it.** The
  `fragment_ids` reader checked containment lexically — rejecting `..` and
  absolute paths — which admits `escape/secret.txt` where `escape/` is a symlink
  pointing above the repository root. A property fuzz over hostile path shapes
  found it reading a planted file outside the jail. Containment is now decided
  after resolution, the fuzz runs in CI, and the case is pinned separately so it
  holds where hypothesis is unavailable.
- **Releases are verifiable.** Every artifact attached to a release — wheels,
  sdist, standalone binaries and the SBOM itself — now carries signed SLSA build
  provenance from the release workflow's OIDC identity
  (`gh attestation verify <file> --repo nikolay-e/diffctx`), PyPI uploads state
  `attestations: true` explicitly rather than relying on an action default that
  has changed between versions, and a CycloneDX SBOM ships as a release asset.
  The binaries are what this is for: unlike the wheels they had no package index
  vouching for them. SECURITY.md documents the verification commands.
- **Error payloads no longer disclose resolved paths.** A refusal used to name
  the path the filesystem resolved to, which told a caller that had just been
  denied exactly what lay outside its jail; and an `OSError` rendered with its
  absolute filename into returned content. Messages now echo only the argument
  the caller supplied, and carry no traceback (#147).

### Changed

- **MCP: one tool instead of three.** `get_diff_context` becomes
  `diffctx_context` and its `diff_range` parameter becomes `diff_ref`;
  `get_tree_map` and `get_file_context` are off by default and return with
  `DIFFCTX_MCP_LEGACY_TOOLS=1`. Tool definitions are sent on every request of
  every session before any work happens, and the three-tool surface cost 1063
  tokens of every context window it was installed in against 267 for the single
  tool (-75%, `o200k_base` over each serialized `{name, description,
  inputSchema}`).

  The default `mode` is now `"locate"`, and the new `fragment_ids` parameter
  reads the bodies of ids from a ranking — `"<path>:<lines>"`, taken straight
  from locate's own fields — so a diff question resolves in two calls that pay
  only for the fragments actually chosen. `mode="pack"` restores the previous
  one-call behaviour. Bodies are read at the diff range's end revision rather
  than from the working tree, so spans from a historical range are not
  mis-sliced, and `.diffctx/ignore` is enforced on `fragment_ids` as it is
  everywhere else (#127).

### Fixed

- **The `.diffctx/ignore` withheld-files count counts files, not hunks.** A
  withheld file with several separated edits inflated the "N changed file(s)
  withheld" notice — the one number a reviewer uses to judge how much of the
  change the output actually shows.

- **C# and Scala regained real cross-file reach after the tags gate** (#131,
  #179). The tags fallback had been these languages' only working linkage:
  Scala's import regex captured a truncated prefix (`com.foo.` instead of
  `com.foo.Bar`), so production Scala produced literally zero import edges;
  chained `package` clauses and `package object` parsed wrong; C# `using`
  resolution required the namespace declaration to sit in the same fragment
  as the lookup key, which per-method fragmentation almost never satisfies.
  Scala imports are now parsed structurally (brace selectors `{A, B => C}`,
  wildcards `._`/`.*`/`given`, object-rooted prefixes like `Tables._`), the
  C# `using` regex accepts aliases, and both builders gained a member-use
  channel: a `receiver.member(...)` call site links to the fragments defining
  that member, but only between file pairs already related through an import,
  a named type, or inheritance — a name match alone stays tags-grade evidence
  and is dropped. Type-name lookups now carry the same ≤8-file ambiguity bar
  as the C-family builder instead of fanning out unbounded. Corpus: 19 cases
  fixed / 1 broken (281 → 263 known-below-threshold), including 13 of the 14
  C#/Scala one-hop cases the tags gate broke.

- **Graph construction no longer hangs on large repositories** (#116, #121).
  Four independent fan-out defects each produced tens of millions of edges on
  envoy-class repos (6k C-family files, 520 sharing the stem `config`):
  `TestEdgeBuilder` paired every test fragment with every fragment of every
  same-stem file (180M edges alone); the C-family builder linked includes by
  bare basename and cross-multiplied same-stem headers×impls at fragment
  level; `link_by_path_match` substring-matched every reference against every
  indexed path; and the config-to-code builder ran every key regex over every
  code fragment (replaced by one Aho-Corasick pass with exact `\b` semantics —
  byte-identical output, 42s → 1.2s measured). Together: an envoy commit that
  never finished under 240s now completes in ~60s; on the 372-instance dcbench
  corpus the produced count rose from 185 to 207 at an unchanged 60s cap.
  Resolution rules that made it possible: a name carried by more than 8 files
  cannot identify a target (ambiguity cap), test/header pairing is scoped to
  the co-located directory first, and file-level relations (an include, a
  path reference, a header/impl pair) now link one representative fragment
  per file — the same representative the sibling builder always used — rather
  than every-fragment-to-every-fragment.
- **The compute deadline now covers the library path** (#121). `timeout` only
  ever bounded git subprocesses; pyo3/MCP callers could sit through an
  unbounded edge build (observed: 8+ minutes past a 420s deadline). The edge
  phase now checks a wall-clock deadline between builders and surfaces expiry
  as an error instead of a hang.
- **Token cache eviction actually reaches its cap** (#122). Evicting one
  random shard of 256 per run is the coupon collector's problem (~1570 runs
  to touch every shard); the cache was measured at 6.3GB against its 512MB
  cap. Each run now sweeps a 16-shard window, reaching full coverage in ~50
  runs.
- **A tiny edit no longer ships the enclosing body as context** (#184). The
  excerpt downshift compresses a changed oversized function to its hunk
  window, but the body's gap chunks re-entered the output as *context* — a
  2-line edit in a 100-line function shipped 81 lines of the body it had just
  compressed. Context candidates that are slices of a core fragment's span
  are now dropped; signature stubs stay.
- **Tags edges are now a fallback, not dual coverage** (#131). The
  identifier-pair builder ran unconditionally, duplicating every dedicated
  semantic edge with same-weight noise; its emissions now survive only where
  at least one endpoint file has no dedicated semantic edge at all. Largest
  single corpus improvement on record: 118 cases fixed, 29 broken (net −89;
  baseline 371 → 281, one stale Swift `xfail` retired). On real commits the
  weakest measured languages double their nontrivial recall (Swift 0.049 →
  0.104, Elixir 0.059 → 0.137) with Tier-1 languages unchanged; the two
  concentrated losses (C#, Scala one-hop reach that only tags provided) are
  the named target of the dedicated-builder work in #179.
- **A gitignore negation no longer excludes the file it un-ignores** (#193).
  `check-ignore -v` prints a record when the last matching pattern is a
  negation — the path is then explicitly NOT ignored — and the record parser
  treated any record as an exclusion, silently dropping files like an
  un-ignored `SECURITY.md` from the diff context. Negation records are now
  skipped for gitignore and `.diffctx/ignore` alike: a policy negation is the
  user re-including a path in the policy's own terms.
- **Withheld changed files are visible as withheld** (#188). A changed file
  excluded by ignore rules vanished silently — a reviewer reading the output
  filed "no tests" against a change whose tests the tool had dropped.
  gitignore exclusions are now listed by path under `ignored_changes`;
  `.diffctx/ignore` exclusions surface as `policy_excluded_count` only, since
  re-publishing the paths a declared confidentiality policy withholds would
  undo the policy (#85).

- **`--scoring pit` was rejected by both CLIs.** The engine, the MCP server and
  the eval harness all accepted the mode, while `diffctx --scoring pit` and the
  standalone binary refused it: each CLI enumerated the accepted values in its
  own literal, and neither was updated when the mode landed. Both now read
  `SCORING_MODES` from the engine, and a test pins the list in both directions —
  a mode the engine parses but does not advertise is as much a defect as the
  reverse (#125).

- **`.diffctx/ignore` no longer stops applying when `git check-ignore` fails or
  when a path contains a newline.** Two holes, both silent. The batched check
  passed every diff path *plus every ancestor directory* as argv, so a
  monorepo-sized range hit the platform limit, git failed to spawn, and the
  result was read as "nothing is ignored" — the one answer that publishes what
  the user asked to withhold. Paths now go over `--stdin` (fed from a private
  temp file, not a pipe we write ourselves — writing the payload before reading
  stdout deadlocks once it outgrows the pipe buffer), and the exchange is
  NUL-delimited in both directions: line-delimited input split
  `secret\nname.py` into two phantom queries, git answered about the stem, and
  the real path never got a verdict. On failure the check now fails **closed**
  when `.diffctx/ignore` declares patterns — excluding everything queried rather
  than risk publishing it — and stays open when it declares none, so a bare
  clone (where `check-ignore` cannot run at all) still produces output.
- **An untracked file is no longer loaded into memory to count its lines.** The
  untracked scan runs before any size filter (`max_changed_file_size` is
  enforced later, in fragmentation), so a dirty tree holding one multi-GB log
  allocated all of it up front. Counting is now chunked over bytes with
  streaming UTF-8 validation; a minified bundle that is one line hundreds of
  megabytes long is bounded too, which a line-based reader would not have been.
  Line counts are unchanged.
- **Acronym-prefixed test files are recognised** — `XMLTest`, `HTTPTest`,
  `DBTest`, `UITest`, `IOTest`, `JSONSpec` all read as ordinary source because
  the CamelCase rule demanded a lowercase character before the marker. A capital
  `T` is itself the word boundary, and the markers are matched case-sensitively,
  so `latest`/`contest`/`attest` were never at risk from dropping that guard
  (#182). `PodSpec`/`JobSpec` and `ABTest` are accepted over-classifications:
  no name-based rule separates them from `AuthSpec` and `FooTest`.
- **`locate` counted tests with its own weaker classifier**, so `summary.tests`
  in the blast-radius block undercounted: it lowercased the path first, which
  hides `FooTest.java`, `AuthSpec.scala`, `widget-spec.js` and `src/tests.rs`.
  It now shares `crate::testfiles` with the edge builder and the needs matcher.
  A `testing/` directory no longer counts as a test tree (it is Go's stdlib
  package name and such directories hold helpers). Affects
  `diffctx.locate.v1` output only; pack selection is unchanged.
- **An inverted line span can no longer reach a `FragmentId`.** `line_count()`
  is `end - start + 1` on unsigned integers, so it panicked in debug and wrapped
  to ~4 billion in release, always somewhere downstream of whoever built the
  span; it had been fixed twice at call sites. The constructor now asserts in
  debug and clamps to a one-line span in release.
- **Rename records with a missing destination are no longer treated as
  renames.** The two `-z` walkers disagreed on validation; they are now one.

- **The lexical similarity builder no longer holds an unbounded pairwise
  accumulator** (#116). Its output is bounded by `top_k_neighbors`, but the
  intermediate `FxHashMap<(u32, u32), f32>` was not: it held every distinct
  fragment pair co-occurring in any posting list under `max_postings`, i.e. up to
  `terms x C(max_postings, 2)` entries. On one large instance that reached 199M
  pairs and tens of GB resident. Contributions now accumulate into a flat vector
  and reduce by pair — 12 bytes per contribution against hashbrown's ~16 plus a
  transient copy of the whole table on every doubling rehash, so peak drops
  several-fold and the rehash spikes disappear. The sort is deliberately
  **stable**, which preserves each pair's original contribution order and keeps
  the f32 sums bit-identical; `sort_unstable` would reorder within a run and f32
  addition is not associative, which could flip a pair across `min_similarity`.
  Pass 6's top-k cut now breaks weight ties by neighbour index, since candidate
  order derives from a sorted pair list rather than hashmap iteration. Verified
  byte-identical output across four scoring modes x three diff ranges, and
  corpus-neutral (2902/2902).
- **One answer to "is this a test file"** (#182). Two implementations disagreed:
  a per-language dispatch gating `TestEdge` emission and a flat suffix list
  gating test-need match strength, so a `.kts` file was a test to one and not the
  other and the two halves of "this is a test for the changed code" could hold
  independently. Both also accepted any stem merely *ending* in the letters
  `test` — they lowercased the name before comparing, which destroys the
  CamelCase boundary the JVM/Scala convention relies on, so `latest`, `greatest`,
  `contest` and `attest` were all classified as tests. Now one
  `testfiles::is_test_path`, where a `test`/`spec` marker counts only at a word
  boundary: its own `_`/`-`/`.`-delimited segment, or a capitalised `Test`/`Spec`
  in the original name. `conftest.py` keeps its previous non-test classification,
  which corpus cases depend on. Corpus-neutral (2902/2902).
- **Latency accounting reconciles with the wall clock** (#183). The phases
  reported only the heavy stage, so a 182s run showed 5.8s of instrumented work
  with nothing to say where the rest went — which is what made a slow range look
  like an unexplained hang. The pre-heavy stage (hunk parse, untracked scan,
  ignore resolution, the `git diff` calls) is now timed as `pre_phase_ms` and
  included in `total_ms`, and the debug log emits `selection` (which has always
  covered the three post-passes) alongside the heavy line. On the range from #121
  that immediately localises the cost: `selection 216.5s, total 222.4s`. The
  reported phases now sum to the total within a render-sized residual, and a
  Python-level test asserts that so a future stage added outside the
  instrumentation fails loudly instead of vanishing — it caught `pre_phase_ms`
  missing from both pybridge call sites while being written.
- **Flat files finally get sub-file granularity** (#105, #107). An uncovered
  region became one fragment however long it was, so a file the grammar extracts
  nothing from — a flat bash script, a `CMakeLists.txt`, any language without a
  grammar — collapsed into a single whole-file chunk and nothing narrower could
  ever be selected. Long gaps are now split into bounded chunks, cutting at a
  blank line where one is within reach, reusing the thresholds that already
  govern sub-fragmenting large definitions rather than adding a second size
  policy. Two consequences: a one-line diff no longer renders the whole file, and
  the file's *unchanged* remainder becomes available as context at a useful
  granularity instead of being all-or-nothing. On the corpus this moved
  `gap_160_shell_terraform_vault_init_single_import` from below-threshold to a
  full 100%, so its baseline entry is gone.
- **`xfail:` in a YAML case was an unconditional silent skip.** The runner
  returned success before building the repo, so a marked case proved nothing and
  an XPASS was unobservable — the day its bug got fixed it still reported a pass.
  `known_below_threshold.txt` is enforced bidirectionally for exactly this
  reason; the two suppression mechanisms now agree. Marked cases run, and one
  that passes fails with instructions to drop the marker. Twelve of the 44
  markers turned out to be stale and were removed (ansible jinja templates,
  HTML `script src`, Rust `build.rs`, an abstract-class case, six C#/PHP one-hop
  cases, Haskell record syntax, a shell/terraform same-file case); 32 remain
  legitimately failing.
- **Excerpt downshift for mostly-unchanged cores** (#149, closing #105, #107 and
  the scoping half of #114). A core fragment is now rendered as its hunk-window
  excerpt whenever that window covers no more than half of it, instead of only
  when the budget forces the substitution. The old rule made granularity a
  function of leftover budget rather than of how much actually changed: the same
  402-line `CMakeLists.txt` shipped whole at `--budget 8000` and tightly
  excerpted at a small budget.

  Two changes make it work. Excerpts are now generated for kinds that *have* a
  signature variant as well — a signature is not a substitute for a
  mostly-unchanged function, because it drops the changed lines, which is the
  one thing the fragment was selected to carry. And `select_core_fragments` now
  reports which cores it satisfied rather than letting the caller infer it from
  id membership: a core represented by a substitute has a different id, so it
  looked "skipped" and the full fragment was handed straight back to the greedy,
  which re-emitted it alongside the excerpt.

  `render` also had to agree with `locate` that an `Excerpt` carries the
  `changed` role. Its id is a synthetic span cut out of the core and is not in
  `core_ids`, so without that the downshift would have stripped the change
  marker from the output — worse than the over-dump it replaces.

  Measured on the reported shapes: a 122-line bash script with one changed line
  goes from the whole file to a 7-line window; a 402-line `CMakeLists.txt` from
  the whole file to 7 lines; a 264-line JavaScript function with two changed
  lines from the whole function to an 8-line window plus the enclosing
  signature as context.
- **Diff-header paths escaping the repository root were accepted on Linux.**
  `Path::starts_with` compares components, not locations, and `canonicalize`
  fails for a path that does not exist — the normal case for the old side of a
  deletion. The guard fell back to the lexically joined path, and
  `<root>/../../escape.py` starts with `<root>` component-wise. It only failed
  on macOS, where the temp root canonicalizes through `/var → /private/var`, so
  the protection rested on an accident of filesystem layout; on Linux the
  accepted path reached `read_file_content`, whose `exists()` check the OS
  resolves through `..`, so content outside the repository could be read into
  the output. A `..` or absolute component is now rejected before any
  resolution. `--with-raw-diff`'s section filter was a second copy of the same
  guard with the same hole; both now share one resolver (#147).
- **`core.excludesFile` was written to a guessable name with `fs::write`**,
  which follows a symlink and truncates its target — so a pre-planted name in
  the shared temp directory could redirect the write. Now `O_CREAT | O_EXCL`
  with mode 0600 and a bounded retry (#147).
- **A rejected or unrecognized diff header charged its hunks to the previous
  file.** The hunk loop could not tell "not a path line" from "path refused",
  so the previous file's paths stayed live. Reset now happens on `diff --git`,
  the per-file boundary git always emits.
- **`TestFileDiscovery` matched the changed file's bare stem repo-wide**, so one
  changed `mod.rs` pulled in every other `mod.rs` in the tree. Bare-stem pairing
  is now scoped to the changed file's own directory, which is what makes such a
  pair meaningful; test prefixes and suffixes still match anywhere (#65).
- **Externally imported types became unanswerable information needs.** The
  external-symbol filter gated only the call-reference loop, so
  `from typing import Optional` plus `: Optional[int]` demanded a definition of
  `optional` from the repository — permanently unsatisfied, which inflates the
  diversity bonus for every candidate and lends match strength to any file
  mentioning the same stdlib type (#65).
- **The nontrivial-context rescue could spend its whole allowance on one file.**
  Its "file not yet represented" filter was a snapshot taken before the loop.
  The metric it serves is file-level, so a second fragment of an already-reached
  file buys nothing and costs the next file its chance.
- **Core seed selection depended on fragment order.** The tie-breaks compared
  kind class and span length only, so equally-ranked candidates were resolved by
  parser emission order — reversing it moved which code the output marks as
  changed. All three selectors now end on the fragment id.
- **Two panics reachable from repository content**: generated-fragment
  truncation checked the cap against the id's line span but sliced the actual
  text, and signature generation produced an id whose end preceded its start
  when a fragment's span was wider than its content. Both are now clamped.
- MCP `get_file_context` reported the raw glob match while checking containment
  on the resolved path, so a file accepted through a symlink raised an
  uncaught `ValueError` instead of returning its contents (#147).
- `build_locate` rejected an empty `diff_range` that `build_diff_context` treats
  as the working tree, so two entry points into one pipeline disagreed.
- Sibling grouping deduped with `Vec::contains` against the bucket, making it
  quadratic in exactly the shape it exists for — thousands of files in one
  directory (#116).

### Removed

- The dead `low_relevance_threshold` gate.
  `PipelineConfig.low_relevance_filter` was `false` for every scoring mode, so
  `filter_low_relevance` — and with it `FILTERING.low_relevance_threshold`
  (0.015) and its `size_penalty_*` scaling — could never execute;
  `filter_positive_relevance` was always the gate that ran. ContextBench result
  rows nevertheless stamped `low_relevance_threshold: 0.015` into their `config`
  block, so every recorded run attributed its selections to a threshold that
  never fired. Removed on both sides. Bit-equivalent: identical output across
  four scoring modes × three diff ranges, plus the full 2725-case corpus.
- Phantom knobs that only ever fed a discarded value:
  `GRAPH_FILTERING.git_rename_similarity_threshold` (its return value was
  dropped at the single call site) and `GitConfig`'s `poll_interval_ms` /
  `default_timeout_seconds` fields, which nothing read. Also a
  `_check_allowed(path.resolve())` in the MCP path validator that ran under a
  comment claiming it closed a symlink-swap race, while comparing the same
  already-resolved value against the same allowlist.

## [1.12.3] - 2026-07-27

### Added

- **Scoop install on Windows.** This repository is now itself the bucket:
  `scoop bucket add diffctx https://github.com/nikolay-e/diffctx` then
  `scoop install diffctx/diffctx`. The manifest moved from `packaging/scoop/`
  to `bucket/diffctx.json`, where `scoop bucket add` reads it, so CD pushing
  the regenerated manifest to `main` is the publication step. Previously the
  manifest was correct but unreachable — no bucket existed, so
  `scoop search diffctx` found nothing.

- `--with-raw-diff` bundles git's raw unified diff ahead of the selected
  context in every Python-CLI format (md/yaml/json/txt) and in the Python API
  (`build_diff_context(..., with_raw_diff=True)`). Additive only — selection is
  byte-identical with and without it — and not charged to `--budget`; the
  stderr token summary reports the real output size and breaks out the patch's
  share. Lock-file (#112), ignored and secret-like sections stay omitted. Not
  in the native binary or the MCP server yet (#150).
- Token counting is documented explicitly: every count and `--budget` use
  tiktoken `o200k_base` (GPT-4o family) and are approximate for other model
  families — `docs/product/token-budget.md`, plus a `Token counting` section in
  `--help` (#150).
- A GitHub Action (`action.yml`) runs diffctx as a CI step and exposes the
  context file, its exact token count and an `empty` flag as step outputs, so a
  downstream job can feed an LLM without re-tokenizing
  (`docs/product/github-action.md`, #145).
- The Claude Code plugin declares its MCP server self-bootstrapping:
  `uvx --from 'diffctx[mcp]' diffctx-mcp`. Installing the plugin no longer
  assumes `pip install 'diffctx[mcp]'` has already happened — `uv` fetches it
  on first use. (The entry point rather than the `diffctx mcp` subcommand: the
  subcommand only exists from this release on, so on any older version the
  bare command would try to map a directory named `mcp`.)
- `diffctx mcp` starts the MCP server, alongside the existing `diffctx-mcp`
  console script. MCP registries publish a *package* name, and clients that
  derive the executable from it run `diffctx` — which started a tree-mapping
  run and wrote 31 MB of the working directory into the protocol transport
  instead of speaking MCP. Both spellings now reach the same server.

### Security

- **A diff range could re-enable repository-configured diff commands.** The
  range validator allowed a leading `-`, so `--ext-diff` or `--textconv` passed
  as a "range" landed in argv *after* the `--no-ext-diff --no-textconv` that
  every diff invocation sets — undoing them and letting `.gitattributes` run
  external commands. Neither side of a range may now begin with a dash, and
  single revisions are additionally rejected for whitespace or control
  characters (a newline split one `cat-file --batch` request into two). Refs
  starting with a dash are unaddressable on a git command line, so nothing
  legitimate is lost.
- MCP tool calls had no wall-clock deadline — the CLI's watchdog covered only
  the CLI, leaving parse, fragmentation and scoring unbounded on the MCP path.
  All three tools now share the CLI's 300 s default.
- `SECURITY.md` documents prompt injection via repository content honestly: it
  is inherent to moving repository text into a model's context, diffctx does
  not detect or neutralize it, and output must be treated as untrusted.

### Fixed

- **A changed file could vanish from the diff entirely when `.gitignore`
  excluded its parent directory.** `check-ignore --no-index` — required for
  `.diffctx/ignore` to apply to tracked files — also revives git's rule that a
  file cannot be re-included once a parent directory is excluded. pandoc
  excludes every dotted root entry with `/*.*` and re-includes `!.github/**`;
  git keeps the tracked workflow file, diffctx dropped it, and a one-file
  commit rendered as an empty selection with exit 4. An exclusion inherited
  from an excluded ancestor no longer counts; a pattern matching the path
  itself still excludes it, so `.diffctx/ignore` and per-directory
  `.gitignore` rules are unaffected (#153).
- A user-level git config (`diff.noprefix`, `diff.external`, `color.ui=always`,
  custom src/dst prefixes) could empty the selection: diffctx now pins the
  diff invocation flags instead of inheriting the caller's configuration.
- `cd.yml` now dispatches `publish-extras.yml`, so npm and the Docker Hub
  mirror track every release instead of silently serving the previous one.

### Removed

- **AUR support.** `diffctx-bin` had never been submitted (the AUR RPC reported
  `resultcount: 0`), the publishing job gated on a credential this repository
  does not hold, and every release regenerated a PKGBUILD nobody could install.
  Arch users are served by `pipx install diffctx` and `cargo install diffctx`.

## [1.12.2] - 2026-07-26

### Fixed

- **The container images ran as root.** The published 1.12.1 image had no
  `USER` directive, so every `docker run` executed as uid 0 while the README
  promised an unprivileged user. The image now runs as uid 10001.
- **The MCP server advertised the SDK's version as its own.** `FastMCP` takes
  no version argument, so `initialize` reported the installed `mcp` package
  version (e.g. `1.28.1`) as the diffctx server version — a number that drifts
  with every SDK bump and never matched the shipped package. Clients now see
  the real version.
- **The native binary hard-capped every run at 4096 tokens.** `--budget`
  carried a fixed clap default instead of leaving the budget unset, so the
  auto-sizing the Python CLI has always used never ran on the binary shipped
  via crates.io, npm, the container images and the release archives — the
  same command returned a truncated selection there (14-file
  self-eat range: 15 fragments across 10 files, against 172 across 44). The
  binary now defaults to auto sizing, and `--budget -1` means unlimited as it
  does in Python.
- The token cache grew without bound (a machine that had analyzed a few dozen
  repositories reached 817k files / 4.0 GB). It is now capped at 512 MB,
  overridable with `DIFFCTX_TOKEN_CACHE_MAX_BYTES` (`0` disables eviction);
  each run trims one of the 256 shards back under its share of the cap,
  oldest entries first (#122).
- The native binary exited `0` on a diff that produced no semantic context
  (clean tree, binary-only, everything over the size cap), so callers on the
  binary channels could not tell an empty selection from a successful one. It
  now mirrors the Python CLI: the `no semantic context` warning plus its hint
  on stderr and exit code `4`.
- The native binary printed no token summary, although the README documents
  one for every run. It now writes `N tokens (o200k_base), SIZE` to stderr,
  silenced by the new `-q/--quiet`.
- `diffctx -v` was a usage error on the native binary while it printed the
  version on the Python CLI. Both short forms (`-v`, `-V`) now work.
- **A diff could lose its change signal entirely.** When the only fragment
  covering a hunk was a whole-file chunk — flat data files, languages without a
  tree-sitter parser, parse degradation — that chunk had no cheap variant to
  fall back on, so an oversized core was skipped and the output carried *zero*
  `role: "changed"` fragments while rendering the unchanged rest of the file as
  context. Such cores now fall back to an excerpt: the changed lines plus three
  lines of context, cut from the chunk itself and rendered as `kind: excerpt`,
  `role: "changed"`. On the elasticsearch `muted-tests.yml` repro the output
  goes from 121 fragments and no change signal to 118 fragments carrying the
  appended entry, 5,337 tokens instead of 5,970 (#103). The whole-file
  fragmentation of flat lists that the same repro shows is the separate
  granularity issue (#105) and is unchanged.
- A diff whose selection came back empty rendered as a bare `name`/`type` stub
  in every format: the writer gated *all* diff metadata on there being
  fragments, so the commit message and the list of changed files — the only
  actionable facts about such a run — were dropped. They are now always
  written.

### Changed

- **Lock files no longer render their hunks in diff mode.** A dependency bump
  is signal, the checksum churn carrying it is not: `diffctx . --diff` used to
  spend 12 KB of a 48 KB output on a `Cargo.lock` chunk. The touched lock files
  are now listed under `lockfile_changes:` (paths only, like `deleted_files:`),
  mirroring the tree-mode ignore policy while keeping the fact that they
  changed — on the reported range the output drops from 12,947 to 7,888 tokens
  (#112). Recognized: `Cargo.lock`, `package-lock.json`, `npm-shrinkwrap.json`,
  `yarn.lock`, `pnpm-lock.yaml`, `bun.lock(b)`, `deno.lock`, `Pipfile.lock`,
  `poetry.lock`, `uv.lock`, `pdm.lock`, `composer.lock`, `Gemfile.lock`,
  `flake.lock`, `go.sum`, `mix.lock`, `packages.lock.json`, `gradle.lockfile`,
  `Package.resolved`, `cabal.project.freeze`. `--full` still renders their
  content — it is the escape hatch that promises every fragment of the changed
  files.
- Native binary CLI parity: `-f` is accepted as the short form of `--format`,
  bare `--diff` means the working tree against `HEAD`, `--scoring` advertises
  its accepted values, and every option carries help text.
- The standalone binary is covered by its own integration suite
  (`crates/diffctx-native/tests/native_cli.rs`, run in CI): exit codes, both
  version flags,
  the token summary, `--quiet`, format validation and budget handling are now
  contract-tested against real git repositories. Every parity defect above
  shipped because nothing exercised the clap parser.

## [1.12.1] - 2026-07-23

### Added

- Standalone native binaries (linux x86_64/aarch64, macOS arm64, Windows
  x64) are built and attached to every GitHub release. The README had
  promised them since 1.9.x; releases only ever carried wheels and an sdist.
- The Rust engine is published to crates.io as the `diffctx` crate
  (`cargo install diffctx` for the native CLI, `cargo add diffctx` to embed the
  selection pipeline). Previously the name held only a reservation stub; the
  crate now carries the released engine, starting at 1.12.0.
- Container image `ghcr.io/nikolay-e/diffctx` (linux amd64/arm64), built from
  the release tag and smoke-tested against a real repository before the tag
  moves: `docker run --rm -v "$PWD:/repo" ghcr.io/nikolay-e/diffctx . --diff HEAD~1`.
  Mirrored to Docker Hub as `nikolajer/diffctx`.
- npm wrapper (`packaging/npm/`) that downloads the platform binary and
  verifies its SHA-256 against the published checksum. Scoop
  (`packaging/scoop/diffctx.json`) and AUR (`packaging/aur/`) manifests are
  generated from the same checksums but are not published to any bucket or
  to the AUR.

### Fixed

- The native binary silently emitted YAML for every unrecognized `--format`,
  including `md` — the documented default of the Python CLI. It now accepts
  only `yaml`/`json` and exits 2 on anything else.

## [1.12.0] - 2026-07-23

### Added

- `--timeout SECONDS` — wall-clock deadline for `--diff` analysis (default
  300); exceeding it exits `124` instead of hanging indefinitely (#70).
- `--no-ignores` — turns off every ignore rule (built-in patterns, project
  `.gitignore`, `.diffctx/ignore`). `--no-default-ignores` only disables the
  built-in list; its help now says so. Not supported with `--diff`.
- Output format is inferred from the `-o` extension when `-f` is omitted, so
  `-o out.json` no longer writes Markdown into a `.json` file; a mismatch
  between `-f` and the extension warns.

### Fixed

- **All error logging was dead.** An import-time `NullHandler` made
  `setup_logging` skip attaching a real handler, so `--log-level` was a no-op
  and all 19 `logger.error/warning/exception` sites were silent — `diffctx . -o
  /bad/path.md` exited 1 with no message at all.
- **diffctx invoked from inside a git hook silently analyzed the wrong
  repository.** Git exports repo-locating env vars (`GIT_DIR`,
  `GIT_INDEX_FILE`, `GIT_WORK_TREE`, ...) to hook subprocesses; inherited,
  they overrode `-C` on every internal git call. All git spawns now scrub
  these variables (`git_command()` in `git.rs`).
- YAML output preserved file content byte-exactly except for trailing
  newlines; the block chomping indicator is now chosen per content.
- Arrow-function fragments bound to variables were never stub-eligible (#106).
- Decorated definitions rendered as a bare `@decorator` line without the
  `class X:` / `def x():` header.
- `--max-depth`-pruned directories were labelled `_(empty directory)_` — a
  factual lie to the reader; they now read
  `_(children omitted: --max-depth reached)_` (`truncated: true` in
  YAML/JSON).
- Mixed directory + glob arguments dropped the glob files' parent path from
  node names.
- Double Ctrl-C printed a ~60-line traceback.
- Lock files `uv.lock`, `pdm.lock`, `bun.lock`, `bun.lockb`, `deno.lock` and
  `flake.lock` leaked into output; they now join the other lock files in the
  default ignore patterns.
- Large-repo hangs/OOM on trivial diffs (#70, #95): discovery no longer
  re-reads and re-tokenizes the whole candidate universe per ensemble
  strategy (one shared pass + a persistent per-blob token cache keyed by
  `(blob OID, tokenizer epoch)`), and edge construction is two-pass with a
  bounded per-source top-K instead of materializing up to tens of millions
  of raw edges before the cap; pass 2 replays a compact 16-byte-per-emission
  log instead of re-running the builders, so generation cost stays 1x.
  Verified: gitpod 8000s-hang -> 35.7s,
  pytorch 1848s-SIGKILL -> 7.4s, mui/material-ui OOM class recovered.
  Outputs are bit-identical (gated by `eval/analysis/equivalence_gate.py`).

### Known limitations

- Near-dense edge emission on huge same-directory trees (observed: 199M
  raw edges, 37GB peak on one mui/material-ui instance) remains expensive
  even with bounded construction; tracked in #116.

### Changed

- **The token budget is now a hard cap.** The changed-files post-pass no
  longer exceeds the budget to guarantee representation: a changed file
  whose cheapest representative does not fit stays unrepresented (visible
  as changed-file retention < 1). `--budget 0` therefore yields an empty
  selection (use `--full` for changed files only); CLI help updated.
- Latency telemetry: new `graph_build_ms` phase (graph construction was
  previously misattributed to `scoring_ms`, which now measures pure
  ranking) and `peak_rss_bytes` (in-process peak memory). Release builds
  carry line tables (`debug = "line-tables-only"`) for profiling at no
  runtime cost.
- CLI diagnostics are honest end to end: an exit-code table in `--help`
  (2 usage, 3 environment, 4 empty diff, 124 timeout), flag-value validation
  exits 2 instead of 1, git failures report a single line plus a
  `git log --oneline` hint on unknown revisions, conflicting flags warn
  (`-q`+`--log-level`, `--full`+selection flags, ...), a failed clipboard
  copy warns before falling back to stdout, and `--tau` / `--scoring` /
  `--alpha` / `--budget 0` help text describes what actually happens.
- `graph --summary` reports category shares as percentages, suppresses
  degenerate top-referenced lists, detects cycles over dominant-direction
  edges only, derives churn from `git log --since`, and disambiguates
  duplicate mermaid labels to relative paths.

## [1.11.0] - 2026-07-07

### Changed

- **The default `--format` is now `md` (Markdown), previously `yaml`.** Markdown
  is ~7% more token-efficient than YAML on real diffs and is preferred by
  reviewers for code-fragment-heavy output (evidence:
  `datasets/real-world-diff/v1/`). YAML remains available via `-f yaml`.
  This also changes the default stdout format of `treemapper` (a passthrough
  wrapper over this engine); downstream scripts that parse the default output
  must now pass `-f yaml` explicitly. (#104)

## [1.10.0] - 2026-06-20

### Changed

- The default `--tau` (stopping threshold) is now **0.12** across the CLI, MCP,
  and Python API — the calibrated grid optimum — bringing the Python side in
  line with the standalone Rust binary (was 0.08). Diff-context selections are
  slightly tighter by default.
- The MCP `get_tree_map` / `get_file_context` default `max_file_bytes` is now
  256 KB, matching the documented CLI default (was 100 KB).

### Fixed

- Document/citation edges can no longer create self-edges (a fragment linking to
  itself); `Graph::add_edge` now rejects `src == dst`.
- Test→source import edges no longer match `import` statements that appear inside
  comments or string literals (the import regex is now line-anchored).
- The MCP `get_file_context` clipboard confirmation now reports the number of
  files actually copied, excluding files skipped for exceeding the size cap.

### Docs

- Corrected the AST-parsing language count (was "12 languages", now "30+"),
  aligned the Rust crate version with the wheel, completed the MCP server README
  (all three tools documented), and fixed the documented `EGO.per_hop_decay`
  default (0.5). Documented the `scoring_mode` / `timeout` Python API params,
  clarified `--budget` / `--tau` help text, and marked the `DIFFCTX_OP_*` /
  `DIFFCTX_*` tuning env vars as an experimental, non-public interface.

## [1.9.2] - 2026-06-14

### Added

- Private-key and keystore files are now excluded from output in **both** tree
  mapping and `--diff` context, since such material is never legitimate LLM
  context: `*.pem`, `*.key`, `*.pfx`, `*.p12`, `*.keystore`, `*.jks`, and SSH
  private keys `id_rsa`/`id_dsa`/`id_ecdsa`/`id_ed25519` (public `.pub` keys stay
  visible). The `--diff` path previously applied no ignore filtering at all, so
  a changed key file would have leaked into context. Use `--no-default-ignores`
  to opt out of tree-mode default ignores. (`.env` files are intentionally still
  included — a changed `.env` is legitimate change context; redacting secret
  *values* is a separate planned content-scan feature.)

### Fixed

- **Diffs touching files larger than 100 KB no longer produce empty output.** A
  changed file (e.g. a 142 KB `Math.h`) was subject to the same 100 KB cap as
  context-discovery candidates, so the whole diff yielded "no semantic context".
  Changed files — the subject of the diff — are now parsed up to 5 MB.
- **C/C++ symbol names** for variable declarations now report the variable, not
  the type: a changed `const unsigned blane = …` is labeled `blane`, not
  `unsigned`. Covers `init`/`array`/pointer/function declarators and C++
  `reference`/`parenthesized` declarators (`int &r`, `int (*f)()`).
- Changed-file fragments are no longer dropped by the generated-file reduction
  (cap of 5 + 30-line content truncation), which could discard the small
  fragment covering the edited hunk and mislocate the change.
- Binary detection no longer misclassifies changed text files that embed ANSI
  escape / control bytes (snapshot and terminal-recording fixtures); it now uses
  git's NUL-byte heuristic, so such files are no longer silently dropped.
- Diff-context selection is now deterministic across processes: ego-graph score
  accumulation, context-fragment capping, and the greedy selection heap use
  stable tie-breaks, so identical inputs always yield byte-identical output.
- Python module-import edges are bidirectional (matching every other language
  and Python's own symbol references), so a changed imported module now
  propagates relevance back to its importers.

### Hardened

- `git cat-file` blob reads are bounded (drain-and-reject above 16 MB) instead of
  allocating an arbitrarily large buffer up front.

## [1.9.1] - 2026-06-14

> Supersedes 1.9.0, which was tagged but never published to PyPI (release-process
> hiccup); 1.9.1 ships the same changes. There is no 1.9.0 on PyPI.

### Added

- Diff-context output now leads with an orientation header — `commit_message`
  and `changed_files` — in every format (YAML/JSON/Markdown/text), so a reader
  sees *what* changed before reading any fragment.
- Each fragment carries a `role` of `changed` when it overlaps the diff hunks
  (omitted for supporting context). Changed code is emitted first; context
  follows, ordered by descending per-file relevance instead of alphabetically.

### Changed

- Line-contiguous fragments of the same role within a file are merged into a
  single entry, cutting the per-fragment scaffolding that dominated output made
  up of one-line snippets (lossless on line coverage).

### Fixed

- `get_changed_files` and `get_untracked_files` canonicalize paths consistently
  with deleted/discovered files, preventing duplicate fragments when a tracked
  path traverses a symlinked directory.
- Signature extraction no longer terminates at braces inside parameter defaults
  or annotations (e.g. Python `def f(x={}):`), which previously truncated the
  signature mid-parameter-list.
- The post-pass that rescues unrepresented changed files reuses the open
  `git cat-file --batch` reader instead of spawning a `git show` per file.
- Degraded token-count fallback returns 0 for the empty string (was 1).

## [1.8.0]

### Added

- Public `diffctx.run(argv=None, *, prog=None, version=None)` engine entry. It
  is the same execution path as the `diffctx` console script but accepts an
  injected program name and version string, so a downstream wrapper (e.g. the
  `treemapper` distribution) can present its own branding in `--help`,
  `--version`, and error prefixes without duplicating the CLI. `main()` now
  delegates to `run()` with the default `diffctx` identity — no behavior change
  for existing callers.
- `diffctx.mcp.__main__.main(prog=..., extra=...)` accepts an injected program
  name and install-extra string for the missing-dependency hint, so wrappers
  can re-expose the MCP entry point with their own name.

## [1.7.0] - 2026-05-22

### Added

- README documents the `graph` subcommand and the `--scoring {ppr,ego,bm25}`
  flag (default: `ego`); the absolutist "Uses Personalized PageRank" language
  has been replaced with a table covering all three scoring modes.
- `SECURITY.md` now ships a "Threat model" section that scopes diffctx as a
  local CLI (filesystem + git subprocess, no network) and documents that the
  optional `diffctx-mcp` server confines its filesystem reach via
  `DIFFCTX_ALLOWED_PATHS`.
- Footer of `README.md` links `CHANGELOG.md`, `SECURITY.md`, and
  `docs/engineering/parameter-strategy.md` so they are no longer orphaned.

### Changed

- **Package renamed from `treemapper` to `diffctx`.** PyPI distribution, CLI
  binary, MCP server binary, and Python import path all use `diffctx`. The
  `treemapper` PyPI package remains at 1.6.1 (frozen); install
  `diffctx` for all new development. The `TREEMAPPER_ALLOWED_PATHS`
  environment variable is now `DIFFCTX_ALLOWED_PATHS`.
- Single source of truth for the package version: the Python wheel reads its
  version from `Cargo.toml` (via maturin) instead of duplicating it in
  `pyproject.toml`, eliminating the Rust-crate-vs-Python-package version
  desync that previously shipped to PyPI.
- `--diff` now defaults to `HEAD` when no range is supplied, matching the
  most common invocation (`diffctx . --diff` → diff of the working tree
  against `HEAD`) and saving an argument in the 30-second demo path.
- `numpy` moved from a required runtime dependency into the `[tree-sitter]`
  extra, so default installs no longer pull a ~20 MB scientific stack the
  core tree-mapping mode does not use.
- CLI error messages are now actionable: instead of a raw Python traceback,
  invalid `--diff` ranges, missing git repositories, and unreadable paths
  print a one-line `Error: <what> — try: <next step>` and exit with code `2`
  for user-input errors (`1` is reserved for runtime failures).
- `automerge.yml` GitHub Actions workflow hardened: explicit minimal
  `permissions:` block, pinned action SHAs, and a guard that refuses to
  auto-merge anything touching `.github/`, `pyproject.toml`, or `Cargo.toml`.

### Fixed

- Replaced every user-reachable `unwrap()`/`expect()` in the Rust core
  (`tokenizer.rs`, `git.rs`, `scoring.rs`, `pybridge.rs`) with proper
  `PyRuntimeError` / `GitError` propagation. A malformed diff, a missing
  BPE table, or an oversized hunk-header integer no longer aborts the
  Python interpreter via `panic = "abort"`.
- `diffctx-mcp` entry point now guards against being launched without the
  `[mcp]` extra installed and prints an install hint instead of an
  `ImportError` traceback.

### Removed

- Dropped Kotlin and F# from the language matrix: tree-sitter grammars for
  both were silently misaligned with the project's import-resolution rules
  and produced misleading edge weights. They will return once the grammars
  are vetted.

### Security

- MCP server (`diffctx-mcp`) now refuses to traverse outside the
  directories listed in `DIFFCTX_ALLOWED_PATHS` (OS-pathsep-separated)
  and refuses to start if the envvar is unset when run as a network-facing
  process. See [`SECURITY.md`](SECURITY.md) for the threat model.

## [1.6.1 and earlier]

Earlier releases shipped as `treemapper`; see
<https://pypi.org/project/treemapper/#history> for legacy versions and
<https://github.com/nikolay-e/diffctx/releases> for the corresponding GitHub
release notes (`1.0.0` through `1.6.1`).

[Unreleased]: https://github.com/nikolay-e/diffctx/compare/v2.0.1...HEAD
[2.0.1]: https://pypi.org/project/diffctx/2.0.1/
[2.0.0]: https://pypi.org/project/diffctx/2.0.0/
[1.20.0]: https://pypi.org/project/diffctx/1.20.0/
[1.19.1]: https://pypi.org/project/diffctx/1.19.1/
[1.19.0]: https://pypi.org/project/diffctx/1.19.0/
[1.18.4]: https://pypi.org/project/diffctx/1.18.4/
[1.18.3]: https://pypi.org/project/diffctx/1.18.3/
[1.18.2]: https://pypi.org/project/diffctx/1.18.2/
[1.18.1]: https://pypi.org/project/diffctx/1.18.1/
[1.18.0]: https://pypi.org/project/diffctx/1.18.0/
[1.17.0]: https://pypi.org/project/diffctx/1.17.0/
[1.16.0]: https://pypi.org/project/diffctx/1.16.0/
[1.15.0]: https://pypi.org/project/diffctx/1.15.0/
[1.14.0]: https://pypi.org/project/diffctx/1.14.0/
[1.13.0]: https://pypi.org/project/diffctx/1.13.0/
[1.12.3]: https://pypi.org/project/diffctx/1.12.3/
[1.12.2]: https://pypi.org/project/diffctx/1.12.2/
[1.7.0]: https://pypi.org/project/diffctx/1.7.0/
