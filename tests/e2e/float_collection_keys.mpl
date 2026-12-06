fn main() do
  let z = 0.0
  let neg = -z
  let nan = 0.0 / 0.0
  println("scalar: #{z == neg} #{z.hash() == neg.hash()} #{nan == nan}")
  let m = %{z => 10, 2.5 => 30}
  let updated = Map.put(m, neg, 20)
  println("map lookup: #{Map.has_key(m, neg)} #{Map.size(updated)} #{Map.size(Map.delete(m, neg))}")
  println("map literal: #{Map.size(%{z => 10, neg => 20})} #{m == %{neg => 10, 2.5 => 30}}")
  println("map value: #{Map.get(updated, neg)} #{Map.get(m, z)}")
  let missing = %{nan => 10}
  println("map nan: #{Map.has_key(missing, nan)} #{missing == missing} #{Map.size(Map.put(missing,
    nan,
    20))}")
  let s = Set.add(Set.new(), z)
  println("set lookup: #{Set.contains(s, neg)} #{Set.size(Set.add(s, neg))} #{Set.size(Set.remove(s,
    neg))}")
  let sn = Set.from_list([nan])
  println("set nan: #{Set.contains(sn, nan)} #{sn == sn} #{Set.size(Set.add(sn, nan))}")
  println("set equality: #{s == Set.from_list([neg])} #{s != Set.from_list([2.5])}")
  let made = Map.from_list([(z, 10), (neg, 20)])
  let collected = Map.collect(Iter.from([(z, 10), (neg, 20)]))
  let merged = Map.merge(m, %{neg => 20})
  println("map build: #{Map.size(made)} #{Map.size(collected)} #{Map.size(merged)}")
  println("map build values: #{Map.get(made, neg)} #{Map.get(collected, neg)} #{Map.get(merged,
    neg)}")
  let other = Set.from_list([neg, 2.5])
  println("set build: #{Set.size(Set.from_list([z, neg]))} #{Set.size(Set.collect(Iter.from([
    z,
    neg
  ])))}")
  println("set algebra: #{Set.size(Set.union(s, other))} #{Set.size(Set.intersection(s,
    other))} #{Set.size(Set.difference(s, other))}")
  println("iteration: #{Map.collect(Iter.from(m)) == m} #{Set.collect(Iter.from(other)) == other}")
end
