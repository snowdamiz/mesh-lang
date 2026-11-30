---
title: Library Builds
description: Build a Mesh project as a static or dynamic library, call its exported functions from C, Swift, Kotlin, or TypeScript, and serve its host callbacks.
---

# Library Builds

Build a Mesh project with `meshc build --artifact staticlib` or
`--artifact cdylib` to call Mesh from a host such as a mobile app.
Exports take request bytes and return response bytes or an error message.
Mesh accesses the host through `Host`. For calling C from Mesh,
see [Native Packages](/docs/native-packages/).

## A minimal library

Create a project with an entry module. No `fn main()` is needed.
Save this manifest as `greeter/mesh.toml`:

```toml
[package]
name = "greeter"
version = "0.1.0"
```

`greeter/main.mpl` exports three functions:

```mesh
@export("greeter_greet")
pub fn greet(request :: Bytes) -> Bytes!String do
  let name = Bytes.to_utf8(request)?
  if String.length(name) == 0 do
    Err("name is empty")
  else
    Ok(Bytes.from_utf8("Hello, #{name}!"))
  end
end

@export("greeter_remember")
pub fn remember(request :: Bytes) -> Bytes!String do
  case put_request(Bytes.from_utf8("greeting"), request) do
    Ok(frame) -> Host.secure_store_put(frame)
    Err(_) -> Err("greeting is too long")
  end
end

@export("greeter_recall")
pub fn recall(request :: Bytes) -> Bytes!String do
  Host.secure_store_get(Bytes.from_utf8("greeting"))
end

fn put_request(key :: Bytes, value :: Bytes) -> Bytes!BinaryError do
  let builder = BytesBuilder.new(4 + Bytes.length(key) + Bytes.length(value))?
  BytesBuilder.write_u32_be(builder, Bytes.length(key))?
  BytesBuilder.write_bytes(builder, key)?
  BytesBuilder.write_bytes(builder, value)?
  BytesBuilder.finish(builder)
end
```

Build it from the parent directory:

```bash
meshc build greeter --artifact staticlib
```

It writes the archive and six binding files:

```text
greeter/libgreeter.a
greeter/libgreeter.h
greeter/libgreeter.swift
greeter/libgreeter.kt
greeter/libgreeter.jni.c
greeter/libgreeter.ts
greeter/libgreeter.abi.json
```

Save this C host as `host.c`. It implements the library's two secure-store
callbacks using a single in-memory record, not persistent secure storage:

```c
#include <stdio.h>
#include <string.h>
#include "libgreeter.h"

/* One record, for brevity. */
static uint8_t saved[256];
static uint64_t saved_len = 0;
static int has_value = 0;

/* input: 4-byte big-endian key length, key, value */
static int32_t store_put(void *context, const uint8_t *input, uint64_t input_len,
                         uint8_t *output, uint64_t output_capacity, uint64_t *output_len) {
  (void)context; (void)output; (void)output_capacity; (void)output_len;
  if (input_len < 4) return 1;
  uint64_t key_len = ((uint64_t)input[0] << 24) | ((uint64_t)input[1] << 16) |
                     ((uint64_t)input[2] << 8) | input[3];
  if (key_len > input_len - 4 || input_len - 4 - key_len > sizeof saved) return 1;
  saved_len = input_len - 4 - key_len;
  memcpy(saved, input + 4 + key_len, saved_len);
  has_value = 1;
  return 0;
}

/* input: the key. Status 2 means there is no record. */
static int32_t store_get(void *context, const uint8_t *input, uint64_t input_len,
                         uint8_t *output, uint64_t output_capacity, uint64_t *output_len) {
  (void)context; (void)input; (void)input_len;
  if (!has_value) return 2;
  if (saved_len > output_capacity) return 4;
  memcpy(output, saved, saved_len);
  *output_len = saved_len;
  return 0;
}

static void print_result(const char *label, int32_t status, MeshLibraryBytes *response) {
  printf("%s: status=%d %.*s\n", label, status, (int)response->len,
         response->data ? (const char *)response->data : "");
  mesh_library_free_returned_bytes(response);
}

int main(void) {
  if (mesh_library_init() != MESH_LIBRARY_OK) return 1;

  MeshLibraryHostCallbacksV1 callbacks = {0};
  callbacks.abi_version = MESH_LIBRARY_ABI_VERSION;
  callbacks.struct_size = sizeof callbacks;
  callbacks.secure_store_put = store_put;
  callbacks.secure_store_get = store_get;
  if (mesh_library_register_host_callbacks(&callbacks) != MESH_LIBRARY_OK) return 1;

  MeshLibraryBytes response = {0};
  print_result("greet", greeter_greet((const uint8_t *)"Ada", 3, &response), &response);
  print_result("greet", greeter_greet(NULL, 0, &response), &response);
  print_result("recall", greeter_recall(NULL, 0, &response), &response);
  print_result("remember", greeter_remember((const uint8_t *)"Hi", 2, &response), &response);
  print_result("recall", greeter_recall(NULL, 0, &response), &response);

  mesh_library_shutdown();
  return 0;
}
```

On macOS:

```bash
cc -Igreeter host.c greeter/libgreeter.a \
  -framework Security -framework CoreFoundation -o host
./host
```

```text
greet: status=0 Hello, Ada!
greet: status=9 name is empty
recall: status=9 host_callback_failed:2:2
remember: status=0
recall: status=0 Hi
```

The first `recall` returns status `9` because the empty store's callback
returned status `2` and Mesh propagated the resulting `Err`.

## Build options

| `--artifact` | Output | Default path |
| --- | --- | --- |
| `executable` (default) | Native program | `<dir>/<name>` |
| `staticlib` | Static archive | `<dir>/lib<name>.a` |
| `cdylib` | Dynamic library | `<dir>/lib<name>.dylib` for Apple targets, `<dir>/lib<name>.dll` for Windows, `<dir>/lib<name>.so` otherwise |

`<name>` is the last component of the directory argument, not the package
name in `mesh.toml`. `meshc build . --artifact staticlib` writes
`./liboutput.a` because `.` has no name. Override the path with `--output`:

```bash
meshc build . --artifact cdylib --output dist/libgreeter.dylib
```

[Generated files](#generated-files) use the artifact path with new extensions.
For example, `dist/libgreeter.dylib` also produces `dist/libgreeter.h`.

For a library build:

- The entry module (`main.mpl`, or `[package].entrypoint`) must exist.
  Mesh compiles `fn main()` if present, but never runs it or emits a C `main`.
- Without an export, the build fails with
  ``library artifacts require at least one `@export` function``.
- `--emit-llvm` writes LLVM IR to a `.ll` file beside the artifact, without
  a program entry point.
- `--opt-level` and `--target` work as for executables. See
  [Tooling](/docs/tooling/#build-projects).

Use one Mesh library per application. Each contains its own Mesh runtime,
and Swift and Kotlin bindings use fixed type names. See [Targets](#targets)
for linking requirements.

## Exported functions

`@export("symbol")` makes a function callable from the host under that C
symbol. The only accepted form is:

```text
@export("c_symbol")
pub fn name(request :: Bytes) -> Bytes!String do ... end
```

The function must be `pub` with exactly one annotated `Bytes` parameter,
an annotated `Bytes!String` (`Result<Bytes, String>`) return type, and no
generics, `where` clause, or guard. The symbol must start with an ASCII
letter or `_` and contain only ASCII letters, digits, and `_`. It cannot be
`main`, a C keyword, or start with `mesh_library_`.

An invalid declaration is error E0055:

```text
[E0055] Error: invalid exported function declaration: stable exports require exactly `(Bytes) -> Result<Bytes, String>`
   ╭─[ ./main.mpl:1:1 ]
   │
 1 │ ╭─▶ @export("bad_sig")
   ┆ ┆
 4 │ ├─▶ end
   │ │
   │ ╰───────── this declaration
   │
   │     Help: use `@export("c_symbol") pub fn name(request :: Bytes) -> Bytes!String`
───╯
  = E0055: meshc explain E0055 · skill diagnostics.md#e0055 · https://meshlang.dev/docs/errors/#e0055
error: 1 error (E0055)
```

Exports may appear in any module. Error `E0108` rejects duplicate symbols
and collisions with functions the compiled module defines or declares.
The collision check sees only runtime functions the program uses. Choose a prefix
unique to your library instead of `mesh_`.

For structured data, choose your own encoding, such as JSON text or a
length-prefixed format built with [`BytesBuilder`](/docs/stdlib/#building-binary-values).

### Display exports

Mark exports that pass message content to or from the host with `@display`,
before or after `@export`. They may use `Plaintext<Bytes>` for the request,
the `Ok` value, or both. The C ABI remains unchanged.

```text
@display
@export("app_show_message")
pub fn show_message(request :: Bytes) -> Plaintext<Bytes>!String do ... end
```

Error E0093 rejects plaintext exports without `@display` and `@display`
exports without plaintext. Review all these exports with
`meshc plaintext-report`. See [Plaintext](/docs/type-system/#plaintext).

## Generated files

| File | Contents |
| --- | --- |
| `<out>.h` | C declarations for the ABI and every export |
| `<out>.swift` | `MeshLibrary` enum and `MeshLibraryFailure` error for Swift |
| `<out>.kt` | `mesh.MeshLibrary` object with JNI `external` functions |
| `<out>.jni.c` | JNI glue that implements the Kotlin functions in C |
| `<out>.ts` | One `Promise`-returning function per export for an Expo native module |
| `<out>.abi.json` | Machine-readable description of the library |

The manifest for the example above:

```json
{
  "abiVersion": 1,
  "artifact": "libgreeter.a",
  "exports": [
    {
      "meshFunction": "greet",
      "request": "bytes",
      "response": "result<bytes,string>",
      "symbol": "greeter_greet"
    }
  ],
  "ownership": {
    "request": "borrowed-for-call",
    "response": "caller-owned; release with mesh_library_free_returned_bytes"
  },
  "target": "aarch64-apple-darwin"
}
```

The full manifest lists every export. The excerpt shows one. `target` is the `--target` triple or,
by default, the host triple.

## The C ABI

An excerpt from `libgreeter.h`, which defines ABI version 1:

```c
#define MESH_LIBRARY_ABI_VERSION 1

typedef struct MeshLibraryBytes {
  uint8_t *data;
  uint64_t len;
} MeshLibraryBytes;

int32_t mesh_library_init(void);
int32_t mesh_library_shutdown(void);
int32_t mesh_library_register_host_callbacks(const MeshLibraryHostCallbacksV1 *callbacks);
void mesh_library_free_returned_bytes(MeshLibraryBytes *bytes);
int32_t greeter_greet(const uint8_t *request, uint64_t request_len, MeshLibraryBytes *response);
```

### Lifecycle

Call the functions in this order:

1. `mesh_library_init()` starts the runtime and returns `0`. Actors run on
   the scheduler, which starts one worker thread by default. Repeated calls
   while running do nothing and return `0`.
2. `mesh_library_register_host_callbacks()`, if the library uses `Host` or
   `StorageKey.platform()`. See [Host callbacks](#host-callbacks).
3. Call exported functions.
4. `mesh_library_shutdown()` waits for an active call and running actors,
   stops actors waiting in `receive` and the scheduler, removes callbacks,
   and returns `0`. If the runtime is not running, it does nothing and
   returns `0`, including before initialization.

The runtime cannot restart in the same process. After shutdown,
`mesh_library_init` and every export return `2`.

### Calling an exported function

```c
int32_t symbol(const uint8_t *request, uint64_t request_len, MeshLibraryBytes *response);
```

- The runtime borrows `request` for the call and copies it before the Mesh
  function runs. It may be `NULL` only if `request_len` is `0`.
- `response` must not be `NULL`. Initialize it to `{0}`. The runtime sets
  `*response` to `{NULL, 0}` as soon as it accepts the arguments, but leaves it
  untouched on status `1`.
- The function runs on the calling thread in a new Mesh process. Its values
  are released when the call returns.
- `Ok(bytes)` returns `0` and a copy of the bytes. `Err(message)` returns `9`
  and the message's UTF-8 bytes. An empty result is `{NULL, 0}`.
- Requests and results, including errors, have a 1 MiB (1,048,576-byte)
  limit. Larger values return `6` with an empty response.
- A panic returns `4` with an empty response and prints the message to standard
  error. The runtime stays usable.

The caller owns the response. Release it, even on failure, with
`mesh_library_free_returned_bytes`, not `free`. It frees the data, resets the struct to
`{NULL, 0}`, and accepts `NULL` or an already released struct.

Keep state across calls in storage or an actor spawned by an export.
A registered [service](/docs/concurrency/#services-genserver) retains state
until shutdown:

```mesh
service Counter do
  fn init(start_val :: Int) -> Int do
    start_val
  end

  call Increment(amount :: Int) :: Int do |count|
    (count + amount, count + amount)
  end
end

@export("counter_start")
pub fn start(request :: Bytes) -> Bytes!String do
  let pid = Counter.start(0)
  if Process.register("counter", pid) == 0 do
    Ok(Bytes.empty())
  else
    Err("already started")
  end
end

@export("counter_bump")
pub fn bump(request :: Bytes) -> Bytes!String do
  let pid = Process.whereis("counter")
  let count = Counter.increment(pid, 1)
  Ok(Bytes.from_utf8("#{count}"))
end
```

Calling `counter_start` once and `counter_bump` three times returns `1`, `2`,
and `3`. A second `counter_start` returns status `9` with `already started`.

### Status codes

| Code | Name | Meaning |
| --- | --- | --- |
| `0` | `MESH_LIBRARY_OK` | Success |
| `1` | `MESH_LIBRARY_ERR_INVALID_ARGUMENT` | A `NULL` response pointer, a `NULL` request with a non-zero length, or a `NULL` callback table |
| `2` | `MESH_LIBRARY_ERR_NOT_INITIALIZED` | The runtime is not running: before `mesh_library_init`, or after `mesh_library_shutdown` |
| `3` | `MESH_LIBRARY_ERR_BUSY` | Another exported call is in progress in this process |
| `4` | `MESH_LIBRARY_ERR_PANIC` | The Mesh function panicked |
| `5` | `MESH_LIBRARY_ERR_HOST_CALLBACK` | Reserved in ABI 1; no function returns it yet |
| `6` | `MESH_LIBRARY_ERR_OUTPUT_TOO_LARGE` | The request or result is larger than 1 MiB, or the response could not be allocated |
| `7` | `MESH_LIBRARY_ERR_ABI` | The callback table's `abi_version` is not `1` or its `struct_size` is wrong |
| `8` | `MESH_LIBRARY_ERR_CALLBACK_MISSING` | Reserved for the host side; the runtime uses it internally when a capability has no callback, and Mesh code sees that as `Err("host_callback_missing")` |
| `9` | `MESH_LIBRARY_ERR_APPLICATION` | The Mesh function returned `Err`; the response holds its message |

A failed or missing callback produces a Mesh `Err`. The host sees status
`9` only if the export returns that error, never `5` or `8`.

### Threads

- Serialize exports in the host, for example with one queue. A concurrent call
  from any thread returns `3` immediately, including an export invoked by a
  host callback during an active call.
- Never call `mesh_library_shutdown` from a host callback. It waits for the
  outer call and never returns.
- `mesh_library_init`, `mesh_library_register_host_callbacks`, and
  `mesh_library_shutdown` may be called from any thread.

## Host callbacks

Each `Host` function takes request `Bytes`, returns `Result<Bytes, String>`,
and invokes one callback:

| Number | Mesh function | Callback field |
| --- | --- | --- |
| 1 | `Host.secure_store_put(request)` | `secure_store_put` |
| 2 | `Host.secure_store_get(request)` | `secure_store_get` |
| 3 | `Host.secure_store_delete(request)` | `secure_store_delete` |
| 4 | `Host.push_get_token(request)` | `push_get_token` |
| 5 | `Host.background_schedule(request)` | `background_schedule` |
| 6 | `Host.network_state(request)` | `network_state` |
| 7 | `Host.monotonic_clock(request)` | `monotonic_clock` |
| 8 | `Host.wall_clock(request)` | `wall_clock` |
| 9 | `Host.log_redacted(request)` | `log_redacted` |

### The callback table

```c
typedef int32_t (*MeshLibraryHostCallback)(void *context, const uint8_t *input, uint64_t input_len, uint8_t *output, uint64_t output_capacity, uint64_t *output_len);

typedef struct MeshLibraryHostCallbacksV1 {
  uint32_t abi_version;
  uint32_t struct_size;
  void *context;
  MeshLibraryHostCallback secure_store_put;
  MeshLibraryHostCallback secure_store_get;
  MeshLibraryHostCallback secure_store_delete;
  MeshLibraryHostCallback push_get_token;
  MeshLibraryHostCallback background_schedule;
  MeshLibraryHostCallback network_state;
  MeshLibraryHostCallback monotonic_clock;
  MeshLibraryHostCallback wall_clock;
  MeshLibraryHostCallback log_redacted;
} MeshLibraryHostCallbacksV1;
```

Set `abi_version` to `MESH_LIBRARY_ABI_VERSION` and `struct_size` to
`sizeof(MeshLibraryHostCallbacksV1)`. Each callback receives `context`
unchanged. Leave unavailable callbacks `NULL`.

`mesh_library_register_host_callbacks` returns `1` for a `NULL` table, `7`
for a wrong version or size, and `2` if the runtime is not running. On
success it returns `0` and copies the table, replacing any previous
registration. Release the table if needed, but keep `context` and functions
valid until the table is replaced or `mesh_library_shutdown` returns.

### Writing a callback

- `input` holds `input_len` bytes borrowed for the call.
- Write at most `output_capacity` bytes to `output` and record the length
  in `*output_len`, initially `0`. Capacity is 1 MiB for `Host` calls
  and can be as small as zero for the runtime's secure-store calls.
- Return `0` for success. On other statuses the runtime ignores `output`.
- Return normally. Never throw, unwind, or `longjmp`.

Make callbacks thread-safe. They run on the calling export's host thread or
an actor's runtime worker thread, and can overlap or run between exports.

### What Mesh code receives

| Result | When |
| --- | --- |
| `Ok(bytes)` | The callback returned `0`; `bytes` are the first `*output_len` bytes of `output` |
| `Err("host_callback_not_registered")` | No table is registered |
| `Err("host_callback_missing")` | A table is registered, but this field is `NULL` |
| `Err("host_callback_failed:<number>:<status>")` | The callback returned a non-zero status, such as `host_callback_failed:2:2` |
| `Err("host_callback_input_too_large")` | The request is larger than 1 MiB |
| `Err("host_callback_output_too_large")` | `*output_len` is larger than `output_capacity` |

The runtime copies raw request and response bytes, then zeroizes the output
buffer. Mesh code and the host must agree on the encoding.

### Secure-store format

[`StorageKey.platform()`](/docs/stdlib/#sealing-secrets-for-storage) uses
these callback formats:

| Callback | Input | Output |
| --- | --- | --- |
| `secure_store_put` | 4-byte big-endian key length, the key, then the value | None |
| `secure_store_get` | The key | The value, or status `2` when the key has no value |
| `secure_store_delete` | The key | None |

`StorageKey.platform()` stores its record under `mesh/storage-key/v2`.
It migrates `mesh/storage-key/v1` and `mesh/storage-counter/v1` into that record,
then deletes them. It treats status `2` from `get` or `delete` as "not found" and other failures as
`Err(InternalFailure)`. Use this format for direct `Host.secure_store_*`
calls too, so they share one store.

The test-only [secure-store](/docs/testing/#in-memory-secure-store) and
[push-token](/docs/testing/#push-token-fixture) fixtures use production
callback formats. Library builds exclude them. See
[Host capabilities](/docs/stdlib/#host-capabilities).

## Swift

Add `lib<name>.h` to the target's bridging header, add `lib<name>.swift` to the
target, and link the library. Link a static archive with the `Security` and
`CoreFoundation` frameworks.

```swift
import Foundation

try MeshLibrary.initialize()
defer { MeshLibrary.shutdown() }

let reply = try MeshLibrary.greet(Data("Ada".utf8))
print(String(decoding: reply, as: UTF8.self))

do {
  _ = try MeshLibrary.greet(Data())
} catch let failure as MeshLibraryFailure {
  print(failure.status, String(decoding: failure.payload, as: UTF8.self))
  print(failure.localizedDescription)
}
```

```text
Hello, Ada!
9 name is empty
Mesh library call failed (status=9): name is empty
```

Each export has a static method named after the Mesh function that takes
and returns `Data`. Methods release responses and throw `MeshLibraryFailure`
on any non-zero status. Its `payload` holds the response bytes (the error
message for status `9`), and its description includes non-empty UTF-8 payloads.
`initialize()` throws on failure, while `shutdown()` ignores the status.

Use non-capturing closures for C function pointers:

```swift
var callbacks = MeshLibraryHostCallbacksV1()
callbacks.abi_version = UInt32(MESH_LIBRARY_ABI_VERSION)
callbacks.struct_size = UInt32(MemoryLayout<MeshLibraryHostCallbacksV1>.size)
callbacks.secure_store_get = { _, input, inputLen, output, capacity, outputLen in
  let value = Array("stored greeting".utf8)
  guard UInt64(value.count) <= capacity, let output, let outputLen else { return 4 }
  output.update(from: value, count: value.count)
  outputLen.pointee = UInt64(value.count)
  return 0
}
precondition(mesh_library_register_host_callbacks(&callbacks) == MESH_LIBRARY_OK)
```

## Kotlin and JNI

`lib<name>.kt` declares `object MeshLibrary` in package `mesh`:

```kotlin
package mesh

object MeshLibrary {
    init {
        System.loadLibrary("greeter")
        val status = initializeNative()
        check(status == 0) { "Mesh library initialization failed (status=$status)" }
    }

    @JvmStatic fun ensureInitialized() = Unit
    @JvmStatic private external fun initializeNative(): Int
    @JvmStatic external fun shutdownNative(): Int
    @JvmStatic external fun greet(request: ByteArray): ByteArray
    @JvmStatic external fun remember(request: ByteArray): ByteArray
    @JvmStatic external fun recall(request: ByteArray): ByteArray
}
```

First use loads the library and calls `mesh_library_init`. Call
`ensureInitialized()` to do this early. Exports return response bytes or
throw `IllegalStateException` with
`Mesh library call failed (status=<n>): <payload>`.

```kotlin
val reply = MeshLibrary.greet("Ada".toByteArray())
```

`System.loadLibrary` takes the file name without `lib` or its extension.
`meshc` does not compile `lib<name>.jni.c`. Compile it with the target's NDK
compiler and link the static archive into the app's `lib<name>.so`. The JNI
functions call the exports and release responses. Register host callbacks from native code after
`mesh_library_init`. The generated Kotlin object does not register them.

## TypeScript

`lib<name>.ts` exports one function per export:

```ts
export const greet = (request: Uint8Array): Promise<Uint8Array> => native.invoke('greeter_greet', request);
```

`native` is `requireNativeModule('MeshMessenger')` from `expo-modules-core`.
Provide that Expo native module yourself. Its
`invoke(symbol: string, request: Uint8Array): Promise<Uint8Array>` calls
the named export, for example through the Swift or Kotlin bindings.

## Targets

`meshc` links the library with the target's own tools:

| Target | `staticlib` | `cdylib` |
| --- | --- | --- |
| macOS (`*-apple-darwin`) | `xcrun libtool -static` | `cc`, or `xcrun --sdk macosx clang -target <triple>` with `--target`; adds `Security` and `CoreFoundation` |
| iOS (`*-apple-ios`, `*-apple-ios-sim`) | `xcrun libtool -static` | `xcrun --sdk iphoneos clang -target <triple>`, or `--sdk iphonesimulator` for a triple ending in `-sim`; adds `Security` and `CoreFoundation` |
| Android (`*-linux-android`) | NDK `llvm-ar` | NDK `<triple>26-clang` |
| Linux and other Unix-like targets | `ar` | `cc -shared` (`cc -target <triple>` with `--target`) |
| Windows MSVC (`*-windows-msvc`) | Not supported | `clang.exe` from `LLVM_SYS_211_PREFIX\bin`, or `clang` on `PATH` |

A library contains the compiled project, Mesh runtime, and dependent
[native-package archives](/docs/native-packages/). Dynamic libraries include
the whole runtime. When linking a static library, include the runtime's system
libraries. On macOS and iOS use `Security` and `CoreFoundation`. On other
Unix-like targets, Mesh executables link the runtime with only `-lm`.

Android builds locate the NDK through `ANDROID_NDK_HOME` or `ANDROID_NDK_ROOT`
and find tools in `toolchains/llvm/prebuilt/*/bin`. The triple must match an
NDK compiler for API level 26, such as `aarch64-linux-android26-clang`.

On Windows MSVC, `--artifact staticlib` fails with `static library artifacts
are not yet supported for Windows MSVC`. A `cdylib` build writes
`lib<name>.dll` with every `@export` symbol and the four `mesh_library_*`
functions. Link the host against the accompanying `lib<name>.lib` import library.

A dynamic library records its file name, as the install name
`@rpath/libgreeter.dylib` on macOS or `soname` `libgreeter.so` on Linux.
Give the host an rpath to the library's directory, for example on macOS:

```bash
cc -Igreeter host.c -Lgreeter -lgreeter -Wl,-rpath,@executable_path/greeter -o host
```

Cross-target builds also need a target-specific Mesh runtime. See
[Tooling](/docs/tooling/#build-projects) for runtime search paths.

See `compiler/meshc/tests/e2e_library.rs` for repository examples that build
static and dynamic libraries, run C hosts and a Swift host on macOS, and check
that test fixtures are absent. The cross-platform compatibility workflow runs
the Windows DLL and C host test.

## See also

- [Native Packages](/docs/native-packages/) for calling C from Mesh.
- [Standard Library](/docs/stdlib/) for `Bytes`, `BytesBuilder`, `StorageKey`,
  and `Host`.
- [Tooling](/docs/tooling/) for `meshc build` options and cross-target builds.
- [Testing](/docs/testing/) for the in-memory secure store and push-token
  fixtures.
