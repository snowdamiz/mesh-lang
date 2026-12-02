# Bind parser M17 fixture

These are the unchanged parser and its record dependency sources from Bind
`0805ff1e9771f6c47721debf060da546c3426852` (`lib/parser` and
`lib/record`). The two actual pending law files, from
`lib/parser/laws-pending`, are intentionally unchanged.

The original `unix_integer.law` omits the explicit dependency-owned
`JsonValue` selection. The combined fixture adds only that context header
at test runtime: the law body and exact private `int_value` remain unchanged.
Both the recursive external nominal layout and the private helper's checked
identity must pass admission before the genuine proof-model refusal. Removing
either selection is a binding failure. The separate context-only semantic
probe remains a regression for dependency ownership, not a surrogate
`unix_integer` obligation. The original `seconds_milliseconds.law`
exercises the helper-only boundary on the full package.
