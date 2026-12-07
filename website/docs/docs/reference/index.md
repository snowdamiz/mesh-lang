---
title: Complete Reference
description: "Inventory of the implemented Mesh 14 language, runtime, standard-library, package, and toolchain surfaces."
---

# Complete Reference

Implemented Mesh 14 syntax, APIs, packages, and tools. Follow the linked guides
for examples and explanation.

## Source files and modules

Mesh files end in `.mpl`. The executable entrypoint defaults to `main.mpl`;
`[package].entrypoint` overrides it.

The root `main.mpl` is unnamed for ordinary source imports: importing it as
`Main` is error `E0031`. Nested paths such as `lib/main.mpl` remain named
modules (`Lib.Main`).

```mesh
module Billing do
  pub fn total(items :: List<Int>) -> Int do
    List.reduce(items, 0, fn acc, item -> acc + item end)
  end
end
```

| Form | Meaning |
| --- | --- |
| `foo/bar_baz.mpl` | A file module named `Foo.BarBaz`: each path segment in PascalCase |
| `module Name do ... end` | Declare a module named exactly `Name` inside a file; import it to use it, from that file only |
| `pub module Name do ... end` | Declare a module any file may import |
| `import Foo.Bar` | Import a module for qualified access through its last segment: `Bar.run()` |
| `from Foo.Bar import one, two` | Import selected public symbols |
| `pub` | Export a function, module, struct, interface, supervisor, sum type, alias, or resource |

Standard-library modules need no import. Module blocks cannot reuse file module
names. Qualified names work in calls, annotations
(`p :: Geo.Point`), struct literals (`Geo.Point { x: 1, y: 2 }`), constructors
and constructor patterns (`Shapes.Circle(r)`), and `impl` headers
(`impl Geo.Describe for Geo.Point`). Public interfaces do not require an import.
Mesh skips implicit interface dependencies that would create a module cycle;
an `impl` of an unavailable interface reports [E0071](/docs/errors/#e0071).

Both import forms also bring the imported module's public structs, sum types
and their variants, and type aliases into unqualified scope, even if a
selective import does not list those types.

Only parenthesized selective imports can span lines. Glob imports are
unsupported. See [Modules](/docs/language-basics/#modules).

## Comments, literals, and separators

| Surface | Syntax and behavior |
| --- | --- |
| Line comment | `# comment` |
| Documentation comment | `## item documentation` |
| Module documentation | `##! module documentation` |
| Nested block comment | `#= outer #= inner =# outer =#` |
| Statements | A newline ends a statement, unless the line ends in `=` or an infix operator or the next line starts with one (other than `-` and `%`); two statements on one line need `;` between them |
| Identifier | Starts with `_` or a Unicode alphabetic code point; later characters may be `_` or a Unicode alphanumeric code point |
| Integer | Decimal, `0x` hexadecimal, `0b` binary, or `0o` octal (prefixes may be uppercase); `_` separators are ignored within the digit run after the first digit or radix prefix, with at least one valid digit; at most `9223372036854775807` in any radix; the minimum may be written with unary `-` directly before the magnitude of 2^63 in any radix (for example `-9223372036854775808` or `-0x8000000000000000`), without parentheses |
| Float | Decimal and scientific notation; any literal with an exponent, such as `1e3`, is a `Float` |
| Boolean | `true`, `false` |
| Unit | `nil` or `()` |
| String | `"text"`, with interpolation and the escapes `\n` `\t` `\r` `\0` `\\` `\"`, `\$` and `\#` (a literal `${` or `#{`), and `\u{1F389}` (1 to 6 hex digits); any other escape is an error |
| Heredoc | `"""multiline text"""`; dedented to the closing `"""`, with escapes and interpolation as in strings |
| Atom | `:name`; the first character after `:` is a lowercase ASCII letter or `_`, later ones may be `_` or any Unicode letter or digit |
| Regex | `~r/pattern/ims`; the pattern may span physical source lines until an unescaped `/`; supported flags are `i`, `m`, and `s` |
| List | `[one, two]` |
| Tuple | `(one, two)` |
| Map | `%{key => value}` (duplicate keys keep the last value) |
| JSON object | `json { bare_key: expression }` |
| Struct | `Point { x: 1, y: 2 }` |
| Struct update | `%{point \| x: 3}` |

Both `"#{expression}"` (preferred) and `"${expression}"` interpolate.

Malformed literals, out-of-range integers, and non-finite float overflow
are compile errors: `0b102`, `0xffffffffffffffff`, and `1e999`. Float
literals can underflow to `0.0` under IEEE 754 rounding, as in `1e-999`.

A heredoc removes the opening newline and final indent-only line, removes up
to the closing delimiter's leading space/tab count from each content line
(counting each space or tab as one character), and normalizes source `\r\n` to `\n`. In a longer run of
quotes, the last three close it: `"""say "hi""""` is `say "hi"`.
Heredocs also work as patterns. See [Heredoc Strings](/docs/language-basics/#heredoc-strings).

Reserved keywords are exact ASCII identifiers: `let` is a keyword, but `letπ`
is a valid ordinary identifier.

`json { ... }` has type `Json`, implicitly compatible with `String` at APIs
that consume encoded JSON. See [JSON](/docs/web/#json) for `Json.parse`,
`Json.object_get`, `Json.array_get`, and typed scalar accessors.

## Core types

| Type | Notes |
| --- | --- |
| `Int` | Signed runtime integer used by ordinary numeric literals and operators |
| `Float` | Floating-point value |
| `Bool` | Boolean value |
| `String` | UTF-8 text |
| `Bytes` | Binary-safe byte sequence |
| `U64`, `U128`, `I128` | Opaque checked wide integers; use their module functions |
| `Json` | Structured JSON value with implicit String compatibility |
| `Atom` | Named atom such as `:ok`; has `Eq`, `Display`, `Debug`, and `Hash`, and matches as a literal pattern |
| `Regex` | Compiled regular expression |
| `()` / `Unit` | Unit |
| `Option<T>` / `T?` | `Some(T)` or `None`; a tuple takes the shorthand too: `(Int, String)?` |
| `Result<T, E>` / `T!E` | `Ok(T)` or `Err(E)`; for example `(Int, Int)!String` |
| `List<T>` | Immutable list |
| `Map<K, V>` | Immutable map |
| `Set<T>` | Immutable set of unique values |
| `Queue<T>` | Immutable first-in, first-out queue |
| `Range` | End-exclusive integer range |
| `(A, B)` | Tuple type |
| `Fun(A, B) -> R` | Function type |
| `Pid<M>` | Process identifier whose mailbox accepts `M` |
| `Pid` | Untyped process-identifier escape hatch |

Modules define other opaque types, including database connections, pools, HTTP
values, WebSocket messages, dates, jobs, iterators, and cluster bootstrap records.
`Ordering` has constructors `Less`, `Equal`, and `Greater`.

In an annotation for a non-indexed generic type or alias such as `List` or
`Pair`, omitting all type arguments leaves them to inference. An explicit
argument list must have the declared number of arguments (E0085).

## Bindings and functions

```mesh
let inferred = 42
let explicit :: Int = 42

fn identity<T>(value :: T) -> T do
  value
end

fn join_display<A, B>(left :: A, right :: B) -> String where A: Display, B: Display do
  left.to_string() <> right.to_string()
end
```

| Form | Support |
| --- | --- |
| `let name = expression` | Immutable inferred binding |
| `let name :: Type = expression` | Annotated binding |
| `let (a, b) = pair` | Tuple destructuring binding |
| `fn name(...) ...` | Named function |
| `def name(...) ...` | Synonym for `fn` |
| `fn name(...) = expression` | One-expression function |
| Multiple same-name clauses | Pattern and guard dispatch; clauses must be consecutive |
| Different arities | Supported as separate overloads |
| `<T, U>` | Explicit generic parameters |
| `where T: Trait` | Generic interface bound; multiple bounds are comma-separated |
| `when guard` | Clause guard |
| `return expression` | Explicit early return |
| `return` | Early Unit return |

The final expression is the function or block's value. The compiler registers
named functions before inferring their bodies, allowing mutual recursion.
Non-exhaustive function clauses warn. Non-exhaustive `case` or `match` arms
are errors.

Parameters accept [patterns](#pattern-matching), including `len(_ :: rest)`
and `small(1 | 2)`. In a parameter, `:: Type`
annotates a name or pattern (`0 :: Int`); a lowercase name, `_`, or a list
pattern after `::` makes a cons pattern. Clauses use `= expression` or
`do ... end`. The first clause of a same-name, same-arity group sets its
visibility, generics, return type, and `where` bounds. An unguarded catch-all
before later clauses of a named function is an error (E0022). Shadowed
specific clauses warn (W0001).

The compiler lowers direct self-calls in tail position to a loop, including
through blocks, `let` continuations, `if` branches, `case` or `match` arms,
`return`, and `receive` arms or timeouts. Mutual recursion and non-tail calls
still use the stack.

## Closures and calls

```mesh
fn(x, y) -> x + y end
fn x, y -> x + y end
fn -> 42 end
fn do
  let value = compute()
  value
end
fn value do
  transform(value)
end
fn 0 -> "zero" | n when n > 0 -> "positive" | _ -> "negative" end
```

A multi-clause closure with an unguarded catch-all before later clauses warns
(W0001) about the unreachable clauses rather than reporting E0022.

Closures capture lexical bindings. Calls support positional and keyword
arguments (keywords form one final map), field and method chaining, and
postfix `?` on `Option` and `Result`. Positional arguments come first.
A trailing `do |x| ... end` closure becomes the
last argument of a call, method call, or pipe step. In the heads of `if`,
`while`, `case`, and `for`, `do` always opens the body.

Methods on `String`, `Int`, `Float`, `Bytes`, `List`, `Map`, `Set`, `Range`,
`Option`, or `Result` fall back to the matching
module function: `xs.contains(x)` is `List.contains(xs, x)`. Interface methods
take precedence. See [Method-Call Syntax](/docs/language-basics/#method-call-syntax).

## Built-in functions

These functions need no module prefix and no import:

| Function | Behavior |
| --- | --- |
| `println(text)`, `print(text)` | Write a `String` to standard output, with or without a newline; interpolate other values |
| `panic(message)` | `String -> Never`; end the current actor, or the program from `main` |
| `default()` | The `Default` value of the type the context expects |
| `compare(a, b)` | An `Ordering` (`Less`, `Equal`, or `Greater`) through `Ord` |
| `map`, `filter`, `reduce`, `head`, `tail` | The `List` functions of the same names |
| `spawn`, `send`, `self`, `link` | Actor operations; see [Actors](#actors-and-concurrent-processes) |
| `test`, `describe`, `setup`, `teardown`, `assert`, `assert_eq`, `assert_ne`, `assert_raises` | The test DSL; see [Testing](/docs/testing/) |

`inspect(value)` and `to_string(value)` call the `Debug` and `Display` methods
`value.inspect()` and `value.to_string()`.

## Pattern matching

`case` and `match` are synonyms:

```mesh
match value do
  Some(head :: tail) when head > 0 -> do
    use(head, tail)
  end
  None -> "missing"
  Some(items) -> inspect(items)
end
```

Supported patterns are:

- wildcard `_` and variable binding;
- integer, float (including negative numbers), string, heredoc, atom, boolean,
  and `nil` literals;
- tuple patterns;
- struct patterns such as `Point { x: 0, y }` and `Geo.Point { x }`: `field: pattern`
  matches a field, a field alone binds a variable of its name, and omitted
  fields match anything;
- qualified or unqualified constructors and their payload patterns (in a
  `case` or `match` arm with `->`, a bare payload-bearing constructor ignores
  all payload fields);
- cons patterns such as `head :: tail`;
- list patterns such as `[]` and `[a, b]`, which match exactly that length;
- or-patterns such as `one | two`;
- alias patterns such as `pattern as whole`.

Both sides of an or-pattern must bind the same names. W0001 reports unreachable
whole arms, not duplicate alternatives inside a single or-pattern. `let` and
`for` require patterns that match every value: names that do not start with
an uppercase code point, `_`, and tuples or structs of those patterns. A name
starting with an uppercase code point denotes a constructor in a pattern.

An arm body is an expression, a `-> do ... end` block, or indented statements
on the following lines. `return` is an expression, so
`None -> return -1` leaves the function.

Separate adjacent `case` or `match` arms with a newline or `;`. Arms on the
same line without a separator are a parse error (P0001).

`when` guards on `case`, `match`, `receive`, function clauses, and multi-clause
closures accept any `Bool` expression. In a `case` or `match` arm with an
or-pattern, alternatives are tried left to right. The guard runs for each
matching alternative; a false guard allows later alternatives to be tried.

A `case` or `match` arm without `->` rebuilds the matched value: `Ok(value)` means
`Ok(value) -> Ok(value)`. The rebuilt value takes the type of the whole
`case`, so `Err(e) -> Err(wrap(e))` can change the error type. The pattern
must name a whole value (name, literal, or constructor, including `None`).
`_` and bare `Ok` are errors (E0056).

## Control flow

| Form | Result |
| --- | --- |
| `if condition do ... else ... end` | Unified branch type |
| `if a do ... else if b do ... else ... end` | `else if` chain closed by one `end` |
| `if condition do ... end` | `()` |
| `case value do ... end` | Unified arm type; exhaustiveness checked |
| `match value do ... end` | Synonym for `case` |
| `for value in iterable [when guard] do ... end` | `List<body type>` |
| `while condition do ... end` | Unit |
| `break` | Exit the enclosing loop |
| `continue` | Continue the enclosing loop |

`for` accepts ranges, lists, maps, sets, and user implementations of
`Iterable` and `Iterator`. An end-exclusive `Range` such as `0..5` yields
`0` through `4`, even outside a loop. Map entries bind as `{key, value}`
or `(key, value)`. See [Iterators](/docs/iterators/).

## Pipes and operators

Operators are listed from lower to higher precedence; binary infix operators are left-associative:

| Precedence group | Operators |
| --- | --- |
| Pipe | `\|>`, `\|N>` |
| Boolean OR | `or`, `\|\|` |
| Boolean AND | `and`, `&&` |
| Equality | `==`, `!=` |
| Ordering | `<`, `>`, `<=`, `>=` |
| Range | `..` |
| Concatenation | `<>`, `++` |
| Additive | `+`, `-` |
| Multiplicative | `*`, `/`, `%` |
| Prefix | `-`, `not`, `!` |
| Postfix | call, field, `?` |

`|>` supplies the first argument, `|N>` argument N (N >= 2). Multiline
pipes may lead or end a line.

Arithmetic and comparisons use built-in interfaces. Comparisons do not chain
mathematically; write `1 < 2 and 2 < 3` rather than `1 < 2 < 3`. Both `<>` and `++`
join strings or lists of the same type.

`Int` division truncates toward zero and `%` takes the dividend's sign.
Division or remainder by zero panics; `-9223372036854775808 / -1` wraps.
`Float` follows IEEE 754 for arithmetic and raw equality and relational
operators. `compare` and `Ord` use IEEE 754 total ordering, including
signed zeros and NaNs. Conversions to `Int` saturate and turn NaN into `0`.
See [Integer and Float Arithmetic](/docs/language-basics/#integer-and-float-arithmetic).

Float `%` is truncating remainder (`fmod`), taking the dividend's sign.
Arithmetic and comparisons do not implicitly mix `Int` and `Float`; convert explicitly
with `Float.from` or `Int.to_float`.

## Structs, sum types, and aliases

```mesh
pub struct Box<T> do
  value :: T
end deriving(Eq, Debug, Json)

pub type Either<A, B> do
  Left(A)
  Right(value :: B)
end deriving(Eq, Debug, Json)

pub type Pair<A, B> = (A, B)
```

- Structs are product types with named fields.
- Sum types may have nullary, positional, or named-payload variants.
- Aliases are transparent and may be generic.
- Struct and sum constructors can be used qualified or unqualified.
- ORM schema metadata may be declared inside structs; see
  [Databases](/docs/databases/).

## Interfaces and implementations

```mesh
pub interface Container<T> do
  type Item
  fn first(self) -> Self.Item
  fn label(self) -> String do
    "container"
  end
end

struct IntBox do
  value :: Int
end

impl Container<Int> for IntBox do
  type Item = Int
  fn first(self) -> Int do
    self.value
  end
end
```

The `interface` keyword declares required or default instance and static
methods, associated types, generics, and `where` bounds. Implementations must
match required method signatures and supply associated types. Extra associated
types, duplicate structural implementations, and ambiguous method resolution
are errors. See [Traits](/docs/type-system/#traits).

## Built-in interfaces

| Group | Interfaces |
| --- | --- |
| Arithmetic | `Add`, `Sub`, `Mul`, `Div`, `Mod`, each with `Output`; `Neg` with `Output` |
| Comparison and logic | `Eq`, `Ord`, `Not` |
| Presentation and identity | `Display`, `Debug`, `Hash`, `Default` |
| Iteration | `Iterator` with `Item`; `Iterable` with `Item` and `Iter` |
| Conversion | `From`, `Into`, `TryFrom`, `TryInto` |
| Generated serialization | `ToJson`, `FromJson`, `FromRow`, and schema metadata behind derives |

Implementing `From<Source>` synthesizes `Into<Target>`; implementing
`TryFrom<Source>` synthesizes `TryInto<Target>`.

## Deriving

An explicit `deriving(...)` selects only the listed derives. `deriving()`
selects none. Without a clause, structs derive `Debug`, `Eq`, `Ord`, and
`Hash`; sum types derive `Debug`, `Eq`, and `Ord`.

| Type kind | Supported derives | Constraints |
| --- | --- | --- |
| Struct | `Eq`, `Ord`, `Display`, `Debug`, `Hash`, `Json`, `Row`, `Schema` | `Ord` requires `Eq`; `Row` and `Schema` are struct-only |
| Sum type | `Eq`, `Ord`, `Display`, `Debug`, `Hash`, `Json` | `Ord` requires `Eq`; `Schema` is rejected |

`Json` generates encoding and decoding. `Row` generates database row
conversion for supported scalar/optional fields. `Schema` generates ORM schema
metadata. See [Type System](/docs/type-system/#deriving) for field rules.

## Errors and propagation

```mesh
fn load() -> Account!AppError do
  let raw = File.read("account.json")?
  let value = Json.parse(raw)?
  decode_account(value)
end
```

In functions and closures, `?` unwraps `Some` or `Ok` and returns
`None` or `Err` early, converting errors through `From` if necessary.
Inside an actor body, `?` unwraps `Some` or `Ok` and continues. On
`None` or `Err`, it ends the actor normally. See [The Try Operator](/docs/language-basics/#the-try-operator)
for propagation and explicit handling with `case` or `match`.

`panic(message)` (`String -> Never`) reports the message as an `R0001`
diagnostic on standard error. It ends the actor (restartable by a supervisor),
or the program from `main` (exit 101).
Runtime errors panic too. Stack overflow ends the whole program with `R0002`.
Diagnostics are JSON lines with `MESH_DIAGNOSTICS=json`.
See [Panics](/docs/language-basics/#panics) for runtime error cases.

## Actors and concurrent processes

| Surface | Purpose |
| --- | --- |
| `actor name(args) do ... end` | Define an actor |
| `spawn(function, args...)` | Start an actor and return `Pid<M>` |
| `send(pid, message)` | Type-check and enqueue a message, returning an observable `Int` status |
| `receive do ... end` | Wait for the next mailbox message |
| `after timeout -> ...` | Receive timeout arm |
| `self()` | Current actor PID; actor context only |
| `link(pid)` | Bidirectional failure link |
| `terminate do ... end` | One actor cleanup callback |
| `Process.monitor` / `Process.demonitor` | One-way process observation: a message of the watching actor's type when the process ends; actor context required |
| `service` | Stateful call/cast actor with generated client functions |
| `supervisor` | Child restart tree |
| `Job` | Short-lived async result |
| `Timer` | Sleep and delayed message delivery |
| `Channel` | Bounded, nonblocking queues between actors |

Receive arms match the next message like
`case` arms, with patterns, guards, multi-line bodies, and exhaustiveness.
Actor self-calls continue with new arguments; tail calls become loops.
See [Concurrency](/docs/concurrency/) for services, supervisors, channels,
jobs, registries, and shutdown.

## Cluster declarations

```mesh
@cluster
pub fn read_model() -> String do
  "ready"
end

@cluster(3)
pub fn replicated_read() -> String do
  "ready"
end
```

`@cluster` and `@cluster(N)` decorate a uniquely named public zero-argument
`fn` or `def`. The count defaults to `[cluster].default_replicas`, or 2.
`clustered(work)` is no longer a declaration. `HTTP.clustered(...)` adapts
declared work to a route, not arbitrary private closures.
See [Distributed Actors](/docs/distributed/) and
[Autonomous Clusters](/docs/autonomous-clusters/) for runtime policy.

## Native declarations

```mesh
@native("mesh_math_add")
pub fn add(left :: Int, right :: Int) -> Int
```

A native declaration binds one literal C identifier in a manifest-listed
bindings file. It must be public, bodyless, fully type-annotated, and concrete
(no generics, `where`, or guards).

ABI 1 passes `Int`, `Float`, `Bool`, `String`, `Bytes`, `U64`, `U128`,
and `I128`. Returns may also be `Option<T>` or `Result<T, E>` of those types.
Other types lack ABI 1 layouts.

See [Native Packages](/docs/native-packages/) for manifests, archive
verification, ownership, errors, and target selection.

## Exported functions

```mesh
@export("mesh_mobile_echo")
pub fn echo(request :: Bytes) -> Bytes!String do
  Ok(request)
end
```

`@export("c_symbol")` exposes a public function in
`meshc build --artifact staticlib` or `--artifact cdylib`. The symbol must
be a C identifier and the signature exactly `(Bytes) -> Bytes!String`,
without generics, `where`, or guards (E0055). Only exports marked `@display`
(before or after `@export`) may replace either `Bytes` with
`Plaintext<Bytes>` (E0093). See [Plaintext](/docs/type-system/#plaintext).
See [Library Builds](/docs/library-builds/).

## Standard-library module index

Compiler-recognized built-in modules:

| Area | Modules | Detailed guide |
| --- | --- | --- |
| Text and collections | `String`, `List`, `Map`, `Set`, `Tuple`, `Range`, `Queue`, `Iter`, `Regex` | [Standard Library](/docs/stdlib/), [Iterators](/docs/iterators/) |
| Binary and numbers | `Bytes`, `BytesBuilder`, `U64`, `U128`, `I128`, `Checked`, `Math`, `Int`, `Float` | [Standard Library](/docs/stdlib/) |
| Encoding and JSON | `JSON`, `Json`, `Base64`, `Hex` | [Web](/docs/web/), [Standard Library](/docs/stdlib/) |
| System and time | `IO`, `Env`, `File`, `DateTime`, `Monotonic`, `Duration`, `Random`, `Crypto` | [Standard Library](/docs/stdlib/) |
| Secrets and keys | `Secret`, `SecretMap`, `StorageKey`, `X25519PrivateKey`, `SigningPrivateKey`, `MlKemPrivateKey`, `BlindRsaSecretKey` | [Standard Library](/docs/stdlib/) |
| Message content | `Plaintext` | [Type System](/docs/type-system/#plaintext) |
| Host callbacks | `Host` | [Standard Library](/docs/stdlib/), [Library Builds](/docs/library-builds/) |
| Concurrent runtime | `Job`, `Timer`, `Channel`, `Process`, `Test` | [Concurrency](/docs/concurrency/), [Testing](/docs/testing/) |
| Web and sockets | `HTTP`, `Request`, `Ws`, `Http`, `WsClient` | [Web](/docs/web/) |
| Databases | `Sqlite`, `Pg`, `Pool`, `Orm`, `Expr`, `Query`, `Repo`, `Changeset`, `Migration` | [Databases](/docs/databases/) |
| Distribution | `Node`, `Global`, `Continuity`, `Cluster` | [Distributed Actors](/docs/distributed/), [Autonomous Clusters](/docs/autonomous-clusters/) |

`JSON` and `Json` are equivalent. New examples use `Json`.

## Official packages

| Package | Current scope |
| --- | --- |
| `mesh-borsh` | Bounded Borsh readers and writers backed by a native archive |
| `mesh-anchor` | Pure-Mesh Anchor discriminator, owner, and versioned-layout validation |
| `mesh-solana` 0.2 | Typed RPC, account decoders, subscriptions, SPL/Jito helpers, instruction inspection, legacy/v0 unsigned messages, and bounded unsigned simulation |

See [Packages and Registry](/docs/packages/) for public functions, installation,
provenance, and explicit non-goals.

## Toolchain index

| Command | Purpose |
| --- | --- |
| `meshc build` | Compile and link a project as an executable, static library, or dynamic library |
| `meshc init` | Generate hello, clustered, or Todo API starters |
| `meshc deps` | Resolve git and path dependencies and fetch git checkouts |
| `meshc fmt` | Format or check `.mpl` files |
| `meshc lint` | Report deep nesting and other lint findings in `.mpl` files |
| `meshc test` | Run `.test.mpl` tests |
| `meshc guide [topic]` | Read the offline guide embedded in the compiler |
| `meshc skills setup` | Choose coding tools and install the Mesh skill |
| `meshc skills refresh` | Update eligible account copies of the Mesh skill |
| `meshc verify [dir]` | List, prove, or check preservation of [laws and proofs](/docs/laws-and-proofs/) |
| `meshc repl` | Start the LLVM-backed REPL |
| `meshc lsp` | Run the language server over stdio |
| `meshc migrate` | Generate, inspect, apply, or roll back migrations |
| `meshc cluster` | Inspect or control a cluster |
| `meshc proof` | Run repository-owned proof scenarios |
| `meshc update` | Refresh an installer-managed toolchain |
| `meshpkg login` | Store a registry token |
| `meshpkg search` | Search the registry |
| `meshpkg install` | Install the latest release of one package, or the manifest's exact registry dependencies |
| `meshpkg publish` | Publish an immutable package version |
| `meshpkg update` | Refresh the toolchain |

See [Developer Tools](/docs/tooling/) for flags, paths, targets, and
editor integration, [Library Builds](/docs/library-builds/) for
`--artifact staticlib|cdylib`, and
[Environment Variables](/docs/environment-variables/) for the variables the
tools and runtime read.

## Keywords

These words are reserved and cannot name a variable or function:

`actor`, `after`, `and`, `break`, `call`, `case`, `cast`, `continue`, `def`,
`do`, `else`, `end`, `false`, `fn`, `for`, `if`, `impl`, `import`, `in`,
`interface`, `json`, `let`, `link`, `match`, `module`, `nil`, `not`, `or`,
`pub`, `receive`, `return`, `self`, `send`, `service`, `spawn`, `struct`,
`supervisor`, `terminate`, `true`, `type`, `when`, `where`, `while`.

Contextual keywords remain ordinary names elsewhere:

| Word | Position |
| --- | --- |
| `from` | `from Module import name` |
| `as` | After a pattern: `pattern as whole` |
| `deriving` | After a struct or sum type's `end` |
| `resource` | Before a type declaration: `resource Name`, `resource struct Name do ... end` |
| `borrow`, `consume` | Parameter ownership after `::`: `handle :: borrow Handle` |
| `table`, `primary_key`, `timestamps`, `belongs_to`, `has_many`, `has_one` | ORM schema metadata inside a struct |
| `strategy`, `max_restarts`, `max_seconds`, `child`, `start`, `restart`, `shutdown` | Fields of a `supervisor` block and its `child` blocks |
| `cluster`, `native`, `export` | Decorator names after `@` |

### Words from other languages

`alias`, `cond`, `trait`, `trap`, `with`, and `monitor` are ordinary names.

- For aliases and imports: `import` or `from ... import`.
- For conditionals: `if`, `case`, or `match`.
- For traits: `interface`.
- For errors and process failures: `Result`, supervision, links, and monitors.
- For monitoring: `Process.monitor`, `Node.monitor`, or `from Process import monitor`.

## Current intentional limits

- Variables and collections are immutable.
- No module-level `let` (E0080) or standalone expression (E0087) in a build.
  Use a function such as `fn limit() -> Int do 10 end`; the program runs
  `main` and its calls. The REPL retains bindings and runs expressions.
- Definitions belong at module level (E0084 inside functions). Use a local
  closure instead: `let helper = fn x -> x + 1 end`.
- There is no bracket indexing: an index expression is error E0078. Use
  module functions such as `List.get`, `Map.get`, `Tuple.nth`, and
  `Json.array_get`.
- Methods are not generic. Each implementation or default method compiles
  once per implementing type. An interface annotation, implementation
  annotation, or the body must fix each parameter's type (E0082) and a called
  method's return type (E0088, such as an untyped empty list). Top-level
  functions may instead infer generic parameters and compile per argument type.
- Wide integers use checked module functions instead of ordinary literal
  operators.
- `Random` is deterministic, not cryptographic.
- Inbound WebSocket TLS is not exposed at the Mesh source API.
- SQLite is a local/single-node application database.
- Native packages supply prebuilt, exact-target static archives.
- `meshc test --coverage` is explicitly unsupported.
- `mesh-solana` does not sign or submit transactions.
