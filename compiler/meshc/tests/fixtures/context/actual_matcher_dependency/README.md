# Exact Bind dependency context fixture

Production modules, manifests and the listed law files are byte-for-byte
from Bind `828155fb24f0d20a74fc096c00b19bf4cc82436f`, under lib/matcher, lib/parser, lib/record.
Law files are stored separately and copied into one disposable law root at a
time by the tests. No real endpoint or store is invoked.

Byte-identical parser and record files are shared from the existing
`actual_parser` fixture; only source differences and this package's own
modules and manifests are stored here. The test copies the exact source
bytes into the corresponding package paths.
