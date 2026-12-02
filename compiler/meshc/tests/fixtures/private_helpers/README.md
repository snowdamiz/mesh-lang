The five Mesh/law files here are unchanged from Bind commit
0805ff1e9771f6c47721debf060da546c3426852 (2026-12-02):
`lib/parser/parser_runtime/{value,cursor}.mpl`, `lib/record/{record,record_json}.mpl`,
and `lib/parser/laws-pending/seconds_milliseconds.law`.
The end-to-end test builds an isolated parser package with these files and the
record path dependency. The test deliberately does not claim a proof for the
String/Result helper law.
