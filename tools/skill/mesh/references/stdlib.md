# Find standard-library APIs

Call compiler-recognized modules directly, for example `Bytes.length(data)`.
Check the exact function signature and error behavior in the linked guide.
For the complete module inventory and official package index, use the
[language reference](https://meshlang.dev/docs/reference/#standard-library-module-index).

| Task | Modules and types | Reference |
| --- | --- | --- |
| Handle errors and absence | `Option`, `Result` | [error handling](error-handling.md), `meshc guide error-handling` |
| Work with text, regex, and JSON | `String`, `Regex`, `Json` (`JSON.encode` accepts only `Json`; use `Json.encode` for structs, maps, and lists) | [strings](strings.md), [text and regex](https://meshlang.dev/docs/stdlib/#strings), [JSON](https://meshlang.dev/docs/web/#json) |
| Transform collections | `List`, `Map`, `Set`, `Tuple`, `Range`, `Queue`, `Iter` | [collections](collections.md), [iterators](https://meshlang.dev/docs/iterators/) |
| Work with binary data and integers | `Bytes`, `BytesBuilder`, `Base64`, `Hex`, `U64`, `U128`, `I128`, `Checked`, `Math`, `Int`, `Float` | [bytes](https://meshlang.dev/docs/stdlib/#bytes), [wide integers](https://meshlang.dev/docs/stdlib/#wide-integers), [encoding](https://meshlang.dev/docs/stdlib/#encoding) |
| Read input, files, environment, or time | `IO`, `Env`, `File`, `DateTime`, `Monotonic`, `Duration`, `Random` | [system APIs](https://meshlang.dev/docs/stdlib/#input-environment-and-files), [time](https://meshlang.dev/docs/stdlib/#datetime), [deterministic randomness](https://meshlang.dev/docs/stdlib/#deterministic-randomness) |
| Work with protected data and keys | `Crypto`, `Secret`, `SecretMap`, `StorageKey`, `AeadKey`, `X25519PrivateKey`, `SigningPrivateKey`, `MlKemPrivateKey`, `BlindRsaSecretKey`, `BlindRsaBlindingState`, `Plaintext`, `declassify` | [cryptography](https://meshlang.dev/docs/stdlib/#crypto), [resources and plaintext](https://meshlang.dev/docs/type-system/#plaintext) |
| Access host capabilities from a library | `Host` | [host capabilities](https://meshlang.dev/docs/stdlib/#host-capabilities), [library builds](https://meshlang.dev/docs/library-builds/) |
| Schedule local work and communicate | `Job`, `Timer`, `Channel`, `Process`, `Test` | [actors](actors.md), [testing](testing.md), [concurrency](https://meshlang.dev/docs/concurrency/) |
| Handle network traffic | `HTTP`, `Request`, `Ws`, `Http`, `WsClient` | [http](http.md), [web and networking](https://meshlang.dev/docs/web/) |
| Query, migrate, and queue durable jobs | `Sqlite`, `Pg`, `Pool`, `Orm`, `Expr`, `Query`, `Repo`, `Changeset`, `Migration`, `Jobs` | [database](database.md), [databases](https://meshlang.dev/docs/databases/) |
| Distribute actors and inspect a cluster | `Node`, `Global`, `Continuity`, `Cluster` | [clustering](clustering.md), [distributed actors](https://meshlang.dev/docs/distributed/) |

## Binary, encoding, and crypto traps

- Use `Bytes` for binary data and `String` for text. `Base64` and `Hex` convert
  between `String` values, whereas `Bytes.to_base64`, `Bytes.to_base58`, and
  `Bytes.to_hex` encode `Bytes -> String`, and `Bytes.from_base64`,
  `Bytes.from_base58`, and `Bytes.from_hex` decode `String -> Result<Bytes, String>`.
- `Bytes` returns `Result<..., String>` for `get`, `slice`, `concat`, `to_utf8`,
  `from_base64`/`from_base58`/`from_hex`, and `read_uint_le`/`write_uint_le`, and
  `Result<..., BytesError>` for `from_list`, `repeat`, and fixed-width
  `read_u16/u32/u64_*` and `write_u16/u32/u64_be`.
- `BytesBuilder` is an affine resource type. Its `write_*` methods borrow it,
  `finish` consumes it, and its calls return `Result<..., BinaryError>`.
- `Crypto.hmac_sha256(borrow SecretBytes, Bytes)` returns `Result<SecretBytes, CryptoError>`,
  `Crypto.hmac_sha256_tag(borrow SecretBytes, Bytes)` returns `Result<Bytes, CryptoError>`,
  and legacy `Crypto.hmac_sha512(String, String)` returns `String`. Load hex
  secrets from the environment with `Env.get_secret_hex(name) -> Result<SecretBytes, CryptoError>`.
- Use the documented checked integer APIs when overflow needs to return an error.

Use the type system's resource and plaintext rules when passing `BytesBuilder`,
secrets, keys, or plaintext between functions, actors, and host code. Read the
operation's ownership signature before reusing a value. Explicit declassification
uses `declassify(value, "literal reason") -> T`, where the reason must be a
string literal. Follow the [resource rules](https://meshlang.dev/docs/type-system/#resource-types)
and [plaintext rules](https://meshlang.dev/docs/type-system/#plaintext).
