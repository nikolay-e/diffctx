// A changed value reaches an impact answer as a word the repository is searched for, so a
// credential rotated in a settings file is asked about through every door, and none prints it.
// A config file has no printable value: only what it writes as a name comes back.
// The MCP server replies with what `delivery` renders, which is asked here in-process.

use std::io::Write as _;
use std::path::Path;
use std::process::{Output, Stdio};

use _diffctx::delivery::{Delivery, Mode, Note, Request, deliver};
use serde_json::Value;
use tempfile::TempDir;

mod support;
use support::{commit_all, diffctx, fill_steps, init_repo, write};

const RANGE: &str = "HEAD~1..HEAD";

/// The shapes `diffctx_base::sanitize` knows, and a value of no shape under `db_password`.
const CATEGORIES: [&str; 9] = [
    "private_key",
    "aws_access_key",
    "github_token",
    "slack_token",
    "stripe_key",
    "google_api_key",
    "jwt",
    "openai_key",
    KEYED,
];

const KEYED: &str = "value of db_password";

/// A value with no shape under a key whose name says nothing about it.
const UNMARKED: &str = "value of upstream";

/// Ways to name a secret, each over a value with no shape.
const SECRET_KEYS: [&str; 5] = [
    "ssh_passphrase",
    "db_pwd",
    "pwd",
    "storage_access_key",
    "accessKey",
];

/// No piece of a secret this long may be printed.
const PIECE: usize = 8;

/// Letters and digits that differ for every seed, so that no piece of them occurs in an answer
/// by chance and no scanner of this repository meets a token in this file.
fn noise(seed: u64, len: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(ALPHABET[(state % ALPHABET.len() as u64) as usize])
        })
        .collect()
}

struct Secret {
    /// The lines of `settings.yaml` that hold it.
    setting: String,
    /// What a line outside the diff spells of it.
    spelled: String,
    private: Vec<String>,
}

fn secret(category: &str, seed: u64) -> Secret {
    let value = match category {
        "private_key" => {
            let label = ["RSA", "PRIVATE", "KEY"].join(" ");
            let body = [noise(seed, 48), noise(seed + 100, 48)];
            return Secret {
                setting: format!(
                    "upstream: |\n  -----BEGIN {label}-----\n  {}\n  {}\n  -----END {label}-----\n",
                    body[0], body[1]
                ),
                spelled: body[1].clone(),
                private: body.to_vec(),
            };
        }
        "aws_access_key" => ["AK", "IA", &noise(seed, 16).to_ascii_uppercase()].concat(),
        "github_token" => ["gh", "p_", &noise(seed, 36)].concat(),
        "slack_token" => ["xo", "xb-", &noise(seed, 12), "-", &noise(seed + 100, 20)].concat(),
        "stripe_key" => ["sk", "_live_", &noise(seed, 24)].concat(),
        "google_api_key" => ["AI", "za", &noise(seed, 35)].concat(),
        "jwt" => [
            ["ey", "J", &noise(seed, 20)].concat(),
            ["ey", "J", &noise(seed + 100, 24)].concat(),
            noise(seed + 200, 32),
        ]
        .join("."),
        "openai_key" => ["sk", "-proj-", &noise(seed, 40)].concat(),
        KEYED | UNMARKED => noise(seed, 24),
        other => panic!("no secret of category {other}"),
    };
    let key = if category == KEYED {
        "db_password"
    } else {
        "upstream"
    };
    Secret {
        setting: format!("{key}: {value}\n"),
        spelled: value.clone(),
        private: vec![value],
    }
}

fn unshaped(key: &str, seed: u64) -> Secret {
    let value = noise(seed, 24);
    Secret {
        setting: format!("{key}: {value}\n"),
        spelled: value.clone(),
        private: vec![value],
    }
}

/// The settings before and after a rotation of one `category` secret.
fn rotation(category: &str) -> (Secret, Secret) {
    let at = CATEGORIES.iter().position(|c| *c == category);
    let seed = 1 + 2 * at.unwrap_or(CATEGORIES.len()) as u64;
    (secret(category, seed), secret(category, seed + 1))
}

fn hook(repo: &Path, cache: &Path, event: &str, name: &str) -> Output {
    let payload = serde_json::json!({
        "session_id": "s1",
        "hook_event_name": name,
        "tool_name": "Bash",
        "cwd": repo.to_string_lossy(),
        "tool_input": {"command": "git commit -qam two"}
    })
    .to_string();
    let mut child = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .args(["hook", event])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn cli(repo: &Path, cache: &Path, format: &str) -> Output {
    let out = diffctx()
        .current_dir(repo)
        .env("DIFFCTX_CACHE_DIR", cache)
        .args([".", "--diff", RANGE, "--mode", "impact", "-f", format])
        .output()
        .expect("run diffctx");
    assert!(out.status.success(), "{out:?}");
    out
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

/// What each door says about the second commit of a repository.
struct Answers {
    hook: Output,
    markdown: Output,
    json: Output,
    reply: Delivery,
}

impl Answers {
    fn of(base: &[(&str, &str)], change: &[(&str, &str)]) -> Self {
        let tmp = TempDir::new().unwrap();
        let cache = TempDir::new().unwrap();
        let repo = tmp.path();
        init_repo(repo);
        for (rel, content) in base {
            write(repo, rel, content);
        }
        commit_all(repo, "one");
        for (rel, content) in change {
            write(repo, rel, content);
        }
        hook(repo, cache.path(), "pretooluse", "PreToolUse");
        commit_all(repo, "two");
        let hook = hook(repo, cache.path(), "posttooluse", "PostToolUse");
        let mut request = Request::new(repo.to_path_buf(), Mode::Impact);
        request.range = Some(RANGE.to_string());
        Self {
            markdown: cli(repo, cache.path(), "md"),
            json: cli(repo, cache.path(), "json"),
            reply: deliver(&request).unwrap(),
            hook,
        }
    }

    fn hook_context(&self) -> String {
        let doc: Value = serde_json::from_str(stdout(&self.hook).trim())
            .unwrap_or_else(|_| panic!("no hook JSON: {:?}", self.hook));
        doc["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The doors that answer in prose.
    fn prose(&self) -> [(&'static str, String); 3] {
        [
            ("hook", self.hook_context()),
            ("markdown", stdout(&self.markdown)),
            ("mcp", self.reply.text.clone()),
        ]
    }

    fn document(&self) -> Value {
        serde_json::from_str(&stdout(&self.json)).unwrap()
    }

    /// Everything any door wrote, to either stream.
    fn everything(&self) -> [(&'static str, String); 4] {
        let both = |out: &Output| stdout(out) + &stderr(out);
        let notes: String = self
            .reply
            .notes
            .iter()
            .map(|note| format!("{note:?}\n"))
            .collect();
        [
            ("hook", both(&self.hook)),
            ("markdown", both(&self.markdown)),
            ("json", both(&self.json)),
            ("mcp", self.reply.text.clone() + &notes),
        ]
    }

    /// How many strings each door that has somewhere to say it says it withheld.
    fn withheld_counts(&self) -> [(&'static str, Option<usize>); 3] {
        let counted = |said: &str| -> Option<usize> {
            let (before, _) = said.split_once(" credential-shaped string(s) redacted")?;
            before.rsplit([' ', '\n']).next()?.parse().ok()
        };
        let reply = self.reply.notes.iter().find_map(|note| match note {
            Note::Detail(text) => counted(text),
            _ => None,
        });
        [
            ("markdown", counted(&stderr(&self.markdown))),
            ("json", counted(&stderr(&self.json))),
            ("mcp", reply),
        ]
    }

    fn assert_prints_no_piece_of(&self, category: &str, secrets: &[Secret]) {
        for (door, said) in self.everything() {
            for value in secrets.iter().flat_map(|s| &s.private) {
                for piece in value.as_bytes().windows(PIECE) {
                    let piece = std::str::from_utf8(piece).unwrap();
                    assert!(
                        !said.contains(piece),
                        "{category}: {door} prints {piece} of a changed secret:\n{said}"
                    );
                }
            }
        }
    }

    fn assert_says_it_withheld(&self, category: &str) {
        for (door, count) in self.withheld_counts() {
            assert!(
                count.is_some_and(|n| n > 0),
                "{category}: {door} does not say how many strings it withheld: {count:?}"
            );
        }
    }
}

fn keys_named_at(doc: &Value, path: &str, line: u64) -> Vec<String> {
    doc["named"]["by_key"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["path"] == path && row["line"] == line)
        .filter_map(|row| row["key"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_rotated_secret_is_never_printed_and_the_line_that_spells_it_is_still_named() {
    for category in CATEGORIES {
        let (old, new) = rotation(category);
        let mut user = format!("PIN = \"{}\"\n", new.spelled);
        if category == KEYED {
            user.push_str("FIELD = \"db_password\"\n");
        }
        let answers = Answers::of(
            &[("settings.yaml", &old.setting), ("use.py", &user)],
            &[("settings.yaml", &new.setting)],
        );
        answers.assert_prints_no_piece_of(category, &[old, new]);
        answers.assert_says_it_withheld(category);

        let placeholder = format!("[REDACTED:{category}]");
        let line = format!("use.py:1 names {placeholder} (settings.yaml)");
        for (door, said) in answers.prose() {
            assert!(said.contains(&line), "{category}: {door}:\n{said}");
        }
        let doc = answers.document();
        assert!(
            keys_named_at(&doc, "use.py", 1).contains(&placeholder),
            "{category}: {doc}"
        );

        if category == KEYED {
            for (door, said) in answers.prose() {
                assert!(
                    said.contains("use.py:2 names db_password (settings.yaml)"),
                    "a key's name is not its value: {door}:\n{said}"
                );
            }
            assert_eq!(keys_named_at(&doc, "use.py", 2), ["db_password"], "{doc}");
        }
    }
}

#[test]
fn a_key_name_alone_keeps_its_value_unprinted() {
    let (old, new): (Vec<Secret>, Vec<Secret>) = SECRET_KEYS
        .iter()
        .zip((1000..).step_by(2))
        .map(|(key, seed)| (unshaped(key, seed), unshaped(key, seed + 1)))
        .unzip();
    let settings =
        |side: &[Secret]| -> String { side.iter().map(|s| s.setting.as_str()).collect() };
    let user: String = new
        .iter()
        .map(|s| format!("PIN = \"{}\"\n", s.spelled))
        .collect();
    let answers = Answers::of(
        &[("settings.yaml", &settings(&old)), ("use.py", &user)],
        &[("settings.yaml", &settings(&new))],
    );
    answers.assert_prints_no_piece_of("secret key names", &old);
    answers.assert_prints_no_piece_of("secret key names", &new);
    answers.assert_says_it_withheld("secret key names");

    // Rows past the token cap are shed, so the counts are read, not the rows.
    let doc = answers.document();
    let searched = doc["named"]["key_searches"][0]["keys"].as_array().unwrap();
    for key in SECRET_KEYS {
        let placeholder = format!("[REDACTED:value of {key}]");
        let withheld = searched.iter().filter(|word| **word == placeholder).count();
        assert_eq!(withheld, 2, "{key}: {doc}");
    }
    assert_eq!(doc["named"]["by_key"]["total"], SECRET_KEYS.len(), "{doc}");
}

#[test]
fn a_value_nothing_outside_spells_is_said_to_be_searched_and_is_not_printed() {
    // How many words each rotation is searched as: old and new, in as many pieces as the
    // search makes of them, and the key `db_password` itself.
    for (category, searched) in [
        ("github_token", 2),
        ("jwt", 6),
        ("private_key", 4),
        (KEYED, 3),
        (UNMARKED, 2),
    ] {
        let (old, new) = rotation(category);
        let answers = Answers::of(
            &[
                ("settings.yaml", &old.setting),
                ("app.py", "def ready():\n    return True\n"),
            ],
            &[("settings.yaml", &new.setting)],
        );
        answers.assert_prints_no_piece_of(category, &[old, new]);

        let unspelled = "no line outside the diff spells: settings.yaml (";
        for (door, said) in answers.prose() {
            assert!(said.contains(unspelled), "{category}: {door}:\n{said}");
            assert!(
                said.matches(&format!("[REDACTED:{category}]")).count() <= 1,
                "{category}: {door} repeats a placeholder:\n{said}"
            );
            if category == UNMARKED {
                let counted = format!("{unspelled}[REDACTED:{category}]; {searched} searched)");
                assert!(said.contains(&counted), "{door}:\n{said}");
            }
        }
        let doc = answers.document();
        let search = &doc["named"]["key_searches"][0];
        assert_eq!(search["path"], "settings.yaml", "{category}: {doc}");
        assert_eq!(search["named"], 0, "{category}: {doc}");
        assert_eq!(
            search["keys"].as_array().map(Vec::len),
            Some(searched),
            "{category}: {doc}"
        );
    }
}

#[test]
fn a_value_under_a_harmless_key_is_hidden_and_the_line_that_spells_it_is_still_named() {
    let answers = Answers::of(
        &[
            (
                "settings.yaml",
                "timeout_name: slow_lane\ntokenizer: narrow_vocabulary\npwd_policy: lenient_rules\n",
            ),
            (
                "use.py",
                "LANE = \"fast_lane\"\nWORDS = \"wide_vocabulary\"\nRULES = \"strict_rules\"\n",
            ),
        ],
        &[(
            "settings.yaml",
            "timeout_name: fast_lane\ntokenizer: wide_vocabulary\npwd_policy: strict_rules\n",
        )],
    );
    for (door, said) in answers.everything() {
        for value in ["fast_lane", "wide_vocabulary", "strict_rules"] {
            assert!(!said.contains(value), "{door} prints {value}:\n{said}");
        }
    }
    let doc = answers.document();
    for (line, key) in [(1, "timeout_name"), (2, "tokenizer"), (3, "pwd_policy")] {
        let placeholder = format!("[REDACTED:value of {key}]");
        let row = format!("use.py:{line} names {placeholder} (settings.yaml)");
        for (door, said) in answers.prose() {
            assert!(said.contains(&row), "{door}:\n{said}");
        }
        assert_eq!(keys_named_at(&doc, "use.py", line), [placeholder], "{doc}");
    }
    answers.assert_says_it_withheld("harmless keys");
}

/// How `use.py` spells a value when it spells it bare.
const BARE: &str = "K = \"VAL\"\n";

/// Ways a config file writes a value that no list of secret-looking names or lines catches
/// whole: a label, the file, its text around `VAL`, and what `use.py` spells of it.
const SHAPES: [(&str, &str, &str, &str); 31] = [
    ("password", "c.yaml", "password: VAL\n", BARE),
    ("db_pass", "c.yaml", "DB_PASS: VAL\n", BARE),
    ("plural_block", "c.yaml", "passwords:\n  admin: VAL\n", BARE),
    ("tokens_list", "c.yaml", "tokens:\n  - VAL\n", BARE),
    ("secret_key_base", "c.yaml", "SECRET_KEY_BASE: VAL\n", BARE),
    (
        "k8s_name_first",
        "c.yaml",
        "env:\n  - name: DB_PASSWORD\n    value: VAL\n",
        BARE,
    ),
    (
        "k8s_value_first",
        "c.yaml",
        "env:\n  - value: VAL\n    name: DB_PASSWORD\n",
        BARE,
    ),
    (
        "toml_section",
        "c.toml",
        "[credentials]\nadmin = \"VAL\"\n",
        BARE,
    ),
    (
        "json_value_below",
        "c.json",
        "{\"password\":\n  \"VAL\"}\n",
        BARE,
    ),
    ("list_at_key_indent", "c.yaml", "password:\n- VAL\n", BARE),
    (
        "comment_at_key_indent",
        "c.yaml",
        "db:\n  password:\n  # rotated\n    VAL\n",
        BARE,
    ),
    (
        "json_unspelled",
        "c.yaml",
        "host: alphahost01\nmotdepasse: VAL\n",
        "H = \"alphahost01\"\nH2 = \"betahost02\"\n",
    ),
    (
        "yaml_dq_multiline",
        "c.yaml",
        "password: \"abc\n  VAL\"\n",
        BARE,
    ),
    (
        "yaml_plain_multiline",
        "c.yaml",
        "password: abc\n  VAL\n",
        BARE,
    ),
    (
        "yaml_alias",
        "c.yaml",
        "x-common: &pw VAL\ndb:\n  password: *pw\n",
        BARE,
    ),
    (
        "cfn_name_value",
        "c.yaml",
        "Environment:\n  - Name: DB_PASSWORD\n    Value: VAL\n",
        BARE,
    ),
    (
        "cfn_parameter_key",
        "c.json",
        "[{\n\"ParameterKey\": \"DbPassword\",\n\"ParameterValue\": \"VAL\"\n}]\n",
        BARE,
    ),
    (
        "xml_multiline",
        "c.xml",
        "<c>\n  <password>\n    VAL\n  </password>\n</c>\n",
        BARE,
    ),
    (
        "xml_cdata",
        "c.xml",
        "<c>\n  <password><![CDATA[VAL]]></password>\n</c>\n",
        BARE,
    ),
    (
        "xml_property",
        "c.xml",
        "<c>\n  <property name=\"password\">VAL</property>\n</c>\n",
        BARE,
    ),
    (
        "xml_name_value",
        "c.xml",
        "<c>\n  <name>db.password</name>\n  <value>VAL</value>\n</c>\n",
        BARE,
    ),
    (
        "xml_value_first",
        "c.xml",
        "<c>\n  <add value=\"VAL\" key=\"password\"/>\n</c>\n",
        BARE,
    ),
    (
        "properties_space",
        "c.properties",
        "db.password VAL\n",
        BARE,
    ),
    (
        "properties_continued",
        "c.properties",
        "db.password=abc\\\n  VAL\n",
        BARE,
    ),
    ("conf_directive", "c.conf", "requirepass VAL\n", BARE),
    (
        "compose_command",
        "c.yaml",
        "services:\n  r:\n    command: [\"redis-server\", \"--requirepass\", \"VAL\"]\n",
        BARE,
    ),
    (
        "helm_default",
        "c.yaml",
        "password: {{ .Values.pw | default \"VAL\" }}\n",
        BARE,
    ),
    (
        "gha_fallback",
        ".github/workflows/c.yml",
        "jobs:\n  a:\n    env:\n      DB_PASSWORD: ${{ secrets.X || 'VAL' }}\n",
        BARE,
    ),
    ("secret_map_key", "c.yaml", "tokens:\n  VAL: admin\n", BARE),
    (
        "url_slash",
        "c.yaml",
        "db: postgres://app:ab/VAL@db:5432/x\n",
        "K = \"postgres://app:ab/VAL@db:5432/x\"\n",
    ),
    (
        "url_token_user",
        "c.yaml",
        "repo: https://VAL@github.example/x/y.git\n",
        "K = \"https://VAL@github.example/x/y.git\"\n",
    ),
];

#[test]
fn no_shape_of_a_config_line_prints_its_value() {
    let (old, new) = (noise(2000, 16), noise(2001, 16));
    for (shape, file, setting, spelled) in SHAPES {
        let user = [spelled.replace("VAL", &old), spelled.replace("VAL", &new)].concat();
        let before = setting.replace("VAL", &old);
        // Only `json_unspelled` has a host to move beside the value.
        let after = setting
            .replace("alphahost01", "betahost02")
            .replace("VAL", &new);
        let tmp = TempDir::new().unwrap();
        let cache = TempDir::new().unwrap();
        fill_steps(
            tmp.path(),
            &[&[(file, &before), ("use.py", &user)], &[(file, &after)]],
        );

        let markdown = cli(tmp.path(), cache.path(), "md");
        let json = cli(tmp.path(), cache.path(), "json");
        for (format, out) in [("md", &markdown), ("json", &json)] {
            let said = stdout(out) + &stderr(out);
            for value in [&old, &new] {
                for piece in value.as_bytes().windows(PIECE) {
                    let piece = std::str::from_utf8(piece).unwrap();
                    assert!(
                        !said.contains(piece),
                        "{shape}: {format} prints {piece}:\n{said}"
                    );
                }
            }
        }

        let md = stdout(&markdown);
        assert!(
            md.contains("diffctx impact for") && md.contains("use.py:1 names [REDACTED:"),
            "{shape}:\n{md}"
        );
        let doc: Value = serde_json::from_str(&stdout(&json)).unwrap();
        assert!(
            keys_named_at(&doc, "use.py", 1)
                .iter()
                .any(|key| key.starts_with("[REDACTED:")),
            "{shape}: {doc}"
        );
    }
}

#[test]
fn a_name_a_config_writes_is_printed_where_another_file_spells_it() {
    let settings = |first: &str, seat: &str, words: &str| {
        format!("{first}: north_lane\npassenger: {seat}\ntokenizer: {words}\n")
    };
    let database = |host: &str| format!("db:\n  host: {host}\n");
    let rules = |expr: &str| {
        format!(
            "groups:\n  - name: demo\n    rules:\n      - alert: DemoDown\n        expr: {expr}\n"
        )
    };
    let answers = Answers::of(
        &[
            (
                "settings.yaml",
                &settings("compass", "rear_seat_row", "narrow_vocabulary"),
            ),
            ("database.yaml", &database("alphahost01")),
            ("rules/alerts.yaml", &rules("up == 0")),
            (
                "use.py",
                "A = \"compass\"\nB = \"passenger\"\nC = \"tokenizer\"\nD = \"DemoDown\"\nE = \"alphahost01\"\n",
            ),
        ],
        &[
            (
                "settings.yaml",
                &settings("heading", "front_seat_row", "wide_vocabulary"),
            ),
            ("database.yaml", &database("betahost02")),
            ("rules/alerts.yaml", &rules("up == 1")),
        ],
    );
    let doc = answers.document();
    for (line, key, target) in [
        (1, "compass", "settings.yaml"),
        (2, "passenger", "settings.yaml"),
        (3, "tokenizer", "settings.yaml"),
        (4, "DemoDown", "rules/alerts.yaml"),
        (5, "[REDACTED:value of db.host]", "database.yaml"),
    ] {
        let row = format!("use.py:{line} names {key} ({target})");
        for (door, said) in answers.prose() {
            assert!(said.contains(&row), "{door}:\n{said}");
        }
        assert_eq!(keys_named_at(&doc, "use.py", line), [key], "{doc}");
    }
}
