fn main() do
  let bias = 7
  let advance = fn (n :: Int) -> n + bias end
  let bias = 10
  let other = fn (n :: Int) -> n + bias end
  println("#{advance(2)} #{other(2)} #{(advance)(3)}")
end
