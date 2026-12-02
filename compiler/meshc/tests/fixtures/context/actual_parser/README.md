# Bind parser M17 fixture

These are the unchanged parser and its record dependency sources from Bind
`0805ff1e9771f6c47721debf060da546c3426852` (`lib/parser` and
`lib/record`). The two actual pending law files, from
`lib/parser/laws-pending`, are intentionally unchanged.

The original `unix_integer.law` omits the explicit dependency-owned
`JsonValue` selection. Its unchanged body continues to refuse private
helper binding even after adding that selection. An independent synthetic
probe with the original checked `FieldValue` and recursive `JsonValue`
tests semantic admission, not the production unix_integer obligation. The unrelated helper error in
`seconds_milliseconds.law` stays a separate task.
