---
title: Language Basics
description: "Core Mesh syntax and semantics: literals, bindings, functions, patterns, control flow, collections, modules, results, options, and pipes."
---

# Language Basics

Use this guide to write Mesh functions and modules, work with collections, match patterns, and handle errors.

## Variables

Bind immutable variables with `let`:

```mesh
fn main() do
  let name = "Mesh"
  let age = 30
  let pi = 3.14
  let active = true
  println("Hello, ${name}!")
end
```

Use `::` to annotate a variable's type:

```mesh
fn main() do
  let x :: Int = 42
  let greeting :: String = "hello"
  println("${x}: ${greeting}")
end
```

`let` binds inside a function. A module-level `let` is error E0080.
Define a shared constant as a function instead:
`fn max_retries() -> Int do 3 end`.

Annotations are optional when the compiler can infer the type.

To reuse a variable name, bind it again (shadowing):

```mesh
fn main() do
  let x = 1
  let x = x + 1
  println("${x}")
end
```

Destructure a tuple in a binding:

```mesh
fn main() do
  let (name, age) = ("Ada", 36)
  println("#{name} is #{age}")
end
```

A call used as a statement drops its result, so no binding is needed.
In a pattern, `_` skips a part of the value
without binding a name:

```mesh
fn main() do
  let (_, age) = ("Ada", 36)
  println("#{age}")
end
```

### Identifiers

An identifier starts with `_` or a Unicode alphabetic code point.
Subsequent characters may be `_` or any
Unicode alphanumeric code point:

```mesh
let κόσμος = "world"
let 四季 = 4
let _private = true
```

Reserved keywords are exact ASCII words.
`let` starts a binding, but `letπ` is an identifier.

## Comments and Statement Boundaries

Mesh has four comment forms:

```mesh
# A regular line comment
## Documentation for the declaration that follows
##! Documentation for this module

#=
  A block comment.
  #= Block comments can nest. =#
=#
```

Newlines end statements. Separate statements on one line with a semicolon to avoid a parse error:

```mesh
let x = 1; let y = 2
```

Statements continue across newlines inside parentheses, brackets, or braces, after `=` or an infix operator, and before an infix operator (for example, `and ready` or `|> f()`). Leading `-` and `%` instead start a new statement. See [Multi-Line Pipes](#multi-line-pipes).

## Basic Types

Core types and their values:

| Type | Description | Example |
|------|-------------|---------|
| `Int` | Signed machine integer | `42`, `-5`, `0xff` |
| `Float` | Floating-point number | `3.14`, `1.0e6` |
| `String` | UTF-8 text | `"hello"` |
| `Bool` | Boolean value | `true`, `false` |
| `Bytes` | Opaque binary data | `Bytes.from_utf8("hello")` |
| `U64`, `U128`, `I128` | Checked wide protocol integers | `U64.parse("18446744073709551615")` |
| `Json` | A typed JSON value | `json { status: "ok" }` |
| `Atom` | A symbolic value | `:ok`, `:not_found` |
| `Regex` | A compiled regular expression | `~r/[a-z]+/i` |
| `()` / `Unit` | Unit, the absence of a useful value | `()`, `nil` |
| `(A, B)` | Tuple | `(1, "one")` |
| `List<T>` | Immutable sequence | `[1, 2, 3]` |
| `Map<K, V>` | Immutable key-value collection | `%{"a" => 1}` |
| `Set<T>` | Immutable collection of unique values | `Set.new()` |
| `Range` | Integer range value | `Range.new(0, 10)` |
| `Queue<T>` | Immutable first-in, first-out queue | `Queue.new()` |
| `Pid<M>` | Actor identity accepting messages of type `M` | returned by `spawn(...)` |
| `Option<T>` | Optional value | `Some(42)`, `None`; shorthand `Int?` |
| `Result<T, E>` | Success or failure | `Ok(42)`, `Err("failed")`; shorthand `Int!String` |
| `Fun(A) -> B` | Function value | `fn x -> x + 1 end` |

For full-width protocol fields, use `U64`, `U128`, or `I128`. Their modules construct and operate on opaque checked values, not integer literals or arithmetic operators.

### Numeric Literals

Integers use decimal, hexadecimal, binary, or octal notation. Underscores within the digit run after the first digit or radix prefix are ignored, including in `1__2`, `1_`, and `0x_ff`. At least one valid digit is required (`0x_` is E0072):

```mesh
let decimal = 1_000_000
let hex = 0xff_ff
let binary = 0b1111_0000
let octal = 0o777
let scientific = 1.25e3
```

Uppercase prefixes `0X`, `0B`, and `0O` also work. An exponent (`1e3`) makes a literal a `Float`.

The compiler rejects malformed literals (`0x`, `1e`), names invalid digits (`2` in `0b102`), and rejects non-finite float overflow (`1e999`). Float literals can underflow to `0.0` under IEEE 754 rounding, as in `1e-999`. Integers must fit `Int`. The largest is `9223372036854775807` in any radix, so `0xffffffffffffffff` is invalid. You can write the minimum by applying unary `-` directly to the magnitude of 2^63 in any radix, as in `-9223372036854775808` or `-0x8000000000000000`. A parenthesized positive magnitude such as `-(0x8000000000000000)` is out of range (E0072).

### Unit and `nil`

`()` and `nil` both denote Unit, a value that carries no information:

```mesh
fn log_done() do
  println("done")
  nil
end
```

### Atoms and Regular Expressions

An atom starts with `:` followed by a lowercase ASCII letter or underscore. The remaining characters may be `_` or any Unicode letter or digit:

```mesh
let status = :ready
let unit = :millisecond
let mixed = :notFound
```

Atoms support `==`, `!=`, patterns, and map keys.
They print as names (`"#{:ready}"` is `ready`). Both `inspect(:ready)` and `:ready.inspect()` return the quoted name (`"ready"`); `inspect([:ready])` returns `[ready]` and `inspect(Some(:ready))` returns `Some(ready)`.

Atoms work in patterns:

```mesh
fn label(status) -> String do
  case status do
    :ready -> "go"
    :waiting -> "hold"
    _ -> "unknown"
  end
end
```

Regex literals use `~r/.../` with flags `i` (case-insensitive), `m` (multiline), and `s` (dot matches newline):

```mesh
let digits = ~r/\d+/
let name = ~r/^[a-z]+$/im
let matched = Regex.is_match(digits, "item-42")
```

The pattern itself may span physical source lines until an unescaped `/`.
Flags follow the closing delimiter:

```mesh
let two_lines = ~r/^first$
^second$/ms
```

The newline is part of the pattern. The `m` flag changes how
`^` and `$` match within the input. The literal can span
source lines with or without `m`.

### String Interpolation

Interpolate expressions with `#{}` (preferred) or `${}`. Mesh renders the result through its `Display` implementation:

```mesh
fn main() do
  let name = "Mesh"
  let val = 42
  println("Hello, #{name}!")
  println("The answer is #{val}")
  println("Double: #{val * 2}")
end
```

### String Escapes

A backslash starts an escape:

| Escape | Meaning |
|--------|---------|
| `\n`, `\t`, `\r`, `\0` | Newline, tab, carriage return, NUL |
| `\\`, `\"` | Backslash, double quote |
| `\$`, `\#` | A literal `$` or `#`, so `"\#{x}"` is the text `#{x}` rather than an interpolation |
| `\u{1F389}` | The Unicode character with that hexadecimal code point (1 to 6 digits) |

Other escapes (such as `\q`) and malformed `\u{...}` cause compile errors.

```mesh
fn main() do
  let price = 5
  println("tab:\t| quote: \" | literal: \#{price} | emoji: \u{1F389}")
end
```

### Heredoc Strings

Use `"""..."""` for a multiline string (heredoc).
Heredocs support interpolation, unescaped quotes, and newlines
until the closing triple quote:

```mesh
fn main() do
  let id = 42
  let name = "Alice"
  let body = """
    {"id": #{id}, "name": "#{name}"}
    """
  println(body)
end
```

Mesh trims heredocs as follows:

- The newline right after the opening `"""` is dropped.
- Mesh drops a final line containing only the closing delimiter's indentation, including its newline.
- The compiler removes up to the closing delimiter's leading space/tab count from each content line, counting each space or tab as one character. Lines with less indentation lose all of their leading spaces and tabs; deeper indentation is kept. Above, the body is `{"id": 42, "name": "Alice"}`.
- Escapes are processed and checked as in ordinary strings.
- A Windows line ending (`\r\n`) in the source becomes `\n`.
- In a run of more than three quotes, the last three close the heredoc, so it can end with a quote: `"""say "hi""""` is `say "hi"`.

Heredoc `case` patterns are trimmed the same way. Use heredocs for SQL and other multiline text. For JSON objects, prefer [JSON literals](#json-literals).

### Type Inference

Mesh infers local types from usage. See [Type Inference](/docs/type-system/#type-inference) for the rules.

```mesh
fn main() do
  let x = 42          # inferred as Int
  let name = "Mesh"   # inferred as String
  let flag = true     # inferred as Bool
  println("${x} ${name} ${flag}")
end
```

### Boolean Logic

Use `and`, `or`, and `not` (or `&&`, `||`, and `!`):

```mesh
fn main() do
  let t = true
  let f = false
  if t and not f do
    println("logic works")
  end
end
```

### Operators and Precedence

Operators, from lowest to highest precedence (binary infix operators are left-associative):

| Group | Operators |
|-------|-----------|
| Pipes | `\|>`, `\|N>` |
| Boolean or | `or`, `\|\|` |
| Boolean and | `and`, `&&` |
| Equality | `==`, `!=` |
| Ordering | `<`, `>`, `<=`, `>=` |
| Range | `..` |
| Concatenation | `<>`, `++` |
| Addition | `+`, `-` |
| Multiplication | `*`, `/`, `%` |
| Prefix | `-`, `not`, `!` |
| Postfix | calls, field access, `?` |

`<>` and `++` both join two strings or two lists of the same type. `a..b` builds a `Range`. Comparisons do not chain mathematically: `1 < 2 < 3` groups as `(1 < 2) < 3`, which is a type error. Write `1 < 2 and 2 < 3` instead. Use parentheses to make grouping explicit.

### Integer and Float Arithmetic

`Int` arithmetic follows these rules:

- `/` truncates toward zero: `-7 / 2` is `-3`.
- `%` takes the sign of the dividend: `-7 % 2` is `-1` and `7 % -2` is `1`.
- Dividing by zero with `/` or `%` is a runtime error that [panics](#panics).
- The one overflowing division, `-9223372036854775808 / -1`, wraps to `-9223372036854775808`.
- `+`, `-`, `*` and negation wrap on overflow in two's complement:
  `9223372036854775807 + 1` is `-9223372036854775808`. The `Checked`
  functions ([Standard Library](/docs/stdlib/#checked-integer-arithmetic))
  return overflow as an error instead.

`Float` follows IEEE 754. `0.0 / 0.0` is NaN, `1.0 / 0.0` is infinity, and NaN is unequal to every value, including itself. `Float.to_int`, `Math.floor`, `Math.ceil`, and `Math.round` saturate to the nearest `Int` limit for out-of-range inputs and return `0` for NaN.

Float `%` computes truncating remainder (`fmod`), taking the dividend's sign; a zero divisor or an infinite dividend yields NaN.

Arithmetic and comparisons do not implicitly mix `Int` and `Float` (E0001). Convert explicitly with `Float.from` or `Int.to_float`.

**Float comparison.** The operators `==`, `!=`, `<`, `<=`, `>`, and `>=`
on two `Float` values retain IEEE semantics: signed zeros are equal, and
all four relational operators return false if either operand is NaN.

In contrast, `compare(a, b)`, `a.compare(b)`, and `Ord.compare(a, b)` use
IEEE 754 total ordering. From least to greatest, values are ordered as
negative NaNs, negative infinity, negative finite values, `-0.0`, `0.0`,
positive finite values, positive infinity, and positive NaNs. NaNs of
each sign are ordered by their signaling/quiet bit and payload (ascending
for positive NaNs, descending for negative NaNs).
`compare(a, b) == Equal` means the binary64 encodings are identical.
`lt(a, b)`, `a.lt(b)`, and `Ord.lt(a, b)` test whether `a` precedes `b`
in this total order.

This is a compatibility change: previously direct `compare` collapsed
NaNs and signed zeros, and qualified `Ord.compare` disagreed on NaNs.
For example, `compare(-0.0, 0.0)` now returns `Less`, even though
`-0.0 == 0.0` is true. A NaN compares `Equal` to itself, even though it
is not equal to itself under `==`. Use `compare` rather than raw Float
relational operators when an algorithm needs total ordering. Equality
and hashing are unchanged. [Derived and generic ordering](/docs/type-system/#built-in-traits)
uses the same total comparison for Float fields.

## Functions

Declare a function with `fn`, a name, parameters, and a `do...end` body:

```mesh
fn add(a :: Int, b :: Int) -> Int do
  a + b
end

fn greet(name :: String) -> String do
  "Hello, ${name}!"
end

fn main() do
  println("${add(10, 20)}")
  println(greet("Mesh"))
end
```

The last expression is the return value. Use `return` for early exits.

`def` is an exact synonym for `fn` on named functions:

```mesh
def greet(name :: String) -> String do
  "Hello, #{name}!"
end
```

A zero-parameter declaration can omit parentheses. `fn version do 3 end` defines `version()`.

### One-Line Functions

Use `=` for an expression body:

```mesh
fn double(x) = x * 2
fn square(x :: Int) -> Int = x * x

fn main() do
  println("${double(21)}")
  println("${square(6)}")
end
```

### Generic Functions and Bounds

Declare type parameters after the function name:

```mesh
fn identity<T>(value :: T) -> T do
  value
end

fn main() do
  println("#{identity(42)}")
  println(identity("mesh"))
end
```

Use a `where` clause when an operation requires a trait:

```mesh
fn render<T>(value :: T) -> String where T: Display do
  value.to_string()
end
```

Separate bounds with commas (`where T: Display, U: Eq`). See [Generics and Trait Bounds](/docs/type-system/#generics-and-trait-bounds).

### Keyword Arguments

A run of `name: value` arguments at the end of a call is collected into one final `Map` argument:

```mesh
fn request(path :: String, options :: Map<String, String>) -> String do
  path
end

let result = request("/events", method: "POST", content_type: "application/json")
```

Positional arguments come first. Keyword arguments pass a map, not default or reordered parameters.

### Multi-Clause Functions

Function clauses match argument patterns:

```mesh
fn fib(0) = 0
fn fib(1) = 1
fn fib(n) = fib(n - 1) + fib(n - 2)

fn to_string(true) = "yes"
fn to_string(false) = "no"

fn main() do
  println("${fib(10)}")
  println(to_string(true))
  println(to_string(false))
end
```

The first matching clause runs. Clauses for the same name and arity must be consecutive. An unguarded catch-all before later clauses of a named function is an error (E0022). Other shadowed clauses, such as duplicate specific clauses, warn (W0001).

Parameters accept any [pattern](#pattern-forms). Clauses also support `do...end` bodies:

```mesh
type Shape do
  Circle(Int)
  Square(Int)
end

fn area(Circle(r)) = r * r * 3
fn area(Square(w)) = w * w

fn len([]) = 0
fn len(_ :: rest) = 1 + len(rest)

fn size_label(1 | 2) = "small"
fn size_label(_) = "large"

fn pick((a, _), true) = a
fn pick((_, b), false) = b

fn fact(0) do
  1
end
fn fact(n) do
  n * fact(n - 1)
end
```

In parameters, `:: Type` annotates a name or pattern (`n :: Int`, `0 :: Int`, `(a, b) :: (Int, String)`). Before a lowercase name, `_`, or list pattern, `::` makes a cons pattern (`_ :: rest`). The ownership modifiers `borrow` and `consume` still form annotations (`r :: borrow Handle`).

Functions can share a name at different arities. A call selects by argument count, including any piped value:

```mesh
fn area(r) = r * r * 3
fn area(w, h) = w * h

fn main() do
  println("${area(2)} ${area(3, 4)} ${3 |> area(4)}")
end
```

To pass an overloaded function as a value, use a closure such as `fn r -> area(r) end`.

### Guard Clauses

Function clauses accept [`when` guards](#guards):

```mesh
fn abs(n) when n < 0 = -n
fn abs(n) = n

fn classify(n) when n > 0 = "positive"
fn classify(n) when n < 0 = "negative"
fn classify(n) = "zero"

fn main() do
  println("${abs(-5)}")
  println(classify(10))
  println(classify(-3))
  println(classify(0))
end
```

### Direct Tail Recursion

A direct call to the current function in tail position is lowered to a loop rather than growing the call stack:

```mesh
fn sum_to(n :: Int, total :: Int) -> Int do
  if n <= 0 do
    total
  else
    sum_to(n - 1, total + n)
  end
end
```

Tail positions include the last expression of blocks, `if` branches, `case` or `match` arms, `let` continuations, explicit `return`, and actor receive arms or timeouts. Mutual recursion and self-calls followed by more work still grow the stack.

### Closures

Write an anonymous function (closure) with `fn...end`:

```mesh
fn main() do
  let factor = 3
  let triple = fn(x :: Int) -> x * factor end
  println("${triple(7)}")
  println("${triple(10)}")
end
```

Closures capture surrounding variables. A closure bound with `let` is polymorphic, like a named function. See [Type Inference](/docs/type-system/#type-inference). Closure forms:

- Arrow: `fn x -> x * 2 end`
- Block: `fn x do ... end`
- No arguments: `fn -> 42 end` or `fn do ... end`
- Multiple clauses: `fn 0 -> "zero" | n -> "non-zero" end`. Unlike a named function, a multi-clause closure with an unguarded catch-all before later clauses reports W0001 for the unreachable clauses.
- Tuple destructuring: `fn ((key, value)) -> "#{key}=#{value}" end`, for pairs from `Map.to_list`. By contrast, `fn (key, value) -> ... end` takes two parameters.

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]

  # Arrow syntax
  let doubled = list |> map(fn x -> x * 2 end)

  # Do-end syntax for multi-line bodies
  let processed = map(list, fn x do
    let doubled = x * 2
    let incremented = doubled + 1
    incremented
  end)

  println("${doubled}")
  println("${processed}")
end
```

A trailing `do |params| ... end` closure becomes the last call argument:

```mesh
fn with_value(value :: Int, block :: Fun(Int) -> Int) -> Int do
  block(value)
end

let result = with_value(10) do |value|
  value * 2
end
```

The same syntax works after a method call or pipe:

```mesh
let doubled = [1, 2, 3].map() do |x|
  x * 2
end

let labels = [1, 2] |> List.map() do |n|
  "item #{n}"
end
```

The heads of `if`, `while`, `case`, and `for` never take trailing closures. In `if ready(x) do`, `do` opens the branch body.

A callable parameter of type `Fun(...) -> ()` accepts a function of any return type and discards its result:

```mesh
fn each_twice(f :: Fun(Int) -> ()) do
  f(1)
  f(2)
end

fn main() do
  each_twice(fn n -> println("#{n}") end)
  each_twice(fn n -> n * 2 end)
end
```

## Pattern Matching

`case` (also `match`) runs the first matching arm whose guard, if any, is true:

```mesh
fn describe(x :: Int) -> String do
  case x do
    0 -> "zero"
    1 -> "one"
    _ -> "other"
  end
end

fn main() do
  println(describe(0))
  println(describe(1))
  println(describe(42))
end
```

`_` matches anything. Adjacent `case` or `match` arms must be separated by a newline or `;`: `case x do 0 -> "zero"; _ -> "other" end`. If an older compiler accepted arms on the same line without a separator, insert a newline or `;` before each following arm.

The compiler rejects non-exhaustive matches and warns about redundant arms. Guarded arms do not count toward exhaustiveness. E0012 reports representative missing patterns and may use `_` to summarize uncovered subfields. W0001 reports unreachable whole arms, not duplicate alternatives inside a single or-pattern. Match each variant explicitly to catch future additions, or use `_` to cover them too.

### Arm Bodies

Write one expression after `->`, or a block with `-> do...end` or indentation on the next line. The last expression is the arm's value. Use `return` to exit the function early:

```mesh
fn score(o :: Option<Int>) -> Int do
  let points = case o do
    Some(n) when n > 100 -> do
      let capped = 100
      capped
    end
    Some(n) ->
      let doubled = n * 2
      doubled + 1
    None -> return 0
  end
  points * 10
end
```

### Pattern Forms

Supported patterns:

| Pattern | Meaning |
|---------|---------|
| `_` | Match anything without binding it |
| `name` | Match anything and bind it (an identifier that does not start with an uppercase code point, for example `name`, `四季`, or `_private`) |
| `42`, `-1`, `"ok"`, `:ok`, `true`, `nil` | Literal pattern |
| `(left, right)` | Tuple pattern |
| `Point { x: 0, y }`, `Geo.Point { x }` | Struct pattern: `field: pattern` matches a field, a field alone binds it, and fields left out match anything |
| `Some(value)`, `Result.Ok(value)`, `None` | Constructor pattern; a name starting with an uppercase code point is always a constructor, and an unknown one is an error. In a case or match arm with `->`, a bare payload-bearing constructor such as `Some` ignores all payload fields. |
| `head :: tail` | Match a non-empty list as its head and tail |
| `[]`, `[first, second]` | Match a list of exactly that length, element by element |
| `left \| right` | Or-pattern; both sides must bind the same names |
| `pattern as whole` | Match a pattern and also bind the complete value |

```mesh
fn describe_pair(value) -> String do
  case value do
    (0, y) -> "on y axis at #{y}"
    (x, 0) -> "on x axis at #{x}"
    (x, y) as _point when x == y -> "diagonal at #{x}"
    _ -> "other"
  end
end
```

`[]` and `head :: tail` together cover every list:

```mesh
fn describe(xs :: List<Int>) -> String do
  case xs do
    [] -> "empty"
    [only] -> "one: #{only}"
    first :: rest -> "starts with #{first}, #{List.length(rest)} more"
  end
end
```

Struct patterns can nest inside constructors, tuples, or other struct patterns:

```mesh
struct Point do
  x :: Int
  y :: Int
end

fn quadrant(p :: Point) -> String do
  case p do
    Point { x: 0, y: 0 } -> "origin"
    Point { x: 0 } | Point { y: 0 } -> "on an axis"
    Point { x, y } when x > 0 and y > 0 -> "first quadrant"
    _ -> "elsewhere"
  end
end

fn manhattan(Point { x, y }) = x + y
```

Struct patterns that match every value also work in `let` and `for`: `let Point { x, y } = p`.

### Matching on Constructors

Match sum type constructors by name:

```mesh
type Color do
  Red
  Green
  Blue
end

fn color_name(c :: Color) -> String do
  case c do
    Red -> "red"
    Green -> "green"
    Blue -> "blue"
  end
end

fn main() do
  let c = Red
  println(color_name(c))
end
```

Qualify variants with their type or module:

```mesh
case result do
  Result.Ok(value) -> value
  Result.Err(_) -> 0
end
```

### Guards

In `case`, `match`, `receive`, function clauses, and multi-clause closures, `when` adds any `Bool` expression. It may use names bound by the pattern, such as `n when n * 2 > limit` or `s when String.length(s) > 3`. In a `case` or `match` arm with an or-pattern, alternatives are tried left to right. The guard runs for each matching alternative; if it is false, later alternatives are tried before the next arm.

```mesh
case score do
  n when n >= 90 -> "excellent"
  n when n >= 60 -> "passing"
  _ -> "retry"
end
```

### Matching on Results

Use `case` to match `Ok` and `Err`:

```mesh
fn safe_divide(a :: Int, b :: Int) -> Int!String do
  if b == 0 do
    return Err("division by zero")
  end
  Ok(a / b)
end

fn main() do
  let r = safe_divide(10, 2)
  case r do
    Ok(val) -> println("Result: ${val}")
    Err(msg) -> println("Error: ${msg}")
  end
end
```

See [Error Handling](#error-handling).

## Control Flow

### If/Else

`if` returns the selected branch's value:

```mesh
fn max(a :: Int, b :: Int) -> Int do
  if a > b do
    a
  else
    b
  end
end

fn main() do
  println("${max(10, 20)}")
end
```

Without `else`, `if` has type `()` and runs only for its effects.

Chain conditions with `else if`. The whole chain closes with a single `end`:

```mesh
fn sign(n :: Int) -> String do
  if n < 0 do
    "negative"
  else if n == 0 do
    "zero"
  else
    "positive"
  end
end
```

### For Loops

Loop over a range or collection with `for...in`:

```mesh
fn main() do
  # Iterate over a range (0 through 4)
  for i in 0..5 do
    println("${i}")
  end
end
```

`start..end` excludes the end. `0..5` yields 0 through 4. `1..5` builds the same value as `Range.new(1, 5)`.

Loop over a list:

```mesh
fn main() do
  let names = ["Alice", "Bob", "Charlie"]
  for name in names do
    println("Hello, ${name}!")
  end
end
```

#### Filter Clauses

Add a `when` clause to filter elements during iteration:

```mesh
fn main() do
  let evens = for i in 0..10 when i % 2 == 0 do
    i
  end
  for e in evens do
    println("${e}")
  end
end
```

Every `for` returns a list of body results, even when used for effects. See [for...in Sources](/docs/iterators/#for-in-sources) for supported inputs.

#### Destructuring Loop Variables

Tuple or struct patterns destructure each element, just as in `let`. A map supplies a `(key, value)` pair:

```mesh
fn main() do
  let pairs = [(1, "one"), (2, "two")]
  for (n, name) in pairs when n > 1 do
    println("#{n} is #{name}")
  end
  for (word, count) in %{"a" => 1} do
    println("#{word}: #{count}")
  end
  for (i, item) in List.enumerate(["x", "y"]) do
    println("#{i}: #{item}")
  end
end
```

#### Map Iteration

Use `{key, value}` or a tuple pattern for map entries. A single name (`for fruit in stock`) binds keys only:

```mesh
fn main() do
  let stock = %{"apples" => 10, "pears" => 20}
  let labels = for {fruit, count} in stock do
    "#{count} #{fruit}"
  end
  println("#{labels}")   # [10 apples, 20 pears]
end
```

### While Loops

`while` repeats while its condition is true:

```mesh
fn main() do
  while true do
    println("loop ran")
    break
  end
  println("after loop")
end
```

### Break and Continue

Use `break` to exit a loop early and `continue` to skip to the next iteration:

```mesh
fn main() do
  # break exits the loop
  while true do
    println("before break")
    break
  end
  println("after loop")

  # continue skips the rest of the current iteration
  let result = for x in [1, 2, 3, 4, 5] when x > 1 do
    if x == 3 do
      continue
    end
    x
  end
  for r in result do
    println("${r}")
  end
end
```

## Pipe Operator

`|>` passes the left value as the first argument of the function on the right:

```mesh
fn double(x :: Int) -> Int do
  x * 2
end

fn add_one(x :: Int) -> Int do
  x + 1
end

fn main() do
  # Without pipes (nested, reads inside-out)
  let a = add_one(double(5))

  # With pipes (chained, reads left-to-right)
  let b = 5 |> double |> add_one

  println("${a}")
  println("${b}")
end
```

Both `a` and `b` equal `11`.

### Pipes with Closures

Pipe a list through functions that accept closures:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]

  let doubled = list |> map(fn x -> x * 2 end)
  let filtered = doubled |> filter(fn x -> x > 4 end)
  let sum = reduce(filtered, 0, fn acc, x -> acc + x end)

  println("${sum}")
end
```

### Slot Pipe Operator

The slot pipe `|N>` inserts the left-hand value at argument position N.
This example prints `left:middle:right`.

```mesh
fn format_three(left :: String, middle :: String, right :: String) -> String do
  "${left}:${middle}:${right}"
end

fn main() do
  "middle" |2> format_three("left", "right") |> println()
end
```

Omit the argument at the chosen slot. A placeholder with plain `|>`, as in `"middle" |> format_three("left", _, "right")`, supplies an extra argument (E0003). Run `meshc guide syntax` for offline examples.

### Multi-Line Pipes

Split pipe chains across lines with `|>` at the end or start of a line:

```mesh
fn double(x :: Int) -> Int do
  x * 2
end

fn add_one(x :: Int) -> Int do
  x + 1
end

fn negate(x :: Int) -> Int do
  -x
end

fn main() do
  # Trailing form: |> at the end of each line
  let result = 5 |>
    double |>
    add_one |>
    negate

  # Leading form: |> at the start of continuation lines
  let result2 = 5
    |> double
    |> add_one
    |> negate

  println("#{result}")
  println("#{result2}")
end
```

Both forms compile like the single-line version. For example, an HTTP router:

```mesh
fn main() do
  let router = HTTP.router()
    |> HTTP.on_post("/api/events", handle_event)
    |> HTTP.on_get("/api/issues", handle_issues)
    |> HTTP.on_get("/api/dashboard", handle_dashboard)
end
```

## Error Handling

A fallible function returns `T!E` (`Result<T, E>`). `Ok(value)` holds a success of type `T`, and `Err(error)` holds a failure of type `E`:

```mesh
fn safe_divide(a :: Int, b :: Int) -> Int!String do
  if b == 0 do
    return Err("division by zero")
  end
  Ok(a / b)
end
```

### The Try Operator

Postfix `?` unwraps `Ok(value)` or `Some(value)`. On `Err(error)` or `None`, it returns early from the enclosing function:

```mesh
fn step1(x :: Int) -> Int!String do
  if x < 0 do
    return Err("negative input")
  end
  Ok(x * 2)
end

fn step2(x :: Int) -> Int!String do
  if x > 100 do
    return Err("too large")
  end
  Ok(x + 1)
end

fn pipeline(x :: Int) -> Int!String do
  let a = step1(x)?
  let b = step2(a)?
  Ok(b)
end

fn main() do
  let r = pipeline(10)
  case r do
    Ok(val) -> println("${val}")
    Err(msg) -> println(msg)
  end
end
```

After a pipe, `?` applies to the entire call. `x |> step1()?` is `(x |> step1())?`. Chain calls as `x |> step1()? |> step2()?`.

The enclosing function or closure must return the same kind of container (`Result` or `Option`). `main` returns Unit, so handle errors there with `case`. Using `?` on a `Result` in a function or closure without a declared return type infers `Result`, so other returns must also be `Ok(...)` or `Err(...)`.

Inside an actor body, `?` unwraps `Some` or `Ok` and continues. On `None` or `Err`, it ends the actor normally without running later statements.

For a different enclosing error type, Mesh converts the error through a matching `From<SourceError>` implementation. See [From/Into Conversion](/docs/type-system/#from-into-conversion).

Example with `Option`:

```mesh
fn first_positive(values :: List<Int>) -> Int? do
  let value = List.find(values, fn n -> n > 0 end)?
  Some(value)
end
```

### Handling Results with Pattern Matching

Use `case` to handle both success and error cases:

```mesh
fn safe_divide(a :: Int, b :: Int) -> Int!String do
  if b == 0 do
    return Err("division by zero")
  end
  Ok(a / b)
end

fn main() do
  let r = safe_divide(10, 0)
  case r do
    Ok(val) -> println("Result: ${val}")
    Err(msg) -> println("Error: ${msg}")
  end
end
```

A pattern-only arm passes its matched value through. `Ok(value)` means `Ok(value) -> Ok(value)`. Here the success stays the same while the error type changes:

```mesh
fn error_length(r :: Int!String) -> Int!Int do
  case r do
    Ok(value)
    Err(message) -> Err(String.length(message))
  end
end
```

Pattern-only arms support bindings, nested constructors (`Some(Ok(value))`), literals (`Ok(true)`), nullary constructors (`None`), and guards. Patterns such as `_` or a bare payload-bearing constructor (such as `Ok`) do not identify a whole value and require `->` (E0056).

### Panics

For an unrecoverable failure, call `panic(message)`. Its type is `String -> Never`, so it fits any branch (`None -> panic("not a port: #{text}")`). It reports the message as R0001 on standard error, with the line and column if known. A panic ends the current actor, which a supervisor can restart, or the program in `main` (exit status 101). See [Standard Library](/docs/stdlib/#strings).

Out-of-range `List.get`, missing keys in `Map.get`, unmatched function calls, and integer division by zero also panic. Stack overflow instead ends the program with R0002. [Direct tail recursion](#direct-tail-recursion) runs as a loop without growing the stack.

## Modules

Built-in modules such as `String`, `List`, and `Map` need no import. Call their functions with dot notation:

```mesh
fn main() do
  let n = String.length("test")
  println("${n}")
end
```

A source file is a module named by its path. Mesh converts each directory and the file name to PascalCase and joins them with dots. The root entry file, `main.mpl`, is unnamed in ordinary source imports.

```text
main.mpl                  entry point
geo/shapes.mpl            Geo.Shapes
lib/linear_algebra.mpl    Lib.LinearAlgebra
lib/main.mpl              Lib.Main
main/helpers.mpl          Main.Helpers
```

Neither `import Main` nor `from Main import name` can import the root entry
file, even if the declarations are public and the imports form no cycle
(`E0031`). A named module with `Main` as part of its path is still importable.
If existing code imported definitions from the root entry file, move those
definitions into a named module (for example, `shared.mpl`) and import that
module from both the entry file and other callers.

`import` exposes a module under its last path segment. Qualified names work in type annotations, struct literals, constructors and patterns, and `impl` headers (`impl Shapes.Describe for Shapes.Point`):

```mesh
import Geo.Shapes

fn area(s :: Shapes.Shape) -> Int do
  case s do
    Shapes.Circle(r) -> r * r * 3
    Shapes.Square(w) -> w * w
  end
end

fn main() do
  let p :: Shapes.Point = Shapes.Point { x: 1, y: 2 }
  println("#{p.x} #{area(Shapes.Circle(2))}")
end
```

Import public names directly with `from`:

```mesh
from String import length

fn main() do
  let n = length("test")
  println("${n}")
end
```

Selective imports resolve the full path, so `from Billing.Policy import invoice` and `from Support.Policy import escalate` select from different modules. Separate names with commas, or wrap a multiline list in parentheses.

```mesh
from Geometry import (
  Point,
  distance,
  translate,
)
```

Both `import Module` and `from Module import name` also make the module's public structs, sum types and their variants, and type aliases available by their unqualified names, even when the selective import does not list those types.

Glob imports are not supported. Private names cannot be imported. A selective import of a private function reports E0035. A qualified call to a private function reports E0074 because private functions are not exported.

Public interfaces from other project modules can be used without an import. Mesh adds an implicit dependency on the interface's module so it can check that module first. If the dependency would create a cycle, Mesh skips the edge. An `impl` whose interface is then unavailable reports E0071 at the interface name. Move the interface to a module that does not depend on the implementing module, or remove the reverse dependency. Cycles made of explicit imports report M0201 instead.

Public function base names, plus all struct, sum type, interface, actor, service, and supervisor names (even private), are project-wide. A public function can be overloaded by arity in its own module, but another module cannot declare a public function with the same base name, even at a different arity. Conflicts report both definitions. Identical structs or sum types in different modules are allowed.

Declare an explicit module with `module...do...end` and export names with `pub`:

```mesh
pub module Geometry do
  pub struct Point do
    x :: Float
    y :: Float
  end

  pub fn origin() -> Point do
    Point { x: 0.0, y: 0.0 }
  end

  fn internal_helper() -> Int do
    0
  end
end
```

Import a module block even in its own file. Its declared name is independent of the path (`module Billing` in `lib/helpers.mpl` is `Billing`). A block and file module cannot share a name. E0081 identifies missing imports. Without `pub`, only the defining file can import the block:

```mesh
import Billing

module Billing do
  pub fn total(items :: List<Int>) -> Int do
    List.reduce(items, 0, fn acc, item -> acc + item end)
  end
end

fn main() do
  println("${Billing.total([1, 2, 3])}")
end
```

`pub` is available on functions, modules, structs, interfaces, supervisors, sum types, type aliases, and resources (`pub resource`; see [Resource Types](/docs/type-system/#resource-types)). Actors, services, impl blocks, imports, and local bindings are not declared `pub`.

### Standard Library Modules

Common built-in modules (see [Standard Library](/docs/stdlib/) for the full reference):

| Module   | Purpose                     | Example                          |
|----------|-----------------------------|----------------------------------|
| `List`   | List operations             | `List.length(xs)`, `List.get(xs, 0)` |
| `Map`    | Key-value maps              | `Map.new()`, `Map.put(m, k, v)` |
| `Set`    | Unique value sets           | `Set.new()`, `Set.add(s, v)`    |
| `String` | String manipulation         | `String.length(s)`              |

### Working with Lists

Create lists with literals or the `List` module:

```mesh
fn main() do
  # List literal
  let xs = [1, 2, 3]
  let len = List.length(xs)
  println("${len}")

  # Access by index
  let first = List.get(xs, 0)
  println("${first}")
end
```

### Working with Maps

Build a map with `Map.new` and `Map.put`:

```mesh
fn main() do
  let m = Map.new()
  let m = Map.put(m, 1, 10)
  let m = Map.put(m, 2, 20)
  let m = Map.put(m, 3, 30)

  for {k, v} in m do
    println("${k}: ${v}")
  end
end
```

`Map.put` returns a new map. Mesh collections are immutable.

Map literals use `%{key => value}`:

```mesh
fn main() do
  let scores = %{"Ada" => 10, "Lin" => 9}
  println("#{Map.size(scores)}")
end
```

### Method-Call Syntax

Call `String`, `Int`, `Float`, `Bytes`, `List`, `Map`, `Set`, `Range`, `Option`, and `Result` functions as methods. `value.fn(args)` means `Module.fn(value, args)`:

```mesh
fn main() do
  let xs = [1, 2, 3]
  let m = %{"a" => 1}.put("b", 2)
  println("#{xs.contains(2)} #{m.get("b")} #{m.size()} #{"mesh".length()}")
end
```

An interface method of the same name takes precedence over the module function.

## Function Decorators

`@cluster`, `@native`, and `@export` have compiler-defined behavior at function boundaries. They are not general-purpose annotations.

### `@cluster`

`@cluster` declares runtime-owned clustered work. It uses `[cluster].default_replicas` from the manifest, or two total copies by default. `@cluster(N)` requests N total copies:

```mesh
@cluster
pub fn refresh_cache() -> Int do
  1
end

@cluster(3)
pub fn rebuild_index() -> Int do
  3
end
```

The target must be a public, non-overloaded function. The old `clustered(work)` spelling is unsupported. See [Autonomous Clusters](/docs/autonomous-clusters/) for deployment and runtime policy.

### `@native`

`@native("symbol")` declares a Mesh signature implemented by a symbol in a checksum-verified static library:

```mesh
@native("mesh_math_add")
pub fn add(left :: Int, right :: Int) -> Int

@native("mesh_decode")
pub fn decode(input :: Bytes) -> Bytes!String
```

A native declaration:

- must be `pub` and have no Mesh body;
- must give every parameter and the return value an explicit type;
- cannot have generic parameters, a `where` clause, or a guard;
- can pass `Int`, `Float`, `Bool`, `String`, `Bytes`, `U64`, `U128`, and `I128`;
- can additionally return `Option` or `Result` containing supported ABI values.

The package's `[native]` manifest entry selects ABI version 1 bindings and a SHA-256-pinned archive for the exact target. The package manager never executes a native build script.

### `@export`

`@export("c_symbol")` makes a Mesh function callable from a host program when the project is built as a library with `meshc build --artifact staticlib` or `--artifact cdylib`:

```mesh
@export("mesh_mobile_echo")
pub fn echo(request :: Bytes) -> Bytes!String do
  Ok(request)
end
```

An exported function must be `pub`, its symbol must be a C identifier, and its signature must be exactly `(Bytes) -> Bytes!String`, with no generic parameters, `where` clause, or guard. Any other declaration is an error (E0055). See [Library Builds](/docs/library-builds/) for building and calling the library.

## JSON Literals

Construct JSON objects with `json { }`:

```mesh
# Simple object literal
let response = json { status: "ok", count: 42 }
# response has type Json and encodes as {"status":"ok","count":42}

# Multi-line (same result)
let event = json {
  issue_id: issue_id,
  severity: "high"
}
```

Keys are bare identifiers, and values are Mesh expressions serialized by type:

| Mesh type | JSON output |
|-----------|-------------|
| `String`  | `"quoted string"` |
| `Int`     | `42` (unquoted number) |
| `Float`   | `3.14` (unquoted); NaN and positive or negative infinity encode as `null` |
| `Bool`    | `true` / `false` |
| `nil`     | `null` |
| `Option<T>` | `null` (None) or the value (Some) |
| `List<T>` | JSON array |
| Struct with `deriving(Json)` | nested JSON object |

Nested JSON objects embed without double-encoding:

```mesh
let inner = json { code: 200 }
let outer = json { result: inner, ok: true }
# outer is: {"result":{"code":200},"ok":true}
```

`json { }` returns `Json`. A `Json` passed to a `String` parameter becomes its JSON text:

```mesh
HTTP.response(200, json { status: "ok", affected: n })
HTTP.response(401, json { error: "unauthorized" })
Ws.broadcast(room, json { id: record_id })
```

Literals and `Json.parse` values work with `Json` functions such as `Json.object_get`, nest in other literals, and interpolate as JSON text. Outside interpolation or a `String` argument, use `Json.encode(value)` to obtain a string (for example, to return one or store it in a `List<String>`).

> Keys cannot be reserved keywords such as `type`, `fn`, or `let`. Use heredoc strings for objects with keyword-named fields.

## Type Aliases

Give an existing type a name without creating a distinct type or requiring conversion:

```mesh
type Url = String
type Count = Int

fn fetch(url :: Url) -> String do
  url
end

fn main() do
  let u :: Url = "https://example.com"
  println(fetch(u))
end
```

### Exported Type Aliases

Use `pub type` to share aliases across modules. Aliases can also be generic (`type Pair<A, B> = (A, B)`). See [Type Aliases](/docs/type-system/#type-aliases) for complete examples of imported and generic aliases.

## What's Next?

- [Type System](/docs/type-system/) -- structs, sum types, traits, and advanced type features
- [Iterators](/docs/iterators/) -- lazy iterator pipelines, combinators, and collection materialization
- [Concurrency](/docs/concurrency/) -- actors, message passing, supervision trees, and services
- [Syntax Cheatsheet](/docs/cheatsheet/) -- quick reference for all Mesh syntax
