---
description: "What the call model cannot follow, and the hedge each limit answers with instead of a false all clear."
---

# Named limits

Where the call model cannot decide an edge it says so: the answer carries a `calls` or `reads` gap
(`unlanded`), a "possibly called from" row or an entry role, never an empty list. Each limit below is
pinned by a case under `tests/cases/impact/` that asserts the hedge.

## Python

- **A function stored in a dict and called through a subscript** (`d["run"]()`, a `d1 | d2` or
  `{**a, **b}` merge, `operator.itemgetter("run")(d)`, a value bound by a `match` mapping pattern or
  left in its `**rest`) is named as registered, and the call site is "possibly called", not a caller:
  a dict value is a registration, not a value flow.
- **A value returned by `__new__`** (`Plugin(Left()).run()` where `Base.__new__` returns its
  argument) leaves the call of the result open: no step follows a returned argument.
- **A `@property` getter or deleter** reached by `account.balance` or `del account.balance` through a
  receiver the binding model cannot type stays a read gap.
- **A `def` bound by `global` inside a function** is not the module's `handler`: its call stays open.
- **A call under `if __name__ == "__main__":`** in the file that defines the callee names the
  callee's script entry role, not a caller (`py_main_guard_is_not_a_caller_outside_the_diff`); another
  file's guard call is a caller.

## Java

- **A constructor reference** (`Supplier<Class> s = Class::new; s.get()`) is not an instantiation:
  the constructor keeps an open `calls` gap.
