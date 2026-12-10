---
description: "What the call model cannot follow, and the hedge each limit answers with instead of a false all clear."
---

# Named limits

Where the call model cannot decide an edge, or a dependency's defect hides one, the answer says so: it
carries a `calls` or `reads` gap (`unlanded`, `not_traced`), a "possibly called from" row or an entry
role, never an empty list. Each limit below is pinned by a case under `tests/cases/impact/` that asserts
the hedge.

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
- **A metaclass `__init__` or `__new__`** runs at the `class` statement with no call written: the
  statement is named as a possible caller only
  (`py_metaclass_init_run_by_the_class_statement_is_a_hedge`).
- **A class stored in a dict by a metaclass hook** (`registry[name] = cls`) and fetched by key has no
  type at its call: the method called on it is a gap
  (`py_class_stored_in_a_registry_by_a_metaclass_is_a_hedge`).
- **`type(name, bases, namespace)`** builds a class from a dict: its methods are gaps
  (`py_class_built_by_type_with_three_arguments_is_a_hedge`).
- **`super()` in a cooperative diamond** names the next class by the instance's MRO, and
  `super(Middle, self)` starts after a named class: both leave the base method's callers a gap
  (`py_super_in_a_diamond_follows_the_instance_mro_is_a_hedge`, `py_two_argument_super_is_a_hedge`).
- **A method called on the result of another call** (`Pipeline().add(f).run()`, fluent `return self`)
  has no receiver type: the callee's callers are a gap
  (`py_method_called_on_the_result_of_a_call_is_a_hedge`).
- **A member of an `Enum`** (`Color.RED.describe()`) is an instance of the class, and calls through
  `Enum` are not traced (`py_enum_member_method_is_not_traced`).

## Java

- **A constructor reference** (`Supplier<Class> s = Class::new; s.get()`) is not an instantiation:
  the constructor keeps an open `calls` gap.

## Bash

- **Bash: tree-sitter-bash 0.25 reads some valid scripts as a parse error (gh#1150).** A bare `-`
  operand of a test (`[ "$raw" = - ]`) after a function whose loop holds a `case` is reported as a
  syntax error although `bash -n` accepts it. The file is "analysed in part" and the lines the
  parse broke on are not counted. It is the grammar's, not a table row of ours.
