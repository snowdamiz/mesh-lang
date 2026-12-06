fn main() do
  let max = 9223372036854775807
  let min = -9223372036854775808

  println("#{Iter.reduce(Iter.from([max, 1]), 0, fn a, x -> a + x end)}")
  println("#{Iter.sum(Iter.from([max, 1]))}")
  println("#{Iter.from([0]) |> Iter.take(0) |> Iter.sum()}")
  println("#{Iter.sum(Iter.from([-2, -3]))}")
  println("#{Iter.sum(Iter.from([min]))}")
  println("#{Iter.sum(Iter.from([min, -1]))}")
  println("#{Iter.sum(Iter.from([max]))}")
end
