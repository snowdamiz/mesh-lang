# Bounded Binary File I/O

Mesh exposes binary range I/O for native protocol cores that must not route
plaintext files through a string or host-language bridge:

```mesh
let size = File.size(path) ?
let chunk = File.read_bytes(path, offset, length) ?
if Bytes.length(chunk) > 0 do
  File.write_bytes(destination, offset, chunk, offset == 0) ?
end
```

`File.read_bytes` reads at most 65,536 bytes and may return fewer bytes at end
of file, including zero bytes. `File.write_bytes` accepts at most 65,536 bytes
and rejects empty chunks. Both reject negative offsets, zero or oversized
lengths, and ranges beyond 16 MiB. A truncating write is valid only at offset
zero. To replace the destination with an empty file, use
`File.write(destination, "")`.
`File.size` returns the size of a regular file and rejects missing paths,
non-regular files, and sizes that do not fit in a Mesh `Int`. It does not impose
the 16 MiB range limit on the reported size.

The 16 MiB ceiling is the reviewed messenger attachment and backup profile.
Larger files require a versioned quota API rather than silently raising this
bound. Each call is synchronous; callers provide progress and cancellation by
performing one range operation at a time.

## Sequential file operations, version 1

These are separate regular-file operations. They do not change the range
profile above.

- `File.binary_source_v1(path, limit)` creates a cold affine `FileSource`.
- `File.open_reader_v1(source)` consumes that source and opens an affine
  `FileReader`. `File.reader_read_v1(reader)` borrows it and returns
  `Result<Option<Bytes>, String>`: `Some` is a nonempty chunk of at most
  8 KiB, and `None` is observed input end. A successful read finish requires
  input end; it consumes the reader and returns the actual delivered count.
- `File.open_binary_writer_v1(path, limit)` opens a new file with a byte
  ceiling. `File.open_exact_binary_writer_v1(path, extent)` instead requires
  that exact extent at finish. Both return an affine `BinaryWriter`.
  `File.writer_write_v1(writer, chunk)` borrows the writer; one nonempty
  chunk of at most 8 KiB per call. `File.writer_finish_v1(writer)` consumes
  the writer and returns the actual written count. This is not a durable
  fsync or a publication receipt.
- `File.reader_cancel_v1` and `File.writer_cancel_v1` consume the respective
  resource, close it and do not report a successful completed byte count.
  Scope and actor exit abandon native state, not partially written files.

The explicit byte bound is nonnegative and applies to the operation, not an
existing range limit or a process-wide byte budget. An owner can hold one cold
source, one active reader and one active writer. The private file drivers
accept one demand at a time and send native-only responses. Managed result
and Bytes allocation happens back on the caller's process. The file-only
native-driver admission input is `MESH_FILE_V1_ACTIVE_DRIVERS`; it has no
default and must be explicitly supplied for the operating process. No other
resource or existing API uses this input. This does not establish a production
driver capacity or total memory bound.
