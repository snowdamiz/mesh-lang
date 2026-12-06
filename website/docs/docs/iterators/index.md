---
title: Iterators
description: Lazy list-iterator pipelines in Mesh with Iter.from, combinators, terminals, collection, and the Iterable protocol used by for-in.
---

# Iterators

Lazy iterator pipelines transform elements on demand without creating intermediate lists. The two entry points support different sources:

- `Iter.from(source)` starts a lazy pipeline: `List<T>` and `Set<T>` give `Iter<T>`, `Map<K, V>` gives `Iter<(K, V)>` of its entries, and `Range` gives `Iter<Int>`.
- `for value in source` accepts the same collections and user-defined `Iterable` or `Iterator` values.

## Creating Iterators

Create an iterator with `Iter.from`:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]
  let iter = Iter.from(list)

  # Counting consumes the iterator
  let n = Iter.count(iter)
  println(n.to_string())
end
```

Pipelines are single-pass. Create another iterator to traverse the collection again.

A pipeline has type `Iter<T>`, with element type `T`. Use `Iter<T>` in signatures (for example, `-> Iter<Int>`). Compiler diagnostics use it too. `ListIterator`, `MapIterator`, `SetIterator`, and `RangeIterator` are deprecated aliases with inferred element types, like bare `List`. For example, `-> ListIterator` returning `Iter.from([1.0])` means `Iter<Float>`.

### Eager List Operations vs Lazy Iterators

Prelude `map`, `filter`, and `reduce` (and their `List` equivalents) operate directly on lists. `map` and `filter` return new lists immediately:

```mesh
let doubled = map([1, 2, 3], fn x -> x * 2 end)
let positive = filter(doubled, fn x -> x > 0 end)
let total = reduce(positive, 0, fn acc, x -> acc + x end)
```

Use eager operations for immediate lists, or `Iter.map` and `Iter.filter` to compose lazy transformations and collect once.

Prelude `head(list)` returns the first element, and `tail(list)` returns the remaining list. Both panic on an empty list.

### Custom Iterables

Implement `Iterable` to support `for...in`. It requires associated types `Item` and `Iter`, and an `iter` method that returns an iterator handle:

```mesh
struct EvenNumbers do
  items :: List<Int>
end

impl Iterable for EvenNumbers do
  type Item = Int
  type Iter = Iter<Int>
  fn iter(self) -> Iter<Int> do
    Iter.from(self.items)
  end
end

fn make_evens() -> EvenNumbers do
  EvenNumbers { items: [2, 4, 6, 8, 10] }
end

fn main() do
  let evens = make_evens()

  # for-in over user-defined Iterable
  let doubled = for x in evens do
    x * 2
  end
  println(doubled.to_string())

  # Iteration with side effects
  for x in evens do
    println(x.to_string())
  end
end
```

### Implementing Iterator

Use `impl Iterator for YourType` without redeclaring the compiler-known interface. It requires `Item` and `next(self) -> Item?`. A `for...in` loop calls `next` until it returns `None`, yielding each `Some(value)`.

`next` receives the same immutable value on each call. Keep the changing position elsewhere, such as in a service:

```mesh
service Countdown do
  fn init(count :: Int) -> Int do
    count
  end

  call Next() :: Int? do |n|
    if n > 0 do
      (n - 1, Some(n))
    else
      (0, None)
    end
  end
end

struct Ticks do
  pid :: Pid
end

impl Iterator for Ticks do
  type Item = Int
  fn next(self) -> Int? do
    Countdown.next(self.pid)
  end
end

fn main() do
  let ticks = Ticks { pid: Countdown.start(3) }
  let seen = for n in ticks do
    n * 10
  end
  println("#{seen}")  # [30, 20, 10]
end
```

Use custom iterators with `for...in` or direct `next` calls. `Iter` functions accept only pipelines from `Iter.from`.

### `for...in` Sources

`for...in` accepts these sources:

| Source | Binding |
|--------|---------|
| `start..end`, or a `Range` value (`let r = 1..5`, `Range.new(1, 5)`) | `Int`; the end is exclusive |
| `List<T>` | `T` |
| `Map<K, V>` | `{key, value}` destructuring, a `(key, value)` tuple pattern, or one name for the key |
| `Set<T>` | `T` |
| `Iter<T>`, a pipeline (`Iter.from(xs) \|> Iter.map(f)`) | `T` |
| `Iterable` | its associated `Item` |
| `Iterator` | its associated `Item` |

Maps and sets iterate in insertion order.

`when` filters before the body. The result is always `List<BodyType>`. See [For Loops](/docs/language-basics/#for-loops).

```mesh
let squares = for n in 0..10 when n % 2 == 0 do
  n * n
end
```

## Lazy Combinators

Combinators return new iterator handles. They defer element processing until a terminal operation or collect requests values.

### map

`Iter.map` applies a function to each element:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Double each element, then sum: 110
  let sum = Iter.from(list) |> Iter.map(fn x -> x * 2 end) |> Iter.sum()
  println(sum.to_string())
end
```

### filter

`Iter.filter` keeps matching elements:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Count even numbers
  let even_count = Iter.from(list) |> Iter.filter(fn x -> x % 2 == 0 end) |> Iter.count()
  println(even_count.to_string())
end
```

Chain `map` and `filter`:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Double each element, then keep only those greater than 10
  let big = Iter.from(list) |> Iter.map(fn x -> x * 2 end) |> Iter.filter(fn x -> x > 10 end) |> Iter.count()
  println(big.to_string())
end
```

### take and skip

`Iter.take` yields at most N elements (none when N is zero or negative).
`Iter.skip` discards the first N (none when N is zero or negative):

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Sum of first 3 elements: 1 + 2 + 3 = 6
  let first3 = Iter.from(list) |> Iter.take(3) |> Iter.sum()
  println(first3.to_string())

  # Skip first 7, sum remaining: 8 + 9 + 10 = 27
  let last3 = Iter.from(list) |> Iter.skip(7) |> Iter.sum()
  println(last3.to_string())
end
```

`take` stops processing after N elements. Combine it with `skip` for windows:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Window: skip first 2, then take 5
  let window = Iter.from(list) |> Iter.skip(2) |> Iter.take(5) |> Iter.count()
  println(window.to_string())
end
```

### enumerate

`Iter.enumerate` produces `(index, value)` pairs, starting at index zero:

```mesh
fn main() do
  let list = [10, 20, 30]

  # Enumerate produces 3 pairs: (0, 10), (1, 20), (2, 30)
  let n = Iter.from(list) |> Iter.enumerate() |> Iter.count()
  println(n.to_string())
end
```

Use [Map.collect](#map-collect) to build maps keyed by these indices.

### zip

`Iter.zip` pairs elements until the shorter input runs out:

```mesh
fn main() do
  let a = [1, 2, 3]
  let b = [4, 5, 6]
  let pairs = Iter.from(a) |> Iter.zip(Iter.from(b)) |> Iter.count()
  println(pairs.to_string())

  # Unequal lengths: shorter determines count
  let short = [1, 2]
  let long = [10, 20, 30, 40]
  let zipped = Iter.from(short) |> Iter.zip(Iter.from(long)) |> Iter.count()
  println(zipped.to_string())
end
```

## Terminal Operations

Terminal operations advance an iterator to compute a value. Some stop early instead of exhausting it.

### count

`Iter.count` returns the number of elements in the iterator:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]
  let c = Iter.from(list) |> Iter.count()
  println(c.to_string())
end
```

### sum

`Iter.sum` adds all integer elements together:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]
  let s = Iter.from(list) |> Iter.sum()
  println(s.to_string())
end
```

### any and all

`Iter.any` returns `true` at the first matching element. `Iter.all` returns `false` at the first non-match. Both stop there:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]

  # any: is there an even number?
  let has_even = Iter.from(list) |> Iter.any(fn x -> x % 2 == 0 end)
  println(has_even.to_string())

  # all: are all elements positive?
  let all_pos = Iter.from(list) |> Iter.all(fn x -> x > 0 end)
  println(all_pos.to_string())

  # all: are all elements even? (false)
  let all_even = Iter.from(list) |> Iter.all(fn x -> x % 2 == 0 end)
  println(all_even.to_string())
end
```

### find

`Iter.find` returns `Some(value)` at the first match or `None` if no element matches:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]
  case Iter.from(list) |> Iter.find(fn x -> x > 3 end) do
    Some(value) -> println(value.to_string())
    None -> println("not found")
  end
end
```

`List.find(list, predicate)` runs the same search on a list directly.

### next

`Iter.next(iter)` or `iter.next()` advances by one element, returning `Some(value)` or `None` when exhausted. Later operations see only the remaining elements.

```mesh
fn main() do
  let words = Iter.from(["alpha", "beta", "gamma"])
  case words.next() do
    Some(first) -> println(first)
    None -> println("empty")
  end
  println(Iter.count(words).to_string()) # 2
end
```

### reduce

`Iter.reduce` folds elements into an accumulator, starting with the value you supply:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5]

  # Product: 1 * 2 * 3 * 4 * 5 = 120
  let product = Iter.from(list) |> Iter.reduce(1, fn acc, x -> acc * x end)
  println(product.to_string())

  # Sum via reduce: 0 + 1 + 2 + 3 + 4 + 5 = 15
  let sum = Iter.from(list) |> Iter.reduce(0, fn acc, x -> acc + x end)
  println(sum.to_string())
end
```

For an `Iter<T>`, the initial accumulator and result both have type `T`. The combining function is `Fun(T, T) -> T`, taking the accumulator then the next element. For another accumulator type, use list `reduce`, such as `reduce(list, "", fn acc, x -> acc <> "#{x}" end)`.

## Collecting Results

Collect a pipeline to materialize its remaining elements.

### List.collect

`List.collect` returns a list:

```mesh
fn main() do
  let list = [1, 2, 3]

  # Map and collect into a new list
  let doubled = Iter.from(list) |> Iter.map(fn x -> x * 2 end) |> List.collect()
  println("${doubled}")

  # Filter and collect
  let big = Iter.from([1, 2, 3, 4, 5]) |> Iter.filter(fn x -> x > 3 end) |> List.collect()
  println("${big}")
end
```

### Map.collect

`Map.collect` builds a map from key-value pairs, such as those from `Iter.enumerate` or `Iter.zip`:

```mesh
fn main() do
  # Enumerate: indices become keys
  let list = [100, 200, 300]
  let m = Iter.from(list) |> Iter.enumerate() |> Map.collect()
  println("${m}")

  # Zip: combine key and value lists
  let keys = [10, 20, 30]
  let vals = [1, 2, 3]
  let m2 = Iter.from(keys) |> Iter.zip(Iter.from(vals)) |> Map.collect()
  println("${m2}")
end
```

### Set.collect

`Set.collect` returns a set, removing duplicates:

```mesh
fn main() do
  let list = ["retry", "ok", "retry"]
  let s = Iter.from(list) |> Set.collect()
  println("${Set.size(s)}")

  # Pipeline into set
  let s2 = Iter.from([1, 2, 3, 4, 5]) |> Iter.filter(fn x -> x > 2 end) |> Set.collect()
  println("${Set.size(s2)}")
end
```

### String.collect

`String.collect` concatenates string elements:

```mesh
fn main() do
  let words = ["hello", " ", "world"]
  let joined = Iter.from(words) |> String.collect()
  println(joined)

  let abc = Iter.from(["a", "b", "c"]) |> String.collect()
  println(abc)
end
```

## API Summary

| Operation | Result | Notes |
|-----------|--------|-------|
| `Iter.from(source)` | `Iter<T>` | `source` is a `List<T>`, `Set<T>`, `Map<K, V>` (`T` is `(K, V)`), or `Range` (`T` is `Int`) |
| `Iter.map(iter, fn)` | `Iter<U>` | Transforms each value with a `(T) -> U` function |
| `Iter.filter(iter, fn)` | `Iter<T>` | Predicate must return `Bool` |
| `Iter.take(iter, n)` | `Iter<T>` | Stops after at most `n` values |
| `Iter.skip(iter, n)` | `Iter<T>` | Discards the first `n` values |
| `Iter.enumerate(iter)` | `Iter<(Int, T)>` | Index starts at zero |
| `Iter.zip(left, right)` | `Iter<(T, U)>` | Stops with the shorter input |
| `Iter.count(iter)` | `Int` | Consumes the iterator |
| `Iter.sum(iter)` | `Int` | Takes an `Iter<Int>` |
| `Iter.any(iter, fn)` | `Bool` | Short-circuits on `true` |
| `Iter.all(iter, fn)` | `Bool` | Short-circuits on `false` |
| `Iter.find(iter, fn)` | `Option<T>` | First value the predicate accepts |
| `Iter.next(iter)` | `Option<T>` | The next value, moving the iterator on; `None` when done |
| `Iter.reduce(iter, initial, fn)` | `T` | `initial` and the function's result have the element type |
| `List.collect(iter)` | `List<T>` | Materializes all remaining values |
| `Map.collect(iter)` | `Map<K, V>` | Takes an `Iter<(K, V)>` |
| `Set.collect(iter)` | `Set<T>` | Takes an `Iter<T>` and removes duplicates |
| `String.collect(iter)` | `String` | Takes an `Iter<String>` |

## Building Pipelines

Compose lazy combinators with pipes:

```mesh
fn main() do
  let list = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]

  # Multi-step pipeline: double, keep values > 10, take first 3, count
  let result = Iter.from(list) |> Iter.map(fn x -> x * 2 end) |> Iter.filter(fn x -> x > 10 end) |> Iter.take(3) |> Iter.count()
  println(result.to_string())

  # Filter, transform, and sum
  let result2 = Iter.from(list) |> Iter.filter(fn x -> x > 5 end) |> Iter.map(fn x -> x * 10 end) |> Iter.sum()
  println(result2.to_string())

  # Closures capture variables from the surrounding scope
  let threshold = 3
  let above = Iter.from(list) |> Iter.filter(fn x -> x > threshold end) |> Iter.count()
  println(above.to_string())
end
```

The first pipeline stops after three accepted elements. Earlier adapters run only as many times as needed.

To materialize a pipeline, use a [collect function](#collecting-results) instead of a terminal.

## Next Steps

- [Type System](/docs/type-system/) -- interfaces, associated types, and traits that power the iterator protocol
- [Syntax Cheatsheet](/docs/cheatsheet/) -- quick reference for all Mesh syntax
