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
