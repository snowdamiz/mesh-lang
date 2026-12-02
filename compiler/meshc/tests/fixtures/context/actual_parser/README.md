# Bind parser M17 fixture

These are the unchanged parser and its record dependency sources from Bind
`0805ff1e9771f6c47721debf060da546c3426852` (`lib/parser` and
`lib/record`). The two actual pending law files, from
`lib/parser/laws-pending`, are intentionally unchanged.

Admitting the exact Float primitive is not enough to make
`unix_integer.law` eligible for V0003: `FieldValue.JsonField` also
references an unselected dependency-owned `JsonValue`, and its expected
body calls a private helper. The fixture tests continued binding refusal;
an isolated checked Float fixture exercises successful semantic binding
and independent MIR representation refusal. The unrelated helper error in
`seconds_milliseconds.law` stays a separate task.
