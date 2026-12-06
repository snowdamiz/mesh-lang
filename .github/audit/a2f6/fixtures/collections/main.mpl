fn main() do
  let xs = [10, 20, 30]
  let view = List.tail(xs)
  println("last:#{List.last(xs)},#{List.last([7])},#{List.last(view)}")
  println("nth:#{List.nth(xs, 0)},#{List.nth([7], 0)},#{List.nth(view, 1)}")
  let empty :: List<Int> = []
  println("flatten:#{List.flatten([[1, 2], [], [3]])}|#{List.flatten([empty, empty])}|#{List.flatten([["a"], ["é"]])}|#{List.flatten([[[1]], [[2], [3]]])}")

  let zero = Iter.from([1, 2]) |> Iter.map(fn n do
    println("unexpected:#{n}")
    n
  end) |> Iter.take(0) |> List.collect()
  println("zero:#{zero}")
  let two = Iter.from([1, 2, 3, 4, 5]) |> Iter.map(fn n do
    println("take:#{n}")
    n
  end) |> Iter.take(2) |> List.collect()
  println("two:#{two}")
  let window = Iter.from(1..11) |> Iter.skip(2) |> Iter.take(5) |> List.collect()
  println("window:#{window}")

  let any = Iter.from([1, 2, 3])
  let got_any = Iter.any(any, fn x do
    println("any:#{x}")
    x == 1
  end)
  println("any:#{got_any}|#{Iter.count(any)}|#{Iter.any(Iter.from(empty), fn x -> true end)}")
  let all = Iter.from([0, 2, 3])
  let got_all = Iter.all(all, fn x do
    println("all:#{x}")
    x > 0
  end)
  println("all:#{got_all}|#{Iter.count(all)}|#{Iter.all(Iter.from(empty), fn x -> false end)}")
  let find = Iter.from([1, 2, 3])
  let got_find = Iter.find(find, fn x do
    println("find:#{x}")
    x > 1
  end)
  println("find:#{got_find}|#{Iter.count(find)}")

  println("negative:#{List.take(xs, -1)}|#{List.drop(xs, -1)}|#{List.collect(Iter.take(Iter.from(xs), -1))}|#{List.collect(Iter.skip(Iter.from(xs), -1))}")

  let lit_dup = %{"a" => 1, "a" => 2}
  let from_dup = Map.from_list([("a", 1), ("a", 2)])
  let collect_dup = Map.collect(Iter.from([("a", 1), ("a", 2)]))
  println("duplicates:#{Map.size(lit_dup)},#{Map.get(lit_dup, "a")}|#{Map.size(from_dup)},#{Map.get(from_dup, "a")}|#{Map.size(collect_dup)},#{Map.get(collect_dup, "a")}")
  let entries = %{"b" => 2, "a" => 1, "c" => 3}
  let updated = Map.put(Map.delete(entries, "a"), "d", 4)
  println("order:#{Map.keys(entries)}|#{Map.to_list(entries)}|#{Set.to_list(Set.from_list([3, 1, 2]))}|#{Map.keys(updated)}")
end
