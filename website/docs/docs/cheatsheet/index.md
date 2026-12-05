---
title: Syntax Cheatsheet
description: Quick Mesh syntax reference for variables, types, functions, actors, HTTP, modules, and testing.
---

# Syntax Cheatsheet

For syntax rules and limits, see the [Complete Reference](/docs/reference/).

## Basics

| Syntax | Example |
|--------|---------|
| Variable binding | `let x = 42` |
| Type annotation | `x :: Int` |
| String interpolation | `"Hello, #{name}!"` or `"Hello, ${name}!"` |
| Heredoc string | `"""multiline #{expr} content"""` |
| Comment | `# this is a comment` |
| Doc comment | `## documents the next declaration` |
| Module doc | `##! documents this module` |
| Nested block comment | `#= outer #= inner =# =#` |
| Tuple binding | `let (name, age) = ("Ada", 36)` |
| Ignore a result | `do_work()` on its own line |
| Multiple statements | `let x = 1; let y = 2` (a newline or `;` must separate them) |
| Print | `println("hello")`, `print("no newline")` (a `String` only) |
| Panic | `panic("message")` |
| Default value | `let n :: Int = default()` |
| Compare | `compare(a, b)` returns `Less`, `Equal`, or `Greater` |
| List prelude | `map(xs, f)`, `filter(xs, f)`, `reduce(xs, 0, f)`, `head(xs)`, `tail(xs)` |
| Debug text | `inspect(value)` |

## Types

| Type | Example |
|------|---------|
| `Int` | `42`, `0`, `-5` |
| `Float` | `3.14`, `0.5` |
| `String` | `"hello"`, `"#{x}"` |
| `Bool` | `true`, `false` |
| `Bytes` | `Bytes.from_utf8("hello")` |
| `U64`, `U128`, `I128` | `U64.parse("18446744073709551615")` |
| `Json` | `json { status: "ok" }` |
| `Atom` | `:ok`, `:not_found` |
| `Regex` | `~r/[a-z]+/i` |
| Unit | `()`, `nil` |
| Tuple | `(1, "one")`; type `(Int, String)` |
| `List<T>` | `[1, 2, 3]` |
| `Map<K, V>` | `%{"key" => "value"}` |
| `Set<T>` | `Set.new()`, `Set.from_list(["a", "b"])` |
| `Range` | `Range.new(0, 10)` or `0..10` |
| `Queue<T>` | `Queue.new()` |
| `Pid<M>` | returned by `spawn(...)` |
| `Option<T>` | `Some(42)`, `None` (shorthand: `Int?`, `(Int, String)?`) |
| `Result<T, E>` | `Ok(42)`, `Err("fail")` (shorthand: `Int!String`, `(Int, Int)!String`) |
| `Fun(A) -> B` | `Fun(Int) -> String` |

Other numeric literals: `1_000_000`, `0xff`, `0b1010`, `0o755`, `1.25e3`, `1e3` (Float). Malformed or out-of-range literals are compile errors. See [Numeric Literals](/docs/language-basics/#numeric-literals).

## String Features

```mesh
# Hash-brace interpolation (preferred)
let name = "World"
println("Hello, #{name}!")
println("Expr: #{count * 2 + 1}")

# Dollar-brace interpolation (also valid)
println("Hello, ${name}!")

# Heredoc strings (multiline; ordinary quotes and newlines can appear directly)
let body = """
  SELECT * FROM events WHERE id = #{id}
  """
# The newline after the opening """, the final indent-only line, and the
# closing """'s indentation are removed: body starts with "SELECT"

# Escapes: \n \t \r \0 \\ \" \$ \# \u{1F389}; any other escape is an error
let literal = "\#{not interpolated} \u{1F389}"

# JSON object literals (prefer over heredoc JSON templates)
let resp = json { status: "ok", count: n }          # {"status":"ok","count":42}
let err  = json { error: reason }                    # {"error":"not found"}
let nest = json { result: json { code: 200 } }       # {"result":{"code":200}}
HTTP.response(200, json { status: "ok", id: id })   # a Json argument is its JSON text

# Regex literals
let rx = ~r/\d+/
let rx_flags = ~r/[a-z]+/i     # i, m, s flags
let matched = Regex.is_match(rx, "hello123")

# Environment variables
let host = Env.get("HOST", "localhost")
let port = Env.get_int("PORT", 8080)
```

See [Language Basics](/docs/language-basics/) for details.

## Functions

```mesh
# Named function with types
fn add(a :: Int, b :: Int) -> Int do
  a + b
end

# def is a synonym for fn on named functions
def double(n :: Int) -> Int = n * 2

# Generic function and trait bound
fn identity<T>(value :: T) -> T = value
fn render<T>(value :: T) -> String where T: Display = value.to_string()

# Multi-clause (pattern matching)
fn fib(0) = 0
fn fib(1) = 1
fn fib(n) = fib(n - 1) + fib(n - 2)

# Clause parameters take any pattern; clauses may have do-end bodies
fn len([]) = 0
fn len(_ :: rest) = 1 + len(rest)
fn size_label(1 | 2) = "small"
fn size_label(_) = "large"

# Guards (a function clause's guard may be any Bool expression)
fn abs(n) when n < 0 = -n
fn abs(n) = n

# Direct self-calls in tail position are lowered to a loop
fn sum_to(n, total) do
  if n <= 0 do
    total
  else
    sum_to(n - 1, total + n)
  end
end

# Anonymous function (closure)
let double = fn(x :: Int) -> x * 2 end
let thunk = fn -> 42 end
let classify = fn 0 -> "zero" | _ -> "other" end

# Multi-line and trailing closures
let worker = fn value do
  transform(value)
end
fn with_value(value :: Int, block :: Fun(Int) -> Int) -> Int = block(value)
let result = with_value(10) do |value|
  value * 2
end
# A trailing closure is the last argument of calls, method calls, and pipes
let doubled = [1, 2, 3].map() do |x|
  x * 2
end

# Stdlib functions as methods on String, List, Map, Set, and Range values
let found = [1, 2, 3].contains(2)   # List.contains([1, 2, 3], 2)
let size = "mesh".length()          # String.length("mesh")

# Keyword arguments become one final Map argument
request("/events", method: "POST", content_type: "application/json")

# Pipe operator
let result = 5 |> double |> add_one

# Slot pipe: route value to argument position N
let result = 10 |2> add(1)   # = add(1, 10) = 11

# Multi-line pipe: trailing form (|> at end of line)
let result = 5 |>
  double |>
  add_one

# Multi-line pipe: leading form (|> at start of next line)
let result = value
  |> transform
  |> process

# Useful for long chains (e.g. HTTP router setup)
let router = HTTP.router()
  |> HTTP.on_post("/events", handle_event)
  |> HTTP.on_get("/issues", handle_issues)
```

Leading and trailing pipes behave like single-line pipes. See [Functions](/docs/language-basics/#functions) and [Pipes](/docs/language-basics/#pipe-operator).

## Patterns

```mesh
# Wildcard and name binding
_
value

# Literal patterns
0
-1
"ok"
:ok
true
nil

# Tuple, constructors and structs
(left, right)
Some(value)
Result.Err(reason)
Point { x: 0, y }     # field `x` is 0; bind field `y`; other fields match anything

# List head/tail, or-pattern, and as-pattern
head :: tail
(0, value) | (1, value)  # alternatives must bind the same names
(x, y) as point

# Guarded match arm
case value do
  n when n > 0 -> "positive"
  _ -> "other"
end
```

`case` and `match` require exhaustive arms. Redundant arms and non-exhaustive function clauses warn; unmatched function calls panic. Guards accept any `Bool` expression. List-literal patterns match exact lengths. See [Pattern matching](/docs/reference/#pattern-matching) for the full pattern rules, including function and closure parameters.

## Control Flow

```mesh
# If/else
if x > 0 do
  "positive"
else
  "non-positive"
end

# else if chains close with one end; an if without else has type ()
if x > 0 do
  "positive"
else if x == 0 do
  "zero"
else
  "negative"
end

# Case (pattern matching)
case x do
  0 -> "zero"
  1 -> "one"
  _ -> "other"
end

# match is a synonym for case; arms can have guards
match x do
  n when n < 0 -> "negative"
  0 -> "zero"
  _ -> "positive"
end

# An arm that is only a pattern passes what it matched through
case r do
  Ok(value) # same as Ok(value) -> Ok(value)
  Err(message) -> Err(String.length(message))
end

# Several statements in an arm: -> do ... end, or an indented next line
case o do
  Some(n) -> do
    let doubled = n * 2
    doubled + 1
  end
  None ->
    let fallback = 0
    fallback
end

# For loop (list comprehension)
let doubled = for x in [1, 2, 3] do
  x * 2
end

# Filtered comprehension
let evens = for x in 0..10 when x % 2 == 0 do
  x
end

# Map iteration uses {key, value} binding syntax
for {key, value} in map do
  println("#{key}: #{value}")
end

# For with range
for i in 0..5 do
  println("#{i}")
end

# While loop
while condition do
  # body
  break
end

# continue skips to the next iteration
for x in values do
  if x < 0 do
    continue
  end
  x
end
```

`for` returns a list, ranges exclude their end, and `while` returns Unit.

## Structs & Types

```mesh
# Struct definition
struct Point do
  x :: Int
  y :: Int
end deriving(Eq, Display)

# Struct creation
let p = Point { x: 1, y: 2 }

# Immutable struct update
let moved = %{p | x: p.x + 10}

# Generic struct
struct Box<T> do
  value :: T
end

# Sum type
type Color do
  Red
  Green
  Blue
end deriving(Eq, Display)

# Generic sum type with stored data
type Outcome<T> do
  Pending
  Complete(value :: T)
  Failed(reason :: String)
end

# Type alias (transparent -- alias and aliased type are interchangeable)
type Url = String
type Count = Int

# Generic type alias
type Pair<A, B> = (A, B)
type StringResult<T> = Result<T, String>

# Exported type alias (importable by other modules)
pub type UserId = Int

# Cross-module import of a type alias
from Types.User import UserId
fn get_user(id :: UserId) -> String do
  String.from(id)
end
```

Aliases are transparent, including generic aliases. See [Type System](/docs/type-system/).

## Interfaces & Traits

```mesh
# Define a custom interface
interface Greeter do
  fn greet(self) -> String

  # Default method
  fn label(self) -> String do
    "greeting=" <> self.greet()
  end
end

# Implement for a type
impl Greeter for Person do
  fn greet(self) -> String do
    "Hello"
  end
end

# Associated types
interface Container do
  type Item
  fn first(self) -> Self.Item
end

impl Container for MyBox do
  type Item = Int
  fn first(self) -> Int do self.value end
end

# Static method: omit self
interface Versioned do
  fn version() -> Int
end

# Generic function bound
fn show<T>(value :: T) -> String where T: Display = value.to_string()

# Deriving built-in traits
struct Tag do
  id :: Int
end deriving(Eq, Hash)

# Struct derives: Eq, Ord, Display, Debug, Hash, Json, Row, Schema
# Sum-type derives: Eq, Ord, Display, Debug, Hash, Json
# Explicit Ord must include Eq.
```

An explicit deriving clause is selective. See [Traits](/docs/type-system/#traits) and [Deriving](/docs/reference/#deriving) for default derives and constraints.

## Numeric Traits

```mesh
# Operator overloading via traits
impl Add for Vec2 do
  type Output = Vec2
  fn add(self, other :: Vec2) -> Vec2 do
    Vec2 { x: self.x + other.x, y: self.y + other.y }
  end
end

# Available: Add (+), Sub (-), Mul (*), Div (/), Mod (%), Neg (unary -)
let sum = v1 + v2     # calls Add.add
let neg = -v1         # calls Neg.neg
```

See [Numeric Traits](/docs/type-system/#numeric-traits).

## From/Into Conversion

```mesh
# User-defined conversion
impl From<Int> for Wrapper do
  fn from(n :: Int) -> Wrapper do
    Wrapper { value: n }
  end
end
let w = Wrapper.from(42)
let w2 :: Wrapper = 42.into()  # synthesized from From<Int> for Wrapper

# Built-in conversions
let f = Float.from(42)       # Int -> Float
let s = String.from(42)      # Int -> String

# ? operator auto-converts error types via From
fn process() -> Int!AppError do
  let n = risky()?  # String error auto-converts to AppError
  Ok(n)
end
```

See [From/Into Conversion](/docs/type-system/#from-into-conversion).

## Iterators

```mesh
# Create a lazy iterator from a list, map, set, or range
let iter = Iter.from([1, 2, 3, 4, 5])

# Lazy combinators (chained with pipe operator)
Iter.from(list) |> Iter.map(fn x -> x * 2 end)
Iter.from(list) |> Iter.filter(fn x -> x > 3 end)
Iter.from(list) |> Iter.take(3)
Iter.from(list) |> Iter.skip(2)
Iter.from(list) |> Iter.enumerate()
Iter.from(a) |> Iter.zip(Iter.from(b))

# Terminal operations
Iter.from(list) |> Iter.count()
Iter.from(list) |> Iter.sum()
Iter.from(list) |> Iter.any(fn x -> x > 3 end)
Iter.from(list) |> Iter.all(fn x -> x > 0 end)
Iter.from(list) |> Iter.reduce(0, fn acc, x -> acc + x end)

# Collect into collections
Iter.from(list) |> Iter.map(fn x -> x * 2 end) |> List.collect()
Iter.from(list) |> Iter.enumerate() |> Map.collect()
Iter.from(list) |> Set.collect()
Iter.from(strings) |> String.collect()
```

`for...in` also accepts pipelines and custom iterables. `List.find(list, predicate)`, `Iter.find(iter, predicate)`, `Iter.next(iter)`, and `iter.next()` return `Option<T>`. See [Iterators](/docs/iterators/).

## Error Handling

```mesh
# Option type (T?)
fn find(x :: Int) -> Int? do
  if x > 0 do
    return Some(x)
  end
  None
end

# Result type (T!E)
fn divide(a :: Int, b :: Int) -> Int!String do
  if b == 0 do
    return Err("division by zero")
  end
  Ok(a / b)
end

# Early return with ?
fn compute(x :: Int) -> Int!String do
  let result = divide(x, 2)?
  Ok(result + 10)
end

# ? also propagates None from an Option-returning function
fn first_positive(values :: List<Int>) -> Int? do
  let value = List.find(values, fn n -> n > 0 end)?
  Some(value)
end

# Option and Result functions spell out common cases
fn describe(x :: Int) -> String do
  let doubled = find(x) |> Option.map(fn n -> n * 2 end)
  "#{Option.unwrap_or(doubled, 0)}"
end

# ? after a pipe applies to the call the value goes into
fn half(x :: Int) -> Int!String do
  let h = x |> divide(2) |> Result.map_err(fn e -> "half: " <> e end)?
  Ok(h)
end

# panic ends the actor (or the program from main, exit status 101)
fn port(text :: String) -> Int do
  case String.to_int(text) do
    Some(n) -> n
    None -> panic("not a port: #{text}")
  end
end
```

See [Panics](/docs/language-basics/#panics) for runtime errors.

## Concurrency

```mesh
# Actor definition
actor worker() do
  receive do
    msg -> println("got: #{msg}")
    after 1000 -> println("idle")
  end

  terminate do
    println("stopping")
  end
end

# Spawn returns Pid<MessageType>; send is checked for typed Pids
let pid = spawn(worker)
send(pid, "hello")

# Actor identity and failure links (inside actor/service execution)
let me = self()
link(pid)

# Supervisor
supervisor MySup do
  strategy: one_for_one
  max_restarts: 3
  max_seconds: 5

  child w do
    start: fn -> spawn(worker) end
    restart: permanent
    shutdown: 5000
  end
end

# Service (GenServer)
service Counter do
  fn init(n :: Int) -> Int do n end
  call Get() :: Int do |s| (s, s) end
  cast Reset() do |_s| 0 end
end

let pid = Counter.start(0)
Counter.get(pid)
Counter.reset(pid)
```

See [Concurrency](/docs/concurrency/).

## Modules

```mesh
# Standard-library modules need no import
let n = String.length("test")

# A file's path names its module: geo/shapes.mpl is Geo.Shapes
import Geo.Shapes
let p = Shapes.Point { x: 1, y: 2 }   # use the last segment

# Import specific functions
from String import length
let n = length("test")

# Parenthesized multiline selective import
from Geometry import (
  Point,
  distance,
)

# Explicit module and public declarations
pub module Geometry do
  pub struct Point do
    x :: Float
    y :: Float
  end

  pub fn origin() -> Point do
    Point { x: 0.0, y: 0.0 }
  end
end
```

Glob imports are not supported, and private declarations cannot be imported.

## Special Function Declarations

```mesh
# Runtime-owned clustered work; default total copy count is 2
@cluster
pub fn refresh_cache() -> Int do
  1
end

# Explicit total copy count
@cluster(3)
pub fn rebuild_index() -> Int do
  3
end

# Bodyless native ABI binding
@native("mesh_math_add")
pub fn native_add(left :: Int, right :: Int) -> Int

# C symbol for a staticlib/cdylib build (meshc build --artifact staticlib)
@export("mesh_mobile_echo")
pub fn echo(request :: Bytes) -> Bytes!String do
  Ok(request)
end
```

`@cluster` requires a unique public zero-argument function; `clustered(work)` is obsolete. See [Native declarations](/docs/reference/#native-declarations) for ABI types, [Exported functions](/docs/reference/#exported-functions) for signatures, and [Library Builds](/docs/library-builds/) for host integration.

## Operators

| Category | Operators |
|----------|-----------|
| Arithmetic | `+`, `-`, `*`, `/`, `%` |
| Comparison | `==`, `!=`, `<`, `>`, `<=`, `>=` |
| Logical | `and` / `&&`, `or` / `\|\|`, `not` / `!` |
| Pipe | `\|>` |
| Slot pipe | `\|N>` (e.g. `\|2>`) |
| Concatenation | `<>`, `++` (either joins two strings or two lists) |
| Error propagation | `?` |
| Range | `..` |

See [Operator precedence](/docs/reference/#pipes-and-operators) and [Integer and Float Arithmetic](/docs/language-basics/#integer-and-float-arithmetic) for overflow, division, and conversion rules.

## Testing

```mesh
# File: my_module.test.mpl
# Run with: meshc test my_app

test("basic assertions") do
  assert(1 + 1 == 2)
  assert_eq(10, 5 + 5)
  assert_ne(3, 4)
  assert_raises(fn() do
    assert(false)
  end)
end

describe("grouped tests") do
  setup() do
    assert(true)   # runs before each test
  end

  teardown() do
    assert(true)   # runs after each test
  end

  test("inner test") do
    assert(true)
  end
end

test("actor messaging") do
  let me = self()
  send(me, 42)
  assert_receive 42, 500
end

test("mock actor") do
  let me = self()
  let mock = Test.mock_actor(fn msg do
    send(me, "saw " <> msg)
    "ignored"
  end)
  send(mock, "ping")
  assert_receive "saw ping", 500
end
```

Tests run as actors. `Test.mock_actor` calls its `String -> String` callback
for each message until the test ends, ignoring the return value.

| Assertion | Description |
|-----------|-------------|
| `assert(expr)` | Fail if `expr` is false |
| `assert_eq(a, b)` | Fail if `a` and `b` display differently, or compare unequal for Eq-only types |
| `assert_ne(a, b)` | Fail if `a` and `b` display the same, or compare equal for Eq-only types |
| `assert_raises(fn)` | Fail if calling `fn` does not panic or fail an assertion |
| `assert_receive pat, ms` | Fail if the next message does not match `pat`, or none arrives within `ms` (default 100) |

See [Testing](/docs/testing/).

## Standard Library

```mesh
# Conversions
let a = Int.to_string(42)      # "42"
let b = Float.to_string(1.5)   # "1.5"
let c = String.from(42)        # any Display value, as "#{42}" shows it
let d = Float.to_int(2.9)      # 2 (truncates; saturates at the Int bounds)

# Crypto
let input = Bytes.from_utf8("hello")
let h256 = Crypto.sha256(input)             # Bytes
let h512 = Crypto.sha512(input)             # Bytes
let h256_text = Crypto.sha256_hex(input)    # String presentation
let secret = Secret.random(32)              # Result<SecretBytes, CryptoError>
let id = Crypto.uuid4()                    # UUID v4 string
# Blind RSA (RFC 9474 BR1): blind, sign on a server, finalize, verify
let issuer = Crypto.blind_rsa_generate()    # Result<BlindRsaSecretKey, CryptoError>

# Encoding
let raw = Bytes.from_utf8("hello")
let size = Bytes.length(raw)
let b64_bytes = Bytes.to_base64(raw)
case Bytes.to_utf8(raw) do
  Ok(s) -> println(s)
  Err(e) -> println(e)
end

# Checked wide integers
case U64.parse("18446744073709551615") do
  Ok(value) -> value |> U64.to_string() |> println()
  Err(e) -> println(e)
end

let b64 = Base64.encode("hello")
case Base64.decode(b64) do
  Ok(s) -> println(s)
  Err(e) -> println(e)
end
let url = Base64.encode_url("hello")

let hex = Hex.encode("hi")   # "6869"
case Hex.decode(hex) do
  Ok(s) -> println(s)
  Err(e) -> println(e)
end

# DateTime
let dt = DateTime.utc_now()
let iso = DateTime.to_iso8601(dt)
let ms = DateTime.to_unix_ms(dt)
case DateTime.from_iso8601("2024-01-15T10:30:00Z") do
  Ok(dt2) ->
    let next = DateTime.add(dt2, 7, :day)
    let diff = DateTime.diff(next, dt2, :day)   # Float
    let earlier = DateTime.is_before(dt2, next)  # Bool
    let later = DateTime.is_after(next, dt2)     # Bool
  Err(e) -> println(e)
end
```

See [Standard Library](/docs/stdlib/).
