---
title: Type System
description: "Static typing and inference in Mesh: generics, enums, traits, aliases, annotations, and compile-time safety."
---

# Type System

Mesh uses Hindley-Milner-style static typing, with inference, unification, let polymorphism, algebraic data types, and trait constraints. Annotate public and native signatures to make their contracts explicit.

## Core Type Forms

| Type form | Meaning |
|-----------|---------|
| `Int`, `Float`, `Bool`, `String` | Literal scalar types |
| `Bytes` | Opaque binary data |
| `U64`, `U128`, `I128` | Checked wide protocol integers |
| `Json` | Typed JSON value, implicitly compatible with `String` at call sites |
| `Atom`, `Regex` | Symbol and compiled-regex values |
| `()` / `Unit` | Unit. Both `()` and `nil` denote the unit value. |
| `(A, B)` | Tuple |
| `Fun(A, B) -> R` | Function |
| `List<T>`, `Map<K, V>` | Parametric collections |
| `Set<T>` | Immutable set of unique values |
| `Range` | Integer range value |
| `Queue<T>` | Immutable first-in, first-out queue |
| `Option<T>` / `T?` | Optional value |
| `Result<T, E>` / `T!E` | Success or failure |
| `Pid<M>` | Actor identity whose mailbox accepts `M` |

`U64`, `U128`, and `I128` are opaque checked values. Construct them through their modules, not literals. Their arithmetic returns `Result` on overflow or underflow.

The `?` and `!` suffixes also work on tuples. `(Int, String)?` is `Option<(Int, String)>`, and `(Int, Int)!String` is `Result<(Int, Int), String>`.

In an annotation for non-indexed generic types and aliases such as `List` and `Pair`, you can omit all type arguments and leave them to inference. For example, `xs :: List` infers the element type. For `type Pair<A, B> = (A, B)`, `p :: Pair` infers both arguments, but `p :: Pair<Int>` is an error (E0085).

## Type Inference

The compiler infers local types from usage:

```mesh
fn main() do
  let x = 42           # inferred as Int
  let name = "hello"   # inferred as String
  let pi = 3.14        # inferred as Float
  let active = true    # inferred as Bool
  println("${x} ${name} ${pi} ${active}")
end
```

The compiler also infers function return types:

```mesh
fn double(x :: Int) do
  x * 2
end
```

Here, `double` returns `Int`. The explicit signature is equivalent:

```mesh
fn double(x :: Int) -> Int do
  x * 2
end
```

The compiler generalizes reusable bindings and functions:

```mesh
fn identity(value) do
  value
end

let number = identity(42)
let text = identity("mesh")
```

A `let` generalizes literals, names, closures (`let id = fn x -> x end`), and module functions (`let len = String.length`). Each use gets its own compiled copy. A computed value such as `let f = make_identity()` has one type shared by all uses. Using it at two types is an error.

Mesh registers function signatures before checking bodies, so functions can refer to later declarations and recurse mutually.

### When to Annotate

Annotate public interfaces and function signatures to document contracts. Add annotations to complex generic functions when inference needs help.

Annotations must name a built-in, local, or imported type, or a type parameter in scope. An unknown name such as `Strng` is error E0069.

## Generics and Trait Bounds

Declare generic type parameters in angle brackets:

```mesh
struct Box<T> do
  value :: T
end deriving(Display, Eq)

fn wrap<T>(value :: T) -> Box<T> do
  Box { value: value }
end

fn choose<A>(condition :: Bool, left :: A, right :: A) -> A do
  if condition do
    left
  else
    right
  end
end

fn main() do
  let b1 = wrap(42)
  let b2 = wrap(42)
  let bs = wrap("hello")
  println("${b1}")
  println("${bs}")
  println("${b1 == b2}")
end
```

Generic bodies must work for every type allowed by their bounds. `fn bad<T>(x :: T) -> T do 5 end` is error E0067 because it works only for `T = Int`.

Add a `where` clause when the function body needs a trait operation:

```mesh
fn render<T>(value :: T) -> String where T: Display do
  value.to_string()
end

fn same<T>(left :: T, right :: T) -> Bool where T: Eq do
  left == right
end

fn combine<A, B>(left :: A, right :: B) -> String where A: Display, B: Display do
  left.to_string() <> right.to_string()
end
```

Separate bounds with commas. Trait names may be qualified. Mesh checks bounds at each call.

`<>` and `++` join strings or lists, not generic values (E0073 regardless of bounds). Convert values first, as `combine` does.

### Function Types

Type callable values as `Fun(ParamTypes) -> ReturnType`:

```mesh
fn apply<A, B>(f :: Fun(A) -> B, value :: A) -> B do
  f(value)
end

fn run_thunk(thunk :: Fun() -> Int) -> Int do
  thunk()
end

let text = apply(fn n -> "value=#{n}" end, 42)
let answer = run_thunk(fn -> 42 end)
```

Mesh infers a closure's captured types separately from its parameter and result types.

## Type Aliases

`type Alias = ExistingType` is transparent. The alias and original type are identical to the compiler, with no conversion or runtime cost.

```mesh
# Type aliases give descriptive names to existing types
type Url = String
type Count = Int

fn fetch_page(url :: Url) -> Int do
  String.length(url)   # Url is String -- no conversion needed
end

fn main() do
  let u :: Url = "https://example.com"
  println("${fetch_page(u)}")
end
```

### Pub Aliases for Cross-Module Use

Export an alias with `pub type` and import it with `from Module import AliasName`:

```mesh
# types/ids.mpl
pub type UserId = Int
pub type Email = String

# main.mpl
from Types.Ids import UserId, Email

fn create_profile(id :: UserId, email :: Email) -> String do
  "user-#{id}: #{email}"
end

fn main() do
  let result = create_profile(42, "alice@example.com")
  println(result)
end
```

### When to Use Type Aliases

Use domain names such as `UserId` for `Int` to document usage without restricting it. Aliases can also be generic:

```mesh
type Pair<A, B> = (A, B)
type StringResult<T> = Result<T, String>
type Handler<Input, Output> = Fun(Input) -> Output

let pair :: Pair<Int, String> = (1, "one")
let result :: StringResult<Int> = Ok(42)
```

Mesh substitutes generic arguments into the target type. Aliases can name other aliases (`type Twin<T> = Pair<T, T>`) and construct struct literals (`IntBox { value: 5 }` with `type IntBox = Box<Int>`). Use a struct or sum type for recursion, not a self-referential alias.

## Structs

A struct groups named fields:

```mesh
struct Point do
  x :: Int
  y :: Int
end deriving(Eq, Ord, Display, Debug, Hash)
```

Use braces to create structs and dots to read fields:

```mesh
fn main() do
  let p = Point { x: 1, y: 2 }
  let q = Point { x: 1, y: 2 }
  let r = Point { x: 3, y: 4 }
  println("${p}")
  println("${p == q}")
  println("${p == r}")
end
```

Every declared field is required. Mesh rejects unknown fields. Structs are immutable, so use `%{base | field: value}` to copy one with changes:

```mesh
let moved = %{p | x: p.x + 10}
```

Structs can be generic:

```mesh
struct Box<T> do
  value :: T
end deriving(Display, Eq)

fn main() do
  let b = Box { value: 42 }
  println("${b}")
end
```

## Sum Types

A sum type (algebraic data type or tagged union) has one of several variants:

```mesh
type Color do
  Red
  Green
  Blue
end
```

Sum types can be generic, and variants can carry positional or named fields:

```mesh
type Outcome<T> do
  Pending
  Complete(value :: T)
  Failed(reason :: String)
end

fn is_complete<T>(outcome :: Outcome<T>) -> Bool do
  case outcome do
    Pending -> false
    Complete(_) -> true
    Failed(_) -> false
  end
end
```

Use qualified or unqualified constructors (`Outcome.Complete(value)` or `Complete(value)`). Patterns destructure named and unnamed fields by position. In a `case` or `match` arm with `->`, a bare payload-bearing constructor matches the variant and ignores all its payload fields. A variant name belongs to one sum type per module. Local variants shadow imported ones, which remain reachable by qualification (`GroupTreeError.InvalidMember`).

Match variants by name with `case`:

```mesh
fn describe(c :: Color) -> Int do
  case c do
    Red -> 1
    Green -> 2
    Blue -> 3
  end
end

fn main() do
  let r = Red
  println("${describe(r)}")
  println("${describe(Green)}")
  println("${describe(Blue)}")
end
```

### Variants with Data

`Option` and `Result` are built-in sum types with data-carrying variants:

```mesh
fn find_positive(a :: Int, b :: Int) -> Int? do
  if a > 0 do
    return Some(a)
  end
  if b > 0 do
    return Some(b)
  end
  None
end

fn main() do
  let r = find_positive(5, 10)
  case r do
    Some(val) -> println("${val}")
    None -> println("none")
  end
end
```

`Int?` means `Option<Int>`, and `Int!String` means `Result<Int, String>`:

```mesh
fn safe_divide(a :: Int, b :: Int) -> Int!String do
  if b == 0 do
    return Err("division by zero")
  end
  Ok(a / b)
end

fn compute(x :: Int) -> Int!String do
  let result = safe_divide(x, 2)?
  Ok(result + 10)
end

fn main() do
  let r = compute(20)
  case r do
    Ok(val) -> println("${val}")
    Err(msg) -> println(msg)
  end
end
```

Postfix `?` returns early on `Err` or `None`. See [The Try Operator](/docs/language-basics/#the-try-operator).

## Traits

Define shared behavior with `interface` and implement it with `impl`:

```mesh
interface Greeter do
  fn greet(self) -> String
end

struct Person do
  name :: String
end

impl Greeter for Person do
  fn greet(self) -> String do
    "Hello, I'm ${self.name}"
  end
end

fn main() do
  let p = Person { name: "Alice" }
  println(p.greet())
end
```

An `impl` requires a non-generic type. Mesh rejects `impl Greeter for Box` for a generic `Box<T>` with E0076. A header such as `impl Greeter for List<Int>` is a parse error (P0001). Generic types can use `deriving(...)`.

Interfaces can be generic and require associated types. An `impl` may omit methods that have a default body:

```mesh
interface Named do
  fn name(self) -> String

  fn label(self) -> String do
    "name=" <> self.name()
  end
end
```

An `impl` provides every required method and associated type with matching signatures. Mesh compiles each method once for its implementing type. Annotate parameters in the interface or `impl` unless the body fixes their types (E0082 otherwise). Overlapping implementations for a trait and type are errors.

Call methods as `value.hello()`, `hello(value)`, `Person.hello(value)`, or `Named.hello(value)`. The last form resolves ambiguity when multiple in-scope interfaces supply the method. An ambiguous call reports the candidates. Pipes work too (`value |> Named.hello()`). A type name is not a value (`let p = Person` is E0083).

Built-in module functions also support [method-call syntax](/docs/language-basics/#method-call-syntax), such as `"mesh".length()` and `(1..4).to_list()`.

### Static Methods

A method without a `self` parameter is static. Call it on the implementing type:

```mesh
interface Versioned do
  fn version() -> Int
end

struct Config do
  path :: String
end

struct Schema do
  name :: String
end

impl Versioned for Config do
  fn version() -> Int do
    1
  end
end

impl Versioned for Schema do
  fn version() -> Int do
    3
  end
end

impl Versioned for Int do
  fn version() -> Int do
    0
  end
end

fn version_of<T>(_value :: T) -> Int where T: Versioned do
  T.version()
end

fn main() do
  println("#{Config.version()} #{Schema.version()} #{Int.version()}")  # 1 3 0
  println("#{version_of(Config { path: "app.toml" })}")                # 1
end
```

A bounded type parameter selects its concrete impl (`T.version()`). Built-in types also work (`Int.version()`). Bare `version()` resolves only when one type implements it. Otherwise, E0066 suggests qualification.

[Conversions](#from-into-conversion) are static methods too. Mesh resolves the compiler-provided `default()` from context:

```mesh
let value :: Int = default()
```

### `Self` in Interface Signatures

`Self` stands for the implementing type in method parameters and results. An impl can also name that type directly, as `merge` does:

```mesh
interface Scalable do
  fn scale(self, factor :: Int) -> Self
  fn merge(self, other :: Self) -> Self
end

struct Size do
  width :: Int
  height :: Int
end

impl Scalable for Size do
  fn scale(self, factor :: Int) -> Self do
    Size { width: self.width * factor, height: self.height * factor }
  end

  fn merge(self, other :: Size) -> Size do
    Size { width: self.width + other.width, height: self.height + other.height }
  end
end

fn grow<T>(value :: T) -> T where T: Scalable do
  value.scale(2).merge(value)
end

fn main() do
  let s = grow(Size { width: 2, height: 3 })
  println("#{s.width}x#{s.height}")  # 6x9
end
```

`grow` returns the caller's `T`. `Self.Item` names an [associated type](#associated-types).

### Choosing an Impl by Result Type

A type can implement a generic interface with different type arguments. If the methods differ only in their return types, the expected result type selects the impl:

```mesh
interface Convert<T> do
  fn convert(self) -> T
end

struct Meters do
  value :: Int
end

impl Convert<String> for Meters do
  fn convert(self) -> String do
    "#{self.value}m"
  end
end

impl Convert<Int> for Meters do
  fn convert(self) -> Int do
    self.value * 100
  end
end

fn centimeters(m :: Meters) -> Int do
  m.convert()
end

fn main() do
  let m = Meters { value: 3 }
  let label :: String = m.convert()
  println("#{label} #{centimeters(m)}")  # 3m 300
end
```

An annotation or return signature fixes the expected type. Without one (`let x = m.convert()`), E0065 lists candidate result types.

### Built-in Traits

Mesh provides these compiler-known traits:

| Trait | Contract |
|-------|----------|
| `Add`, `Sub`, `Mul`, `Div`, `Mod` | Binary numeric operators with associated `Output` |
| `Neg` | Unary `-` with associated `Output` |
| `Eq` | `==` and `!=` |
| `Ord` | `lt` returning `Bool` and `compare` returning `Ordering`; also `<`, `>`, `<=`, `>=` except for raw Float operators, which retain IEEE semantics. An impl defines `lt(self, other) -> Bool`, and `compare` follows from it |
| `Not` | Boolean negation |
| `Display` | `to_string()` and interpolation |
| `Debug` | `inspect()` |
| `Hash` | `hash()` returning an `Int` hash value |
| `Default` | Static `default()` constructor |
| `Iterator` | `next()` with associated `Item` |
| `Iterable` | `iter()` with associated `Item` and `Iter` |
| `From<S>`, `Into<T>` | Infallible conversion |
| `TryFrom<S>`, `TryInto<T>` | Fallible conversion |

`Option`, `Result`, and `Ordering` are built-in sum types. `Ordering` has `Less`, `Equal`, and `Greater` constructors.

- Tuples, unit, `Option`, `Result`, `Ordering`, lists, maps, and sets compare by contents with `==`, including nested values. Values holding a function or iterator cannot compare.
- Tuples, lists, `Option`, `Result`, and `Ordering` also order element by element. `Bool` orders `false < true`. `compare(a, b)` works on any ordered value.
- Different constructors order as `Some(...) < None` for `Option`, and `Ok(...) < Err(...)` for `Result`.
- Tuples, lists, `Option`, `Result`, and `Ordering` support `to_string()`, `inspect()`, and interpolation. `(1, "a")` prints as `(1, a)`, and `Some(2.5)` as `Some(2.5)`. `inspect()` quotes and escapes strings at every level, so a list holding `a"b` inspects as `["a\"b"]`.
- Floats print a decimal point (`0.0`, `-0.0`, `42.0`, `1.0e20`, `1.5e-7`), except `inf`, `-inf`, and `NaN`.

For `Float`, `Ord` uses [IEEE total ordering](/docs/language-basics/#integer-and-float-arithmetic),
not the raw Float relational operators. Derived records and sum types,
tuples, and lists compare Float fields or elements by this total order,
including in their relational operators. Their structural equality
still uses IEEE Float equality, so `compare(a, b) == Equal` need not
agree with `a == b` for types containing Float. For generic `T` with an
`Ord` bound, use `compare(a, b)` to request total ordering: `a < b`
still has IEEE behavior when `T` is Float.

Derived traits use each field's type, including generic instantiations. A `List<String>` field prints as a list of strings, compares by element, and hashes consistently with `==`. Each instantiation such as `Box<List<Int>>` gets its own impl.

Call function-valued struct fields directly. For `struct Op do run :: Fun(Int) -> Int end`, `op.run(10)` calls the stored function.

`deriving(Json)` generates `ToJson` and `FromJson`, not an interface named `Json`. `Row` generates row decoding and `Schema` generates schema metadata.

## Deriving

Generate trait implementations with `deriving(...)` after a struct or sum type:

```mesh
struct Point do
  x :: Int
  y :: Int
end deriving(Eq, Ord, Display, Debug, Hash)

fn main() do
  let p = Point { x: 1, y: 2 }
  let q = Point { x: 1, y: 2 }
  println("${p}")
  println("${p == q}")
end
```

An explicit clause generates only listed traits. `deriving()` generates none. Omitting the clause retains these defaults for compatibility:

| Definition | No `deriving` clause |
|------------|----------------------|
| Struct | `Debug`, `Eq`, `Ord`, `Hash` |
| Sum type | `Debug`, `Eq`, `Ord` |

List `Display`, `Json`, `Row`, and `Schema` explicitly. A type containing a function cannot derive `Debug`, `Eq`, `Ord`, or `Hash`, even by default. Explicitly requesting them is an error. [Resource types](#resource-types) derive nothing.

### Deriving on Sum Types

Sum types support `Eq`, `Ord`, `Display`, `Debug`, `Hash`, and `Json`:

```mesh
type Color do
  Red
  Green
  Blue
end deriving(Eq, Ord, Display, Debug, Hash)

fn main() do
  let r = Red
  let g = Green
  println("${r}")
  println("${g}")
  println("${r == r}")
  println("${r == g}")
end
```

### Selective Deriving

List only the traits you need:

```mesh
struct Tag do
  id :: Int
end deriving(Eq)

fn main() do
  let a = Tag { id: 1 }
  let b = Tag { id: 1 }
  println("${a == b}")
end
```

### Deriving on Generic Types

Derives also work on generic types:

```mesh
struct Box<T> do
  value :: T
end deriving(Display, Eq)

fn main() do
  let b1 = Box { value: 42 }
  let b2 = Box { value: 42 }
  let b3 = Box { value: 99 }
  println("${b1}")
  println("${b1 == b2}")
  println("${b1 == b3}")
end
```

### Available Derives

| Derive | Struct | Sum type | What it generates |
|--------|:------:|:--------:|-------------------|
| `Eq` | Yes | Yes | Structural equality |
| `Ord` | Yes | Yes | Structural ordering |
| `Display` | Yes | Yes | Human-readable `to_string()` |
| `Debug` | Yes | Yes | Detailed `inspect()` |
| `Hash` | Yes | Yes | Hash value |
| `Json` | Yes | Yes | `to_json()` and static `from_json(...)` |
| `Row` | Yes | No | Static row decoding |
| `Schema` | Yes | No | Static database-schema metadata |

An explicit `Ord` derive requires `Eq` in the same list:

```mesh
struct Coordinate do
  x :: Int
  y :: Int
end deriving(Eq, Ord)
```

`deriving(Json)` checks all fields. It supports `Int`, `Float`, `Bool`, `String`, generic parameters, tuples (JSON arrays), `Option` (`None` is `null`), `List`, `Map<String, V>`, and other types deriving `Json`, including itself and later declarations. Context selects the generic instantiation (`let r :: Result<Box<Int>, String> = Box.from_json(text)`). An `Int` field decodes only whole numbers in range.

On failure, `from_json` returns an `Err` with the path, such as `$.home.zip: expected String`. Paths use `.name` for fields and map keys, `[1]` for list and tuple indices, and `.fields` for variant values. Absent fields report `missing field: name`, with the parent path if nested.

`deriving(Row)` accepts `Int`, `Float`, `Bool`, `String`, and `Option` of those types. `deriving(Schema)` emits struct metadata for database queries: table, fields, primary key, relationships, field types, and column accessors.

## Associated Types

Interfaces can require associated types, whose concrete types each impl defines:

```mesh
interface Container do
  type Item
  fn first(self) -> Self.Item
end

struct IntBox do
  value :: Int
end

impl Container for IntBox do
  type Item = Int
  fn first(self) -> Int do
    self.value
  end
end

fn main() do
  let b = IntBox { value: 42 }
  println("${b.first()}")
end
```

In method signatures, `Self.Item` resolves to the impl's concrete type.

Bind each required associated type exactly once. Mesh rejects missing or undeclared bindings.

Interfaces can have multiple associated types:

```mesh
interface Mapper do
  type Input
  type Output
  fn apply(self) -> Self.Output
end
```

## Numeric Traits

Implement these traits to use arithmetic operators on custom types:

| Trait | Operator | Method |
|-------|----------|--------|
| `Add` | `+` | `add(self, other)` |
| `Sub` | `-` | `sub(self, other)` |
| `Mul` | `*` | `mul(self, other)` |
| `Div` | `/` | `div(self, other)` |
| `Mod` | `%` | `mod(self, other)` |
| `Neg` | `-` (unary) | `neg(self)` |

The associated `type Output` determines the result type:

```mesh
struct Vec2 do
  x :: Float
  y :: Float
end

impl Add for Vec2 do
  type Output = Vec2
  fn add(self, other :: Vec2) -> Vec2 do
    Vec2 { x: self.x + other.x, y: self.y + other.y }
  end
end

impl Neg for Vec2 do
  type Output = Vec2
  fn neg(self) -> Vec2 do
    Vec2 { x: 0.0 - self.x, y: 0.0 - self.y }
  end
end

fn main() do
  let a = Vec2 { x: 1.0, y: 2.0 }
  let b = Vec2 { x: 3.0, y: 4.0 }
  let sum = a + b
  let neg = -a
  println("${sum.x}, ${sum.y}")
  println("${neg.x}, ${neg.y}")
end
```

## From/Into Conversion

Implement `From<SourceType> for TargetType` for infallible conversions:

```mesh
struct Wrapper do
  value :: Int
end

impl From<Int> for Wrapper do
  fn from(n :: Int) -> Wrapper do
    Wrapper { value: n * 2 }
  end
end

fn main() do
  let w = Wrapper.from(21)
  println("${w.value}")
end
```

`Wrapper.from(value)` selects the impl for the complete source type (`From<(Int, Int)>`, `From<List<Int>>`, and `From<List<String>>` are distinct). No matching impl is E0065. Pipes work too (`21 |> Wrapper.from()`).

### Automatic Into

`impl From<Source> for Target` automatically provides `Into<Target>` on the source, including built-in conversions. Context selects the target type:

```mesh
fn main() do
  let w :: Wrapper = 21.into()
  let f :: Float = 2.into()
  let s :: String = 7.into()
  println("#{w.value} #{f} #{s}")  # 42 2.0 7
end
```

Without an expected target type (`let x = 5.into()`), Mesh reports E0065. Do not implement `Into` separately.

### Built-in Conversions

Mesh provides built-in `From` implementations for common type conversions:

| Conversion | Example | Result |
|------------|---------|--------|
| Int to Float | `Float.from(42)` | `42.0` |
| Int to String | `String.from(42)` | `"42"` |
| Float to String | `String.from(3.14)` | `"3.14"` |
| Bool to String | `String.from(true)` | `"true"` |

### Error Type Conversion with ?

`?` uses `From<SourceError> for TargetError` to convert errors during propagation:

```mesh
struct AppError do
  message :: String
end

impl From<String> for AppError do
  fn from(msg :: String) -> AppError do
    AppError { message: msg }
  end
end

fn risky() -> Int!String do
  Err("something failed")
end

fn process() -> Int!AppError do
  let n = risky()?    # auto-converts String error to AppError
  Ok(n + 1)
end

fn main() do
  let r = process()
  case r do
    Ok(val) -> println("${val}")
    Err(e) -> println(e.message)
  end
end
```

## TryFrom/TryInto Conversion

`TryFrom` and `TryInto` return `Result<TargetType, ErrorType>` for fallible conversions.

### Implementing TryFrom

Implement `TryFrom<SourceType>` with `try_from` returning `Result<Self, E>`. Call `TargetType.try_from(value)`:

```mesh
struct PositiveInt do
  value :: Int
end

impl TryFrom<Int> for PositiveInt do
  fn try_from(n :: Int) -> Result<PositiveInt, String> do
    if n > 0 do
      Ok(PositiveInt { value: n })
    else
      Err("must be positive")
    end
  end
end

fn main() do
  let r = PositiveInt.try_from(42)
  case r do
    Ok(p) -> println("${p.value}")    # prints: 42
    Err(e) -> println("error: ${e}")
  end
  let r2 = PositiveInt.try_from(-1)
  case r2 do
    Ok(p) -> println("${p.value}")
    Err(e) -> println("${e}")         # prints: must be positive
  end
end
```

### Automatic TryInto

`TryFrom<F>` provides `TryInto` on the source type automatically. When only one implementation matches the source type, the compiler can infer the result of `.try_into()`. If multiple targets match, the expected result type selects the target. Without that context, the call is ambiguous (E0065).

For example, annotate the result to select the target:

```mesh
# No TryInto impl needed -- derived automatically from TryFrom<Int> for PositiveInt
fn main() do
  let r :: Result<PositiveInt, String> = 42.try_into()
  case r do
    Ok(p) -> println("${p.value}")    # prints: 42
    Err(e) -> println("error: ${e}")
  end
  let r2 :: Result<PositiveInt, String> = (-5).try_into()
  case r2 do
    Ok(p) -> println("${p.value}")
    Err(e) -> println("${e}")         # prints: must be positive
  end
end
```

### Using ? with TryFrom

`?` propagates failed conversions like any other `Result`:

```mesh
fn double_positive(n :: Int) -> Int!String do
  let p = PositiveInt.try_from(n)?   # propagates Err if n <= 0
  Ok(p.value * 2)
end

fn main() do
  case double_positive(21) do
    Ok(v) -> println("${v}")         # prints: 42
    Err(e) -> println("error: ${e}")
  end
  case double_positive(-1) do
    Ok(v) -> println("${v}")
    Err(e) -> println("${e}")        # prints: must be positive
  end
end
```

For infallible conversions, use [From/Into](#from-into-conversion).

## Resource Types

Resource types are affine. Each value can move at most once, so open connections or keys cannot be duplicated. Mesh reports move and borrow violations as E0053 (`resource-ownership-violation`) and operations that cannot preserve single ownership as E0101 (`resource-crosses-boundary`).

```mesh
resource struct Session do
  id :: Int
  user :: String
end

fn describe(session :: borrow Session) -> String do
  "session #{session.id} for #{session.user}"
end

fn rename(session :: Session, user :: String) -> Session do
  %{session | user: user}
end

fn close(session :: consume Session) -> Int do
  println("closing #{session.id}")
  session.id
end

fn main() do
  let session = Session { id: 1, user: "ada" }
  println(describe(session))
  let session = rename(session, "grace")
  println(describe(session))
  let closed = close(session)
  println("closed #{closed}")
end
```

Using `session` after `close(session)` would be an error: ``resource `session` was used after it moved``.

### Declaring Resources

| Declaration | Meaning |
|-------------|---------|
| `resource struct Name do ... end` | A struct whose values are resources. It is built, read and updated like any struct. |
| `resource Name` | An opaque resource: it has no fields, and its name is not a constructor, so Mesh code cannot create a value of it. |
| `pub resource Name`, `pub resource struct Name do ... end` | Exported forms |

Structs, sum types, `Option`, `Result`, and tuples containing a resource are resources too.

### Moves and Parameter Modes

Binding a resource to another name, passing it by value, returning it, storing it in a struct, variant, or tuple, and updating it with `%{value | field: new}` move it. The old name becomes unusable. A move in any `if` or `case` branch counts as a move afterwards. Loops cannot move resources from outside the loop because they may repeat. Reading non-resource fields (`session.id`) does not move the value. Extracting a resource field moves the whole value unless passed directly to a `borrow` parameter.

Parameter modes determine ownership:

| Parameter | Effect on the caller's value |
|-----------|------------------------------|
| `x :: T` | Moved into the call |
| `x :: consume T` | Moved into the call; states the intent explicitly |
| `x :: borrow T` | Lent for the duration of the call; the caller keeps it |

Functions cannot move borrowed parameters (``borrowed resource `x` cannot be moved``). They can read fields or pass the parameter to another `borrow` parameter. Owned parameters need not move before return. Methods always borrow `self` (`session.close()`, `close(session)`, `Closer.close(session)`), with other parameters following the table.

### Restrictions

A resource cannot:

- be sent to an actor, passed to `spawn`, or captured by a closure;
- be interpolated, printed, compared with `==`, hashed, or encoded as JSON;
- go into a `List`, `Map` or `Set`, and `List<Session>` is not a valid annotation;
- pass through an indirect call, such as a function held in a variable, or through a parameter of a generic type; call a named function directly;
- be bound by a top-level `let`.

Patterns in `case` arms, `let`, and function parameters (`fn consume((secret, n))`) own their bound resources. Unmoved resources are destroyed when their scope ends. Guards cannot move resources because a failing guard passes the value to the next arm or clause. `_` owns and destroys a resource too. A pattern cannot bind a resource both inside the pattern and with `as`.

Resource types have no default derives. Listing any trait in `deriving(...)` is an error.

### Standard Library Resources

`Pg.connect` returns a resource `PgConn`. `Pg.execute` and `Pg.query` borrow it, and `Pg.close` consumes it. `Pg.transaction` and `Repo.transaction` callbacks require `conn :: borrow PgConn`. See [Databases](/docs/databases/). `SqliteConn` is an ordinary value.

Resources include `SecretBytes`, `AeadKey`, `BlindRsaSecretKey`, `BlindRsaBlindingState`, and private `Crypto` keys, making `X25519KeyPair`, `SigningKeyPair`, `MlKemKeyPair`, and `BlindRsaBlinded` resources too. `BytesBuilder` is also a resource. Writes borrow it, while `finish` consumes it. See the [Standard Library](/docs/stdlib/).

## Plaintext

`Plaintext<T>` labels content such as messages, captions, filenames, and contact names. Labeled values can leave only through a seal, an `@display` export, or explicit `declassify`. Other exits fail compilation with E0093 or a type error naming permitted exits. At runtime `Plaintext<T>` is its `T`, with no labeling cost.

```mesh
fn seal(key :: borrow AeadKey, nonce :: Bytes, body :: Plaintext<String>) -> Bytes!CryptoError do
  let bytes = Plaintext.map(body, fn(text) -> Bytes.from_utf8(text) end)
  Crypto.aead_seal_plaintext(key, nonce, Bytes.empty(), bytes)
end

fn bucket(body :: Plaintext<Bytes>) -> Int do
  declassify(Plaintext.map(body, fn(bytes) -> (Bytes.length(bytes) / 256 + 1) * 256 end), "padding bucket")
end
```

### Where plaintext comes from

| Source | Gives |
|--------|-------|
| `Plaintext.from(value)` | `value` labeled: text the program writes itself, or data it decides to treat as content |
| `Crypto.aead_open_plaintext(key, nonce, aad, ciphertext)` | `Result<Plaintext<Bytes>, CryptoError>` |
| `Crypto.hpke_open_plaintext(private_key, info, aad, sealed)` | `Result<Plaintext<Bytes>, CryptoError>` |
| `Plaintext.unseal_from_storage(sealed, key, context)` | `Result<Plaintext<Bytes>, CryptoError>` |
| an `@display` export's `Plaintext<Bytes>` parameter | what the host (the UI) passes in |

### Working on it

`Plaintext.map(value, f)` transforms content and labels the result. `Plaintext.map2(a, b, f)` combines two labeled values. Use maps to slice, concatenate, trim, split, measure, or compare content:

```mesh
let preview = Plaintext.map(body, fn(text) -> String.slice(text, 0, 40) end)
let joined = Plaintext.map2(first, second, fn(a, b) -> a <> b end)
let same = Plaintext.map2(first, second, fn(a, b) -> a == b end)   # Plaintext<Bool>
```

Records, variants, tuples, and collections containing plaintext inherit the label, however deeply nested. They have no default derives and cannot derive `Json`, `Display`, `Debug`, `Row`, `Eq`, `Ord`, or `Hash`. `Schema` is allowed because it only names fields. Custom impls cannot read the content.

Mesh verifies that each map function has no exits. Pass an inline closure or a named program function. Wrap standard-library functions (`fn(x) -> String.trim(x) end`). The function and any program functions it calls cannot:

- call outside the pure standard-library modules (`String`, `Bytes`, `List`, `Map`, `Set`, `Option`, `Result`, `Int`, `Float`, `Math`, `Json`, `Crypto`, `Base64`, `Hex`, and others). Excluded calls include `IO`, `File`, `Http`, `Ws`, `Env`, `Host`, `Process`, `Node`, `Timer`, database modules, `println`, `panic`, and native code;
- send, spawn, receive or link;
- call an externally supplied function value, such as a parameter or record field;
- show, compare, hash, or encode custom types because their trait impls might have exits. Only built-in implementations are known.

A runtime panic inside a map ends the program as usual, but suppresses its message because that message might reveal content.

### Exits

| Exit | Why |
|------|-----|
| `Crypto.aead_seal_plaintext(key, nonce, aad, Plaintext<Bytes>)` | Encryption |
| `Crypto.hpke_seal_plaintext(recipient, info, aad, Plaintext<Bytes>)` | Encryption |
| `Plaintext.seal_for_storage(Plaintext<Bytes>, key, context)` | Local storage, sealed under a `StorageKey` |
| An export marked `@display` | The host (a UI) shows the content |
| `declassify(value, "reason")` | A deliberate disclosure: returns the `T` |

Call `declassify` directly with a non-empty string literal as the reason. Every call and reason, and every `@display` export, appear in the [plaintext report](#the-plaintext-report).

Everything else refuses plaintext: printing, logging, `panic`, string interpolation, JSON, files, HTTP bodies, headers and URLs, WebSockets, host callbacks, `Crypto.sha256` and the other functions that take `String` or `Bytes`, `==`, map keys and `List.contains`.

### Exports

An export can take or return `Plaintext<Bytes>` instead of `Bytes` only with `@display` before or after `@export`. Mesh rejects `@display` on functions without plaintext or without an export.

```mesh
@display
@export("app_show_message")
pub fn show_message(request :: Bytes) -> Plaintext<Bytes>!String do
  let key = case StorageKey.platform() do
    Ok(key)
    Err(_) -> Err("no storage key")
  end?
  case Plaintext.unseal_from_storage(request, key, message_context()) do
    Ok(body)
    Err(_) -> Err("unreadable")
  end
end
```

### Actors

Only local actors and services accept plaintext through typed `Pid<M>` values from `spawn`, `self()`, or service `start`:

- untyped `Pid` values from `Process.whereis` or `Global.whereis` cannot receive plaintext;
- an untyped `Pid` cannot become a plaintext-carrying `Pid<M>`. You can register and monitor a typed PID, including one from a plaintext service, but lookups return untyped PIDs;
- `Node.spawn` and `Node.spawn_link` cannot take plaintext or start an actor whose messages hold it, and an `@cluster` function cannot take or return it.

Messages cannot carry closures across nodes, so captured plaintext stays local.

### The plaintext report

`meshc build <dir> --plaintext-report <file>` writes sorted JSON after a successful build, with every declassification (file, line, function, reason) and display export (file, line, function, symbol). `meshc plaintext-report <dir>` prints the report, `--output <file>` writes it, and `--check <file>` compares against a committed report. Differences fail the check and list added (`+`) or removed (`-`) sites. Moving code does not fail the check because it ignores line numbers.

```json
{
  "format": "mesh-plaintext-report/1",
  "package": "app",
  "declassify": [
    { "file": "padding.mpl", "line": 12, "function": "bucket", "reason": "padding bucket" }
  ],
  "display": [
    { "file": "main.mpl", "line": 40, "function": "show_message", "symbol": "app_show_message" }
  ]
}
```

### What it does not cover

The compiler checks source, not whether an installed binary came from that build. It does not check host code, native libraries, Rust or C, or protect a compromised device. Plaintext computations can still vary in timing or crash behavior.

## Next Steps

- [Laws and Proofs](/docs/laws-and-proofs/) -- indexed types, compile-time proof evidence, and verification
- [Iterators](/docs/iterators/) -- lazy iterator pipelines, combinators, and collection materialization
- [Concurrency](/docs/concurrency/) -- actors, message passing, and supervision
- [Syntax Cheatsheet](/docs/cheatsheet/) -- quick reference for all Mesh syntax
