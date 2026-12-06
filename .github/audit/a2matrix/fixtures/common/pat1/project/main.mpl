fn main() do
  let (a, b) = (2, 3)
  let sums = for {k, v} in %{1 => 7} do k + v end
  println("#{a+b} #{sums}")
end
