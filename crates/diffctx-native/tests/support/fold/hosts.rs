// The hosts of the fold sweep: for each Tier-1 language a small project whose
// pricing file holds the definitions the sweep edits, and the callers, readers
// and re-exports that have to stay named whatever the edit is. A target is a
// definition's text from `from` up to `until`, its body starting at `body_from`
// (a field has none). Each host carries every construct its grammar can place
// inside a function and the decorators or attributes it can place above one.

use crate::support::seeds::Lang;

pub(crate) struct Target {
    pub name: &'static str,
    pub from: &'static str,
    pub body_from: Option<&'static str>,
    pub until: &'static str,
    pub callers: &'static [(&'static str, &'static str)],
}

pub(crate) struct Host {
    pub path: &'static str,
    pub files: &'static [(&'static str, &'static str)],
    pub targets: &'static [Target],
}

pub(crate) fn host(lang: Lang) -> &'static Host {
    match lang {
        Lang::Python => &PYTHON,
        Lang::TypeScript => &TYPESCRIPT,
        Lang::Rust => &RUST,
        Lang::Kotlin => &KOTLIN,
    }
}

static PYTHON: Host = Host {
    path: "shop/pricing.py",
    files: &[
        (
            "pyproject.toml",
            "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n",
        ),
        (
            "shop/__init__.py",
            r##"from .pricing import scaled as scaled
from .pricing import total as total
"##,
        ),
        (
            "shop/pricing.py",
            r##"def tagged(label, weight=1):
    def wrap(fn):
        return fn

    return wrap


@tagged("base", weight=2)
def scaled(items, factor=2):
    return [item * factor for item in items]


def total(items, rate=1, *extra, scale: float = 1.5, **options):
    count = len(items)
    # steady rate
    table = {"a": 1, "b": [2, 3]}
    seen = {item for item in items if item > 0}
    pairs = {item: rate for item in items}
    lazy = (item for item in items)
    label = "n=%s\t" % count
    shown = f"{count:>{rate}} {{raw}} {table['a']!r}"
    pick = items[0] if items else -1
    window = items[1:2]
    parts = (count, rate, *extra)
    check = lambda value, step=1: value + step
    while count > 100 and not seen:
        count -= 1
        if count == 50 or count <= 0:
            break
        elif count != 7:
            continue
        else:
            pass
    for index, item in enumerate(items):
        count += item ** 2 // 3 % 5
    try:
        count = count / rate
    except ZeroDivisionError as problem:
        raise ValueError(label) from problem
    finally:
        count = count + 0.5
    with open("log.txt", "w") as sink:
        sink.write(shown)
    assert count >= 0, "negative"
    if (found := table.get("a")) is not None:
        count += found
    match rate:
        case 1 | 2:
            count += 1
        case _:
            count -= 1
    return count + pick + len(window) + len(parts) + check(1) + len(pairs) + sum(lazy) + scale
"##,
        ),
        (
            "shop/checkout.py",
            r##"from shop.pricing import scaled, total


def charge(cart):
    result = total(cart)
    return result


def rescale(cart):
    return scaled(cart)
"##,
        ),
    ],
    targets: &[
        Target {
            name: "scaled",
            from: "@tagged(\"base\", weight=2)",
            body_from: Some("\n    return [item"),
            until: "\n\n\ndef total",
            callers: &[("shop/checkout.py", "rescale")],
        },
        Target {
            name: "total",
            from: "def total(",
            body_from: Some("\n    count = len(items)"),
            until: "",
            callers: &[("shop/checkout.py", "charge")],
        },
    ],
};

static TYPESCRIPT: Host = Host {
    path: "src/pricing.ts",
    files: &[
        (
            "package.json",
            r##"{"name":"shop","version":"1.0.0"}
"##,
        ),
        (
            "tsconfig.json",
            r##"{"compilerOptions":{"strict":true,"experimentalDecorators":true}}
"##,
        ),
        (
            "src/index.ts",
            r##"export { scaled, total } from "./pricing";
"##,
        ),
        (
            "src/pricing.ts",
            r##"export function Route(opts: { path: string }) {
  return (target: any, key: string) => {};
}

export function Input(opts: { required: boolean }) {
  return (target: any, key: string) => {};
}

export class Ctl {
  @Input({ required: true })
  name: string = '';

  @Route({ path: '/a' })
  list(): number {
    return 1;
  }
}

export function scaled(items: number[], factor = 2): number[] {
  return items.map((item) => item * factor);
}

export function total(items: number[], rate: number = 1, ...extra: number[]): number {
  let count: number = items.length;
  // steady rate
  const table = { a: 1, b: [2, 3], [`k${rate}`]: 0x1f };
  const { a, ...rest } = table;
  const label = 'n=\t' + count;
  const shown = `${count} \n ${table.a}`;
  const pick = items.length > 0 ? items[0] : -1;
  const part = items.slice(1, 2);
  const spread = [count, rate, ...extra];
  const check = (value: number, step = 1) => value + step;
  const pattern = /a+b/g;
  const maybe = table?.a ?? 0;
  const guess = (table as any).b!;
  while (count > 100 && !pattern.test(label)) {
    count -= 1;
    if (count === 50 || count <= 0) {
      break;
    } else if (count !== 7) {
      continue;
    }
  }
  for (const item of items) {
    count += (item ** 2) / 3 % 5;
  }
  for (let i = 0; i < 2; i++) {
    count += i;
  }
  switch (rate) {
    case 1:
      count += 1.5;
      break;
    default:
      count -= 1;
  }
  try {
    count = count / rate;
  } catch (problem) {
    throw new Error(label);
  } finally {
    count = count + 0.5;
  }
  return count + pick + part.length + spread.length + check(1) + a + maybe + rest.b.length + guess.length + typeof shown;
}
"##,
        ),
        (
            "src/use.ts",
            r##"import { Ctl, scaled, total } from './pricing';

export function charge(cart: number[]): number {
  const result = total(cart);
  return result;
}

export function rescale(cart: number[]): number[] {
  return scaled(cart);
}

export function go(): number {
  return new Ctl().list();
}

export function called(c: Ctl): string {
  return c.name;
}
"##,
        ),
    ],
    targets: &[
        Target {
            name: "name",
            from: "@Input({ required: true })",
            body_from: None,
            until: "\n\n  @Route",
            callers: &[("src/use.ts", "called")],
        },
        Target {
            name: "list",
            from: "@Route({ path: '/a' })",
            body_from: Some("\n    return 1;"),
            until: "\n}\n\nexport function scaled",
            callers: &[("src/use.ts", "go")],
        },
        Target {
            name: "scaled",
            from: "export function scaled",
            body_from: Some("\n  return items.map"),
            until: "\n\nexport function total",
            callers: &[("src/use.ts", "rescale")],
        },
        Target {
            name: "total",
            from: "export function total",
            body_from: Some("\n  let count"),
            until: "",
            callers: &[("src/use.ts", "charge")],
        },
    ],
};

static RUST: Host = Host {
    path: "src/pricing.rs",
    files: &[
        (
            "Cargo.toml",
            r##"[package]
name = "shop"
version = "0.1.0"
edition = "2021"
"##,
        ),
        (
            "src/lib.rs",
            r##"pub mod pricing;
pub mod checkout;
pub use pricing::{scaled, total};
"##,
        ),
        (
            "src/pricing.rs",
            r##"pub struct Opts {
    #[serde(default)]
    pub exact: bool,
    pub limit: i64,
}

#[inline(always)]
pub fn scaled(items: &[i64], factor: i64) -> Vec<i64> {
    items.iter().map(|item| item * factor).collect()
}

pub fn total(items: &[i64], rate: i64) -> i64 {
    let mut count: i64 = items.len() as i64;
    // steady rate
    let table = [1_i64, 2, 0x1f];
    let ratio = 1.5_f64;
    let label = "n=\t{}";
    let letter = 'x';
    let pair = (count, rate);
    let opts = Opts { exact: true, limit: 3 };
    #[allow(unused_variables)]
    let spare = vec![1, 2];
    let shown = format!("{label}{}", count);
    let check = |value: i64, step: i64| value + step;
    while count > 100 && !opts.exact {
        count -= 1;
        if count == 50 || count <= 0 {
            break;
        } else if count != 7 {
            continue;
        }
    }
    for index in 0..items.len() {
        count += items[index] * 2 / 3 % 5;
    }
    let pick = if let Some(first) = items.first() { *first } else { -1 };
    count += match rate {
        1 | 2 => 1,
        value if value > 5 => table[0],
        _ => 0,
    };
    let _ = (ratio, letter, pair, spare, shown);
    loop {
        count += check(1, 2) + opts.limit;
        break;
    }
    count + pick + (ratio as i64) + items.iter().sum::<i64>()
}
"##,
        ),
        (
            "src/checkout.rs",
            r##"use crate::pricing::{scaled, total, Opts};

pub fn charge(cart: &[i64]) -> i64 {
    let result = total(cart, 1);
    result
}

pub fn rescale(cart: &[i64]) -> Vec<i64> {
    scaled(cart, 2)
}

pub fn exactly(opts: &Opts) -> bool {
    opts.exact
}
"##,
        ),
    ],
    targets: &[
        Target {
            name: "exact",
            from: "#[serde(default)]",
            body_from: None,
            until: "\n    pub limit",
            callers: &[("src/checkout.rs", "exactly")],
        },
        Target {
            name: "scaled",
            from: "#[inline(always)]",
            body_from: Some("\n    items.iter().map"),
            until: "\n\npub fn total",
            callers: &[("src/checkout.rs", "rescale")],
        },
        Target {
            name: "total",
            from: "pub fn total",
            body_from: Some("\n    let mut count"),
            until: "",
            callers: &[("src/checkout.rs", "charge")],
        },
    ],
};

static KOTLIN: Host = Host {
    path: "src/main/kotlin/shop/Pricing.kt",
    files: &[
        (
            "build.gradle.kts",
            r##"plugins { kotlin("jvm") version "2.0.0" }
"##,
        ),
        (
            "src/main/kotlin/shop/Pricing.kt",
            r##"package shop

@Suppress("unused")
fun scaled(items: List<Int>, factor: Int = 2): List<Int> {
    return items.map { it * factor }
}

fun total(items: List<Int>, rate: Int = 1): Int {
    var count: Int = items.size
    // steady rate
    val table = mapOf("a" to 1, "b" to 0x1f)
    val big = 10_000L
    val ratio = 1.5
    val label = "n=\t$count ${table["a"]}"
    val letter = 'x'
    val pick = if (items.isNotEmpty()) items[0] else -1
    val maybe: Int? = table["z"]
    val safe = maybe ?: 0
    val check = { value: Int, step: Int -> value + step }
    while (count > 100 && !label.isEmpty()) {
        count -= 1
        if (count == 50 || count <= 0) {
            break
        } else if (count != 7) {
            continue
        }
    }
    for (item in items) {
        count += item * 2 / 3 % 5
    }
    for (i in 0..2) {
        count += i
    }
    when (rate) {
        1, 2 -> count += 1
        in 3..5 -> count += 2
        else -> count -= 1
    }
    try {
        count = count / rate
    } catch (problem: ArithmeticException) {
        throw IllegalStateException(label)
    } finally {
        count = count + 1
    }
    return count + pick + safe + check(1, 2) + big.toInt() + ratio.toInt() + letter.code
}
"##,
        ),
        (
            "src/main/kotlin/shop/Checkout.kt",
            r##"package shop

fun charge(cart: List<Int>): Int {
    val result = total(cart)
    return result
}

fun rescale(cart: List<Int>): List<Int> {
    return scaled(cart)
}
"##,
        ),
    ],
    targets: &[
        Target {
            name: "scaled",
            from: "@Suppress(\"unused\")",
            body_from: Some("\n    return items.map"),
            until: "\n\nfun total",
            callers: &[("src/main/kotlin/shop/Checkout.kt", "rescale")],
        },
        Target {
            name: "total",
            from: "fun total",
            body_from: Some("\n    var count"),
            until: "",
            callers: &[("src/main/kotlin/shop/Checkout.kt", "charge")],
        },
    ],
};
