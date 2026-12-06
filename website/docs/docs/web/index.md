---
title: Web
description: HTTP servers and clients, JSON, WebSocket servers and clients, routing, middleware, TLS, limits, and graceful shutdown in Mesh
---

# Web

Mesh includes HTTP and WebSocket servers and scheduler-aware clients without external packages. Use uppercase `HTTP` for the server and `Http` for the client. For adaptive routing and admission control, see [Autonomous Clusters](/docs/autonomous-clusters/).

## HTTP Server

Register a route and start the server:

```mesh
fn handler(request) do
  HTTP.response(200, "Hello from Mesh!")
end

fn main() do
  let r = HTTP.router()
  let r = HTTP.route(r, "/", handler)
  HTTP.serve(r, 8080)
end
```

Each matching handler receives a `Request` and returns a `Response`.

### Listener Address

`HTTP.serve(router, port)` retains the wildcard listener (`[::]`, with the OS's dual-stack behavior). To listen on a particular local IP, use `HTTP.serve_on(router, address, port)`. For example, a local-only health endpoint can use:

```mesh
fn health(request) do
  HTTP.response(200, "ok")
end

fn main() do
  Process.install_shutdown_signals()
  HTTP.router()
    |> HTTP.on_get("/healthz", health)
    |> HTTP.serve_on("127.0.0.1", 8080)
end
```

The address is a numeric IPv4 or IPv6 literal (for example `"127.0.0.1"` or `"::1"`), without brackets, a scope ID, a hostname, surrounding whitespace, or an embedded port. The separate integer port must be in `0..=65535`; zero asks the OS for an ephemeral port. An unspecified address (`"0.0.0.0"` or `"::"`) is still a wildcard, not a loopback address. Mesh does not resolve hostnames or fall back to a wildcard when the explicit address cannot be bound.

Like `HTTP.serve`, the explicit form blocks until shutdown and returns unit. Invalid address or port arguments, and bind errors, are reported to standard error and return without serving.

### Creating Responses

`HTTP.response(status, body)` defaults to `application/json; charset=utf-8`, even for plain text. Add headers or override `Content-Type` with `HTTP.response_with_headers`:

```mesh
fn handler(request) do
  let headers = Map.new()
    |> Map.put("Cache-Control", "no-store")
    |> Map.put("Content-Type", "application/json; charset=utf-8")
  HTTP.response_with_headers(200, json { status: "ok" }, headers)
end
```

For binary payloads, use `Request.body_bytes(request)` and `HTTP.response_bytes(status, bytes)`. Binary responses default to `application/octet-stream`. Use `HTTP.response_bytes_with_headers(status, bytes, headers)` to add headers.

## Routing

### Basic Routes

`HTTP.route` matches any HTTP method. The router checks exact paths first, then parameterized paths, then wildcards. Within a category, the first registered match wins:

```mesh
fn home_handler(request) do
  HTTP.response(200, "home")
end

fn health_handler(request) do
  HTTP.response(200, json { status: "ok" })
end

fn main() do
  let r = HTTP.router()
  let r = HTTP.route(r, "/", home_handler)
  let r = HTTP.route(r, "/health", health_handler)
  HTTP.serve(r, 8080)
end
```

### Method-Specific Routes

Match specific methods with `HTTP.on_get`, `HTTP.on_post`, `HTTP.on_put`, or `HTTP.on_delete`:

```mesh
fn me_handler(request) do
  HTTP.response(200, "me")
end

fn user_handler(request) do
  let param = Request.param(request, "id")
  case param do
    Some(id) -> HTTP.response(200, id)
    None -> HTTP.response(400, "no-id")
  end
end

fn post_handler(request) do
  HTTP.response(200, "posted")
end

fn fallback_handler(request) do
  HTTP.response(200, "fallback")
end

fn main() do
  let r = HTTP.router()
  let r = HTTP.on_get(r, "/users/me", me_handler)
  let r = HTTP.on_get(r, "/users/:id", user_handler)
  let r = HTTP.on_post(r, "/data", post_handler)
  let r = HTTP.route(r, "/*", fallback_handler)
  HTTP.serve(r, 8080)
end
```

Here `/users/me` takes precedence over `/users/:id`, and `/*` matches paths with no other match.

### Path Parameters

Use `:param` to capture a path segment. As in the [method-specific routing example](#method-specific-routes), `Request.param(request, name)` returns `Some(value)` or `None`.

### Clustered Routes

Use `HTTP.clustered` to let Mesh route a request to a node and retain its record for replay:

```mesh
pub fn handle_get_account(request :: Request) -> Response do
  case Request.param(request, "id") do
    Some(id) -> HTTP.response(200, json { id: id })
    None -> HTTP.response(400, json { error: "missing id" })
  end
end

pub fn handle_create_account(request :: Request) -> Response do
  HTTP.response(201, Request.body(request))
end

fn main() do
  let router = HTTP.router()
    |> HTTP.on_get("/accounts/:id", HTTP.clustered(1, handle_get_account))
    |> HTTP.on_post("/accounts", HTTP.clustered(2, handle_create_account))
  HTTP.serve(router, 8080)
end
```

Use `HTTP.clustered(handler)` or `HTTP.clustered(N, handler)` only as the handler argument of `HTTP.route` or `HTTP.on_*`. Name a public function directly or qualify it with its module. `N` is a positive integer literal counting all copies of the request record, including the executing node. It defaults to `[cluster].default_replicas` (2 if unset). One handler cannot have two replica counts.

Clustered responses include `X-Mesh-Continuity-Request-Key`, `X-Mesh-Ingress-Node`, `X-Mesh-Execution-Node`, and `X-Mesh-Routed-Remotely`. Repeat a completed request with the same `Idempotency-Key` to replay the retained response with `Idempotency-Replayed: true`. Reusing a key for a different request is rejected. See [request identity and safe replay](/docs/autonomous-clusters/#request-identity-and-safe-replay) for key scope.

If Mesh cannot place a request, it returns `503` with a JSON `error` field. Without peers, routes requiring more than one replica return `{"error":"replica_required_unavailable"}`. See [handler and replica semantics](/docs/autonomous-clusters/#handler-and-replica-semantics).

### Request Accessors

| Function | Returns | Description |
|----------|---------|-------------|
| `Request.method(request)` | `String` | HTTP method (GET, POST, etc.) |
| `Request.path(request)` | `String` | Request path |
| `Request.body(request)` | `String` | Request body |
| `Request.body_bytes(request)` | `Bytes` | Byte-exact request body |
| `Request.header(request, name)` | `Option<String>` | Header value by name, whatever its case (`x-agent` finds `X-Agent`) |
| `Request.query(request, name)` | `Option<String>` | Query parameter by name |
| `Request.param(request, name)` | `Option<String>` | Path parameter by name |
| `HTTP.request_id(request)` | `String` | Runtime-generated request correlation ID |
| `HTTP.idempotency_key(request)` | `Option<String>` | Validated idempotency key, when supplied |

The server limits the request line and full header section to 8 KiB each, header count to 100, and body to 1 MiB. Send a bounded `Content-Length`. The server rejects `Transfer-Encoding`.

`HTTP.idempotency_key` reads the case-insensitive `Idempotency-Key` header. Keys must contain 1–255 visible ASCII bytes with no surrounding whitespace. Invalid keys return `400` before the handler runs.

### Graceful Shutdown

Call `Process.install_shutdown_signals()` before serving. On `SIGINT`, `SIGTERM`, or a call to `Process.request_shutdown()`, `HTTP.serve`, `HTTP.serve_on`, `HTTP.serve_tls`, and `HTTP.serve_tls_on` stop accepting connections and drain existing ones.

## Middleware

Register middleware for logging, authentication, or CORS with `HTTP.use`:

```mesh
fn logger(request :: Request, next) -> Response do
  next(request)
end

fn auth_check(request :: Request, next) do
  let path = Request.path(request)
  let is_secret = String.starts_with(path, "/secret")
  if is_secret do
    HTTP.response(401, "Unauthorized")
  else
    next(request)
  end
end

fn handler(request :: Request) do
  HTTP.response(200, "hello-world")
end

fn secret_handler(request :: Request) do
  HTTP.response(200, "secret-data")
end

fn main() do
  let r = HTTP.router()
  let r = HTTP.use(r, logger)
  let r = HTTP.use(r, auth_check)
  let r = HTTP.route(r, "/hello", handler)
  let r = HTTP.route(r, "/secret", secret_handler)
  HTTP.serve(r, 8080)
end
```

### Middleware Signature

Middleware receives a `Request` and a continuation function, `next`. Call `next(request)` to continue to the next middleware or handler. Return a `Response` without calling `next` to stop the chain. Middleware runs in registration order (here, `logger` then `auth_check`).

## JSON

### JSON Object Literals

Pass a `json { }` object directly to `HTTP.response` as its JSON text:

```mesh
fn api_handler(request) do
  HTTP.response(200, json { status: "ok", count: 42 })
end

fn error_handler(request) do
  HTTP.response(400, json { error: "bad request" })
end
```

See [JSON Literals](/docs/language-basics/#json-literals) for the type mapping, nested objects without double-encoding, and key restrictions.

### Json Module

`Json.parse` returns a structured `Json` value. Checked accessors return `Err` for missing fields, invalid indices, or wrong types. Chain their results with `?`:

```mesh
fn first_user_name(body :: String) -> String!String do
  let root = Json.parse(body)?
  let users = Json.object_get(root, "users")?
  let user = Json.array_get(users, 0)?
  let name = Json.object_get(user, "name")?
  Json.as_string(name)
end

fn main() do
  case first_user_name("{\"users\":[{\"name\":\"Ada\"}],\"cursor\":null}") do
    Ok(name) -> println(name)
    Err(error) -> println(error)
  end
end
```

`JSON` aliases `Json`. `Json.encode` accepts `Int`, `Float`, `Bool`, `String`, tuples (arrays), `Option` (`None` is `null`), `List` and `Map<String, V>` of supported values, and types with `deriving(Json)`.

Non-finite `Float` values (NaN and positive or negative infinity) encode as `null`.

Encoding preserves key order: literal order, struct declaration order, map insertion order, or parsed text order. Duplicate parsed keys keep their first position and last value.

| Function | Returns | Description |
|----------|---------|-------------|
| `Json.parse(text)` | `Result<Json, String>` | Parse one JSON value |
| `Json.encode(value)` | `String` | Encode a `Json` value or a value with JSON support |
| `Json.encode_string(value)` | `String` | Encode a JSON string scalar |
| `Json.encode_int(value)` | `String` | Encode an integer scalar |
| `Json.encode_bool(value)` | `String` | Encode a boolean scalar |
| `Json.encode_map(value)` | `String` | Encode a map |
| `Json.encode_list(value)` | `String` | Encode a list |
| `Json.object_get(value, key)` | `Result<Json, String>` | Read an object member |
| `Json.array_get(value, index)` | `Result<Json, String>` | Read a checked zero-based array element |
| `Json.array_length(value)` | `Result<Int, String>` | Read an array's length |
| `Json.is_null(value)` | `Bool` | Test for JSON `null` |
| `Json.as_string(value)` | `Result<String, String>` | Require a JSON string |
| `Json.as_int(value)` | `Result<Int, String>` | Require an integral JSON number in `Int` range |
| `Json.as_float(value)` | `Result<Float, String>` | Require a JSON number |
| `Json.as_bool(value)` | `Result<Bool, String>` | Require a JSON boolean |

Legacy `Json.get(json_text, key)`, `Json.get_nested(json_text, first, second)`, and `Json.is_string(json_text, key)` operate on JSON text and provide lossy scalar access. Prefer checked accessors on `Json.parse` results.

### Struct Serialization with deriving(Json)

Structs that derive `Json` get automatic `to_json` and `from_json` methods:

```mesh
struct User do
  name :: String
  age :: Int
  active :: Bool
end deriving(Json)

fn main() do
  # Encode to JSON string
  let user = User { name: "Alice", age: 30, active: true }
  let json_str = Json.encode(user)
  println(json_str)

  # Decode from JSON string
  let result = User.from_json("{\"name\":\"Bob\",\"age\":25,\"active\":false}")
  case result do
    Ok(u) -> println("${u.name}")
    Err(e) -> println("Error: ${e}")
  end
end
```

Use the encoded string as an HTTP response body, or return a [JSON object literal](#json-object-literals) directly.

## WebSocket

Start a WebSocket server with three lifecycle callbacks:

```mesh
fn on_connect(conn, path, headers) do
  println("connected on #{path}")
  Ws.send(conn, "Welcome!")
  1
end

fn on_message(conn, msg) do
  Ws.send(conn, msg)
end

fn on_close(conn, code, reason) do
  println("client disconnected: #{code} #{reason}")
end

fn main() do
  Ws.serve(on_connect, on_message, on_close, 9001)
end
```

### Lifecycle Callbacks

| Callback | Arguments | Purpose |
|----------|-----------|---------|
| `on_connect` | `(conn, path, headers)` | Called after the upgrade with the request path and `Map<String, String>` headers; return nonzero to accept or `0` to reject with close code 1008 |
| `on_message` | `(conn, msg)` | Called for each message from the client. Its return value is discarded. |
| `on_close` | `(conn, code, reason)` | Called with the close code and reason. Cleanup is automatic, and the return value is discarded. |

Each connection is an isolated actor, so handler crashes affect only that connection. `Ws.serve` returns after binding the port and accepts connections in a background thread. Keep the process alive with an HTTP server or other work.

### Sending Messages

Use `Ws.send` to send a text message to a specific connection:

```mesh
fn on_message(conn, msg) do
  let status = Ws.send(conn, "Echo: " <> msg)
  if status != 0 do
    println("send failed")
  end
end
```

### Rooms and Broadcasting

Join named rooms to broadcast to their members:

```mesh
fn on_connect(conn, path, headers) do
  Ws.join(conn, "lobby")
  Ws.send(conn, "Welcome to the lobby!")
  1
end

fn on_message(conn, msg) do
  # Broadcast to all connections in the room
  Ws.broadcast("lobby", msg)
end

fn on_close(conn, code, reason) do
  # Room membership is automatically cleaned up on disconnect
  println("client left")
end

fn main() do
  Ws.serve(on_connect, on_message, on_close, 9001)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Ws.send(conn, message)` | `Int` | Send text; `0` indicates success |
| `Ws.join(conn, room)` | `Int` | Subscribe a connection to a named room |
| `Ws.leave(conn, room)` | `Int` | Unsubscribe a connection from a room |
| `Ws.broadcast(room, msg)` | `Int` | Send to every room member; returns the local write-failure count |
| `Ws.broadcast_except(room, msg, conn)` | `Int` | Send to all room members except one local connection |

Disconnects remove room membership automatically. A failed room write disconnects its recipient. Broadcasts reach room members on other cluster nodes but are not durable delivery acknowledgements. Catch up on missed data after subscribing.

## WebSocket Client

`WsClient` accepts `ws://` and certificate-validated `wss://` URLs. It yields while connecting or receiving and bounds message size and its inbound queue.

```mesh
fn exchange(url :: String, options :: Int) -> Int!String do
  let connection = WsClient.connect(url, options)?
  WsClient.send_text(connection, "subscribe")?
  let frame = Bytes.from_hex("0102")?
  WsClient.send_bytes(connection, frame)?

  let message = WsClient.recv(connection, 5_000)?
  if message.kind == "text" do
    case Bytes.to_utf8(message.data) do
      Ok(text) -> println(text)
      Err(error) -> println(error)
    end
  else if message.kind == "binary" do
    println(Bytes.to_hex(message.data))
  else
    println("closed: #{message.close_code}:#{message.close_reason}")
  end

  WsClient.close(connection, 1_000, "done")?
  Ok(0)
end

fn main() do
  let options = WsClient.options()
    |> WsClient.connect_timeout(5_000)
    |> WsClient.heartbeat_timeout(30_000)
    |> WsClient.max_message_bytes(1_048_576)
    |> WsClient.queue_capacity(256)

  case exchange("wss://example.com/feed", options) do
    Ok(_) -> println("done")
    Err(error) -> println(error)
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `WsClient.options()` | `Int` | Create a single-use options handle |
| `WsClient.connect_timeout(options, ms)` | `Int` | Set the DNS/TCP/TLS/upgrade timeout |
| `WsClient.heartbeat_timeout(options, ms)` | `Int` | Set the ping/pong liveness timeout |
| `WsClient.max_message_bytes(options, bytes)` | `Int` | Bound inbound and outbound text or binary messages, including fragments |
| `WsClient.queue_capacity(options, messages)` | `Int` | Bound unread inbound messages |
| `WsClient.connect(url, options)` | `Result<Int, String>` | Connect, consume the options handle, and return a connection handle |
| `WsClient.send_text(connection, text)` | `Result<Unit, String>` | Send a masked text frame |
| `WsClient.send_bytes(connection, bytes)` | `Result<Unit, String>` | Send a masked binary frame |
| `WsClient.recv(connection, timeout_ms)` | `Result<WsMessage, String>` | Receive the next message; only one receiver may wait per connection |
| `WsClient.close(connection, code, reason)` | `Result<Unit, String>` | Send a close frame and release the handle |
| `WsClient.reconnect_delay(attempt, base_ms, max_ms, jitter_ppm)` | `Result<Int, String>` | Return a bounded exponential backoff delay in milliseconds, with jitter |

Setters return the same options handle. `connect` validates and consumes it.

| Option | Default | Accepted range |
|--------|---------|----------------|
| Connect timeout | 10 seconds | 1–120,000 ms |
| Heartbeat timeout | 30 seconds | 1,000–300,000 ms |
| Message limit | 1 MiB | 1 byte–16 MiB |
| Queue capacity | 256 messages | 1–65,536 messages |

`WsMessage` has four fields:

| Field | Type | Meaning |
|-------|------|---------|
| `kind` | `String` | `"text"`, `"binary"`, or `"close"` |
| `data` | `Bytes` | Payload bytes, with text as UTF-8; empty for `"close"` |
| `close_code` | `Int` | Close code for `"close"`, otherwise `0` |
| `close_reason` | `String` | Close reason for `"close"`, otherwise empty |

`WsClient.recv` returns `Err("TIMEOUT: WebSocket receive")` on receive timeout and rejects negative timeouts. Queue overflow closes the connection with a `BACKPRESSURE` error. Heartbeat timeouts and other disconnects also return errors.

After a disconnect, choose whether to reconnect, restore subscriptions, and check source sequence numbers for regressions. The runtime never restores subscriptions or retries writes automatically. `reconnect_delay` doubles `base_ms` per attempt up to `max_ms`, with jitter within `jitter_ppm` parts per million and a cap of `max_ms`. Valid arguments are attempts `0..62`, positive `base_ms <= max_ms`, and jitter `0..1_000_000`. Others return `Err`.

## TLS

`HTTP.serve_tls` serves HTTPS with a PEM certificate and private key:

```mesh
fn handler(request) do
  HTTP.response(200, "Secure hello!")
end

fn main() do
  let r = HTTP.router()
  let r = HTTP.route(r, "/", handler)
  HTTP.serve_tls(r, 8443, "cert.pem", "key.pem")
end
```

To serve TLS on a specific interface rather than the wildcard, use `HTTP.serve_tls_on(router, address, port, cert_path, key_path)`, for example `HTTP.serve_tls_on(r, "127.0.0.1", 8443, "cert.pem", "key.pem")`. It uses the same numeric-address and port rules as `HTTP.serve_on`. Invalid inputs, bind failures, and certificate-loading failures report an error to standard error and return without serving.

Both servers negotiate TLS with rustls. `Ws.serve_tls(on_connect, on_message, on_close, port, "cert.pem", "key.pem")` serves `wss://`. If it cannot load a certificate, it reports the error and returns without serving.

## HTTP Client

### Fluent Builder

Pipe builder functions that return the same single-use request handle:

```mesh
fn main() do
  let request = Http.build(:get, "https://api.example.com/data")
    |> Http.header("Authorization", "Bearer token")
    |> Http.query("market", "SOL/USDC")
    |> Http.timeout(30_000)
    |> Http.stage_timeout(:resolve, 2_000)
    |> Http.stage_timeout(:connect, 5_000)
    |> Http.stage_timeout(:send, 5_000)
    |> Http.stage_timeout(:first_byte, 10_000)
    |> Http.stage_timeout(:body, 10_000)
    |> Http.max_redirects(5)
    |> Http.max_response_bytes(1_048_576)

  case Http.send(request) do
    Ok(response) -> println("#{response.status}: #{response.body}")
    Err(error) -> println("error: #{error}")
  end
end
```

| Function | Description |
|----------|-------------|
| `Http.build(method, url)` | Create a request for `:get`, `:head`, `:post`, `:put`, `:patch`, `:delete`, or `:options` |
| `Http.header(req, key, value)` | Add a request header |
| `Http.query(req, key, value)` | Add a percent-encoded query parameter |
| `Http.body(req, value)` | Set a POST, PUT, or PATCH body |
| `Http.body_bytes(req, value)` | Set a byte-exact POST, PUT, or PATCH body |
| `Http.json(req, value)` | Set a body and the JSON content type |
| `Http.timeout(req, ms)` | Set the total timeout |
| `Http.stage_timeout(req, stage, ms)` | Set `:resolve`, `:connect`, `:send`, `:first_byte`, or `:body` timeout |
| `Http.max_redirects(req, count)` | Set the request-local redirect limit; `0` disables redirects |
| `Http.max_response_bytes(req, bytes)` | Set the buffered or streamed response limit |
| `Http.send(req)` | Yield while executing; return `Result<HttpResponse, String>` |

`HttpResponse` has `status`, `body`, `body_bytes`, and `headers` fields. `body_bytes` preserves exact bytes. `body` is empty for invalid UTF-8. HTTP error statuses such as 404 return `Ok(response)`, so inspect `status`. Network, timeout, and body-limit failures return `Err`.

Timeouts range from 1 to 120,000 ms. Redirects default to 10 (range 0–20); response limits default to 8 MiB (maximum 64 MiB).

### POST Requests

```mesh
fn main() do
  let request = Http.build(:post, "https://api.example.com/items")
    |> Http.json(json { name: "widget", price: 9 })
    |> Http.max_response_bytes(65_536)

  case Http.send(request) do
    Ok(response) -> println("created: #{response.body}")
    Err(error) -> println("error: #{error}")
  end
end
```

### Streaming

`Http.stream` emits UTF-8 `String` chunks and `Http.stream_bytes` emits `Bytes`. The I/O thread waits for each callback before reading the next chunk (up to 8 KiB).

```mesh
fn main() do
  let handle = Http.build(:get, "https://example.com/large-file")
    |> Http.max_response_bytes(8_388_608)
    |> Http.stream_bytes(fn chunk do
      println(Bytes.to_hex(chunk))
      "continue"
    end)

  Timer.sleep(100)
  Http.cancel(handle)
end
```

Return `"stop"` from the callback or call `Http.cancel(handle)` to stop. Streaming runs on a dedicated I/O thread without blocking a scheduler worker. The callback has no error channel: setup and read failures end the stream and appear in `Http.metrics`.

### Cancellation

Before `Http.send` or `Http.send_with`, share the request handle with another actor. That actor can call `Http.cancel(request)` to wake the suspended caller immediately. In-progress OS I/O remains subject to the stage timeout.

Repeated calls to `Http.cancel` or `Http.client_close` are safe.

### Keep-Alive Client

Reuse one connection pool across requests to the same origin:

```mesh
fn fetch(client :: Int, url :: String) do
  case Http.build(:get, url) |2> Http.send_with(client) do
    Ok(response) -> println(response.body)
    Err(error) -> println(error)
  end
end

fn main() do
  let client = Http.client()
  fetch(client, "https://api.example.com/data")
  fetch(client, "https://api.example.com/health")
  Http.client_close(client)
end
```

| Function | Description |
|----------|-------------|
| `Http.client()` | Create a keep-alive HTTP client handle |
| `Http.send_with(client, req)` | Send request reusing the client's connection pool |
| `Http.stream(req, callback)` | Stream UTF-8 text with callback backpressure |
| `Http.stream_bytes(req, callback)` | Stream `Bytes` with callback backpressure |
| `Http.cancel(handle)` | Cancel a pending/active request or stream |
| `Http.client_close(client)` | Close the client and release connections |

### Retries and Metrics

Mesh never retries HTTP requests automatically. `Http.retry_class(method, error)` returns `"safe_retry"` for transient GET, HEAD, or OPTIONS failures, `"unsafe_retry"` for transient writes, or `"do_not_retry"` for permanent failures. Choose retry count, backoff, and idempotency policy in the caller.

`Http.metrics()` returns cumulative process-wide metrics:

| Field | Meaning |
|-------|---------|
| `requests`, `in_flight`, `cancellations` | Request count, current gauge, and cancellation count |
| `dns_micros`, `connect_micros`, `tls_micros` | Time spent creating new connections; pooled requests do not repeat these stages |
| `first_byte_micros`, `total_micros` | Cumulative time to first byte and total request time |
| `dns_failures`, `connect_failures`, `tls_failures`, `timeouts` | Classified failure counts |
| `response_bytes` | Successfully read or streamed bytes |

## What's Next?

- [Databases](/docs/databases/) -- SQLite, PostgreSQL, connection pooling, and struct mapping
- [Concurrency](/docs/concurrency/) -- actors, message passing, and supervision trees
- [Syntax Cheatsheet](/docs/cheatsheet/) -- quick reference for all Mesh syntax
