fn score(n :: Int) -> Int = n + 2
fn main() do
  let original = score(3)
  let score = fn (n :: Int) -> n * 3 end
  println("#{original} #{score(3)} #{(score)(4)}")
end
