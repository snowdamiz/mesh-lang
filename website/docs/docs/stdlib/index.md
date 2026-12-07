---
title: Standard Library
description: Strings, collections, Option and Result, files, regex, checked arithmetic, bytes, cryptography, host capabilities, encoding, and time in Mesh
---

# Standard Library

Built-in modules need no import or package installation. See the
[module index](/docs/reference/#standard-library-module-index) for specialized
modules and their guides.

Some module functions also work as methods: `"mesh".length()` is
`String.length("mesh")`. See [Method-Call Syntax](/docs/language-basics/#method-call-syntax).

## Strings

String offsets count Unicode code points, not bytes. Slices use zero-based
positions and an exclusive end, clamped to the string's bounds. If the start
is at or after the end after clamping, the slice is empty.

| Function | Returns | Description |
|----------|---------|-------------|
| `String.length(text)` | `Int` | Count Unicode code points |
| `String.slice(text, start, end)` | `String` | Return a clamped code-point slice |
| `String.contains(text, needle)` | `Bool` | Test for a substring |
| `String.starts_with(text, prefix)` | `Bool` | Test the beginning |
| `String.ends_with(text, suffix)` | `Bool` | Test the ending |
| `String.trim(text)` | `String` | Remove surrounding whitespace |
| `String.trim_start(text)`, `String.trim_end(text)` | `String` | Remove leading or trailing whitespace |
| `String.repeat(text, count)` | `String` | `text` `count` times over; `""` for a count of zero or less |
| `String.to_upper(text)` | `String` | Unicode uppercase conversion |
| `String.to_lower(text)` | `String` | Unicode lowercase conversion |
| `String.replace(text, from, to)` | `String` | Replace every occurrence |
| `String.split(text, delimiter)` | `List<String>` | Split on a literal delimiter; an empty delimiter splits at every code-point boundary, including leading and trailing empty strings |
| `String.join(parts, separator)` | `String` | Join a list of strings |
| `String.to_int(text)` | `Option<Int>` | Parse a signed integer after trimming |
| `String.to_float(text)` | `Option<Float>` | Parse a float after trimming; accepts `inf` and `NaN`, and overflowing text such as `1e999` yields infinity |
| `String.from(value)` | `String` | Show any value with `Display`, as `"${value}"` would |
| `String.collect(iterator)` | `String` | Consume a string-producing iterator |

`<>` joins strings. `println` and `print` write strings to standard output,
with or without a newline respectively. Format other values with
`println("#{count}")` or `println(String.from(count))`.

`panic(message)` never returns, so it fits any branch. See [Panics](/docs/language-basics/#panics)
for exit and diagnostic behavior.

```mesh
fn parse_port(text :: String) -> Int do
  case String.to_int(text) do
    Some(port) -> port
    None -> panic("not a port: #{text}")
  end
end

fn main() do
  println("${parse_port("8080")}")
end
```

## Input, Environment, and Files

| Function | Returns | Description |
|----------|---------|-------------|
| `IO.read_line()` | `Result<String, String>` | Read one line from standard input, without its line ending; `Err("end of input")` once input is exhausted |
| `IO.eprintln(text)` | `Unit` | Write a line to standard error |
| `Env.get(name, default)` | `String` | Read an environment variable or use a default |
| `Env.get_int(name, default)` | `Int` | Read a decimal environment variable or use a default |
| `Env.get_secret_hex(name)` | `Result<SecretBytes, CryptoError>` | Decode a required hex value directly into actor-owned secret storage |
| `Env.args()` | `List<String>` | Return native command-line arguments |
| `File.read(path)` | `Result<String, String>` | Read a UTF-8 text file |
| `File.write(path, text)` | `Result<Unit, String>` | Create or replace a text file |
| `File.append(path, text)` | `Result<Unit, String>` | Append text, creating the file when needed |
| `File.exists(path)` | `Bool` | Test whether a path exists |
| `File.delete(path)` | `Result<Unit, String>` | Delete a file |
| `File.rename(from, to)` | `Result<Unit, String>` | Rename a file, atomically replacing `to` if it exists |
| `File.sync(path)` | `Result<Unit, String>` | Flush a file's data and metadata to disk |
| `File.read_bytes(path, offset, length)` | `Result<Bytes, String>` | Read up to `length` bytes starting at `offset` |
| `File.write_bytes(path, offset, bytes, truncate)` | `Result<Unit, String>` | Write bytes at `offset`, creating the file when needed |
| `File.size(path)` | `Result<Int, String>` | Byte length of a regular file |

File operations return errors instead of panicking:

```mesh
case File.read("settings.txt") do
  Ok(contents) -> println(contents)
  Err(error) -> IO.eprintln("settings: #{error}")
end
```

Byte functions do not decode UTF-8. Each call requests 1 byte to 64 KiB at
a non-negative offset, ending within the first 16 MiB. Out-of-range requests
return `Err("invalid binary file range")`, subject to the truncation check below.

- `File.read_bytes` returns fewer bytes near the end of the file and empty
  `Bytes` at or past it.
- `File.write_bytes` preserves later bytes and fills gaps past the end with zeros.
  For a valid write, `truncate = true` empties the file before writing. It
  requires offset `0`. A nonzero offset, including a negative offset, returns
  `Err("invalid binary file write")` before range validation without changing
  the file. To empty a file without writing bytes, use `File.write(path, "")`.
- `File.size` rejects non-regular files, including directories.

```mesh
fn copy_from(source :: String, target :: String, offset :: Int, size :: Int) -> Int!String do
  if offset >= size do
    Ok(size)
  else
    let chunk = File.read_bytes(source, offset, 65_536)?
    File.write_bytes(target, offset, chunk, offset == 0)?
    copy_from(source, target, offset + Bytes.length(chunk), size)
  end
end

fn copy_file(source :: String, target :: String) -> Int!String do
  copy_from(source, target, 0, File.size(source)?)
end
```

`File.rename` atomically replaces `to` on the same filesystem. On Unix it
also syncs the destination directory for crash durability. If only the sync
fails, the error starts with `renamed, but syncing the directory failed`.
`File.sync` uses `fsync`, `F_FULLFSYNC` on macOS and iOS (including drive
cache), or `FlushFileBuffers` on Windows. On Unix, syncing a directory makes
its created or deleted names durable. Missing paths are errors.

To save a file with either the old or new contents after a crash:

```mesh
fn save(path :: String, contents :: String) -> Result<Unit, String> do
  let temp = "#{path}.tmp"
  File.write(temp, contents)?
  File.sync(temp)?
  File.rename(temp, path)
end
```

## Regular Expressions

Literal patterns use `~r/pattern/` with flags `i` (case-insensitive), `m`
(multiline), and `s` (dot matches newlines). Dynamic patterns use `Regex.compile`.

```mesh
fn main() do
  let identifier = ~r/^[a-z][a-z0-9_]*$/i
  if Regex.is_match(identifier, "mesh_14") do
    println("valid")
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Regex.compile(pattern)` | `Result<Regex, String>` | Compile a dynamic pattern |
| `Regex.is_match(regex, text)` | `Bool` | Test whether the pattern matches |
| `Regex.captures(regex, text)` | `Option<List<String>>` | Return the whole match followed by capture groups |
| `Regex.replace(regex, text, replacement)` | `String` | Replace every non-overlapping match |
| `Regex.split(regex, text)` | `List<String>` | Split text at matches |

## Eager Collections

Collections are generic and immutable. Set elements and map keys use `Eq`:
strings compare by content, tuples and structs field by field. Updates return
new collections.

### Lists

| Functions | Purpose |
|-----------|---------|
| `List.new`, `List.length`, `List.append` | Create, count, and append |
| `List.head`, `List.tail`, `List.get`, `List.last`, `List.nth` | Positional access |
| `List.concat`, `List.reverse`, `List.take`, `List.drop` | Reshape a list; negative counts for `List.take` and `List.drop` clamp to zero |
| `List.map`, `List.filter`, `List.reduce`, `List.flat_map`, `List.flatten` | Transform and fold |
| `List.find`, `List.any`, `List.all`, `List.contains` | Search and predicates |
| `List.sort` | Sort with a comparator returning a negative, zero, or positive `Int` |
| `List.zip`, `List.enumerate` | Pair lists or attach zero-based indices |
| `List.collect` | Consume an iterator into a list |

`List.head`, `List.tail`, `List.get`, `List.last`, and `List.nth` require an
existing element. Check the length or use `List.find` (`Option<T>`) when
absence is expected.

`map`, `filter`, `reduce`, `head`, and `tail` also work without `List.`.

### Maps and Sets

| Functions | Purpose |
|-----------|---------|
| `Map.new`, `Map.put`, `Map.get`, `Map.delete`, `Map.has_key`, `Map.size` | Core map operations |
| `Map.keys`, `Map.values`, `Map.merge` | Inspect or combine maps |
| `Map.to_list`, `Map.from_list`, `Map.collect` | Convert `(key, value)` tuples |
| `Set.new`, `Set.add`, `Set.remove`, `Set.contains`, `Set.size` | Core set operations |
| `Set.union`, `Set.intersection`, `Set.difference` | Set algebra |
| `Set.to_list`, `Set.from_list`, `Set.collect` | Convert sets to and from lists and iterators |

`Map.get` panics for a missing key. Check `Map.has_key` when absence is expected.
For duplicate keys in map literals, `Map.from_list`, and `Map.collect`, the last value wins.

The newest version of a list, map, or set grows in place in amortized constant
time; modifying an older version copies it. Maps and sets preserve insertion
order for traversal and conversion and use a hash index for lookup.
`Queue.push` and `Queue.pop` also take amortized constant time.

### Tuples, Ranges, and Queues

| Function | Returns | Description |
|----------|---------|-------------|
| `Tuple.first(tuple)` | element's own type | First element |
| `Tuple.second(tuple)` | element's own type | Second element |
| `Tuple.nth(tuple, index)` | element's own type | Element at a zero-based index |
| `Tuple.size(tuple)` | `Int` | Tuple arity |
| `Range.new(start, end)` | `Range` | Create the half-open range `[start, end)` |
| `Range.length(range)` | `Int` | Number of integers in the range; `0` when `end <= start`, and the largest `Int` when the true count is larger |
| `Range.to_list(range)` | `List<Int>` | Materialize a range |
| `Range.map(range, fn)` | `List<B>` | Apply `fn :: Int -> B` to each integer |
| `Range.filter(range, predicate)` | `List<Int>` | Retain matching integers |
| `Queue.new()` | `Queue<T>` | Create an empty FIFO |
| `Queue.push(queue, value)` | `Queue<T>` | Return a queue with a value appended |
| `Queue.pop(queue)` | `(T, Queue<T>)` | Return `(front_value, remaining_queue)` |
| `Queue.peek(queue)` | `T` | Read the front value |
| `Queue.size(queue)` | `Int` | Count queued values |
| `Queue.is_empty(queue)` | `Bool` | Test for an empty queue |

Tuple accessors return the element's type: `Tuple.first(("a", 1))` is a
`String`. A generic helper like `fn head(p) do Tuple.first(p) end` works on
any tuple long enough. Literal indices allow mixed element types; computed
indices require one shared type. If the accessor cannot infer the tuple type
(such as an unannotated parameter with a computed index), the result defaults
to `Int`. Annotate the parameter for other element types. Out-of-range indices
panic.

`Queue<T>` is an in-memory FIFO. `Queue.pop` and `Queue.peek` require a
non-empty queue. `let (front, rest) = Queue.pop(queue)` binds the typed value
and remaining queue.

## Option and Result

These functions take the `Option` or `Result` first, so they work in pipes
and as methods (`result.map_err(f)`).

| Function | Returns | Description |
|----------|---------|-------------|
| `Option.map(option, fn)` | `Option<B>` | `Some(fn(value))`, or `None` |
| `Option.and_then(option, fn)` | `Option<B>` | `fn(value)`, where `fn` returns an `Option`, or `None` |
| `Option.unwrap_or(option, default)` | `T` | The value, or `default` |
| `Option.is_some(option)`, `Option.is_none(option)` | `Bool` | Test which it is |
| `Option.ok_or(option, error)` | `Result<T, E>` | `Ok(value)`, or `Err(error)` |
| `Result.map(result, fn)` | `Result<B, E>` | `Ok(fn(value))`, or the same `Err` |
| `Result.map_err(result, fn)` | `Result<T, F>` | The same `Ok`, or `Err(fn(error))` |
| `Result.and_then(result, fn)` | `Result<B, E>` | `fn(value)`, where `fn` returns a `Result`, or the same `Err` |
| `Result.unwrap_or(result, default)` | `T` | The value, or `default` |
| `Result.is_ok(result)`, `Result.is_err(result)` | `Bool` | Test which it is |
| `Result.ok(result)` | `Option<T>` | `Some(value)`, or `None` |

`unwrap_or` always evaluates the default before the call. To add context
before propagating an error:

```mesh
fn load(path :: String) -> Result<String, String> do
  let text = File.read(path) |> Result.map_err(fn e -> "#{path}: #{e}" end)?
  Ok(String.trim(text))
end
```

## Bytes

`Bytes` stores binary data and does not implicitly convert to `String`.
`Bytes.to_utf8` validates and decodes text.

```mesh
case "ff0041" |> Bytes.from_hex() do
  Ok(raw) ->
    println("#{Bytes.length(raw)}")
    raw |> Bytes.to_base64() |> println()
  Err(error) -> println(error)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Bytes.empty()` | `Bytes` | Empty byte sequence |
| `Bytes.from_list(values)` | `Result<Bytes, BytesError>` | Copy checked integer byte values (0 through 255) |
| `Bytes.to_list(bytes)` | `List<Int>` | Copy bytes to integer values |
| `Bytes.repeat(byte, count)` | `Result<Bytes, BytesError>` | Construct a checked repeated byte sequence |
| `Bytes.length(bytes)` | `Int` | Byte length |
| `Bytes.get(bytes, index)` | `Result<Int, String>` | Byte value at a checked index |
| `Bytes.slice(bytes, start, length)` | `Result<Bytes, String>` | Checked subrange |
| `Bytes.concat(left, right)` | `Result<Bytes, String>` | Concatenate two byte sequences |
| `Bytes.secure_equals(left, right)` | `Bool` | Constant-time equality |
| `Bytes.from_utf8(text)` | `Bytes` | Copy UTF-8 string bytes |
| `Bytes.to_utf8(bytes)` | `Result<String, String>` | Validate and decode UTF-8 |
| `Bytes.to_base64(bytes)` | `String` | Standard padded Base64 |
| `Bytes.from_base64(text)` | `Result<Bytes, String>` | Decode padded or unpadded Base64 |
| `Bytes.to_base58(bytes)` | `String` | Base58 encode |
| `Bytes.from_base58(text)` | `Result<Bytes, String>` | Base58 decode |
| `Bytes.to_hex(bytes)` | `String` | Lowercase hexadecimal |
| `Bytes.from_hex(text)` | `Result<Bytes, String>` | Decode case-insensitive hexadecimal |
| `Bytes.read_u16_be(bytes, offset)` | `Result<Int, BytesError>` | Read a checked big-endian 16-bit integer |
| `Bytes.read_u32_be(bytes, offset)` | `Result<U64, BytesError>` | Read a checked big-endian 32-bit integer |
| `Bytes.read_u64_be(bytes, offset)` | `Result<U64, BytesError>` | Read a checked big-endian 64-bit integer |
| `Bytes.read_u16_le(bytes, offset)` | `Result<Int, BytesError>` | Read a checked little-endian 16-bit integer |
| `Bytes.read_u32_le(bytes, offset)` | `Result<U64, BytesError>` | Read a checked little-endian 32-bit integer |
| `Bytes.read_u64_le(bytes, offset)` | `Result<U64, BytesError>` | Read a checked little-endian 64-bit integer |
| `Bytes.write_u16_be(value)` | `Result<Bytes, BytesError>` | Write a checked big-endian 16-bit integer |
| `Bytes.write_u32_be(value)` | `Result<Bytes, BytesError>` | Write a checked big-endian 32-bit integer |
| `Bytes.write_u64_be(value)` | `Result<Bytes, BytesError>` | Write a big-endian 64-bit integer |
| `Bytes.read_uint_le(bytes, offset, width)` | `Result<String, String>` | Read a 1, 2, 4, or 8-byte unsigned integer as a full-range decimal string |
| `Bytes.write_uint_le(value, width)` | `Result<Bytes, String>` | Write a decimal unsigned integer at width 1, 2, 4, or 8 |

Checked construction and fixed-width APIs return nominal `BytesError` values.
Match `Err(_)` without relying on error text.

### Building binary values

`BytesBuilder` constructs `Bytes` in a fixed-capacity buffer:

```mesh
fn encode_frame(kind :: Int, payload :: Bytes) -> Bytes!BinaryError do
  let builder = BytesBuilder.new(7 + Bytes.length(payload))?
  BytesBuilder.write_u8(builder, 1)?
  BytesBuilder.write_u16_be(builder, kind)?
  BytesBuilder.write_u32_be(builder, Bytes.length(payload))?
  BytesBuilder.write_bytes(builder, payload)?
  BytesBuilder.finish(builder)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `BytesBuilder.new(capacity)` | `Result<BytesBuilder, BinaryError>` | Start an empty builder that holds at most `capacity` bytes (0 through 65,536) |
| `BytesBuilder.write_u8(builder, value)` | `Result<Unit, BinaryError>` | Append one byte |
| `BytesBuilder.write_u16_be(builder, value)` | `Result<Unit, BinaryError>` | Append a big-endian 16-bit integer |
| `BytesBuilder.write_u32_be(builder, value)` | `Result<Unit, BinaryError>` | Append a big-endian 32-bit integer |
| `BytesBuilder.write_bytes(builder, bytes)` | `Result<Unit, BinaryError>` | Append bytes |
| `BytesBuilder.finish(builder)` | `Result<Bytes, BinaryError>` | Consume the builder and return what it holds |

Writes borrow the move-only builder and append nothing on failure. `finish`
consumes it. The shared `BinaryError` type has eight variants. The builder
operations above can return only these four:

- `InvalidLimit`: capacity outside 0 through 65,536.
- `InvalidValue`: integer exceeds the field width.
- `OutputTooLarge`: write exceeds capacity.
- `InvalidLength`: builder no longer usable.

The other four variants are `InputTooLarge`, `UnexpectedEnd`,
`VectorTooLarge`, and `TrailingBytes`. The `mesh-binary` package declares
the shared type. Use `from Binary.Reader import BinaryError` to match the
variants. An exhaustive match must cover all eight or include a wildcard,
even when matching a builder error. Without the package, match `Err(_)`.
The package's bounded, immutable `BinaryReader` uses canonical
unsigned 32-bit big-endian vector lengths; `finish` rejects trailing bytes.

## Compression

`Gzip` and `Zstd` operate on binary `Bytes`, with fallible one-shot
encoding and decoding and a shared move-only incremental decoder.

| Function | Returns | Description |
|----------|---------|-------------|
| `Gzip.encode(bytes)` / `Zstd.encode(bytes)` | `Result<Bytes, String>` | Encode one member or frame |
| `Gzip.decode(bytes, limit)` / `Zstd.decode(bytes, limit)` | `Result<Bytes, String>` | Decode and validate a complete stream |
| `Gzip.decoder(limit)` / `Zstd.decoder(limit)` | `Result<CodecDecoder, String>` | Create an actor-local incremental decoder |
| `CodecDecoder.push(decoder, chunk)` | `Result<Bytes, String>` | Borrow decoder, consume the entire compressed chunk, return newly decoded bytes (possibly empty) |
| `CodecDecoder.finish(decoder)` | `Result<Unit, String>` | Consume decoder and check that it ended at a complete member/frame boundary |

`limit` is a required cumulative decoded-byte ceiling, inclusive (zero
through 16 MiB). Encoding accepts at most 16 MiB. Decoding additionally
limits total compressed bytes to 32 MiB and zstd windows to 16 MiB;
at most four incremental decoders may be open in one actor. Concatenated
gzip members and zstd frames share one limit. An empty *encoded* stream
(for example `Gzip.encode(Bytes.empty())`) is valid, but no compressed
input at all is not a complete stream. Malformed input, trailing non-frame
bytes, truncation, and an exceeded limit return `Err(String)`.

An incremental decoder does not retain the whole compressed stream or
previous output. Input chunks may split headers, bodies, and trailers
at any byte. **Output from push is provisional**: a later push or finish
can fail (for example if a trailer is incomplete). Do not commit effects
based on decoded data until finish succeeds. On a push error the decoder
is unusable; finish always consumes it, even on error. Unfinished
decoders are also destroyed on scope cleanup and actor exit.

```mesh
fn unpack(packed :: Bytes) -> Bytes ! String do
  Gzip.decode(packed, 65536)
end

fn streamed(first :: Bytes, second :: Bytes) -> Bytes ! String do
  let decoder = Zstd.decoder(65536) ?
  let a = CodecDecoder.push(decoder, first) ?
  let b = CodecDecoder.push(decoder, second) ?
  case CodecDecoder.finish(decoder) do
    Err(error)
    Ok(_) -> Bytes.concat(a, b)
  end
end
```

## Protobuf wire primitives

`Protobuf` works on ordinary `Bytes`, independent of message schemas. It
provides the four modern wire types: varint (0), fixed64 (1), length-delimited
(2) and fixed32 (5). Deprecated groups (3 and 4) and invalid wire types (6
and 7) are rejected. Field numbers are 1 through 536,870,911; schema-level
constraints such as reserved declarations, expected wire type, duplicate
field semantics and required fields are the caller's responsibility.

All decode ranges are **absolute, half-open byte offsets** `[start, end)`
within the original `Bytes`. The selected range may be at most 16 MiB.
`next_field` reads exactly one complete field, returning
`(number, wire_type, payload_start, next_offset)`. The payload range ends at
`next_offset`; for type 2 it excludes both the key and length prefix.
Advance to `next_offset` to skip even unknown fields without copying them.
Stop when the cursor equals the enclosing end; calling at end returns an
error. The per-field `max_payload` counts payload bytes (including the
encoded scalar width), not the key or length prefix, and must be in
0 through 16 MiB. `validate` additionally caps the number of fields in the
selected range (0 through 8,388,608), and returns the actual count. An empty
range is a valid empty message. These are inclusive limits; errors produce
no partial result.

| Function | Returns |
|----------|---------|
| `Protobuf.next_field(bytes, start, end, max_payload)` | `Result<(Int, Int, Int, Int), String>` |
| `Protobuf.validate(bytes, start, end, max_fields, max_payload)` | `Result<Int, String>` |
| `Protobuf.varint_end(bytes, start, end)` | `Result<Int, String>` |
| `Protobuf.read_varint(bytes, start, end)` | `Result<U64, String>` |
| `Protobuf.read_int64(bytes, start, end)` | `Result<Int, String>` |
| `Protobuf.read_sint64(bytes, start, end)` | `Result<Int, String>` |
| `Protobuf.read_fixed32(bytes, start, end)` | `Result<U64, String>` |
| `Protobuf.read_fixed64(bytes, start, end)` | `Result<U64, String>` |
| `Protobuf.read_float(bytes, start, end)` | `Result<Float, String>` |
| `Protobuf.read_double(bytes, start, end)` | `Result<Float, String>` |

Varints are checked for truncation and overflow at ten bytes. Non-minimal
but in-range varints are accepted; encoders emit minimal varints.
The scalar readers require an exact payload extent, never reading beyond
it. Signed `int64` interprets the full bit pattern as two's complement;
`sint64` uses ZigZag. Fixed integers are unsigned little-endian;
`float` converts IEEE binary32 to Mesh's binary64 and `double` reads
IEEE binary64. Use the fixed integer readers if exact bits are required.

For length-delimited values, use the returned range directly for nested
messages, `Bytes.slice` to copy a bounded value, and `Bytes.to_utf8` for
strings. The runtime never infers a nested schema or recursively decodes
a length-delimited value. When traversing embedded messages or packed
repeated values, the caller must enforce its own cumulative field/item
budget and depth budget across all selected ranges. `validate` is flat,
not a recursive schema validator. To traverse packed varints, repeatedly
call `varint_end` within the enclosing range, then read that exact extent.

Example: a single `uint64` field with number 1 and value 150:

```mesh
fn read_id(raw :: Bytes) -> U64!String do
  let (number, kind, start, stop) = Protobuf.next_field(raw, 0, Bytes.length(raw), 10)?
  if number == 1 and kind == 0 and stop == Bytes.length(raw) do
    Protobuf.read_varint(raw, start, stop)
  else
    Err("expected a single id field")
  end
end
```

The following encoders return a complete field (key plus payload, and
length prefix for type 2). Pass the **remaining output budget** as
`max_output` (0 through 16 MiB); the whole encoded field must fit.
No output is allocated before the size check. There is no implicit
message assembler or accumulated budget: subtract each returned field's
length and use the remainder for the next field before concatenating
or writing. For small messages the existing `BytesBuilder` can also
enforce a total capacity.

| Function | Returns |
|----------|---------|
| `Protobuf.encode_varint(number, value: U64, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_int64(number, value: Int, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_sint64(number, value: Int, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_fixed32(number, value: U64, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_fixed64(number, value: U64, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_float(number, value: Float, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_double(number, value: Float, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_bytes(number, payload: Bytes, max_output)` | `Result<Bytes, String>` |
| `Protobuf.encode_varint_value(value: U64)` | `Result<Bytes, String>` |

`encode_fixed32` rejects values wider than 32 bits. `encode_float`
narrows to IEEE binary32 with the ordinary floating-point conversion;
use `encode_fixed32` for an exact bit pattern. `encode_varint_value`
emits only the canonical one-to-ten-byte value, for packed fields.
Apply the enclosing field's length and output budgets before accumulating
packed values. Use `encode_bytes` with UTF-8 text, a nested message, or
packed bytes; schema interpretation stays outside the wire module.

## Wide integers

`U64`, `U128`, and `I128` are opaque integers with checked construction,
arithmetic, and conversion to `Int`. They compare by value, including in
derived struct equality and `Option`, and interpolate as decimal text.

```mesh
fn parse_count(text :: String) -> Int!String do
  let value = U64.parse(text)?
  println(U64.to_string(value))
  U64.to_int(value)
end

fn main() do
  # Prints the value, then "u64 does not fit Int"
  case parse_count("18446744073709551615") do
    Ok(count) -> println("#{count}")
    Err(error) -> println(error)
  end
end
```

All three modules provide these operations:

| Function | Returns | Description |
|----------|---------|-------------|
| `U64.parse(text)` | `Result<U64, String>` | Checked decimal parse |
| `U64.compare(left, right)` | `Int` | `-1`, `0`, or `1` |
| `U64.add(left, right)` | `Result<U64, String>` | Checked addition |
| `U64.subtract(left, right)` | `Result<U64, String>` | Checked subtraction |
| `U64.multiply(left, right)` | `Result<U64, String>` | Checked multiplication |
| `U64.divide(left, right)` | `Result<U64, String>` | Checked integer division; division by zero is an error |
| `U64.to_int(value)` | `Result<Int, String>` | Bounded conversion |
| `U64.to_string(value)` | `String` | Canonical decimal string |

Substitute `U128` or `I128` for the corresponding width and signedness.
For example, `U128.multiply` does checked 128-bit unsigned multiplication.
`U64.parse` accepts decimal output from `Bytes.read_uint_le`.

## Checked Integer Arithmetic

Use `Checked` when overflow or invalid division must return an error
instead of wrapping or panicking.

| Function | Returns | Description |
|----------|---------|-------------|
| `Checked.add(left, right)` | `Result<Int, String>` | Checked addition |
| `Checked.sub(left, right)` | `Result<Int, String>` | Checked subtraction |
| `Checked.mul(left, right)` | `Result<Int, String>` | Checked multiplication |
| `Checked.div(left, right)` | `Result<Int, String>` | Checked division, including zero and minimum-value overflow |
| `Checked.abs(value)` | `Result<Int, String>` | Checked absolute value |
| `Checked.mul_div(a, b, denominator, rounding)` | `Result<Int, String>` | Multiply through a wide intermediate, divide, and round |
| `Checked.rescale(raw, from_scale, to_scale, rounding)` | `Result<Int, String>` | Convert a fixed-point integer between decimal scales |

Rounding is explicit: `:toward_zero`, `:floor`, `:ceil`, `:half_away_from_zero`, or `:half_even`. Any other atom returns `Err("invalid rounding mode")`, even when the result needs no rounding.

```mesh
case Checked.mul_div(1_005, 1, 100, :half_even) do
  Ok(value) -> println("#{value}")
  Err(error) -> println(error)
end
```

## Math and Numeric Conversion

| Function | Returns | Description |
|----------|---------|-------------|
| `Math.abs(value)` | Same numeric type | Absolute value; for `Int`, the minimum value wraps to itself (use `Checked.abs` to report overflow) |
| `Math.min(left, right)` | Same numeric type | Smaller value |
| `Math.max(left, right)` | Same numeric type | Larger value |
| `Math.pi` | `Float` | π constant |
| `Math.pow(base, exponent)` | `Float` | Floating-point power |
| `Math.sqrt(value)` | `Float` | Square root |
| `Math.floor(value)` | `Int` | Round down |
| `Math.ceil(value)` | `Int` | Round up |
| `Math.round(value)` | `Int` | Round to the nearest integer; halfway cases round away from zero. Out-of-range values saturate to `Int` limits; NaN returns zero |
| `Int.to_float(value)` | `Float` | Convert an integer |
| `Int.to_string(value)` | `String` | Decimal formatting |
| `Float.to_int(value)` | `Int` | Convert a float to an integer |
| `Float.to_string(value)` | `String` | Shortest text that reads back as the same value (`1.5`, `2.0`, `1.0e20`) |
| `Float.from(value)` | `Float` | Convert an integer to a float |

For `Float`, `Math.min` and `Math.max` return the non-NaN operand when exactly one
operand is NaN, and NaN when both are NaN. The sign of a zero result when the
inputs are opposite signed zeros is target-dependent.

`Float.to_string` and string interpolation always show a finite `Float` with a decimal point. Nonzero magnitudes of at least `1e16` or below `1e-4` use exponent form, such as `1.0e20` and `1.5e-7`; `1e15` prints as `1000000000000000.0`. Positive and negative zero print as `0.0` and `-0.0`, respectively. The special values print as `inf`, `-inf`, and `NaN`.

## Crypto

`Crypto` uses `Bytes` for public data. Private keys and derived key material
are move-only resources that cannot be printed, serialized, or sent through
mailboxes. Fallible operations return `CryptoError`.

The runtime tracks secrets, private keys, AEAD keys, secret maps, and storage
keys by their creating actor. It zeroizes destroyed resources, including on
actor exit. Quotas are 64 KiB per resource, 4,096 resources and 4 MiB per
actor, and 65,536 resources and 64 MiB per process. Exceeding them returns
`ResourceLimitExceeded`.

### Hashing

```mesh
fn main() do
  let input = Bytes.from_utf8("hello")
  let hash = Crypto.sha256(input)
  println(Bytes.to_hex(hash))
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Crypto.sha256(input)` | `Bytes` | Binary SHA-256 digest |
| `Crypto.sha512(input)` | `Bytes` | Binary SHA-512 digest |
| `Crypto.sha256_hex(input)` | `String` | Lowercase presentation form |
| `Crypto.sha512_hex(input)` | `String` | Lowercase presentation form |

### Secrets and authenticated cryptography

```mesh
fn authenticate() -> Int!CryptoError do
  let key = Secret.random(32)?
  let tag = Crypto.hmac_sha256(key, Bytes.from_utf8("message"))?
  Secret.destroy(tag)
  Secret.destroy(key)
  Ok(0)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Crypto.random_bytes(length)` | `Result<Bytes, CryptoError>` | OS-backed random public bytes |
| `Secret.random(length)` | `Result<SecretBytes, CryptoError>` | OS-backed move-only secret bytes |
| `Secret.concat(first, second)` | `Result<SecretBytes, CryptoError>` | Consume two secrets and join them, up to 64 KiB |
| `Secret.from_bytes(value)` | `Result<SecretBytes, CryptoError>` | Take in 1 byte to 64 KiB that arrived as ordinary data (a code a person typed) as a secret; the `Bytes` itself is not erased |
| `Crypto.hmac_sha256(key, message)` | `Result<SecretBytes, CryptoError>` | HMAC with a borrowed secret key and a message up to 64 KiB. Returns secret key material. |
| `Crypto.hmac_sha256_tag(key, message)` | `Result<Bytes, CryptoError>` | HMAC with a borrowed secret key and a whole message up to 1 MiB. Returns a public 32-byte tag for comparison with `Bytes.secure_equals`. Larger messages return `InvalidLength(maximum, actual)` in bytes. |
| `Crypto.hkdf_sha256(key, salt, info, length)` | `Result<SecretBytes, CryptoError>` | Bounded HKDF output |
| `Crypto.argon2id(password, salt, memory_kib, iterations, parallelism, length)` | `Result<SecretBytes, CryptoError>` | Argon2id v1.3 password KDF with a borrowed secret |
| `Crypto.x25519_generate()` | `Result<X25519KeyPair, CryptoError>` | Generate an X25519 key pair |
| `Crypto.x25519_from_seed(seed)` | `Result<X25519KeyPair, CryptoError>` | Legacy 32-byte `Bytes` private-key constructor |
| `Crypto.x25519_from_secret(material)` | `Result<X25519KeyPair, CryptoError>` | Consume 32 secret bytes as an X25519 private key |
| `Crypto.x25519_public(key)` | `Result<X25519PublicKey, CryptoError>` | Derive the public key again |
| `Crypto.x25519_shared(key, peer)` | `Result<SecretBytes, CryptoError>` | Derive a shared secret |
| `Crypto.signing_generate()` | `Result<SigningKeyPair, CryptoError>` | Generate an Ed25519 key pair |
| `Crypto.signing_from_seed(seed)` | `Result<SigningKeyPair, CryptoError>` | Legacy 32-byte `Bytes` seed constructor |
| `Crypto.signing_from_secret(material)` | `Result<SigningKeyPair, CryptoError>` | Consume 32 secret bytes as an Ed25519 private key |
| `Crypto.mlkem_from_seed(seed)` | `Result<MlKemKeyPair, CryptoError>` | Legacy 64-byte `Bytes` seed constructor |
| `Crypto.mlkem_from_secret(material)` | `Result<MlKemKeyPair, CryptoError>` | Consume 64 secret bytes as an ML-KEM-768 private key |
| `Crypto.sign(key, message)` | `Result<Signature, CryptoError>` | Sign with a borrowed private key |
| `Crypto.verify(key, message, signature)` | `Result<Bool, CryptoError>` | Strict signature verification |
| `Crypto.aead_key(material)` | `Result<AeadKey, CryptoError>` | Consume 32 secret bytes as an AEAD key |
| `Crypto.aead_seal(key, nonce, aad, plaintext)` | `Result<Bytes, CryptoError>` | ChaCha20-Poly1305 encryption |
| `Crypto.aead_open(key, nonce, aad, ciphertext)` | `Result<Bytes, CryptoError>` | Authenticate before returning plaintext |
| `Crypto.aead_seal_plaintext(key, nonce, aad, content)` | `Result<Bytes, CryptoError>` | `aead_seal` of a `Plaintext<Bytes>`: an exit for [message content](/docs/type-system/#plaintext) |
| `Crypto.aead_open_plaintext(key, nonce, aad, ciphertext)` | `Result<Plaintext<Bytes>, CryptoError>` | `aead_open`, labeling what it opens |

Borrowed keys remain with the caller. `Crypto.aead_key`, `Secret.concat`, and
`*_from_secret` consume their inputs even on error. The compiler destroys
resources on scope exit; `Secret.destroy` destroys them early.

Legacy `Crypto.hmac_sha512(key, message)` takes two strings, treats the key as
ordinary data, and returns lowercase HMAC-SHA-512 hex. Use `Crypto.hmac_sha256`
with a `SecretBytes` key in new code.

`Crypto.argon2id` accepts 8 to 64-byte salts, `8 * parallelism` to 65,536 KiB
of memory, 1 to 10 iterations, 1 to 8 lanes, 16 to 64-byte outputs, and
passwords up to 65,536 bytes. These resource limits allow published vectors,
compatibility tests, and versioned profiles. They are not a password policy.
Pin a reviewed profile rather than exposing parameters to users. Messenger
recovery uses its versioned backup profile and stores the salt and profile
version with the ciphertext.

### Public-key encryption (HPKE)

`Crypto.hpke_seal` uses RFC 9180 HPKE base mode with DHKEM(X25519,
HKDF-SHA256), HKDF-SHA256, and ChaCha20-Poly1305. Each message uses a fresh
ephemeral key. Output is a 32-byte encapsulated key, ciphertext, and 16-byte
tag (48 bytes of overhead).

```mesh
fn send_invite() -> Bool!CryptoError do
  let recipient = Crypto.x25519_generate()?
  let info = Bytes.from_utf8("example-app/v1/invite")
  let aad = Bytes.from_utf8("room 42")
  let plaintext = Bytes.from_utf8("welcome")
  let sealed = Crypto.hpke_seal(recipient.public_key, info, aad, plaintext)?
  let opened = Crypto.hpke_open(recipient.private_key, info, aad, sealed)?
  Ok(Bytes.secure_equals(opened, plaintext))
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Crypto.hpke_seal(public_key, info, aad, plaintext)` | `Result<Bytes, CryptoError>` | Encrypt `Bytes` to a recipient |
| `Crypto.hpke_open(private_key, info, aad, sealed)` | `Result<Bytes, CryptoError>` | Decrypt with a borrowed private key |
| `Crypto.hpke_seal_secret(public_key, info, aad, secret)` | `Result<Bytes, CryptoError>` | Encrypt a borrowed `SecretBytes` without copying it into `Bytes` |
| `Crypto.hpke_open_secret(private_key, info, aad, sealed)` | `Result<SecretBytes, CryptoError>` | Decrypt directly into a new secret |
| `Crypto.hpke_seal_plaintext(public_key, info, aad, content)` | `Result<Bytes, CryptoError>` | `hpke_seal` of a `Plaintext<Bytes>` |
| `Crypto.hpke_open_plaintext(private_key, info, aad, sealed)` | `Result<Plaintext<Bytes>, CryptoError>` | `hpke_open`, labeling what it opens |

`info` binds application context into the key schedule (up to 65,472 bytes).
`aad` is authenticated, not encrypted. Both `aad` and plaintext are limited
to 64 KiB. A mismatched key, `info`, or `aad`, or a modified message, returns
`AuthenticationFailed`. Sealed values under 48 bytes return `InvalidLength`;
malformed or low-order recipient keys return `InvalidPublicKey`.

The export functions also return the same new secret on both sides,
`Export(exporter_context, 32)` (RFC 9180 section 5.3). Protocols such as
Oblivious HTTP (RFC 9458) derive additional keys this way. The derived-key AEAD
uses HKDF-SHA256 on a borrowed secret and public salt (`Extract(salt, secret)`,
then `Expand` with labels `key` and `nonce`) for ChaCha20-Poly1305 messages
up to 1 MiB. The nonce stays in the runtime.

| Function | Returns | Description |
|----------|---------|-------------|
| `Crypto.hpke_seal_export(public_key, info, aad, plaintext, exporter_context)` | `Result<(Bytes, SecretBytes), CryptoError>` | `hpke_seal`, and the sender's 32-byte export |
| `Crypto.hpke_open_export(private_key, info, aad, sealed, exporter_context)` | `Result<(Bytes, SecretBytes), CryptoError>` | `hpke_open`, and the receiver's 32-byte export |
| `Crypto.hkdf_aead_seal(secret, salt, aad, plaintext)` | `Result<Bytes, CryptoError>` | Seal under the key and nonce derived from `secret` and `salt` |
| `Crypto.hkdf_aead_open(secret, salt, aad, ciphertext)` | `Result<Bytes, CryptoError>` | Open what `hkdf_aead_seal` sealed |

### ML-KEM-768

ML-KEM is a post-quantum key encapsulation mechanism: the sender encapsulates
to a public key, producing ciphertext and a 32-byte shared secret. The receiver
decapsulates to recover the secret.

```mesh
fn agree() -> Bool!CryptoError do
  let receiver = Crypto.mlkem_generate()?
  let (ciphertext, sender_secret) = Crypto.mlkem_encapsulate(receiver.public_key)?
  let receiver_secret = Crypto.mlkem_decapsulate(receiver.private_key, ciphertext)?
  let sender_key = Crypto.aead_key(sender_secret)?
  let receiver_key = Crypto.aead_key(receiver_secret)?
  let nonce = Bytes.from_utf8("unique nonce")
  let sealed = Crypto.aead_seal(sender_key, nonce, Bytes.empty(), Bytes.from_utf8("hi"))?
  let opened = Crypto.aead_open(receiver_key, nonce, Bytes.empty(), sealed)?
  Ok(Bytes.length(opened) == 2)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Crypto.mlkem_generate()` | `Result<MlKemKeyPair, CryptoError>` | Generate an ML-KEM-768 key pair |
| `Crypto.mlkem_encapsulate(public_key)` | `Result<(MlKemCiphertext, SecretBytes), CryptoError>` | Return a ciphertext for the receiver and the shared secret |
| `Crypto.mlkem_decapsulate(private_key, ciphertext)` | `Result<SecretBytes, CryptoError>` | Recover the shared secret with a borrowed private key |

Public keys are 1,184 bytes and ciphertexts 1,088 bytes. Other lengths return
`InvalidPublicKey` and `InvalidLength(1088, actual)`, respectively. FIPS 203
implicit rejection means a modified ciphertext still decapsulates to `Ok`
with a different secret. Authenticate the result before trusting it, for
example with AEAD as above.

### RSA PKCS#1 v1.5 (RS256)

These operations implement RSASSA-PKCS1-v1_5 with SHA-256 (RFC 8017 and
RFC 7518's RS256 algorithm) on ordinary binary messages. They do not handle
JWTs or any application-level token format or validation.

| Function | Returns | Targets |
|----------|---------|---------|
| `Crypto.rs256_sign(private_key, message)` | `Result<Bytes, CryptoError>` | Linux and macOS |
| `Crypto.rs256_verify(public_key, message, signature)` | `Result<Bool, CryptoError>` | All |

The signing key is a borrowed `SecretBytes` containing an unencrypted
RFC 7468 PEM document: PKCS#8 (`PRIVATE KEY`, RSA) or PKCS#1
(`RSA PRIVATE KEY`). It remains owned by the calling actor on success or
failure, just like a borrowed HMAC key. Signing does not export private
material. Signing requires a calling actor. It checks message length, then
validates the borrowed resource, including its ownership and kind. After
those checks, a target without the server RSA provider returns
`UnsupportedTarget` before checking private PEM length or format, even for
private PEM inputs over 8 KiB.

Verification accepts public PEM bytes containing a PKCS#1 `RSA PUBLIC KEY`
or `PUBLIC KEY` (rsaEncryption SubjectPublicKeyInfo). A well-formed key and
correct-length signature return `Ok(true)` for a valid signature and
`Ok(false)` otherwise. No public key or token is discovered or fetched by
these functions.

Both functions limit messages to 64 KiB on every target. Signing on Linux
and macOS and verification on all targets limit PEM input to 8 KiB and the
actual modulus size to 2,048–4,096 bits. Signing permits odd public exponents
between 65,537 and 2^33−1; verification additionally permits legacy odd
exponents starting at 3. Signatures are raw bytes of modulus length
(256–512 bytes). Inputs beyond an applicable byte bound return
`InvalidLength`, subject to the signing check order above;
malformed or unsupported key encodings and parameters return
`InvalidKey` or `InvalidPublicKey`. A signature within the overall
size bound but not matching the modulus length returns `InvalidSignature`.
The API does not accept caller-supplied digests, algorithm selectors or
padding modes.

### Blind RSA

Blind RSA (RFC 9474) lets an issuer sign a blinded message without seeing it.
The client finalizes an RSASSA-PSS signature verifiable with the public key
but unlinkable by the issuer to the request. Privacy Pass tokens of type
`0x0002` (RFC 9578) use this method.

Mesh supports only BR1: RSABSSA-SHA384-PSS-Deterministic, 2,048-bit keys,
exponent 65,537 (SHA-384, MGF1-SHA-384, 48-byte salt). It rejects other key
sizes, exponents, and randomized variants without substitution.

```mesh
fn issue_and_verify(message :: Bytes) -> Bool!CryptoError do
  let issuer = Crypto.blind_rsa_generate()?
  let published = Crypto.blind_rsa_public(issuer)?
  let key = Crypto.blind_rsa_public_from_spki(published.bytes)?
  let blinded = Crypto.blind_rsa_blind(key, message)?
  let request = blinded.blinded
  let response = Crypto.blind_rsa_sign(issuer, request)?
  let signature = Crypto.blind_rsa_finalize(key, message, response, blinded.state)?
  Crypto.blind_rsa_verify(key, message, signature)
end
```

| Function | Returns | Where | Description |
|----------|---------|-------|-------------|
| `Crypto.blind_rsa_generate()` | `Result<BlindRsaSecretKey, CryptoError>` | Servers | Generate a 2,048-bit issuer key |
| `Crypto.blind_rsa_from_secret(material)` | `Result<BlindRsaSecretKey, CryptoError>` | Servers | Consume PKCS#8 DER secret bytes as an issuer key |
| `Crypto.blind_rsa_public(private_key)` | `Result<BlindRsaPublicKey, CryptoError>` | Servers | The public key of a borrowed issuer key |
| `Crypto.blind_rsa_sign(private_key, blinded)` | `Result<Bytes, CryptoError>` | Servers | Sign a 256-byte blinded message |
| `Crypto.blind_rsa_public_from_spki(spki)` | `Result<BlindRsaPublicKey, CryptoError>` | All | Accept a public key by its RFC 9578 SPKI |
| `Crypto.blind_rsa_blind(public_key, message)` | `Result<BlindRsaBlinded, CryptoError>` | All | Blind a message of up to 64 KiB |
| `Crypto.blind_rsa_finalize(public_key, message, blind_signature, state)` | `Result<Bytes, CryptoError>` | All | Unblind the issuer's signature, consuming the state |
| `Crypto.blind_rsa_verify(public_key, message, signature)` | `Result<Bool, CryptoError>` | All | Verify a 256-byte signature |

Server functions run on Linux and macOS. On iOS, Android, and Windows they
return `UnsupportedTarget`; `blind_rsa_from_secret` still consumes its input.

`BlindRsaPublicKey.bytes` holds the 342-byte RFC 9578 SPKI (RSASSA-PSS object
identifier with SHA-384 parameters). Every public-key operation rejects any
other encoding, key size, or exponent with `InvalidPublicKey`. RFC 9578's
`token_key_id` is `Crypto.sha256(key.bytes)`.

`BlindRsaBlinded.blinded` holds the 256 bytes to send to the issuer.
`state` holds the inverse of the random blinding factor in a move-only
`BlindRsaBlindingState`. Keep it secret to prevent linking the request and
signature. `Crypto.blind_rsa_finalize` consumes the state; reusing it is a
compile error. Moving `state` moves the whole value, so read `blinded` first.
Dropped states are destroyed.

`Crypto.blind_rsa_sign` requires 256 bytes numerically below the modulus.
Other lengths return `InvalidLength(256, actual)`; oversized values return
`InvalidLength(256, 256)`. It checks each signature against the public key
before returning it. `Crypto.blind_rsa_finalize` returns `InvalidSignature`
if verification fails or the blind signature is not 256 bytes.
`Crypto.blind_rsa_verify` returns `InvalidSignature` for a wrong-length
signature and `Ok(false)` for one that fails verification.

`Crypto.blind_rsa_from_secret` accepts an `rsaEncryption` PKCS#8 DER private
key, such as from `Env.get_secret_hex`. It validates the key's components and
stores it re-encoded, or returns `InvalidKey`. The private key is never
available as `Bytes`. Persist it with `BlindRsaSecretKey.seal_for_storage`
(purpose 18).

### Key types and errors

`X25519KeyPair`, `SigningKeyPair` (Ed25519), and `MlKemKeyPair` have a
move-only `private_key` and a `public_key`.
`X25519PublicKey`, `SigningPublicKey`, `MlKemPublicKey`, `MlKemCiphertext`,
`BlindRsaPublicKey`, and `Signature` each hold `bytes :: Bytes`. Construct
one as `X25519PublicKey { bytes: received }`; the operation using it checks
the length. `BlindRsaSecretKey`, `BlindRsaBlindingState`, and
`BlindRsaBlinded` (which holds a state) are move-only.

`CryptoError` has these variants:

| Variant | Returned when |
|---------|---------------|
| `InvalidLength(expected, actual)` | An input or requested output is outside its bound; `expected` is the bound or exact size |
| `InvalidKey` | Key material has the wrong size or kind, or a `SecretMap` key is invalid, duplicated, or missing |
| `InvalidPublicKey` | A public key has the wrong length, an X25519 key is a low-order point, or a blind RSA key is not the exact RFC 9578 SPKI |
| `InvalidSignature` | A signature is malformed, or a blind RSA signature does not verify when finalized; a well-formed signature that does not verify returns `Ok(false)` from `verify` |
| `AuthenticationFailed` | AEAD, HPKE, or storage authentication failed; no plaintext is returned |
| `EntropyUnavailable` | The operating system's random source failed |
| `SecretDestroyed` | A resource was already destroyed or belongs to another actor |
| `ResourceLimitExceeded` | A resource quota, a `SecretMap` capacity, or a storage-key counter is exhausted |
| `UnsupportedOperation` | A storage blob or context has an unknown version, algorithm, or purpose, or the purpose does not match the sealed value |
| `InternalFailure` | An unexpected runtime failure, including a platform storage key without host callbacks |
| `UnsupportedTarget` | A server-only operation (RS256 signing, blind RSA key generation, import, signing and storage) on iOS, Android or Windows |

```mesh
fn describe(error :: CryptoError) -> String do
  case error do
    InvalidLength(expected, actual) -> "expected #{expected} bytes, got #{actual}"
    AuthenticationFailed -> "authentication failed"
    _ -> "crypto failure"
  end
end
```

### Secret maps

`SecretMap` groups up to 64 secrets by public `Bytes` keys (for example,
skipped message keys) in one actor-owned, zeroizing resource. Like
`SecretBytes`, it cannot be printed, compared, sent, or serialized except
by sealing.

```mesh
fn open_skipped(
  skipped :: borrow SecretMap,
  id :: Bytes,
  nonce :: Bytes,
  aad :: Bytes,
  ciphertext :: Bytes
) -> Bytes!CryptoError do
  let message_key = SecretMap.copy(skipped, id)?
  SecretMap.delete(skipped, id)?
  let key = Crypto.aead_key(message_key)?
  Crypto.aead_open(key, nonce, aad, ciphertext)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `SecretMap.new(capacity)` | `Result<SecretMap, CryptoError>` | Empty map holding 1 to 64 entries |
| `SecretMap.insert(map, key, secret)` | `Result<Unit, CryptoError>` | Consume `secret` and store it under a new key |
| `SecretMap.contains(map, key)` | `Bool` | Test for a key |
| `SecretMap.copy(map, key)` | `Result<SecretBytes, CryptoError>` | Return a new secret holding the stored value; the entry stays |
| `SecretMap.delete(map, key)` | `Result<Unit, CryptoError>` | Remove and zeroize an entry; a missing key is not an error |
| `SecretMap.fork(map)` | `Result<SecretMap, CryptoError>` | Independent map with the same capacity and entries |
| `SecretMap.merge(target, source)` | `Result<Unit, CryptoError>` | Consume `source` and add its entries to `target` |
| `SecretMap.seal_for_storage(map, storage_key, context)` | `Result<Bytes, CryptoError>` | Seal a borrowed map; see below |
| `SecretMap.unseal_from_storage(blob, storage_key, context)` | `Result<SecretMap, CryptoError>` | Restore a sealed map |

All operations borrow their maps except `merge`, which consumes `source`.
Keys must be 1 to 128 bytes. The encoded map must fit in 64 KiB, including
six framing bytes per entry.

- `insert` returns `InvalidKey` for invalid or duplicate keys,
  `ResourceLimitExceeded` when full, and destroys the secret on failure.
- `copy` returns `InvalidKey` for a missing key. `contains` returns `false`
  for an invalid key.
- `merge` rejects overlapping keys with `InvalidKey` and destroys `source`
  on failure. If the result exceeds capacity, it drops the oldest entries in
  insertion order until it fits.
- `fork` copies all secrets into a new resource. Modify the fork, keep it
  after verifying the update, and let the unused map expire at scope exit.

### Sealing secrets for storage

Persist resources as authenticated `Bytes` blobs sealed with a `StorageKey`,
never directly. Unsealing creates a new resource:

```mesh
fn storage_context(
  account :: Bytes,
  device :: Bytes,
  session :: Bytes,
  object :: Bytes,
  purpose :: Int,
  snapshot :: Int
) -> Bytes!BinaryError do
  let builder = BytesBuilder.new(123)?
  BytesBuilder.write_u8(builder, 1)?
  BytesBuilder.write_bytes(builder, account)?
  BytesBuilder.write_bytes(builder, device)?
  BytesBuilder.write_bytes(builder, session)?
  BytesBuilder.write_bytes(builder, object)?
  BytesBuilder.write_u16_be(builder, purpose)?
  BytesBuilder.write_u32_be(builder, snapshot / 4_294_967_296)?
  BytesBuilder.write_u32_be(builder, snapshot % 4_294_967_296)?
  BytesBuilder.finish(builder)
end

fn seal_attachment_key(context :: Bytes) -> Bytes!CryptoError do
  let storage_key = StorageKey.ephemeral()?
  let attachment_key = Secret.random(32)?
  let blob = Secret.seal_for_storage(attachment_key, storage_key, context)?
  let restored = Secret.unseal_from_storage(blob, storage_key, context)?
  Secret.destroy(restored)
  Ok(blob)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `StorageKey.ephemeral()` | `Result<StorageKey, CryptoError>` | Random key that exists only in this process |
| `StorageKey.platform()` | `Result<StorageKey, CryptoError>` | Load or create the application's durable key through the host secure store |
| `StorageKey.from_secret(material, context)` | `Result<StorageKey, CryptoError>` | Consume a secret of at least 16 bytes someone holds and derive a key from it and a 1- to 256-byte context |
| `StorageKey.seal_bytes(value, storage_key, context)` | `Result<Bytes, CryptoError>` | Seal public `Bytes` of up to 64 KiB |
| `StorageKey.unseal_bytes(blob, storage_key, context)` | `Result<Bytes, CryptoError>` | Authenticate a blob and return its `Bytes` |

`Secret`, `SecretMap`, `X25519PrivateKey`, `SigningPrivateKey`,
`MlKemPrivateKey`, and `BlindRsaSecretKey` provide
`seal_for_storage(value, storage_key, context) -> Result<Bytes, CryptoError>`
(borrows the value and key) and `unseal_from_storage(blob, storage_key, context)`
(returns a new resource of that type). `Secret.seal_for_storage` accepts
exactly 32 bytes. `MlKemPrivateKey` seals its 64-byte seed, and
`BlindRsaSecretKey` seals its
PKCS#8 encoding (1,190 to 1,220 bytes) on servers only.

The context is exactly 123 bytes and names what the blob holds:

| Bytes | Field | Rule |
|-------|-------|------|
| 0 | Version | `1` |
| 1–32 | Account ID | 32 bytes |
| 33–48 | Device ID | 16 bytes |
| 49–80 | Session ID | 32 bytes; all zero for purposes 5 through 10, 15 and 18 |
| 81–112 | Object ID | 32 bytes |
| 113–114 | Purpose | Big-endian 16-bit identifier |
| 115–122 | Snapshot version | Big-endian 64-bit integer, not zero |

The purpose must match the sealed value:

| Value | Accepted purposes |
| --- | --- |
| `Secret` | 1 (root key), 2 (sending chain key), 3 (receiving chain key), 4 (header key), 5 (attachment key), 11 (skipped message key), 16 (group epoch secret) |
| `SecretMap` | 12 (skipped-key map) |
| `SigningPrivateKey` | 6 (account authorization key), 7 (device signing key) |
| `X25519PrivateKey` | 8 (device DH key), 9 (signed prekey), 10 (one-time prekey), 13 (ratchet DH key), 17 (group TreeKEM key) |
| `MlKemPrivateKey` | 15 (ML-KEM prekey seed) |
| `BlindRsaSecretKey` | 18 (blind RSA issuer key) |
| `StorageKey.seal_bytes` | 14 (local data) |

The runtime checks the version, purpose, session rule, and snapshot. You
choose the opaque ID bytes.

The blob binds the whole context with SHA-256. Unsealing requires the same
123 bytes and key. Errors include:

- `AuthenticationFailed` for a different key or context, or modified blob.
  No plaintext is returned.
- `InvalidLength(123, actual)` for a wrong-length context; `InvalidLength`
  also covers a zero snapshot or a session ID that must be zero but is not.
- `UnsupportedOperation` for an unknown version or purpose, or a purpose
  for another value type.

A blob contains ChaCha20-Poly1305 ciphertext plus 67 bytes of header and tag
(99 bytes for a 32-byte key). Each nonce combines the key's 4-byte prefix and
a 64-bit counter reserved before every seal, never reused even after failure.

`StorageKey.ephemeral()` keeps its key and counter in memory. Its blobs
cannot be opened after process exit; use it for tests and short-lived tools.

`StorageKey.platform()` creates one secure-store record on first use,
`mesh/storage-key/v2`, holding the key, nonce prefix, and counter, and
rewrites it to reserve each counter. Without the [host secure-store callbacks](#host-capabilities),
it returns `Err(InternalFailure)`. In tests use
`Test.install_in_memory_secure_store()`.

`StorageKey.from_secret(material, context)` allows opening blobs wherever
the secret is known, such as when restoring a backup on another device.
The key is `HKDF-SHA-256(material, "mesh/storage-key/derived/v1", context)`.
Only the same secret and context reproduce the key. Each derivation draws a
random nonce prefix and starting counter below 2^63 instead of persisting
the counter. Across two derivations, a seal has about a 2^-95 chance of nonce
collision. The constructor consumes the secret even on error. A secret
under 16 bytes returns `InvalidLength(16, actual)`; a context outside 1 to
256 bytes returns `InvalidLength(256, actual)`.

```mesh
fn seal_for_backup(code :: Bytes, key :: borrow SigningPrivateKey, context :: Bytes) -> Bytes ! CryptoError do
  let backup_key = StorageKey.from_secret(Secret.from_bytes(code)?, Bytes.from_utf8("app/backup-keys/v1"))?
  SigningPrivateKey.seal_for_storage(key, backup_key, context)
end
```

### Message content

`Plaintext<T>` labels content that may leave only through the seals above,
`Plaintext.seal_for_storage`, an `@display` export, or `declassify`.
See [Plaintext](/docs/type-system/#plaintext).

| Function | Returns | Description |
|----------|---------|-------------|
| `Plaintext.from(value)` | `Plaintext<T>` | Label a value the program treats as content |
| `Plaintext.map(content, f)` | `Plaintext<B>` | Apply `f`, which the compiler checks has no exits |
| `Plaintext.map2(a, b, f)` | `Plaintext<C>` | The same for two labeled values |
| `Plaintext.seal_for_storage(content, key, context)` | `Result<Bytes, CryptoError>` | `StorageKey.seal_bytes` of a `Plaintext<Bytes>` |
| `Plaintext.unseal_from_storage(sealed, key, context)` | `Result<Plaintext<Bytes>, CryptoError>` | `StorageKey.unseal_bytes`, labeling what it opens |
| `declassify(content, "reason")` | `T` | A deliberate disclosure, listed with its reason in the plaintext report |

### UUID

```mesh
fn main() do
  let id = Crypto.uuid4()
  println(id)   # e.g. "550e8400-e29b-41d4-a716-446655440000"
end
```

`Crypto.uuid4()` generates a cryptographically random UUID v4 (`8-4-4-4-12`).

## Host Capabilities

`Host` calls the application embedding a Mesh library. The host calls
`mesh_library_register_host_callbacks` after `mesh_library_init` (see
[Library Builds](/docs/library-builds/)). Functions exchange request and
response `Bytes`:

| Function | Returns | Host callback |
|----------|---------|---------------|
| `Host.secure_store_put(request)` | `Result<Bytes, String>` | `secure_store_put` |
| `Host.secure_store_get(request)` | `Result<Bytes, String>` | `secure_store_get` |
| `Host.secure_store_delete(request)` | `Result<Bytes, String>` | `secure_store_delete` |
| `Host.push_get_token(request)` | `Result<Bytes, String>` | `push_get_token` |
| `Host.background_schedule(request)` | `Result<Bytes, String>` | `background_schedule` |
| `Host.network_state(request)` | `Result<Bytes, String>` | `network_state` |
| `Host.monotonic_clock(request)` | `Result<Bytes, String>` | `monotonic_clock` |
| `Host.wall_clock(request)` | `Result<Bytes, String>` | `wall_clock` |
| `Host.log_redacted(request)` | `Result<Bytes, String>` | `log_redacted` |

The runtime copies opaque request and response bytes. The host and Mesh code
agree on their format, except the [secure-store format](/docs/library-builds/#secure-store-format)
required by `StorageKey.platform()`.

Callbacks run synchronously on the calling actor's thread. Requests and
responses have a 1 MiB limit each; the runtime zeroizes the response buffer
after copying it. Failures return `Err` text:

| Error | Meaning |
|-------|---------|
| `host_callback_not_registered` | No callbacks are registered, as in an ordinary executable |
| `host_callback_missing` | Callbacks are registered, but not this one |
| `host_callback_failed:<capability>:<status>` | The callback returned a non-zero status; capabilities are numbered 1 through 9 in table order |
| `host_callback_input_too_large` | The request is larger than 1 MiB |
| `host_callback_output_too_large` | The callback reported a response larger than 1 MiB |

`meshc test` supports test callbacks through
`Test.install_in_memory_secure_store()` and `Test.set_push_token(selector, token)`.
See [Testing](/docs/testing/).

## Encoding

### Base64

`Base64` encodes UTF-8 string bytes and rejects malformed input or invalid
decoded UTF-8. For binary data, use `Bytes.to_base64` and `Bytes.from_base64`.

```mesh
fn main() do
  let encoded = Base64.encode("hello world")
  println(encoded)   # aGVsbG8gd29ybGQ=

  case Base64.decode(encoded) do
    Ok(s) -> println(s)   # hello world
    Err(e) -> println("decode error: #{e}")
  end

  # URL-safe variant (replaces + with - and / with _)
  let url_enc = Base64.encode_url("hello world")
  case Base64.decode_url(url_enc) do
    Ok(s) -> println(s)
    Err(e) -> println(e)
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Base64.encode(s)` | `String` | Encode to standard Base64 (padded) |
| `Base64.decode(s)` | `Result<String, String>` | Decode standard Base64 |
| `Base64.encode_url(s)` | `String` | Encode to URL-safe Base64 |
| `Base64.decode_url(s)` | `Result<String, String>` | Decode URL-safe Base64 |

### Hex

`Hex` encodes UTF-8 string bytes and decodes pairs of hex digits of either case.
Invalid digits or odd lengths return `Err("invalid hex")`; non-text output
returns `Err("invalid utf-8")`. For binary data, use `Bytes.to_hex` and
`Bytes.from_hex`.

```mesh
fn main() do
  let h = Hex.encode("hi")
  println(h)   # 6869

  case Hex.decode(h) do
    Ok(s) -> println(s)   # hi
    Err(e) -> println("decode error: #{e}")
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Hex.encode(s)` | `String` | Encode bytes as lowercase hex |
| `Hex.decode(s)` | `Result<String, String>` | Decode hex string (case-insensitive) |

## DateTime

`DateTime` stores UTC timestamps as 64-bit Unix milliseconds.

### Current Time

```mesh
fn main() do
  let dt = DateTime.utc_now()
  let ms = DateTime.to_unix_ms(dt)
  let iso = DateTime.to_iso8601(dt)
  println(iso)   # e.g. "2024-01-15T10:30:00.000Z"
end
```

### Parsing and Formatting

```mesh
fn main() do
  case DateTime.from_iso8601("2024-01-15T10:30:00Z") do
    Ok(dt) ->
      let formatted = DateTime.to_iso8601(dt)
      println(formatted)   # "2024-01-15T10:30:00.000Z"
    Err(e) -> println("parse error: #{e}")
  end
end
```

### Unix Timestamp Interop

```mesh
fn main() do
  case DateTime.from_unix_ms(1705316200000) do
    Ok(dt) -> println("#{DateTime.to_unix_ms(dt)}")
    Err(error) -> println(error)
  end

  case DateTime.from_unix_secs(1705316200) do
    Ok(dt) -> println("#{DateTime.to_unix_secs(dt)}")
    Err(error) -> println(error)
  end
end
```

### Arithmetic

```mesh
fn main() do
  case DateTime.from_iso8601("2024-01-15T10:30:00Z") do
    Ok(dt) ->
      let next_week = DateTime.add(dt, 7, :day)
      let tomorrow = DateTime.add(dt, 1, :day)
      let later = DateTime.add(dt, 2, :hour)
      let diff = DateTime.diff(next_week, dt, :day)
      println("#{diff}")   # 7.0
    Err(_) -> println("error")
  end
end
```

`DateTime.add` and `DateTime.diff` accept `:ms`, `:second`, `:minute`,
`:hour`, `:day`, and `:week`. Negative `n` subtracts; `diff(dt1, dt2, unit)`
returns a negative `Float` if `dt1` is earlier.

### Comparison

```mesh
fn main() do
  case DateTime.from_iso8601("2024-01-15T10:30:00Z") do
    Ok(dt) ->
      let future = DateTime.add(dt, 1, :day)
      let is_before = DateTime.is_before(dt, future)   # true
      let is_after = DateTime.is_after(future, dt)     # true
      println("#{is_before}")
    Err(_) -> println("error")
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `DateTime.utc_now()` | `DateTime` | Current UTC time |
| `DateTime.from_iso8601(s)` | `Result<DateTime, String>` | Parse ISO 8601 string |
| `DateTime.to_iso8601(dt)` | `String` | Format as ISO 8601 (`"...Z"`) |
| `DateTime.from_unix_ms(n)` | `Result<DateTime, String>` | Validate Unix milliseconds |
| `DateTime.from_unix_secs(n)` | `Result<DateTime, String>` | Validate Unix seconds |
| `DateTime.to_unix_ms(dt)` | `Int` | To Unix milliseconds |
| `DateTime.to_unix_secs(dt)` | `Int` | To Unix seconds |
| `DateTime.add(dt, n, unit)` | `DateTime` | Add duration (`:ms`, `:second`, `:minute`, `:hour`, `:day`, `:week`) |
| `DateTime.diff(dt1, dt2, unit)` | `Float` | Signed difference in given unit |
| `DateTime.is_before(dt1, dt2)` | `Bool` | True if dt1 is before dt2 |
| `DateTime.is_after(dt1, dt2)` | `Bool` | True if dt1 is after dt2 |

## Monotonic Time and Durations

Use `DateTime` for timestamps and `Monotonic` for elapsed time and deadlines.
Wall-clock changes do not affect `Monotonic`.

| Function | Returns | Description |
|----------|---------|-------------|
| `Monotonic.now_nanos()` | `Int` | Nanoseconds since a process-local monotonic origin |
| `Monotonic.elapsed(start, finish)` | `Result<Int, String>` | Checked non-negative difference |
| `Duration.millis(value)` | `Result<Int, String>` | Convert non-negative milliseconds to nanoseconds |
| `Duration.seconds(value)` | `Result<Int, String>` | Convert non-negative seconds to nanoseconds |

Duration conversions reject negative inputs and overflow. APIs such as
`Channel.recv` accept the nanosecond results.

## Deterministic Randomness

`Random` passes generator state explicitly for reproducible results:

| Function | Returns | Description |
|----------|---------|-------------|
| `Random.seed(seed)` | `Int` | Create a deterministic state |
| `Random.next_int(state, min, max)` | `(Int, Int)` | Return `(next_state, value)` over the inclusive range, which may be all of `Int`; panics when `min > max` |
| `Random.next_unit_ppm(state)` | `(Int, Int)` | Return `(next_state, value)` from `0` through `999_999` |

This generator is not suitable for secrets. Use `Crypto.uuid4` for cryptographically random identifiers.

## What's Next?

- [Concurrency](/docs/concurrency/) — actors, jobs, timers, and bounded channels
- [Iterators](/docs/iterators/) — lazy pipelines and collection terminals
- [Testing](/docs/testing/) — write and run tests with `meshc test`
- [Developer Tools](/docs/tooling/) — meshc, meshpkg, formatter, REPL, LSP
- [Web](/docs/web/) — HTTP server, client, and WebSocket
